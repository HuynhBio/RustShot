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
    fn getenv(name: *const c_char) -> *const c_char;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
    fn setsid() -> c_int;
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn signal(sig: c_int, handler: usize) -> usize;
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

        // Try Native Wayland data-control clipboard first (Sway, Hyprland, KDE 6, Niri, COSMIC);
        // fall back seamlessly to X11/XWayland clipboard (GNOME, Cinnamon, Xorg) if unavailable.
        let wl_env = getenv(b"WAYLAND_DISPLAY\0".as_ptr().cast::<c_char>());
        let served_wl = if !wl_env.is_null() && *wl_env != 0 {
            serve_wayland_clipboard_child(mime_nul, payload)
        } else {
            false
        };
        if !served_wl {
            serve_x11_clipboard_child(mime_nul, payload);
        }
        _exit(0);
    }
}

// ---------------------------------------------------------------------------
// Native Wayland Clipboard (`ext_data_control_manager_v1` / `zwlr_data_control_manager_v1`)
// ---------------------------------------------------------------------------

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

unsafe impl Sync for WlMessage {}
unsafe impl Sync for WlInterface {}

#[repr(transparent)]
struct SyncIfacePtr(*const WlInterface);
unsafe impl Sync for SyncIfacePtr {}

static WL_NULL_TYPES: [SyncIfacePtr; 4] = [
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
];

