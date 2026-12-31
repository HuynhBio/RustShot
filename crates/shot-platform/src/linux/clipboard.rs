//! Linux Clipboard holder via `fork()` (< 1 MB child RAM after parent drops `RawImage`).
//!
//! Child process claims X11 `CLIPBOARD` ownership and sleeps in `poll()` serving
//! `TARGETS` + `image/png` (or `UTF8_STRING`) until overwritten (`SelectionClear`).

use core::ffi::{c_char, c_int, c_long, c_short, c_uchar, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::err;

use super::dl::DynLib;

const POLLIN: c_short = 0x0001;
const PROP_MODE_REPLACE: c_int = 0;
const XA_ATOM: c_ulong = 4;

const EV_SELECTION_CLEAR: c_int = 29;
const EV_SELECTION_REQUEST: c_int = 30;
const EV_SELECTION_NOTIFY: c_int = 31;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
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
    req: XSelectionRequestEvent,
    notify: XSelectionEvent,
    pad: [c_long; 24],
}

extern "C" {
    fn fork() -> c_int;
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

/// Forks a lightweight background holder serving `mime_nul` with `payload` on X11 `CLIPBOARD`.
pub fn copy_bytes_forked(mime_nul: &[u8], payload: &[u8]) -> Result<(), i32> {
    if payload.is_empty() || mime_nul.last() != Some(&0) {
        return Err(err::ERR_INVALID_ARG);
    }

    // SAFETY: Standard POSIX `fork()`; parent returns immediately (0 MB idle RAM) while
    // child serves X11 `CLIPBOARD` until `SelectionClear`, then calls `_exit(0)`.
    unsafe {
        let pid = fork();
        if pid < 0 {
            return Err(err::ERR_IO_FAILED);
        }
        if pid > 0 {
            return Ok(());
        }

        let _ = setsid();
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
    let atom_mime = x_intern(dpy, mime_nul.as_ptr().cast::<c_char>(), 0);

    let _ = x_set_owner(dpy, atom_clipboard, win, 0);
    let _ = x_flush(dpy);

    let fd = x_conn_fd(dpy);
    loop {
        while x_pending(dpy) > 0 {
            let mut ev: XEvent = core::mem::zeroed();
            let _ = x_next_ev(dpy, &mut ev);
            if ev.ev_type == EV_SELECTION_CLEAR {
                let _ = x_close(dpy);
                return;
            }
            if ev.ev_type == EV_SELECTION_REQUEST {
                let req = ev.req;
                let mut reply = XEvent {
                    notify: XSelectionEvent {
                        ev_type: EV_SELECTION_NOTIFY,
                        serial: 0,
                        send_event: 1,
                        display: dpy,
                        requestor: req.requestor,
                        selection: req.selection,
                        target: req.target,
                        property: req.property,
                        time: req.time,
                    },
                };

                if req.target == atom_targets {
                    let targets = [atom_targets, atom_mime];
                    let _ = x_change_prop(
                        dpy,
                        req.requestor,
                        req.property,
                        XA_ATOM,
                        32,
                        PROP_MODE_REPLACE,
                        targets.as_ptr().cast::<c_uchar>(),
                        targets.len() as c_int,
                    );
                } else if req.target == atom_mime {
                    let _ = x_change_prop(
                        dpy,
                        req.requestor,
                        req.property,
                        atom_mime,
                        8,
                        PROP_MODE_REPLACE,
                        payload.as_ptr(),
                        payload.len() as c_int,
                    );
                } else {
                    reply.notify.property = 0;
                }

                let _ = x_send_ev(dpy, req.requestor, 0, 0, &mut reply);
                let _ = x_flush(dpy);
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

