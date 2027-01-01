//! Linux Wayland screen capture via dynamically loaded `libwayland-client.so.0`.
//!
//! Implements direct `zwlr_screencopy_manager_v1` + `wl_shm` + `memfd_create` capture
//! (wlroots/Sway/Hyprland/River), falling back to `xdg-desktop-portal` (`portal.rs`)
//! on compositors that do not expose `zwlr_screencopy_manager_v1` (GNOME/KDE).

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::ptr;

use shot_core::{err, RawImage, Rect};

use super::dl::DynLib;
use super::portal;

const MFD_CLOEXEC: c_uint = 0x0001;
const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const MAP_SHARED: c_int = 1;

const WL_SHM_FORMAT_ARGB8888: u32 = 0;
const WL_SHM_FORMAT_XRGB8888: u32 = 1;
const WL_SHM_FORMAT_ABGR8888: u32 = 0x3432_4241;
const WL_SHM_FORMAT_XBGR8888: u32 = 0x3432_4258;
const WLR_SCREENCOPY_FLAG_Y_INVERT: u32 = 1;

extern "C" {
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    fn ftruncate(fd: c_int, length: i64) -> c_int;
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, length: usize) -> c_int;
    fn close(fd: c_int) -> c_int;
}

type WlDisplayConnectFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type WlDisplayDisconnectFn = unsafe extern "C" fn(*mut c_void);
type WlDisplayRoundtripFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type WlDisplayDispatchFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type WlProxyMarshalFlagsFn = unsafe extern "C" fn(
    *mut c_void,
    u32,
    *const WlInterface,
    u32,
    u32,
    ...
) -> *mut c_void;
type WlProxyAddListenerFn =
    unsafe extern "C" fn(*mut c_void, *const *const c_void, *mut c_void) -> c_int;
type WlProxyDestroyFn = unsafe extern "C" fn(*mut c_void);

#[repr(C)]
struct WlMessage {
    name: *const c_char,
    signature: *const c_char,
    types: *const *const WlInterface,
}

#[repr(C)]
struct WlInterface {
    name: *const c_char,
    version: c_int,
    method_count: c_int,
    methods: *const WlMessage,
    event_count: c_int,
    events: *const WlMessage,
}

// SAFETY: `WlMessage` and `WlInterface` contain static read-only protocol descriptors.
unsafe impl Sync for WlMessage {}
unsafe impl Sync for WlInterface {}

#[repr(transparent)]
struct SyncIfacePtr(*const WlInterface);
// SAFETY: Points only to static immutable `WlInterface` protocol descriptors.
unsafe impl Sync for SyncIfacePtr {}

static NULL_TYPES: [SyncIfacePtr; 4] = [
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
];

