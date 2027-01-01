//! Linux `xdg-desktop-portal` Screenshot capture via dynamically loaded `libdbus-1.so.3`.
//!
//! Works across Cinnamon (Muffin), GNOME (Mutter), KDE Plasma (KWin), and any Freedesktop
//! Wayland compositor that does not expose `zwlr_screencopy_manager_v1`.
//! Decodes the returned PNG directly into `RawImage` via `libpng16.so` (`png::decode_png`).

use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::ptr;

use shot_core::{err, RawImage, Rect};

use super::dl::DynLib;
use super::png::decode_png;

const DBUS_BUS_SESSION: c_int = 0;
const DBUS_TYPE_BOOLEAN: c_int = b'b' as c_int;
const DBUS_TYPE_INT32: c_int = b'i' as c_int;
const DBUS_TYPE_UINT32: c_int = b'u' as c_int;
const DBUS_TYPE_UINT64: c_int = b't' as c_int;
const DBUS_TYPE_STRING: c_int = b's' as c_int;
const DBUS_TYPE_OBJECT_PATH: c_int = b'o' as c_int;
const DBUS_TYPE_ARRAY: c_int = b'a' as c_int;
const DBUS_TYPE_VARIANT: c_int = b'v' as c_int;
const DBUS_TYPE_DICT_ENTRY: c_int = b'e' as c_int;

const O_RDONLY: c_int = 0;

extern "C" {
    fn open(path: *const c_char, oflag: c_int, ...) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn unlink(path: *const c_char) -> c_int;
}

/// Generous 8-byte aligned storage for `DBusError` (40 bytes on x86_64).
#[repr(C)]
struct DBusErrorBuf([u64; 8]);

/// Generous 8-byte aligned storage for `DBusMessageIter` (72–80 bytes on x86_64).
#[repr(C)]
struct DBusIterBuf([u64; 16]);

type DBusErrorInitFn = unsafe extern "C" fn(*mut DBusErrorBuf);
type DBusErrorFreeFn = unsafe extern "C" fn(*mut DBusErrorBuf);
type DBusErrorIsSetFn = unsafe extern "C" fn(*const DBusErrorBuf) -> u32;
type DBusBusGetFn = unsafe extern "C" fn(c_int, *mut DBusErrorBuf) -> *mut c_void;
type DBusBusAddMatchFn = unsafe extern "C" fn(*mut c_void, *const c_char, *mut DBusErrorBuf);
type DBusBusRemoveMatchFn = unsafe extern "C" fn(*mut c_void, *const c_char, *mut DBusErrorBuf);
type DBusConnectionFlushFn = unsafe extern "C" fn(*mut c_void);
type DBusConnectionSendReplyBlockFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, *mut DBusErrorBuf) -> *mut c_void;
type DBusConnectionReadWriteFn = unsafe extern "C" fn(*mut c_void, c_int) -> u32;
type DBusConnectionPopMessageFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type DBusConnectionUnrefFn = unsafe extern "C" fn(*mut c_void);
type DBusMessageNewMethodCallFn = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
) -> *mut c_void;
type DBusMessageUnrefFn = unsafe extern "C" fn(*mut c_void);
type DBusMessageIsSignalFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> u32;
type DBusMessageGetPathFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type DBusMessageIterInitAppendFn = unsafe extern "C" fn(*mut c_void, *mut DBusIterBuf);
type DBusMessageIterAppendBasicFn =
    unsafe extern "C" fn(*mut DBusIterBuf, c_int, *const c_void) -> u32;
type DBusMessageIterOpenContainerFn =
    unsafe extern "C" fn(*mut DBusIterBuf, c_int, *const c_char, *mut DBusIterBuf) -> u32;
type DBusMessageIterCloseContainerFn =
    unsafe extern "C" fn(*mut DBusIterBuf, *mut DBusIterBuf) -> u32;
type DBusMessageIterInitFn = unsafe extern "C" fn(*mut c_void, *mut DBusIterBuf) -> u32;
type DBusMessageIterGetArgTypeFn = unsafe extern "C" fn(*mut DBusIterBuf) -> c_int;
type DBusMessageIterGetBasicFn = unsafe extern "C" fn(*mut DBusIterBuf, *mut c_void);
type DBusMessageIterRecurseFn = unsafe extern "C" fn(*mut DBusIterBuf, *mut DBusIterBuf);
type DBusMessageIterNextFn = unsafe extern "C" fn(*mut DBusIterBuf) -> u32;

unsafe fn cstr_bytes(p: *const c_char) -> &'static [u8] {
    if p.is_null() {
        return &[];
    }
    let mut len = 0usize;
    while *p.add(len) != 0 {
        len += 1;
    }
    core::slice::from_raw_parts(p.cast::<u8>(), len)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Converts a `file:///path/to/img%201.png` URI into a NUL-terminated filesystem path.
fn decode_file_uri(uri: &[u8]) -> Option<Vec<u8>> {
    let raw = uri.strip_prefix(b"file://")?;
    let mut out = Vec::with_capacity(raw.len() + 1);
    let mut i = 0usize;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out.push(0);
    Some(out)
}

