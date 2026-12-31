//! Linux Clipboard holder via double-`fork()` (< 1 MB grandchild RAM after parent drops `RawImage`).
//!
//! Grandchild claims X11 `CLIPBOARD` ownership and sleeps in `poll()` serving
//! `TARGETS` + `image/png` (or `UTF8_STRING`), using X11 `INCR` chunked transfer
//! for large payloads (> 200 KB) until overwritten (`SelectionClear`).

use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_short, c_uchar, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::err;

use super::dl::DynLib;

const POLLIN: c_short = 0x0001;
const PROP_MODE_REPLACE: c_int = 0;
const XA_ATOM: c_ulong = 4;
const PROPERTY_CHANGE_MASK: c_long = 1 << 22;
const PROPERTY_DELETE: c_int = 1;

const EV_PROPERTY_NOTIFY: c_int = 28;
const EV_SELECTION_CLEAR: c_int = 29;
const EV_SELECTION_REQUEST: c_int = 30;
const EV_SELECTION_NOTIFY: c_int = 31;

/// Payloads larger than 200 KB use X11 `INCR` chunked protocol to stay under `XMaxRequestSize`.
const INCR_THRESHOLD: usize = 200 * 1024;
const INCR_CHUNK: usize = 64 * 1024;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XPropertyEvent {
    ev_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    window: c_ulong,
    atom: c_ulong,
    time: c_ulong,
    state: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XSelectionRequestEvent {
    ev_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    owner: c_ulong,
    requestor: c_ulong,
    selection: c_ulong,
    target: c_ulong,
    property: c_ulong,
    time: c_ulong,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XSelectionEvent {
    ev_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    requestor: c_ulong,
    selection: c_ulong,
    target: c_ulong,
    property: c_ulong,
    time: c_ulong,
}

#[repr(C)]
union XEvent {
    ev_type: c_int,
    prop: XPropertyEvent,
    req: XSelectionRequestEvent,
    notify: XSelectionEvent,
    pad: [c_long; 24],
}

extern "C" {
    fn fork() -> c_int;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
    fn setsid() -> c_int;
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
}

type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XDefaultScreenFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XRootWindowFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_ulong;
type XCreateSimpleWindowFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_uint,
    c_ulong,
    c_ulong,
) -> c_ulong;
type XInternAtomFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_ulong;
type XSetSelectionOwnerFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_ulong, c_ulong) -> c_int;
type XSelectInputFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_long) -> c_int;
type XChangePropertyFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_ulong,
    c_ulong,
    c_int,
    c_int,
    *const c_uchar,
    c_int,
) -> c_int;
type XSendEventFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_long, *mut XEvent) -> c_int;
type XFlushFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XPendingFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XNextEventFn = unsafe extern "C" fn(*mut c_void, *mut XEvent) -> c_int;
type XConnectionNumberFn = unsafe extern "C" fn(*mut c_void) -> c_int;

struct IncrTransfer {
    requestor: c_ulong,
    property: c_ulong,
    offset: usize,
}

/// Double-forks a lightweight background holder serving `mime_nul` with `payload` on X11 `CLIPBOARD`.
/// Double-fork prevents zombie processes even if the parent continues running.
pub fn copy_bytes_forked(mime_nul: &[u8], payload: &[u8]) -> Result<(), i32> {
    if payload.is_empty() || mime_nul.last() != Some(&0) {
        return Err(err::ERR_INVALID_ARG);
    }

    // SAFETY: Standard POSIX double-fork; intermediate child exits immediately and is reaped
    // by `waitpid`, leaving the grandchild orphaned to init/systemd with zero zombies.
    unsafe {
        let pid1 = fork();
        if pid1 < 0 {
            return Err(err::ERR_IO_FAILED);
        }
        if pid1 > 0 {
            let mut status: c_int = 0;
            let _ = waitpid(pid1, &mut status, 0);
            return Ok(());
        }

        let _ = setsid();
        let pid2 = fork();
        if pid2 != 0 {
            _exit(0);
        }

        serve_x11_clipboard_child(mime_nul, payload);
        _exit(0);
    }
}