static WLR_FRAME_METHODS: [WlMessage; 2] = [
    WlMessage {
        name: b"copy\0".as_ptr().cast::<c_char>(),
        signature: b"o\0".as_ptr().cast::<c_char>(),
        types: NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"destroy\0".as_ptr().cast::<c_char>(),
        signature: b"\0".as_ptr().cast::<c_char>(),
        types: NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
];

static WLR_FRAME_EVENTS: [WlMessage; 4] = [
    WlMessage {
        name: b"buffer\0".as_ptr().cast::<c_char>(),
        signature: b"uuuu\0".as_ptr().cast::<c_char>(),
        types: NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"flags\0".as_ptr().cast::<c_char>(),
        signature: b"u\0".as_ptr().cast::<c_char>(),
        types: NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"ready\0".as_ptr().cast::<c_char>(),
        signature: b"uuu\0".as_ptr().cast::<c_char>(),
        types: NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"failed\0".as_ptr().cast::<c_char>(),
        signature: b"\0".as_ptr().cast::<c_char>(),
        types: NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
];

static WLR_FRAME_INTERFACE: WlInterface = WlInterface {
    name: b"zwlr_screencopy_frame_v1\0".as_ptr().cast::<c_char>(),
    version: 1,
    method_count: 2,
    methods: WLR_FRAME_METHODS.as_ptr(),
    event_count: 4,
    events: WLR_FRAME_EVENTS.as_ptr(),
};

static WLR_CAPTURE_TYPES: [SyncIfacePtr; 3] = [
    SyncIfacePtr(&WLR_FRAME_INTERFACE as *const WlInterface),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
];

static WLR_MGR_METHODS: [WlMessage; 1] = [WlMessage {
    name: b"capture_output\0".as_ptr().cast::<c_char>(),
    signature: b"nio\0".as_ptr().cast::<c_char>(),
    types: WLR_CAPTURE_TYPES.as_ptr().cast::<*const WlInterface>(),
}];

static WLR_MGR_INTERFACE: WlInterface = WlInterface {
    name: b"zwlr_screencopy_manager_v1\0".as_ptr().cast::<c_char>(),
    version: 1,
    method_count: 1,
    methods: WLR_MGR_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

#[repr(C)]
struct WlRegistryListener {
    global: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *const c_char, u32),
    global_remove: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
struct WlOutputListener {
    geometry: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        i32,
        i32,
        i32,
        i32,
        i32,
        *const c_char,
        *const c_char,
        i32,
    ),
    mode: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, i32, i32, i32),
    done: unsafe extern "C" fn(*mut c_void, *mut c_void),
    scale: unsafe extern "C" fn(*mut c_void, *mut c_void, i32),
}

struct OutputGeom {
    x: i32,
    y: i32,
}

unsafe extern "C" fn out_geometry(
    data: *mut c_void,
    _out: *mut c_void,
    x: i32,
    y: i32,
    _pw: i32,
    _ph: i32,
    _sub: i32,
    _make: *const c_char,
    _model: *const c_char,
    _transform: i32,
) {
    let g = &mut *(data.cast::<OutputGeom>());
    g.x = x;
    g.y = y;
}

unsafe extern "C" fn out_mode(_d: *mut c_void, _o: *mut c_void, _f: u32, _w: i32, _h: i32, _r: i32) {}
unsafe extern "C" fn out_done(_d: *mut c_void, _o: *mut c_void) {}
unsafe extern "C" fn out_scale(_d: *mut c_void, _o: *mut c_void, _s: i32) {}

#[repr(C)]
struct WlrFrameListener {
    buffer: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32, u32),
    flags: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
    ready: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32),
    failed: unsafe extern "C" fn(*mut c_void, *mut c_void),
}

struct RegistryState {
    wlr_mgr_name: Option<u32>,
    wl_shm_name: Option<u32>,
    output_names: Vec<u32>,
}

struct FrameState {
    got_buffer: bool,
    format: u32,
    width: u32,
    height: u32,
    stride: u32,
    flags: u32,
    ready: bool,
    failed: bool,
}

unsafe fn cstr_eq(ptr: *const c_char, target: &[u8]) -> bool {
    if ptr.is_null() {
        return false;
    }
    for (i, &b) in target.iter().enumerate() {
        if *ptr.add(i) as u8 != b {
            return false;
        }
    }
    *ptr.add(target.len()) == 0
}

unsafe extern "C" fn registry_global(
    data: *mut c_void,
    _registry: *mut c_void,
    name: u32,
    interface: *const c_char,
    _version: u32,
) {
    let state = &mut *(data.cast::<RegistryState>());
    if cstr_eq(interface, b"zwlr_screencopy_manager_v1") {
        state.wlr_mgr_name = Some(name);
    } else if cstr_eq(interface, b"wl_shm") {
        state.wl_shm_name = Some(name);
    } else if cstr_eq(interface, b"wl_output") {
        state.output_names.push(name);
    }
}

unsafe extern "C" fn registry_global_remove(
    _data: *mut c_void,
    _registry: *mut c_void,
    _name: u32,
) {
}

unsafe extern "C" fn frame_buffer(
    data: *mut c_void,
    _frame: *mut c_void,
    format: u32,
    width: u32,
    height: u32,
    stride: u32,
) {
    let st = &mut *(data.cast::<FrameState>());
    st.got_buffer = true;
    st.format = format;
    st.width = width;
    st.height = height;
    st.stride = stride;
}

unsafe extern "C" fn frame_flags(data: *mut c_void, _frame: *mut c_void, flags: u32) {
    let st = &mut *(data.cast::<FrameState>());
    st.flags = flags;
}

unsafe extern "C" fn frame_ready(
    data: *mut c_void,
    _frame: *mut c_void,
    _sec_hi: u32,
    _sec_lo: u32,
    _nsec: u32,
) {
    let st = &mut *(data.cast::<FrameState>());
    st.ready = true;
}

unsafe extern "C" fn frame_failed(data: *mut c_void, _frame: *mut c_void) {
    let st = &mut *(data.cast::<FrameState>());
    st.failed = true;
}