fn read_all_file_cstr(path_nul: &[u8]) -> Result<Vec<u8>, i32> {
    // SAFETY: `path_nul` is NUL-terminated; closes fd before returning.
    unsafe {
        let fd = open(path_nul.as_ptr().cast::<c_char>(), O_RDONLY);
        if fd < 0 {
            return Err(err::ERR_IO_FAILED);
        }
        let mut data = Vec::new();
        let mut buf = [0u8; 65536];
        loop {
            let n = read(fd, buf.as_mut_ptr().cast::<c_void>(), buf.len());
            if n < 0 {
                let _ = close(fd);
                return Err(err::ERR_IO_FAILED);
            }
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n as usize]);
            if data.len() > 64 * 1024 * 1024 {
                let _ = close(fd);
                return Err(err::ERR_ALLOC_FAILED);
            }
        }
        let _ = close(fd);
        Ok(data)
    }
}

/// Silent compositor D-Bus capture (`org.gnome.Shell.Screenshot`, supported by Cinnamon Muffin
/// and GNOME Shell) — zero OS screenshot dialogs for both fullscreen and active window capture.
fn capture_shell_dbus(window_only: bool) -> Result<RawImage, i32> {
    let dbus = DynLib::open_any(&[b"libdbus-1.so.3\0", b"libdbus-1.so\0"])?;

    // SAFETY: Standard `libdbus-1.so.3` C ABI; cleans up message, reply, error, and temp file.
    unsafe {
        let err_init: DBusErrorInitFn = dbus.symbol(b"dbus_error_init\0")?;
        let err_free: DBusErrorFreeFn = dbus.symbol(b"dbus_error_free\0")?;
        let err_is_set: DBusErrorIsSetFn = dbus.symbol(b"dbus_error_is_set\0")?;
        let bus_get: DBusBusGetFn = dbus.symbol(b"dbus_bus_get\0")?;
        let conn_send_block: DBusConnectionSendReplyBlockFn =
            dbus.symbol(b"dbus_connection_send_with_reply_and_block\0")?;
        let conn_unref: DBusConnectionUnrefFn = dbus.symbol(b"dbus_connection_unref\0")?;
        let msg_new_call: DBusMessageNewMethodCallFn =
            dbus.symbol(b"dbus_message_new_method_call\0")?;
        let msg_unref: DBusMessageUnrefFn = dbus.symbol(b"dbus_message_unref\0")?;
        let iter_init_append: DBusMessageIterInitAppendFn =
            dbus.symbol(b"dbus_message_iter_init_append\0")?;
        let iter_append_basic: DBusMessageIterAppendBasicFn =
            dbus.symbol(b"dbus_message_iter_append_basic\0")?;
        let iter_init: DBusMessageIterInitFn = dbus.symbol(b"dbus_message_iter_init\0")?;
        let iter_get_type: DBusMessageIterGetArgTypeFn =
            dbus.symbol(b"dbus_message_iter_get_arg_type\0")?;
        let iter_get_basic: DBusMessageIterGetBasicFn =
            dbus.symbol(b"dbus_message_iter_get_basic\0")?;
        let iter_next: DBusMessageIterNextFn = dbus.symbol(b"dbus_message_iter_next\0")?;

        let mut derr = DBusErrorBuf([0; 8]);
        err_init(&mut derr);
        let conn = bus_get(DBUS_BUS_SESSION, &mut derr);
        if conn.is_null() || err_is_set(&derr) != 0 {
            err_free(&mut derr);
            if !conn.is_null() {
                conn_unref(conn);
            }
            return Err(err::ERR_UNSUPPORTED);
        }

        let tmp_path: &[u8] = if window_only {
            b"/tmp/rustshot_wl_win.png\0"
        } else {
            b"/tmp/rustshot_wl_cap.png\0"
        };
        let method: &[u8] = if window_only {
            b"ScreenshotWindow\0"
        } else {
            b"Screenshot\0"
        };

        // Try `org.cinnamon.Screenshot` (`bsb` / `bbsb`) first, then `org.gnome.Shell.Screenshot` (`bbs` / `bbbs`).
        let targets: [(&[u8], &[u8], &[u8], bool); 2] = [
            (
                b"org.cinnamon.Screenshot\0",
                b"/org/cinnamon/Screenshot\0",
                b"org.cinnamon.Screenshot\0",
                true,
            ),
            (
                b"org.gnome.Shell.Screenshot\0",
                b"/org/gnome/Shell/Screenshot\0",
                b"org.gnome.Shell.Screenshot\0",
                false,
            ),
        ];

        let mut saved_path: Option<Vec<u8>> = None;
        for &(dest, obj_path, iface, is_cinnamon) in &targets {
            let msg = msg_new_call(
                dest.as_ptr().cast::<c_char>(),
                obj_path.as_ptr().cast::<c_char>(),
                iface.as_ptr().cast::<c_char>(),
                method.as_ptr().cast::<c_char>(),
            );
            if msg.is_null() {
                continue;
            }
            let mut it = DBusIterBuf([0; 16]);
            iter_init_append(msg, &mut it);
            let true_v: u32 = 1;
            let false_v: u32 = 0;
            let fname_ptr: *const c_char = tmp_path.as_ptr().cast::<c_char>();
            if is_cinnamon {
                // Cinnamon signatures:
                //   Screenshot(b flash, s filename, b include_cursor) -> bsb
                //   ScreenshotWindow(b include_frame, b flash, s filename, b include_cursor) -> bbsb
                if window_only {
                    let _ = iter_append_basic(
                        &mut it,
                        DBUS_TYPE_BOOLEAN,
                        (&true_v as *const u32).cast::<c_void>(),
                    );
                }
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_BOOLEAN,
                    (&false_v as *const u32).cast::<c_void>(),
                );
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_STRING,
                    (&fname_ptr as *const *const c_char).cast::<c_void>(),
                );
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_BOOLEAN,
                    (&false_v as *const u32).cast::<c_void>(),
                );
            } else {
                // GNOME Shell signatures:
                //   Screenshot(b include_cursor, b flash, s filename) -> bbs
                //   ScreenshotWindow(b include_frame, b include_cursor, b flash, s filename) -> bbbs
                if window_only {
                    let _ = iter_append_basic(
                        &mut it,
                        DBUS_TYPE_BOOLEAN,
                        (&true_v as *const u32).cast::<c_void>(),
                    );
                }
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_BOOLEAN,
                    (&false_v as *const u32).cast::<c_void>(),
                );
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_BOOLEAN,
                    (&false_v as *const u32).cast::<c_void>(),
                );
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_STRING,
                    (&fname_ptr as *const *const c_char).cast::<c_void>(),
                );
            }

            err_init(&mut derr);
            let reply = conn_send_block(conn, msg, 3000, &mut derr);
            msg_unref(msg);
            if reply.is_null() || err_is_set(&derr) != 0 {
                err_free(&mut derr);
                if !reply.is_null() {
                    msg_unref(reply);
                }
                continue;
            }

            let mut rit = DBusIterBuf([0; 16]);
            if iter_init(reply, &mut rit) != 0 && iter_get_type(&mut rit) == DBUS_TYPE_BOOLEAN {
                let mut ok_flag: u32 = 0;
                iter_get_basic(&mut rit, (&mut ok_flag as *mut u32).cast::<c_void>());
                if ok_flag != 0 {
                    if iter_next(&mut rit) != 0 && iter_get_type(&mut rit) == DBUS_TYPE_STRING {
                        let mut p: *const c_char = ptr::null();
                        iter_get_basic(&mut rit, (&mut p as *mut *const c_char).cast::<c_void>());
                        let mut v = cstr_bytes(p).to_vec();
                        v.push(0);
                        saved_path = Some(v);
                    } else {
                        saved_path = Some(tmp_path.to_vec());
                    }
                }
            }
            msg_unref(reply);
            if saved_path.is_some() {
                break;
            }
        }

        conn_unref(conn);

        let path_nul = saved_path.ok_or(err::ERR_UNSUPPORTED)?;
        let data = read_all_file_cstr(&path_nul);
        let _ = unlink(path_nul.as_ptr().cast::<c_char>());
        decode_png(&data?)
    }
}