static DC_SRC_METHODS: [WlMessage; 2] = [
    WlMessage {
        name: b"offer\0".as_ptr().cast::<c_char>(),
        signature: b"s\0".as_ptr().cast::<c_char>(),
        types: WL_NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"destroy\0".as_ptr().cast::<c_char>(),
        signature: b"\0".as_ptr().cast::<c_char>(),
        types: WL_NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
];

static DC_SRC_EVENTS: [WlMessage; 2] = [
    WlMessage {
        name: b"send\0".as_ptr().cast::<c_char>(),
        signature: b"sh\0".as_ptr().cast::<c_char>(),
        types: WL_NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"cancelled\0".as_ptr().cast::<c_char>(),
        signature: b"\0".as_ptr().cast::<c_char>(),
        types: WL_NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
];

static WLR_DC_SRC_IFACE: WlInterface = WlInterface {
    name: b"zwlr_data_control_source_v1\0".as_ptr().cast::<c_char>(),
    version: 1,
    method_count: 2,
    methods: DC_SRC_METHODS.as_ptr(),
    event_count: 2,
    events: DC_SRC_EVENTS.as_ptr(),
};

static EXT_DC_SRC_IFACE: WlInterface = WlInterface {
    name: b"ext_data_control_source_v1\0".as_ptr().cast::<c_char>(),
    version: 1,
    method_count: 2,
    methods: DC_SRC_METHODS.as_ptr(),
    event_count: 2,
    events: DC_SRC_EVENTS.as_ptr(),
};

static DC_DEV_METHODS: [WlMessage; 2] = [
    WlMessage {
        name: b"set_selection\0".as_ptr().cast::<c_char>(),
        signature: b"?o\0".as_ptr().cast::<c_char>(),
        types: WL_NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"destroy\0".as_ptr().cast::<c_char>(),
        signature: b"\0".as_ptr().cast::<c_char>(),
        types: WL_NULL_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
];

static WLR_DC_DEV_IFACE: WlInterface = WlInterface {
    name: b"zwlr_data_control_device_v1\0".as_ptr().cast::<c_char>(),
    version: 1,
    method_count: 2,
    methods: DC_DEV_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

static EXT_DC_DEV_IFACE: WlInterface = WlInterface {
    name: b"ext_data_control_device_v1\0".as_ptr().cast::<c_char>(),
    version: 1,
    method_count: 2,
    methods: DC_DEV_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

static WLR_MGR_SRC_TYPES: [SyncIfacePtr; 1] = [SyncIfacePtr(&WLR_DC_SRC_IFACE as *const WlInterface)];
static WLR_MGR_DEV_TYPES: [SyncIfacePtr; 2] = [
    SyncIfacePtr(&WLR_DC_DEV_IFACE as *const WlInterface),
    SyncIfacePtr(ptr::null()),
];
static WLR_DC_MGR_METHODS: [WlMessage; 2] = [
    WlMessage {
        name: b"create_data_source\0".as_ptr().cast::<c_char>(),
        signature: b"n\0".as_ptr().cast::<c_char>(),
        types: WLR_MGR_SRC_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"get_data_device\0".as_ptr().cast::<c_char>(),
        signature: b"no\0".as_ptr().cast::<c_char>(),
        types: WLR_MGR_DEV_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
];
static WLR_DC_MGR_IFACE: WlInterface = WlInterface {
    name: b"zwlr_data_control_manager_v1\0".as_ptr().cast::<c_char>(),
    version: 1,
    method_count: 2,
    methods: WLR_DC_MGR_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

static EXT_MGR_SRC_TYPES: [SyncIfacePtr; 1] = [SyncIfacePtr(&EXT_DC_SRC_IFACE as *const WlInterface)];
static EXT_MGR_DEV_TYPES: [SyncIfacePtr; 2] = [
    SyncIfacePtr(&EXT_DC_DEV_IFACE as *const WlInterface),
    SyncIfacePtr(ptr::null()),
];
static EXT_DC_MGR_METHODS: [WlMessage; 2] = [
    WlMessage {
        name: b"create_data_source\0".as_ptr().cast::<c_char>(),
        signature: b"n\0".as_ptr().cast::<c_char>(),
        types: EXT_MGR_SRC_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
    WlMessage {
        name: b"get_data_device\0".as_ptr().cast::<c_char>(),
        signature: b"no\0".as_ptr().cast::<c_char>(),
        types: EXT_MGR_DEV_TYPES.as_ptr().cast::<*const WlInterface>(),
    },
];
static EXT_DC_MGR_IFACE: WlInterface = WlInterface {
    name: b"ext_data_control_manager_v1\0".as_ptr().cast::<c_char>(),
    version: 1,
    method_count: 2,
    methods: EXT_DC_MGR_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

#[repr(C)]
struct WlRegistryListener {
    global: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *const c_char, u32),
    global_remove: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
struct DcSourceListener {
    send: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char, c_int),
    cancelled: unsafe extern "C" fn(*mut c_void, *mut c_void),
}

struct WlClipReg {
    ext_mgr: Option<u32>,
    wlr_mgr: Option<u32>,
    seat: Option<u32>,
}

struct WlClipServeState<'a> {
    payload: &'a [u8],
    cancelled: bool,
}

unsafe fn wl_cstr_eq(p: *const c_char, target: &[u8]) -> bool {
    if p.is_null() {
        return false;
    }
    for (i, &b) in target.iter().enumerate() {
        if *p.add(i) as u8 != b {
            return false;
        }
    }
    *p.add(target.len()) == 0
}

unsafe extern "C" fn wl_clip_reg_global(
    data: *mut c_void,
    _reg: *mut c_void,
    name: u32,
    iface: *const c_char,
    _ver: u32,
) {
    let st = &mut *(data.cast::<WlClipReg>());
    if wl_cstr_eq(iface, b"ext_data_control_manager_v1") {
        st.ext_mgr = Some(name);
    } else if wl_cstr_eq(iface, b"zwlr_data_control_manager_v1") {
        st.wlr_mgr = Some(name);
    } else if wl_cstr_eq(iface, b"wl_seat") && st.seat.is_none() {
        st.seat = Some(name);
    }
}

unsafe extern "C" fn wl_clip_reg_remove(_d: *mut c_void, _r: *mut c_void, _n: u32) {}

unsafe extern "C" fn dc_source_send(
    data: *mut c_void,
    _src: *mut c_void,
    _mime: *const c_char,
    fd: c_int,
) {
    let st = &*(data.cast::<WlClipServeState<'_>>());
    let mut off = 0usize;
    while off < st.payload.len() {
        let n = write(
            fd,
            st.payload.as_ptr().add(off).cast::<c_void>(),
            st.payload.len() - off,
        );
        if n <= 0 {
            break;
        }
        off += n as usize;
    }
    let _ = close(fd);
}

unsafe extern "C" fn dc_source_cancelled(data: *mut c_void, _src: *mut c_void) {
    let st = &mut *(data.cast::<WlClipServeState<'_>>());
    st.cancelled = true;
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

/// Serves Wayland clipboard via `ext_data_control_manager_v1` / `zwlr_data_control_manager_v1`.
/// Returns `true` if served natively on Wayland, or `false` to fall back to X11/XWayland.
unsafe fn serve_wayland_clipboard_child(mime_nul: &[u8], payload: &[u8]) -> bool {
    let Ok(wl) = DynLib::open_any(&[b"libwayland-client.so.0\0", b"libwayland-client.so\0"]) else {
        return false;
    };
    let Ok(connect): Result<WlDisplayConnectFn, _> = wl.symbol(b"wl_display_connect\0") else {
        return false;
    };
    let Ok(disconnect): Result<WlDisplayDisconnectFn, _> = wl.symbol(b"wl_display_disconnect\0")
    else {
        return false;
    };
    let Ok(roundtrip): Result<WlDisplayRoundtripFn, _> = wl.symbol(b"wl_display_roundtrip\0")
    else {
        return false;
    };
    let Ok(dispatch): Result<WlDisplayDispatchFn, _> = wl.symbol(b"wl_display_dispatch\0") else {
        return false;
    };
    let Ok(marshal_flags): Result<WlProxyMarshalFlagsFn, _> =
        wl.symbol(b"wl_proxy_marshal_flags\0")
    else {
        return false;
    };
    let Ok(add_listener): Result<WlProxyAddListenerFn, _> = wl.symbol(b"wl_proxy_add_listener\0")
    else {
        return false;
    };
    let Ok(proxy_destroy): Result<WlProxyDestroyFn, _> = wl.symbol(b"wl_proxy_destroy\0") else {
        return false;
    };
    let Ok(wl_reg_iface): Result<*const WlInterface, _> = wl.symbol(b"wl_registry_interface\0")
    else {
        return false;
    };
    let Ok(wl_seat_iface): Result<*const WlInterface, _> = wl.symbol(b"wl_seat_interface\0") else {
        return false;
    };

    let display = connect(ptr::null());
    if display.is_null() {
        return false;
    }

    let registry = marshal_flags(display, 1, wl_reg_iface, 1, 0, ptr::null_mut::<c_void>());
    if registry.is_null() {
        disconnect(display);
        return false;
    }

    let mut reg_st = WlClipReg {
        ext_mgr: None,
        wlr_mgr: None,
        seat: None,
    };
    let reg_lis = WlRegistryListener {
        global: wl_clip_reg_global,
        global_remove: wl_clip_reg_remove,
    };
    let _ = add_listener(
        registry,
        (&reg_lis as *const WlRegistryListener).cast::<*const c_void>(),
        (&mut reg_st as *mut WlClipReg).cast::<c_void>(),
    );
    let _ = roundtrip(display);

    let (mgr_name, mgr_iface, src_iface, dev_iface, mgr_cname) = if let Some(n) = reg_st.ext_mgr {
        (
            n,
            &EXT_DC_MGR_IFACE as *const WlInterface,
            &EXT_DC_SRC_IFACE as *const WlInterface,
            &EXT_DC_DEV_IFACE as *const WlInterface,
            b"ext_data_control_manager_v1\0".as_slice(),
        )
    } else if let Some(n) = reg_st.wlr_mgr {
        (
            n,
            &WLR_DC_MGR_IFACE as *const WlInterface,
            &WLR_DC_SRC_IFACE as *const WlInterface,
            &WLR_DC_DEV_IFACE as *const WlInterface,
            b"zwlr_data_control_manager_v1\0".as_slice(),
        )
    } else {
        proxy_destroy(registry);
        disconnect(display);
        return false;
    };

    let Some(seat_name) = reg_st.seat else {
        proxy_destroy(registry);
        disconnect(display);
        return false;
    };

    let mgr = marshal_flags(
        registry,
        0,
        mgr_iface,
        1,
        0,
        mgr_name,
        mgr_cname.as_ptr().cast::<c_char>(),
        1u32,
        ptr::null_mut::<c_void>(),
    );
    let seat = marshal_flags(
        registry,
        0,
        wl_seat_iface,
        1,
        0,
        seat_name,
        b"wl_seat\0".as_ptr().cast::<c_char>(),
        1u32,
        ptr::null_mut::<c_void>(),
    );
    if mgr.is_null() || seat.is_null() {
        if !seat.is_null() { proxy_destroy(seat); }
        if !mgr.is_null() { proxy_destroy(mgr); }
        proxy_destroy(registry);
        disconnect(display);
        return false;
    }

    let source = marshal_flags(mgr, 0, src_iface, 1, 0, ptr::null_mut::<c_void>());
    let device = marshal_flags(mgr, 1, dev_iface, 1, 0, ptr::null_mut::<c_void>(), seat);
    if source.is_null() || device.is_null() {
        if !device.is_null() { proxy_destroy(device); }
        if !source.is_null() { proxy_destroy(source); }
        proxy_destroy(seat);
        proxy_destroy(mgr);
        proxy_destroy(registry);
        disconnect(display);
        return false;
    }

    // Ignore SIGPIPE so a receiver closing its pipe early never kills the clipboard holder.
    let _ = signal(13, 1);

    let mut serve_st = WlClipServeState {
        payload,
        cancelled: false,
    };
    let src_lis = DcSourceListener {
        send: dc_source_send,
        cancelled: dc_source_cancelled,
    };
    let _ = add_listener(
        source,
        (&src_lis as *const DcSourceListener).cast::<*const c_void>(),
        (&mut serve_st as *mut WlClipServeState<'_>).cast::<c_void>(),
    );

    if mime_nul == b"UTF8_STRING\0" {
        let _ = marshal_flags(
            source,
            0,
            ptr::null(),
            1,
            0,
            b"text/plain;charset=utf-8\0".as_ptr().cast::<c_char>(),
        );
        let _ = marshal_flags(
            source,
            0,
            ptr::null(),
            1,
            0,
            b"text/plain\0".as_ptr().cast::<c_char>(),
        );
    } else {
        let _ = marshal_flags(source, 0, ptr::null(), 1, 0, mime_nul.as_ptr().cast::<c_char>());
    }

    // set_selection (opcode 0)
    let _ = marshal_flags(device, 0, ptr::null(), 1, 0, source);
    let _ = roundtrip(display);

    // Event-driven sleep in `wl_display_dispatch` (0.0% idle CPU) until another app takes clipboard.
    while !serve_st.cancelled {
        if dispatch(display) < 0 {
            break;
        }
    }

    proxy_destroy(source);
    proxy_destroy(device);
    proxy_destroy(seat);
    proxy_destroy(mgr);
    proxy_destroy(registry);
    disconnect(display);
    true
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