/// Captures the screen on Wayland via `zwlr_screencopy_manager_v1` or `xdg-desktop-portal`.
pub fn capture_screen(screen_index: Option<usize>) -> Result<RawImage, i32> {
    let wl = DynLib::open_any(&[b"libwayland-client.so.0\0", b"libwayland-client.so\0"])?;

    // SAFETY: Standard `libwayland-client.so.0` C ABI symbols; all proxies, fds, and mmaps
    // are explicitly released before returning.
    unsafe {
        let connect: WlDisplayConnectFn = wl.symbol(b"wl_display_connect\0")?;
        let disconnect: WlDisplayDisconnectFn = wl.symbol(b"wl_display_disconnect\0")?;
        let roundtrip: WlDisplayRoundtripFn = wl.symbol(b"wl_display_roundtrip\0")?;
        let dispatch: WlDisplayDispatchFn = wl.symbol(b"wl_display_dispatch\0")?;
        let marshal_flags: WlProxyMarshalFlagsFn = wl.symbol(b"wl_proxy_marshal_flags\0")?;
        let add_listener: WlProxyAddListenerFn = wl.symbol(b"wl_proxy_add_listener\0")?;
        let proxy_destroy: WlProxyDestroyFn = wl.symbol(b"wl_proxy_destroy\0")?;
        let wl_registry_iface: *const WlInterface = wl.symbol(b"wl_registry_interface\0")?;
        let wl_shm_iface: *const WlInterface = wl.symbol(b"wl_shm_interface\0")?;
        let wl_shm_pool_iface: *const WlInterface = wl.symbol(b"wl_shm_pool_interface\0")?;
        let wl_buffer_iface: *const WlInterface = wl.symbol(b"wl_buffer_interface\0")?;
        let wl_output_iface: *const WlInterface = wl.symbol(b"wl_output_interface\0")?;

        let display = connect(ptr::null());
        if display.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }

        // wl_display::get_registry (opcode 1)
        let registry = marshal_flags(display, 1, wl_registry_iface, 1, 0, ptr::null_mut::<c_void>());
        if registry.is_null() {
            disconnect(display);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let mut reg_state = RegistryState {
            wlr_mgr_name: None,
            wl_shm_name: None,
            output_names: Vec::new(),
        };
        let reg_listener = WlRegistryListener {
            global: registry_global,
            global_remove: registry_global_remove,
        };
        let _ = add_listener(
            registry,
            (&reg_listener as *const WlRegistryListener).cast::<*const c_void>(),
            (&mut reg_state as *mut RegistryState).cast::<c_void>(),
        );
        let _ = roundtrip(display);

        let (Some(mgr_name), Some(shm_name)) = (reg_state.wlr_mgr_name, reg_state.wl_shm_name)
        else {
            proxy_destroy(registry);
            disconnect(display);
            return portal::capture_portal(screen_index);
        };

        // wl_registry::bind (opcode 0) for `wl_shm` and `zwlr_screencopy_manager_v1`.
        let shm = marshal_flags(
            registry,
            0,
            wl_shm_iface,
            1,
            0,
            shm_name,
            b"wl_shm\0".as_ptr().cast::<c_char>(),
            1u32,
            ptr::null_mut::<c_void>(),
        );
        let mgr = marshal_flags(
            registry,
            0,
            &WLR_MGR_INTERFACE as *const WlInterface,
            1,
            0,
            mgr_name,
            b"zwlr_screencopy_manager_v1\0".as_ptr().cast::<c_char>(),
            1u32,
            ptr::null_mut::<c_void>(),
        );

        if shm.is_null() || mgr.is_null() {
            if !mgr.is_null() {
                proxy_destroy(mgr);
            }
            if !shm.is_null() {
                proxy_destroy(shm);
            }
            proxy_destroy(registry);
            disconnect(display);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        // Capture a single `wl_output` proxy into a `RawImage` with its virtual origin `(ox, oy)`.
        let capture_one_output = |out_name: u32| -> Result<RawImage, i32> {
            let output = marshal_flags(
                registry,
                0,
                wl_output_iface,
                2,
                0,
                out_name,
                b"wl_output\0".as_ptr().cast::<c_char>(),
                2u32,
                ptr::null_mut::<c_void>(),
            );
            if output.is_null() {
                return Err(err::ERR_CAPTURE_FAILED);
            }
            let mut geom = OutputGeom { x: 0, y: 0 };
            let olis = WlOutputListener {
                geometry: out_geometry,
                mode: out_mode,
                done: out_done,
                scale: out_scale,
            };
            let _ = add_listener(
                output,
                (&olis as *const WlOutputListener).cast::<*const c_void>(),
                (&mut geom as *mut OutputGeom).cast::<c_void>(),
            );

            // zwlr_screencopy_manager_v1::capture_output (opcode 0)
            let frame = marshal_flags(
                mgr,
                0,
                &WLR_FRAME_INTERFACE as *const WlInterface,
                1,
                0,
                ptr::null_mut::<c_void>(),
                0i32,
                output,
            );
            if frame.is_null() {
                proxy_destroy(output);
                return Err(err::ERR_CAPTURE_FAILED);
            }

            let mut fstate = FrameState {
                got_buffer: false,
                format: 0,
                width: 0,
                height: 0,
                stride: 0,
                flags: 0,
                ready: false,
                failed: false,
            };
            let flistener = WlrFrameListener {
                buffer: frame_buffer,
                flags: frame_flags,
                ready: frame_ready,
                failed: frame_failed,
            };
            let _ = add_listener(
                frame,
                (&flistener as *const WlrFrameListener).cast::<*const c_void>(),
                (&mut fstate as *mut FrameState).cast::<c_void>(),
            );
            let _ = roundtrip(display);

            let res = if fstate.got_buffer
                && fstate.width > 0
                && fstate.height > 0
                && fstate.stride >= fstate.width * 4
            {
                let buf_size = (fstate.stride as usize)
                    .checked_mul(fstate.height as usize)
                    .ok_or(err::ERR_ALLOC_FAILED);
                match buf_size {
                    Ok(size) => {
                        let fd =
                            memfd_create(b"rustshot-wl\0".as_ptr().cast::<c_char>(), MFD_CLOEXEC);
                        if fd < 0 || ftruncate(fd, size as i64) != 0 {
                            if fd >= 0 {
                                let _ = close(fd);
                            }
                            Err(err::ERR_ALLOC_FAILED)
                        } else {
                            let mapped = mmap(
                                ptr::null_mut(),
                                size,
                                PROT_READ | PROT_WRITE,
                                MAP_SHARED,
                                fd,
                                0,
                            );
                            if mapped as isize == -1 {
                                let _ = close(fd);
                                Err(err::ERR_ALLOC_FAILED)
                            } else {
                                let pool = marshal_flags(
                                    shm,
                                    0,
                                    wl_shm_pool_iface,
                                    1,
                                    0,
                                    ptr::null_mut::<c_void>(),
                                    fd,
                                    size as i32,
                                );
                                let buffer = if !pool.is_null() {
                                    marshal_flags(
                                        pool,
                                        0,
                                        wl_buffer_iface,
                                        1,
                                        0,
                                        ptr::null_mut::<c_void>(),
                                        0i32,
                                        fstate.width as i32,
                                        fstate.height as i32,
                                        fstate.stride as i32,
                                        fstate.format,
                                    )
                                } else {
                                    ptr::null_mut()
                                };
                                let img_res = if !buffer.is_null() {
                                    let _ = marshal_flags(frame, 0, ptr::null(), 1, 0, buffer);
                                    while !fstate.ready && !fstate.failed {
                                        if dispatch(display) < 0 {
                                            fstate.failed = true;
                                            break;
                                        }
                                    }
                                    if fstate.ready && !fstate.failed {
                                        convert_shm_to_raw(mapped.cast::<u8>(), &fstate).map(
                                            |mut img| {
                                                img.origin_x = geom.x;
                                                img.origin_y = geom.y;
                                                img
                                            },
                                        )
                                    } else {
                                        Err(err::ERR_CAPTURE_FAILED)
                                    }
                                } else {
                                    Err(err::ERR_CAPTURE_FAILED)
                                };

                                if !buffer.is_null() {
                                    proxy_destroy(buffer);
                                }
                                if !pool.is_null() {
                                    proxy_destroy(pool);
                                }
                                let _ = munmap(mapped, size);
                                let _ = close(fd);
                                img_res
                            }
                        }
                    }
                    Err(e) => Err(e),
                }
            } else {
                Err(err::ERR_CAPTURE_FAILED)
            };

            proxy_destroy(frame);
            proxy_destroy(output);
            res
        };

        let result = if let Some(idx) = screen_index {
            match reg_state.output_names.get(idx) {
                Some(&out_name) => capture_one_output(out_name),
                None => Err(err::ERR_SCREEN_NOT_FOUND),
            }
        } else if reg_state.output_names.len() == 1 {
            capture_one_output(reg_state.output_names[0])
        } else {
            // Multi-monitor Wayland capture: capture all `wl_output`s and stitch into one
            // unified virtual-desktop `RawImage` (handles negative/positive coordinates).
            let mut tiles: Vec<RawImage> = Vec::with_capacity(reg_state.output_names.len());
            for &out_name in &reg_state.output_names {
                if let Ok(tile) = capture_one_output(out_name) {
                    tiles.push(tile);
                }
            }
            stitch_output_tiles(tiles)
        };

        proxy_destroy(mgr);
        proxy_destroy(shm);
        proxy_destroy(registry);
        disconnect(display);

        result
    }
}

fn stitch_output_tiles(tiles: Vec<RawImage>) -> Result<RawImage, i32> {
    if tiles.is_empty() {
        return Err(err::ERR_SCREEN_NOT_FOUND);
    }
    if tiles.len() == 1 {
        return Ok(tiles.into_iter().next().unwrap());
    }
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    for t in &tiles {
        min_x = min_x.min(t.origin_x);
        min_y = min_y.min(t.origin_y);
        max_x = max_x.max(t.origin_x.saturating_add(t.width as i32));
        max_y = max_y.max(t.origin_y.saturating_add(t.height as i32));
    }
    let total_w = (max_x - min_x).max(1) as u32;
    let total_h = (max_y - min_y).max(1) as u32;
    let total_px = (total_w as usize)
        .checked_mul(total_h as usize)
        .ok_or(err::ERR_ALLOC_FAILED)?;
    let mut pixels = vec![0xFF00_0000u32; total_px].into_boxed_slice();

    for t in &tiles {
        let ox = (t.origin_x - min_x) as usize;
        let oy = (t.origin_y - min_y) as usize;
        let tw = t.width as usize;
        let th = t.height as usize;
        for row in 0..th {
            let dst_start = (oy + row) * (total_w as usize) + ox;
            let src_start = row * tw;
            pixels[dst_start..dst_start + tw].copy_from_slice(&t.pixels[src_start..src_start + tw]);
        }
    }
    Ok(RawImage::with_origin(min_x, min_y, total_w, total_h, pixels))
}

unsafe fn convert_shm_to_raw(base: *const u8, f: &FrameState) -> Result<RawImage, i32> {
    let w = f.width as usize;
    let h = f.height as usize;
    let total = w.checked_mul(h).ok_or(err::ERR_ALLOC_FAILED)?;
    let mut pixels = vec![0xFF00_0000u32; total].into_boxed_slice();
    let stride = f.stride as usize;
    let y_invert = (f.flags & WLR_SCREENCOPY_FLAG_Y_INVERT) != 0;
    let swap_rb = matches!(f.format, WL_SHM_FORMAT_ABGR8888 | WL_SHM_FORMAT_XBGR8888);
    let _is_bgra = matches!(f.format, WL_SHM_FORMAT_ARGB8888 | WL_SHM_FORMAT_XRGB8888);

    for y in 0..h {
        let src_y = if y_invert { h - 1 - y } else { y };
        let src_row = base.add(src_y * stride).cast::<u32>();
        let dst_row = &mut pixels[y * w..(y + 1) * w];
        for x in 0..w {
            let px = ptr::read_unaligned(src_row.add(x));
            dst_row[x] = if swap_rb {
                let r = px & 0xFF;
                let g = (px >> 8) & 0xFF;
                let b = (px >> 16) & 0xFF;
                0xFF00_0000 | (r << 16) | (g << 8) | b
            } else {
                px | 0xFF00_0000
            };
        }
    }

    Ok(RawImage::new(f.width, f.height, pixels))
}

extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
    fn fork() -> c_int;
    fn pipe(fds: *mut c_int) -> c_int;
    fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn execlp(file: *const c_char, arg0: *const c_char, ...) -> c_int;
    fn _exit(status: c_int) -> !;
}