/// Captures the full Wayland desktop silently: tries compositor D-Bus (`org.gnome.Shell.Screenshot`)
/// first (zero dialog on Cinnamon/GNOME), falling back to non-interactive `xdg-desktop-portal`.
pub fn capture_portal(_screen_index: Option<usize>) -> Result<RawImage, i32> {
    if let Ok(img) = capture_shell_dbus(false) {
        return Ok(img);
    }
    capture_portal_ex(false)
}

/// Lets the user click any window on Cinnamon (`SelectWindow` -> `ScreenshotWindowById`,
/// zero OS screenshot dialog) and returns the cropped window image.
fn capture_cinnamon_select_window() -> Result<RawImage, i32> {
    let dbus = DynLib::open_any(&[b"libdbus-1.so.3\0", b"libdbus-1.so\0"])?;

    // SAFETY: Standard `libdbus-1.so.3` C ABI; cleans up messages, replies, errors, and temp file.
    unsafe {
        let err_init: DBusErrorInitFn = dbus.symbol(b"dbus_error_init\0")?;
        let err_free: DBusErrorFreeFn = dbus.symbol(b"dbus_error_free\0")?;
        let err_is_set: DBusErrorIsSetFn = dbus.symbol(b"dbus_error_is_set\0")?;
        let bus_get: DBusBusGetFn = dbus.symbol(b"dbus_bus_get\0")?;
        let conn_send_block: DBusConnectionSendReplyBlockFn =
            dbus.symbol(b"dbus_connection_send_with_reply_and_block\0")?;
        let conn_unref: DBusConnectionUnrefFn = dbus.symbol(b"dbus_connection_unref\0")?;
        let msg_new_call: DBusMessageNewMethodCallFn =
            dbus.symbol(b"dbus_message_new_method_call\0")?;
        let msg_unref: DBusMessageUnrefFn = dbus.symbol(b"dbus_message_unref\0")?;
        let iter_init_append: DBusMessageIterInitAppendFn =
            dbus.symbol(b"dbus_message_iter_init_append\0")?;
        let iter_append_basic: DBusMessageIterAppendBasicFn =
            dbus.symbol(b"dbus_message_iter_append_basic\0")?;
        let iter_init: DBusMessageIterInitFn = dbus.symbol(b"dbus_message_iter_init\0")?;
        let iter_get_type: DBusMessageIterGetArgTypeFn =
            dbus.symbol(b"dbus_message_iter_get_arg_type\0")?;
        let iter_get_basic: DBusMessageIterGetBasicFn =
            dbus.symbol(b"dbus_message_iter_get_basic\0")?;
        let iter_next: DBusMessageIterNextFn = dbus.symbol(b"dbus_message_iter_next\0")?;

        let mut derr = DBusErrorBuf([0; 8]);
        err_init(&mut derr);
        let conn = bus_get(DBUS_BUS_SESSION, &mut derr);
        if conn.is_null() || err_is_set(&derr) != 0 {
            err_free(&mut derr);
            if !conn.is_null() {
                conn_unref(conn);
            }
            return Err(err::ERR_UNSUPPORTED);
        }

        let dest = b"org.cinnamon.Screenshot\0".as_ptr().cast::<c_char>();
        let obj = b"/org/cinnamon/Screenshot\0".as_ptr().cast::<c_char>();
        let iface = b"org.cinnamon.Screenshot\0".as_ptr().cast::<c_char>();

        // Step 1: `SelectWindow() -> t (u64 window_id)` — crosshair cursor, zero OS dialog.
        let sel_msg = msg_new_call(dest, obj, iface, b"SelectWindow\0".as_ptr().cast::<c_char>());
        if sel_msg.is_null() {
            conn_unref(conn);
            return Err(err::ERR_UNSUPPORTED);
        }
        err_init(&mut derr);
        let sel_reply = conn_send_block(conn, sel_msg, 30_000, &mut derr);
        msg_unref(sel_msg);
        if sel_reply.is_null() || err_is_set(&derr) != 0 {
            let service_missing = err_is_set(&derr) != 0 && {
                let name_ptr = *((&derr as *const DBusErrorBuf).cast::<*const c_char>());
                let name = cstr_bytes(name_ptr);
                name == b"org.freedesktop.DBus.Error.ServiceUnknown"
                    || name == b"org.freedesktop.DBus.Error.NameHasNoOwner"
                    || name == b"org.freedesktop.DBus.Error.UnknownObject"
                    || name == b"org.freedesktop.DBus.Error.UnknownMethod"
                    || name == b"org.freedesktop.DBus.Error.UnknownInterface"
            };
            err_free(&mut derr);
            if !sel_reply.is_null() {
                msg_unref(sel_reply);
            }
            conn_unref(conn);
            // If `org.cinnamon.Screenshot` exists and `SelectWindow` returned an error (e.g. Esc),
            // treat it as user cancellation so RustShot exits cleanly instead of falling back.
            return Err(if service_missing {
                err::ERR_UNSUPPORTED
            } else {
                err::ERR_CANCELLED
            });
        }

        let mut win_id: u64 = 0;
        let mut rit = DBusIterBuf([0; 16]);
        if iter_init(sel_reply, &mut rit) != 0 && iter_get_type(&mut rit) == DBUS_TYPE_UINT64 {
            iter_get_basic(&mut rit, (&mut win_id as *mut u64).cast::<c_void>());
        }
        msg_unref(sel_reply);

        if win_id == 0 {
            conn_unref(conn);
            return Err(err::ERR_CANCELLED);
        }

        // Step 2: `ScreenshotWindowById(t id, b include_frame, b flash, s filename, b include_cursor) -> bs`
        let tmp_path = b"/tmp/rustshot_wl_win.png\0";
        let cap_msg = msg_new_call(
            dest,
            obj,
            iface,
            b"ScreenshotWindowById\0".as_ptr().cast::<c_char>(),
        );
        if cap_msg.is_null() {
            conn_unref(conn);
            return Err(err::ERR_CAPTURE_FAILED);
        }
        let mut it = DBusIterBuf([0; 16]);
        iter_init_append(cap_msg, &mut it);
        let true_v: u32 = 1;
        let false_v: u32 = 0;
        let fname_ptr: *const c_char = tmp_path.as_ptr().cast::<c_char>();
        let _ = iter_append_basic(
            &mut it,
            DBUS_TYPE_UINT64,
            (&win_id as *const u64).cast::<c_void>(),
        );
        let _ = iter_append_basic(
            &mut it,
            DBUS_TYPE_BOOLEAN,
            (&true_v as *const u32).cast::<c_void>(),
        );
        let _ = iter_append_basic(
            &mut it,
            DBUS_TYPE_BOOLEAN,
            (&false_v as *const u32).cast::<c_void>(),
        );
        let _ = iter_append_basic(
            &mut it,
            DBUS_TYPE_STRING,
            (&fname_ptr as *const *const c_char).cast::<c_void>(),
        );
        let _ = iter_append_basic(
            &mut it,
            DBUS_TYPE_BOOLEAN,
            (&false_v as *const u32).cast::<c_void>(),
        );

        err_init(&mut derr);
        let cap_reply = conn_send_block(conn, cap_msg, 3000, &mut derr);
        msg_unref(cap_msg);
        if cap_reply.is_null() || err_is_set(&derr) != 0 {
            err_free(&mut derr);
            if !cap_reply.is_null() {
                msg_unref(cap_reply);
            }
            conn_unref(conn);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let mut saved_path: Option<Vec<u8>> = None;
        let mut crit = DBusIterBuf([0; 16]);
        if iter_init(cap_reply, &mut crit) != 0 && iter_get_type(&mut crit) == DBUS_TYPE_BOOLEAN {
            let mut ok_flag: u32 = 0;
            iter_get_basic(&mut crit, (&mut ok_flag as *mut u32).cast::<c_void>());
            if ok_flag != 0 {
                if iter_next(&mut crit) != 0 && iter_get_type(&mut crit) == DBUS_TYPE_STRING {
                    let mut p: *const c_char = ptr::null();
                    iter_get_basic(&mut crit, (&mut p as *mut *const c_char).cast::<c_void>());
                    let mut v = cstr_bytes(p).to_vec();
                    v.push(0);
                    saved_path = Some(v);
                } else {
                    saved_path = Some(tmp_path.to_vec());
                }
            }
        }
        msg_unref(cap_reply);
        conn_unref(conn);

        let path_nul = saved_path.ok_or(err::ERR_CAPTURE_FAILED)?;
        let data = read_all_file_cstr(&path_nul);
        let _ = unlink(path_nul.as_ptr().cast::<c_char>());
        decode_png(&data?)
    }
}

/// Captures a specific screen region silently via compositor D-Bus (`ScreenshotArea`) for
/// Wayland screen recording on Cinnamon (`iiiibsb`) and GNOME (`iiiibs`), with zero OS dialog.
pub fn capture_area_silent(region: Rect) -> Result<RawImage, i32> {
    if region.is_empty() {
        return Err(err::ERR_INVALID_ARG);
    }
    let dbus = DynLib::open_any(&[b"libdbus-1.so.3\0", b"libdbus-1.so\0"])?;

    // SAFETY: Standard `libdbus-1.so.3` C ABI; cleans up message, reply, error, and temp file.
    unsafe {
        let err_init: DBusErrorInitFn = dbus.symbol(b"dbus_error_init\0")?;
        let err_free: DBusErrorFreeFn = dbus.symbol(b"dbus_error_free\0")?;
        let err_is_set: DBusErrorIsSetFn = dbus.symbol(b"dbus_error_is_set\0")?;
        let bus_get: DBusBusGetFn = dbus.symbol(b"dbus_bus_get\0")?;
        let conn_send_block: DBusConnectionSendReplyBlockFn =
            dbus.symbol(b"dbus_connection_send_with_reply_and_block\0")?;
        let conn_unref: DBusConnectionUnrefFn = dbus.symbol(b"dbus_connection_unref\0")?;
        let msg_new_call: DBusMessageNewMethodCallFn =
            dbus.symbol(b"dbus_message_new_method_call\0")?;
        let msg_unref: DBusMessageUnrefFn = dbus.symbol(b"dbus_message_unref\0")?;
        let iter_init_append: DBusMessageIterInitAppendFn =
            dbus.symbol(b"dbus_message_iter_init_append\0")?;
        let iter_append_basic: DBusMessageIterAppendBasicFn =
            dbus.symbol(b"dbus_message_iter_append_basic\0")?;
        let iter_init: DBusMessageIterInitFn = dbus.symbol(b"dbus_message_iter_init\0")?;
        let iter_get_type: DBusMessageIterGetArgTypeFn =
            dbus.symbol(b"dbus_message_iter_get_arg_type\0")?;
        let iter_get_basic: DBusMessageIterGetBasicFn =
            dbus.symbol(b"dbus_message_iter_get_basic\0")?;
        let iter_next: DBusMessageIterNextFn = dbus.symbol(b"dbus_message_iter_next\0")?;

        let mut derr = DBusErrorBuf([0; 8]);
        err_init(&mut derr);
        let conn = bus_get(DBUS_BUS_SESSION, &mut derr);
        if conn.is_null() || err_is_set(&derr) != 0 {
            err_free(&mut derr);
            if !conn.is_null() {
                conn_unref(conn);
            }
            return Err(err::ERR_UNSUPPORTED);
        }

        let tmp_path = b"/tmp/rustshot_wl_rec.png\0";
        let targets: [(&[u8], &[u8], &[u8], bool); 2] = [
            (
                b"org.cinnamon.Screenshot\0",
                b"/org/cinnamon/Screenshot\0",
                b"org.cinnamon.Screenshot\0",
                true,
            ),
            (
                b"org.gnome.Shell.Screenshot\0",
                b"/org/gnome/Shell/Screenshot\0",
                b"org.gnome.Shell.Screenshot\0",
                false,
            ),
        ];

        let mut saved_path: Option<Vec<u8>> = None;
        for &(dest, obj_path, iface, is_cinnamon) in &targets {
            let msg = msg_new_call(
                dest.as_ptr().cast::<c_char>(),
                obj_path.as_ptr().cast::<c_char>(),
                iface.as_ptr().cast::<c_char>(),
                b"ScreenshotArea\0".as_ptr().cast::<c_char>(),
            );
            if msg.is_null() {
                continue;
            }
            let mut it = DBusIterBuf([0; 16]);
            iter_init_append(msg, &mut it);
            let x_v: i32 = region.x;
            let y_v: i32 = region.y;
            let w_v: i32 = region.w as i32;
            let h_v: i32 = region.h as i32;
            let false_v: u32 = 0;
            let fname_ptr: *const c_char = tmp_path.as_ptr().cast::<c_char>();

            let _ = iter_append_basic(&mut it, DBUS_TYPE_INT32, (&x_v as *const i32).cast::<c_void>());
            let _ = iter_append_basic(&mut it, DBUS_TYPE_INT32, (&y_v as *const i32).cast::<c_void>());
            let _ = iter_append_basic(&mut it, DBUS_TYPE_INT32, (&w_v as *const i32).cast::<c_void>());
            let _ = iter_append_basic(&mut it, DBUS_TYPE_INT32, (&h_v as *const i32).cast::<c_void>());
            if is_cinnamon {
                // Pass `false` for both boolean flags (`iiiibsb`) so Cinnamon's white flash animation
                // is guaranteed disabled across all Cinnamon versions.
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_BOOLEAN,
                    (&false_v as *const u32).cast::<c_void>(),
                );
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_STRING,
                    (&fname_ptr as *const *const c_char).cast::<c_void>(),
                );
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_BOOLEAN,
                    (&false_v as *const u32).cast::<c_void>(),
                );
            } else {
                // GNOME `ScreenshotArea(i x, i y, i w, i h, b flash, s filename)`
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_BOOLEAN,
                    (&false_v as *const u32).cast::<c_void>(),
                );
                let _ = iter_append_basic(
                    &mut it,
                    DBUS_TYPE_STRING,
                    (&fname_ptr as *const *const c_char).cast::<c_void>(),
                );
            }

            err_init(&mut derr);
            let reply = conn_send_block(conn, msg, 1500, &mut derr);
            msg_unref(msg);
            if reply.is_null() || err_is_set(&derr) != 0 {
                err_free(&mut derr);
                if !reply.is_null() {
                    msg_unref(reply);
                }
                continue;
            }

            let mut rit = DBusIterBuf([0; 16]);
            if iter_init(reply, &mut rit) != 0 && iter_get_type(&mut rit) == DBUS_TYPE_BOOLEAN {
                let mut ok_flag: u32 = 0;
                iter_get_basic(&mut rit, (&mut ok_flag as *mut u32).cast::<c_void>());
                if ok_flag != 0 {
                    if iter_next(&mut rit) != 0 && iter_get_type(&mut rit) == DBUS_TYPE_STRING {
                        let mut p: *const c_char = ptr::null();
                        iter_get_basic(&mut rit, (&mut p as *mut *const c_char).cast::<c_void>());
                        let mut v = cstr_bytes(p).to_vec();
                        v.push(0);
                        saved_path = Some(v);
                    } else {
                        saved_path = Some(tmp_path.to_vec());
                    }
                }
            }
            msg_unref(reply);
            if saved_path.is_some() {
                break;
            }
        }

        conn_unref(conn);

        let path_nul = saved_path.ok_or(err::ERR_UNSUPPORTED)?;
        let data = read_all_file_cstr(&path_nul);
        let _ = unlink(path_nul.as_ptr().cast::<c_char>());
        decode_png(&data?)
    }
}