unsafe fn serve_x11_clipboard_child(mime_nul: &[u8], payload: &[u8]) {
    let Ok(x11) = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"]) else {
        return;
    };
    let Ok(x_open): Result<XOpenDisplayFn, _> = x11.symbol(b"XOpenDisplay\0") else {
        return;
    };
    let Ok(x_close): Result<XCloseDisplayFn, _> = x11.symbol(b"XCloseDisplay\0") else {
        return;
    };
    let Ok(x_screen): Result<XDefaultScreenFn, _> = x11.symbol(b"XDefaultScreen\0") else {
        return;
    };
    let Ok(x_root): Result<XRootWindowFn, _> = x11.symbol(b"XRootWindow\0") else {
        return;
    };
    let Ok(x_create_win): Result<XCreateSimpleWindowFn, _> =
        x11.symbol(b"XCreateSimpleWindow\0")
    else {
        return;
    };
    let Ok(x_intern): Result<XInternAtomFn, _> = x11.symbol(b"XInternAtom\0") else {
        return;
    };
    let Ok(x_set_owner): Result<XSetSelectionOwnerFn, _> =
        x11.symbol(b"XSetSelectionOwner\0")
    else {
        return;
    };
    let Ok(x_select_input): Result<XSelectInputFn, _> = x11.symbol(b"XSelectInput\0") else {
        return;
    };
    let Ok(x_change_prop): Result<XChangePropertyFn, _> = x11.symbol(b"XChangeProperty\0") else {
        return;
    };
    let Ok(x_send_ev): Result<XSendEventFn, _> = x11.symbol(b"XSendEvent\0") else {
        return;
    };
    let Ok(x_flush): Result<XFlushFn, _> = x11.symbol(b"XFlush\0") else {
        return;
    };
    let Ok(x_pending): Result<XPendingFn, _> = x11.symbol(b"XPending\0") else {
        return;
    };
    let Ok(x_next_ev): Result<XNextEventFn, _> = x11.symbol(b"XNextEvent\0") else {
        return;
    };
    let Ok(x_conn_fd): Result<XConnectionNumberFn, _> = x11.symbol(b"XConnectionNumber\0") else {
        return;
    };

    let dpy = x_open(ptr::null());
    if dpy.is_null() {
        return;
    }

    let root = x_root(dpy, x_screen(dpy));
    let win = x_create_win(dpy, root, 0, 0, 1, 1, 0, 0, 0);
    let atom_clipboard = x_intern(dpy, b"CLIPBOARD\0".as_ptr().cast::<c_char>(), 0);
    let atom_targets = x_intern(dpy, b"TARGETS\0".as_ptr().cast::<c_char>(), 0);
    let atom_incr = x_intern(dpy, b"INCR\0".as_ptr().cast::<c_char>(), 0);
    let atom_mime = x_intern(dpy, mime_nul.as_ptr().cast::<c_char>(), 0);

    let _ = x_set_owner(dpy, atom_clipboard, win, 0);
    let _ = x_flush(dpy);

    let mut active_incr: Vec<IncrTransfer> = Vec::new();
    let fd = x_conn_fd(dpy);

    loop {
        while x_pending(dpy) > 0 {
            let mut ev: XEvent = core::mem::zeroed();
            let _ = x_next_ev(dpy, &mut ev);
            match ev.ev_type {
                EV_SELECTION_CLEAR => {
                    let _ = x_close(dpy);
                    return;
                }
                EV_SELECTION_REQUEST => {
                    let req = ev.req;
                    let prop = if req.property == 0 {
                        req.target
                    } else {
                        req.property
                    };
                    let mut reply = XEvent {
                        notify: XSelectionEvent {
                            ev_type: EV_SELECTION_NOTIFY,
                            serial: 0,
                            send_event: 1,
                            display: dpy,
                            requestor: req.requestor,
                            selection: req.selection,
                            target: req.target,
                            property: prop,
                            time: req.time,
                        },
                    };

                    if req.target == atom_targets {
                        let targets = [atom_targets, atom_mime];
                        let _ = x_change_prop(
                            dpy,
                            req.requestor,
                            prop,
                            XA_ATOM,
                            32,
                            PROP_MODE_REPLACE,
                            targets.as_ptr().cast::<c_uchar>(),
                            targets.len() as c_int,
                        );
                    } else if req.target == atom_mime {
                        if payload.len() > INCR_THRESHOLD {
                            // Initiate ICCCM INCR transfer for large PNG payloads.
                            let _ = x_select_input(dpy, req.requestor, PROPERTY_CHANGE_MASK);
                            let total_len: c_ulong = payload.len() as c_ulong;
                            let _ = x_change_prop(
                                dpy,
                                req.requestor,
                                prop,
                                atom_incr,
                                32,
                                PROP_MODE_REPLACE,
                                (&total_len as *const c_ulong).cast::<c_uchar>(),
                                1,
                            );
                            active_incr.push(IncrTransfer {
                                requestor: req.requestor,
                                property: prop,
                                offset: 0,
                            });
                        } else {
                            let _ = x_change_prop(
                                dpy,
                                req.requestor,
                                prop,
                                atom_mime,
                                8,
                                PROP_MODE_REPLACE,
                                payload.as_ptr(),
                                payload.len() as c_int,
                            );
                        }
                    } else {
                        reply.notify.property = 0;
                    }

                    let _ = x_send_ev(dpy, req.requestor, 0, 0, &mut reply);
                    let _ = x_flush(dpy);
                }
                EV_PROPERTY_NOTIFY => {
                    let p = ev.prop;
                    if p.state == PROPERTY_DELETE {
                        if let Some(idx) = active_incr
                            .iter()
                            .position(|t| t.requestor == p.window && t.property == p.atom)
                        {
                            let off = active_incr[idx].offset;
                            if off >= payload.len() {
                                // Send empty property to signal end of INCR transfer.
                                let _ = x_change_prop(
                                    dpy,
                                    p.window,
                                    p.atom,
                                    atom_mime,
                                    8,
                                    PROP_MODE_REPLACE,
                                    ptr::null(),
                                    0,
                                );
                                active_incr.swap_remove(idx);
                            } else {
                                let end = (off + INCR_CHUNK).min(payload.len());
                                let chunk = &payload[off..end];
                                let _ = x_change_prop(
                                    dpy,
                                    p.window,
                                    p.atom,
                                    atom_mime,
                                    8,
                                    PROP_MODE_REPLACE,
                                    chunk.as_ptr(),
                                    chunk.len() as c_int,
                                );
                                active_incr[idx].offset = end;
                            }
                            let _ = x_flush(dpy);
                        }
                    }
                }
                _ => {}
            }
        }

        let mut pfd = PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        };
        if poll(&mut pfd, 1, -1) < 0 {
            break;
        }
    }

    let _ = x_close(dpy);
}