fn run_cmd_stdout(cmd: &[u8], arg1: &[u8], arg2: &[u8]) -> Option<Vec<u8>> {
    // SAFETY: Standard POSIX pipe + fork + execlp + read + waitpid.
    unsafe {
        let mut fds = [0 as c_int; 2];
        if pipe(fds.as_mut_ptr()) != 0 {
            return None;
        }
        let pid = fork();
        if pid < 0 {
            let _ = close(fds[0]);
            let _ = close(fds[1]);
            return None;
        }
        if pid == 0 {
            let _ = close(fds[0]);
            let _ = dup2(fds[1], 1);
            let _ = close(fds[1]);
            let c = cmd.as_ptr().cast::<c_char>();
            let a1 = arg1.as_ptr().cast::<c_char>();
            let a2 = arg2.as_ptr().cast::<c_char>();
            execlp(c, c, a1, a2, ptr::null::<c_char>());
            _exit(127);
        }
        let _ = close(fds[1]);
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = read(fds[0], buf.as_mut_ptr().cast::<c_void>(), buf.len());
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > 2 * 1024 * 1024 {
                break;
            }
        }
        let _ = close(fds[0]);
        let mut status: c_int = 0;
        let _ = waitpid(pid, &mut status, 0);
        if ((status >> 8) & 0xFF) == 0 && !out.is_empty() {
            Some(out)
        } else {
            None
        }
    }
}