/// Captures a user-selected Wayland window via Cinnamon's click-to-pick `SelectWindow` +
/// `ScreenshotWindowById` (zero OS dialog). Returns `ERR_UNSUPPORTED` on other Wayland DEs/WMs
/// so `shot-app` opens RustShot's own 1-click hover-to-snap overlay instead of auto-capturing
/// the terminal.
pub fn capture_active_window_silent() -> Result<RawImage, i32> {
    capture_cinnamon_select_window()
}

fn capture_portal_ex(interactive: bool) -> Result<RawImage, i32> {
    let dbus = DynLib::open_any(&[b"libdbus-1.so.3\0", b"libdbus-1.so\0"])?;

    // SAFETY: Standard `libdbus-1.so.3` C ABI; every message, error, match rule, and connection
    // reference is cleaned up before returning.
    unsafe {
        let err_init: DBusErrorInitFn = dbus.symbol(b"dbus_error_init\0")?;
        let err_free: DBusErrorFreeFn = dbus.symbol(b"dbus_error_free\0")?;
        let err_is_set: DBusErrorIsSetFn = dbus.symbol(b"dbus_error_is_set\0")?;
        let bus_get: DBusBusGetFn = dbus.symbol(b"dbus_bus_get\0")?;
        let bus_add_match: DBusBusAddMatchFn = dbus.symbol(b"dbus_bus_add_match\0")?;
        let bus_remove_match: DBusBusRemoveMatchFn = dbus.symbol(b"dbus_bus_remove_match\0")?;
        let conn_flush: DBusConnectionFlushFn = dbus.symbol(b"dbus_connection_flush\0")?;
        let conn_send_block: DBusConnectionSendReplyBlockFn =
            dbus.symbol(b"dbus_connection_send_with_reply_and_block\0")?;
        let conn_rw: DBusConnectionReadWriteFn = dbus.symbol(b"dbus_connection_read_write\0")?;
        let conn_pop: DBusConnectionPopMessageFn = dbus.symbol(b"dbus_connection_pop_message\0")?;
        let conn_unref: DBusConnectionUnrefFn = dbus.symbol(b"dbus_connection_unref\0")?;
        let msg_new_call: DBusMessageNewMethodCallFn =
            dbus.symbol(b"dbus_message_new_method_call\0")?;
        let msg_unref: DBusMessageUnrefFn = dbus.symbol(b"dbus_message_unref\0")?;
        let msg_is_signal: DBusMessageIsSignalFn = dbus.symbol(b"dbus_message_is_signal\0")?;
        let msg_get_path: DBusMessageGetPathFn = dbus.symbol(b"dbus_message_get_path\0")?;
        let iter_init_append: DBusMessageIterInitAppendFn =
            dbus.symbol(b"dbus_message_iter_init_append\0")?;
        let iter_append_basic: DBusMessageIterAppendBasicFn =
            dbus.symbol(b"dbus_message_iter_append_basic\0")?;
        let iter_open_container: DBusMessageIterOpenContainerFn =
            dbus.symbol(b"dbus_message_iter_open_container\0")?;
        let iter_close_container: DBusMessageIterCloseContainerFn =
            dbus.symbol(b"dbus_message_iter_close_container\0")?;
        let iter_init: DBusMessageIterInitFn = dbus.symbol(b"dbus_message_iter_init\0")?;
        let iter_get_type: DBusMessageIterGetArgTypeFn =
            dbus.symbol(b"dbus_message_iter_get_arg_type\0")?;
        let iter_get_basic: DBusMessageIterGetBasicFn =
            dbus.symbol(b"dbus_message_iter_get_basic\0")?;
        let iter_recurse: DBusMessageIterRecurseFn = dbus.symbol(b"dbus_message_iter_recurse\0")?;
        let iter_next: DBusMessageIterNextFn = dbus.symbol(b"dbus_message_iter_next\0")?;

        let mut derr = DBusErrorBuf([0; 8]);
        err_init(&mut derr);
        let conn = bus_get(DBUS_BUS_SESSION, &mut derr);
        if conn.is_null() || err_is_set(&derr) != 0 {
            err_free(&mut derr);
            if !conn.is_null() {
                conn_unref(conn);
            }
            return Err(err::ERR_UNSUPPORTED);
        }

        let match_rule =
            b"type='signal',interface='org.freedesktop.portal.Request',member='Response'\0";
        bus_add_match(conn, match_rule.as_ptr().cast::<c_char>(), &mut derr);
        if err_is_set(&derr) != 0 {
            err_free(&mut derr);
            conn_unref(conn);
            return Err(err::ERR_UNSUPPORTED);
        }
        conn_flush(conn);

        let msg = msg_new_call(
            b"org.freedesktop.portal.Desktop\0".as_ptr().cast::<c_char>(),
            b"/org/freedesktop/portal/desktop\0".as_ptr().cast::<c_char>(),
            b"org.freedesktop.portal.Screenshot\0".as_ptr().cast::<c_char>(),
            b"Screenshot\0".as_ptr().cast::<c_char>(),
        );
        if msg.is_null() {
            bus_remove_match(conn, match_rule.as_ptr().cast::<c_char>(), ptr::null_mut());
            conn_unref(conn);
            return Err(err::ERR_UNSUPPORTED);
        }

        // Build args: ("", {"interactive": false, "modal": false})
        let mut root_iter = DBusIterBuf([0; 16]);
        iter_init_append(msg, &mut root_iter);
        let empty_str: *const c_char = b"\0".as_ptr().cast::<c_char>();
        let _ = iter_append_basic(
            &mut root_iter,
            DBUS_TYPE_STRING,
            (&empty_str as *const *const c_char).cast::<c_void>(),
        );

        let mut dict_iter = DBusIterBuf([0; 16]);
        if iter_open_container(
            &mut root_iter,
            DBUS_TYPE_ARRAY,
            b"{sv}\0".as_ptr().cast::<c_char>(),
            &mut dict_iter,
        ) != 0
        {
            for key in [b"interactive\0".as_slice(), b"modal\0".as_slice()] {
                let mut entry_iter = DBusIterBuf([0; 16]);
                if iter_open_container(&mut dict_iter, DBUS_TYPE_DICT_ENTRY, ptr::null(), &mut entry_iter) != 0 {
                    let kptr: *const c_char = key.as_ptr().cast::<c_char>();
                    let _ = iter_append_basic(
                        &mut entry_iter,
                        DBUS_TYPE_STRING,
                        (&kptr as *const *const c_char).cast::<c_void>(),
                    );
                    let mut var_iter = DBusIterBuf([0; 16]);
                    if iter_open_container(
                        &mut entry_iter,
                        DBUS_TYPE_VARIANT,
                        b"b\0".as_ptr().cast::<c_char>(),
                        &mut var_iter,
                    ) != 0
                    {
                        let flag_val: u32 = if interactive && key == b"interactive\0" { 1 } else { 0 };
                        let _ = iter_append_basic(
                            &mut var_iter,
                            DBUS_TYPE_BOOLEAN,
                            (&flag_val as *const u32).cast::<c_void>(),
                        );
                        let _ = iter_close_container(&mut entry_iter, &mut var_iter);
                    }
                    let _ = iter_close_container(&mut dict_iter, &mut entry_iter);
                }
            }
            let _ = iter_close_container(&mut root_iter, &mut dict_iter);
        }

        let reply = conn_send_block(conn, msg, 5000, &mut derr);
        msg_unref(msg);
        if reply.is_null() || err_is_set(&derr) != 0 {
            err_free(&mut derr);
            if !reply.is_null() {
                msg_unref(reply);
            }
            bus_remove_match(conn, match_rule.as_ptr().cast::<c_char>(), ptr::null_mut());
            conn_unref(conn);
            return Err(err::ERR_UNSUPPORTED);
        }

        let mut req_path = Vec::new();
        let mut r_iter = DBusIterBuf([0; 16]);
        if iter_init(reply, &mut r_iter) != 0
            && iter_get_type(&mut r_iter) == DBUS_TYPE_OBJECT_PATH
        {
            let mut p: *const c_char = ptr::null();
            iter_get_basic(&mut r_iter, (&mut p as *mut *const c_char).cast::<c_void>());
            req_path.extend_from_slice(cstr_bytes(p));
        }
        msg_unref(reply);

        if req_path.is_empty() {
            bus_remove_match(conn, match_rule.as_ptr().cast::<c_char>(), ptr::null_mut());
            conn_unref(conn);
            return Err(err::ERR_UNSUPPORTED);
        }

        // Wait up to 30 seconds for `org.freedesktop.portal.Request.Response`.
        let mut uri_bytes: Option<Vec<u8>> = None;
        let mut cancelled = false;
        let wait_ticks = if interactive { 120 } else { 60 };
        for _ in 0..wait_ticks {
            if conn_rw(conn, 250) == 0 {
                break;
            }
            loop {
                let incoming = conn_pop(conn);
                if incoming.is_null() {
                    break;
                }
                let is_resp = msg_is_signal(
                    incoming,
                    b"org.freedesktop.portal.Request\0".as_ptr().cast::<c_char>(),
                    b"Response\0".as_ptr().cast::<c_char>(),
                ) != 0;
                if is_resp && cstr_bytes(msg_get_path(incoming)) == req_path.as_slice() {
                    let mut s_iter = DBusIterBuf([0; 16]);
                    if iter_init(incoming, &mut s_iter) != 0
                        && iter_get_type(&mut s_iter) == DBUS_TYPE_UINT32
                    {
                        let mut code: u32 = 1;
                        iter_get_basic(&mut s_iter, (&mut code as *mut u32).cast::<c_void>());
                        if code != 0 {
                            cancelled = true;
                        } else if iter_next(&mut s_iter) != 0
                            && iter_get_type(&mut s_iter) == DBUS_TYPE_ARRAY
                        {
                            let mut a_iter = DBusIterBuf([0; 16]);
                            iter_recurse(&mut s_iter, &mut a_iter);
                            while iter_get_type(&mut a_iter) == DBUS_TYPE_DICT_ENTRY {
                                let mut e_iter = DBusIterBuf([0; 16]);
                                iter_recurse(&mut a_iter, &mut e_iter);
                                if iter_get_type(&mut e_iter) == DBUS_TYPE_STRING {
                                    let mut kptr: *const c_char = ptr::null();
                                    iter_get_basic(
                                        &mut e_iter,
                                        (&mut kptr as *mut *const c_char).cast::<c_void>(),
                                    );
                                    if cstr_bytes(kptr) == b"uri"
                                        && iter_next(&mut e_iter) != 0
                                        && iter_get_type(&mut e_iter) == DBUS_TYPE_VARIANT
                                    {
                                        let mut v_iter = DBusIterBuf([0; 16]);
                                        iter_recurse(&mut e_iter, &mut v_iter);
                                        if iter_get_type(&mut v_iter) == DBUS_TYPE_STRING {
                                            let mut uptr: *const c_char = ptr::null();
                                            iter_get_basic(
                                                &mut v_iter,
                                                (&mut uptr as *mut *const c_char).cast::<c_void>(),
                                            );
                                            uri_bytes = Some(cstr_bytes(uptr).to_vec());
                                        }
                                    }
                                }
                                if iter_next(&mut a_iter) == 0 {
                                    break;
                                }
                            }
                        }
                    }
                    msg_unref(incoming);
                    break;
                }
                msg_unref(incoming);
            }
            if uri_bytes.is_some() || cancelled {
                break;
            }
        }

        bus_remove_match(conn, match_rule.as_ptr().cast::<c_char>(), ptr::null_mut());
        conn_unref(conn);

        if cancelled {
            return Err(err::ERR_CANCELLED);
        }
        let uri = uri_bytes.ok_or(err::ERR_CAPTURE_FAILED)?;
        let path_nul = decode_file_uri(&uri).ok_or(err::ERR_CAPTURE_FAILED)?;
        let png_data = read_all_file_cstr(&path_nul)?;
        decode_png(&png_data)
    }
}