fn parse_i32_at(bytes: &[u8], start: usize) -> Option<(i32, usize)> {
    let mut i = start;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b':' | b',' | b'[') {
        i += 1;
    }
    let neg = if i < bytes.len() && bytes[i] == b'-' {
        i += 1;
        true
    } else {
        false
    };
    let mut val: i64 = 0;
    let mut digits = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        val = val * 10 + (bytes[i] - b'0') as i64;
        digits += 1;
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    Some((if neg { -val } else { val } as i32, i))
}

fn find_bytes(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from + needle.len() > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| from + p)
}

/// Enumerates visible Wayland window rectangles on Hyprland (`hyprctl clients -j`)
/// and Sway (`swaymsg -t get_tree`) with zero external JSON crates.
pub fn enumerate_wl_windows() -> Vec<Rect> {
    let mut out = Vec::new();
    // SAFETY: NUL-terminated env var names.
    let is_hypr = unsafe { !getenv(b"HYPRLAND_INSTANCE_SIGNATURE\0".as_ptr().cast::<c_char>()).is_null() };
    let is_sway = unsafe { !getenv(b"SWAYSOCK\0".as_ptr().cast::<c_char>()).is_null() };

    if is_hypr {
        if let Some(json) = run_cmd_stdout(b"hyprctl\0", b"clients\0", b"-j\0") {
            let mut pos = 0usize;
            while let Some(at_pos) = find_bytes(&json, b"\"at\":", pos) {
                let Some((x, p1)) = parse_i32_at(&json, at_pos + 5) else {
                    pos = at_pos + 5;
                    continue;
                };
                let Some((y, p2)) = parse_i32_at(&json, p1) else {
                    pos = p1;
                    continue;
                };
                if let Some(sz_pos) = find_bytes(&json, b"\"size\":", p2) {
                    if let Some((w, p3)) = parse_i32_at(&json, sz_pos + 7) {
                        if let Some((h, p4)) = parse_i32_at(&json, p3) {
                            if w >= 24 && h >= 24 {
                                out.push(Rect::new(x, y, w as u32, h as u32));
                            }
                            pos = p4;
                            continue;
                        }
                    }
                }
                pos = p2;
            }
        }
    } else if is_sway {
        if let Some(json) = run_cmd_stdout(b"swaymsg\0", b"-t\0", b"get_tree\0") {
            let mut pos = 0usize;
            while let Some(r_pos) = find_bytes(&json, b"\"rect\":", pos) {
                let Some(xp) = find_bytes(&json, b"\"x\":", r_pos) else { break; };
                let Some((x, p1)) = parse_i32_at(&json, xp + 4) else { pos = xp + 4; continue; };
                let Some(yp) = find_bytes(&json, b"\"y\":", p1) else { break; };
                let Some((y, p2)) = parse_i32_at(&json, yp + 4) else { pos = yp + 4; continue; };
                let Some(wp) = find_bytes(&json, b"\"width\":", p2) else { break; };
                let Some((w, p3)) = parse_i32_at(&json, wp + 8) else { pos = wp + 8; continue; };
                let Some(hp) = find_bytes(&json, b"\"height\":", p3) else { break; };
                let Some((h, p4)) = parse_i32_at(&json, hp + 9) else { pos = hp + 9; continue; };
                if w >= 24 && h >= 24 && w < 8000 && h < 8000 {
                    out.push(Rect::new(x, y, w as u32, h as u32));
                }
                pos = p4;
            }
        }
    }
    out
}
