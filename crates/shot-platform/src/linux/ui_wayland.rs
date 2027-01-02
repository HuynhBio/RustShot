//! Native Linux Wayland UI windows (Settings Bar, Mode Picker Bar, Pin Window, and
//! Click-Through Recording Frame + Floating Mini Control Bar).
//!
//! - Zero external binding crates: loads `libwayland-client.so.0` dynamically via `dlopen`.
//! - Uses `zwlr_layer_shell_v1` + `wl_surface::set_input_region(empty_region)` for true
//!   click-through recording borders on wlroots/KDE/COSMIC, and `xdg_wm_base` (`xdg_toplevel`)
//!   for floating Settings/Mode/Pin/Control Bar windows on all Wayland compositors (including GNOME).
//! - 100% Event-Driven (`poll()` on Wayland fd + PipeWire fd, 0.0% idle CPU).
//! - Returns `ERR_UNSUPPORTED` on protocol unavailability so callers fall back cleanly to X11/XWayland.

use alloc::string::String;
use core::ffi::{c_char, c_int, c_short, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::mouse_fx::{render_mouse_effects_on_frame, MouseFxRuntime, MOUSE_BTN_RIGHT};
use shot_core::raster::apply_rounded_window_mask_premul;
use shot_core::rec_ui::{
    align_even_rect, render_rec_bar, RecBarHit, RecordFormat, RecordPhase, RecordSessionState,
    REC_BAR_H, REC_BAR_W,
};
use shot_core::settings_bar::{
    render_settings_bar, BarVariant, SettingsBarState, SettingsHit, SettingsOutcome,
};
use shot_core::{err, AppConfig, RawImage, Rect};

use super::dl::DynLib;
use super::io::monotonic_micros;
use super::record::{
    capture_record_frame, LinuxClickSound, LinuxEncoder, LinuxPointerPoller, PipeWireFrameReader,
};
use super::settings::{composite_labels_freetype, pick_folder_linux};

const POLLIN: c_short = 0x0001;
const MFD_CLOEXEC: c_uint = 0x0001;
const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const MAP_SHARED: c_int = 1;

const WL_SHM_FORMAT_ARGB8888: u32 = 0;
const WL_SEAT_CAP_POINTER: u32 = 1;
const WL_SEAT_CAP_KEYBOARD: u32 = 2;
const LAYER_OVERLAY: u32 = 3;
const ANCHOR_TOP_LEFT: u32 = 1 | 4;
const ANCHOR_BOTTOM: u32 = 2;
const KEYBOARD_INTERACTIVITY_EXCLUSIVE: u32 = 1;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BORDER_PX: i32 = 2;
const COL_ORANGE_ARGB: u32 = 0xFFEA_580C;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

extern "C" {
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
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

static NULL_TYPES: [SyncIfacePtr; 8] = [
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
];

static LAYER_SURF_METHODS: [WlMessage; 8] = [
    WlMessage { name: b"set_size\0".as_ptr().cast(), signature: b"uu\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_anchor\0".as_ptr().cast(), signature: b"u\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_exclusive_zone\0".as_ptr().cast(), signature: b"i\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_margin\0".as_ptr().cast(), signature: b"iiii\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_keyboard_interactivity\0".as_ptr().cast(), signature: b"u\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"get_popup\0".as_ptr().cast(), signature: b"o\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"ack_configure\0".as_ptr().cast(), signature: b"u\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"destroy\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static LAYER_SURF_EVENTS: [WlMessage; 2] = [
    WlMessage { name: b"configure\0".as_ptr().cast(), signature: b"uuu\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"closed\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static LAYER_SURF_IFACE: WlInterface = WlInterface {
    name: b"zwlr_layer_surface_v1\0".as_ptr().cast(),
    version: 1,
    method_count: 8,
    methods: LAYER_SURF_METHODS.as_ptr(),
    event_count: 2,
    events: LAYER_SURF_EVENTS.as_ptr(),
};

static LAYER_SHELL_RET_TYPES: [SyncIfacePtr; 5] = [
    SyncIfacePtr(&LAYER_SURF_IFACE as *const WlInterface),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
    SyncIfacePtr(ptr::null()),
];
static LAYER_SHELL_METHODS: [WlMessage; 1] = [WlMessage {
    name: b"get_layer_surface\0".as_ptr().cast(),
    signature: b"no?ous\0".as_ptr().cast(),
    types: LAYER_SHELL_RET_TYPES.as_ptr().cast(),
}];
static LAYER_SHELL_IFACE: WlInterface = WlInterface {
    name: b"zwlr_layer_shell_v1\0".as_ptr().cast(),
    version: 1,
    method_count: 1,
    methods: LAYER_SHELL_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

static XDG_TOPLEVEL_METHODS: [WlMessage; 14] = [
    WlMessage { name: b"destroy\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_parent\0".as_ptr().cast(), signature: b"?o\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_title\0".as_ptr().cast(), signature: b"s\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_app_id\0".as_ptr().cast(), signature: b"s\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"show_window_menu\0".as_ptr().cast(), signature: b"ouii\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"move\0".as_ptr().cast(), signature: b"ou\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"resize\0".as_ptr().cast(), signature: b"ouu\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_max_size\0".as_ptr().cast(), signature: b"ii\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_min_size\0".as_ptr().cast(), signature: b"ii\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_maximized\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"unset_maximized\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_fullscreen\0".as_ptr().cast(), signature: b"?o\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"unset_fullscreen\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_minimized\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static XDG_TOPLEVEL_EVENTS: [WlMessage; 2] = [
    WlMessage { name: b"configure\0".as_ptr().cast(), signature: b"iia\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"close\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static XDG_TOPLEVEL_IFACE: WlInterface = WlInterface {
    name: b"xdg_toplevel\0".as_ptr().cast(),
    version: 1,
    method_count: 14,
    methods: XDG_TOPLEVEL_METHODS.as_ptr(),
    event_count: 2,
    events: XDG_TOPLEVEL_EVENTS.as_ptr(),
};

static XDG_SURF_TL_TYPES: [SyncIfacePtr; 1] = [SyncIfacePtr(&XDG_TOPLEVEL_IFACE as *const WlInterface)];
static XDG_SURF_METHODS: [WlMessage; 5] = [
    WlMessage { name: b"destroy\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"get_toplevel\0".as_ptr().cast(), signature: b"n\0".as_ptr().cast(), types: XDG_SURF_TL_TYPES.as_ptr().cast() },
    WlMessage { name: b"get_popup\0".as_ptr().cast(), signature: b"n?oo\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_window_geometry\0".as_ptr().cast(), signature: b"iiii\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"ack_configure\0".as_ptr().cast(), signature: b"u\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static XDG_SURF_EVENTS: [WlMessage; 1] = [
    WlMessage { name: b"configure\0".as_ptr().cast(), signature: b"u\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static XDG_SURF_IFACE: WlInterface = WlInterface {
    name: b"xdg_surface\0".as_ptr().cast(),
    version: 1,
    method_count: 5,
    methods: XDG_SURF_METHODS.as_ptr(),
    event_count: 1,
    events: XDG_SURF_EVENTS.as_ptr(),
};

static XDG_WM_SURF_TYPES: [SyncIfacePtr; 2] = [
    SyncIfacePtr(&XDG_SURF_IFACE as *const WlInterface),
    SyncIfacePtr(ptr::null()),
];
static XDG_WM_METHODS: [WlMessage; 4] = [
    WlMessage { name: b"destroy\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"create_positioner\0".as_ptr().cast(), signature: b"n\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"get_xdg_surface\0".as_ptr().cast(), signature: b"no\0".as_ptr().cast(), types: XDG_WM_SURF_TYPES.as_ptr().cast() },
    WlMessage { name: b"pong\0".as_ptr().cast(), signature: b"u\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static XDG_WM_EVENTS: [WlMessage; 1] = [
    WlMessage { name: b"ping\0".as_ptr().cast(), signature: b"u\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static XDG_WM_BASE_IFACE: WlInterface = WlInterface {
    name: b"xdg_wm_base\0".as_ptr().cast(),
    version: 1,
    method_count: 4,
    methods: XDG_WM_METHODS.as_ptr(),
    event_count: 1,
    events: XDG_WM_EVENTS.as_ptr(),
};

static WP_VIEWPORT_METHODS: [WlMessage; 3] = [
    WlMessage { name: b"destroy\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_source\0".as_ptr().cast(), signature: b"ffff\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"set_destination\0".as_ptr().cast(), signature: b"ii\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
];
static WP_VIEWPORT_IFACE: WlInterface = WlInterface {
    name: b"wp_viewport\0".as_ptr().cast(),
    version: 1,
    method_count: 3,
    methods: WP_VIEWPORT_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};
static WP_VP_RET_TYPES: [SyncIfacePtr; 2] = [
    SyncIfacePtr(&WP_VIEWPORT_IFACE as *const WlInterface),
    SyncIfacePtr(ptr::null()),
];
static WP_VIEWPORTER_METHODS: [WlMessage; 2] = [
    WlMessage { name: b"destroy\0".as_ptr().cast(), signature: b"\0".as_ptr().cast(), types: NULL_TYPES.as_ptr().cast() },
    WlMessage { name: b"get_viewport\0".as_ptr().cast(), signature: b"no\0".as_ptr().cast(), types: WP_VP_RET_TYPES.as_ptr().cast() },
];
static WP_VIEWPORTER_IFACE: WlInterface = WlInterface {
    name: b"wp_viewporter\0".as_ptr().cast(),
    version: 1,
    method_count: 2,
    methods: WP_VIEWPORTER_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

type WlDisplayConnectFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type WlDisplayDisconnectFn = unsafe extern "C" fn(*mut c_void);
type WlDisplayGetFdFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type WlDisplayRoundtripFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type WlDisplayFlushFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type WlDisplayDispatchFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type WlDisplayDispatchPendingFn = unsafe extern "C" fn(*mut c_void) -> c_int;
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
struct WlRegistryListener {
    global: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *const c_char, u32),
    global_remove: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
struct WlSeatListener {
    capabilities: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
    name: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char),
}

#[repr(C)]
struct WlPointerListener {
    enter: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, i32, i32),
    leave: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void),
    motion: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, i32, i32),
    button: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32, u32),
    axis: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, i32),
    frame: unsafe extern "C" fn(*mut c_void, *mut c_void),
    axis_source: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
    axis_stop: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32),
    axis_discrete: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, i32),
}

#[repr(C)]
struct WlKeyboardListener {
    keymap: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, c_int, u32),
    enter: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, *mut c_void),
    leave: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void),
    key: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32, u32),
    modifiers: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32, u32, u32),
    repeat_info: unsafe extern "C" fn(*mut c_void, *mut c_void, i32, i32),
}

#[repr(C)]
struct LayerSurfaceListener {
    configure: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32),
    closed: unsafe extern "C" fn(*mut c_void, *mut c_void),
}

#[repr(C)]
struct XdgWmBaseListener {
    ping: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
struct XdgSurfaceListener {
    configure: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
struct XdgToplevelListener {
    configure: unsafe extern "C" fn(*mut c_void, *mut c_void, i32, i32, *mut c_void),
    close: unsafe extern "C" fn(*mut c_void, *mut c_void),
}

struct WlGlobals {
    compositor: Option<u32>,
    shm: Option<u32>,
    seat: Option<u32>,
    layer_shell: Option<u32>,
    xdg_wm_base: Option<u32>,
    viewporter: Option<u32>,
}

unsafe fn cstr_eq(p: *const c_char, target: &[u8]) -> bool {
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

unsafe extern "C" fn on_reg_global(
    data: *mut c_void,
    _reg: *mut c_void,
    name: u32,
    iface: *const c_char,
    _ver: u32,
) {
    let g = &mut *(data.cast::<WlGlobals>());
    if cstr_eq(iface, b"wl_compositor") {
        g.compositor = Some(name);
    } else if cstr_eq(iface, b"wl_shm") {
        g.shm = Some(name);
    } else if cstr_eq(iface, b"wl_seat") && g.seat.is_none() {
        g.seat = Some(name);
    } else if cstr_eq(iface, b"zwlr_layer_shell_v1") {
        g.layer_shell = Some(name);
    } else if cstr_eq(iface, b"xdg_wm_base") {
        g.xdg_wm_base = Some(name);
    } else if cstr_eq(iface, b"wp_viewporter") {
        g.viewporter = Some(name);
    }
}

unsafe extern "C" fn on_reg_remove(_d: *mut c_void, _r: *mut c_void, _n: u32) {}
unsafe extern "C" fn noop_seat_name(_d: *mut c_void, _s: *mut c_void, _n: *const c_char) {}
unsafe extern "C" fn noop_ptr_leave(_d: *mut c_void, _p: *mut c_void, _s: u32, _sf: *mut c_void) {}
unsafe extern "C" fn noop_ptr_frame(_d: *mut c_void, _p: *mut c_void) {}
unsafe extern "C" fn noop_ptr_axis_src(_d: *mut c_void, _p: *mut c_void, _s: u32) {}
unsafe extern "C" fn noop_ptr_axis_stop(_d: *mut c_void, _p: *mut c_void, _t: u32, _a: u32) {}
unsafe extern "C" fn noop_ptr_axis_disc(_d: *mut c_void, _p: *mut c_void, _a: u32, _d2: i32) {}
unsafe extern "C" fn noop_kb_keymap(_d: *mut c_void, _k: *mut c_void, _f: u32, fd: c_int, _sz: u32) {
    let _ = close(fd);
}
unsafe extern "C" fn noop_kb_enter(_d: *mut c_void, _k: *mut c_void, _s: u32, _sf: *mut c_void, _a: *mut c_void) {}
unsafe extern "C" fn noop_kb_leave(_d: *mut c_void, _k: *mut c_void, _s: u32, _sf: *mut c_void) {}
unsafe extern "C" fn noop_kb_repeat(_d: *mut c_void, _k: *mut c_void, _r: i32, _del: i32) {}
unsafe extern "C" fn noop_tl_configure(_d: *mut c_void, _t: *mut c_void, _w: i32, _h: i32, _s: *mut c_void) {}

/// Owned `wl_shm` + `memfd_create` pixel buffer with deterministic RAII cleanup.
struct ShmBuf {
    pool: *mut c_void,
    buffer: *mut c_void,
    mapped: *mut c_void,
    fd: c_int,
    byte_len: usize,
    marshal: WlProxyMarshalFlagsFn,
    destroy: WlProxyDestroyFn,
}

impl ShmBuf {
    unsafe fn create(
        shm: *mut c_void,
        w: u32,
        h: u32,
        pool_iface: *const WlInterface,
        buf_iface: *const WlInterface,
        marshal: WlProxyMarshalFlagsFn,
        destroy: WlProxyDestroyFn,
    ) -> Option<Self> {
        let byte_len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        let fd = memfd_create(b"rustshot-ui\0".as_ptr().cast(), MFD_CLOEXEC);
        if fd < 0 || ftruncate(fd, byte_len as i64) != 0 {
            if fd >= 0 { let _ = close(fd); }
            return None;
        }
        let mapped = mmap(ptr::null_mut(), byte_len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
        if mapped as isize == -1 {
            let _ = close(fd);
            return None;
        }
        let pool = marshal(shm, 0, pool_iface, 1, 0, ptr::null_mut::<c_void>(), fd, byte_len as i32);
        if pool.is_null() {
            let _ = munmap(mapped, byte_len);
            let _ = close(fd);
            return None;
        }
        let buffer = marshal(
            pool, 0, buf_iface, 1, 0, ptr::null_mut::<c_void>(),
            0i32, w as i32, h as i32, (w * 4) as i32, WL_SHM_FORMAT_ARGB8888,
        );
        if buffer.is_null() {
            let _ = marshal(pool, 1, ptr::null(), 1, 0);
            destroy(pool);
            let _ = munmap(mapped, byte_len);
            let _ = close(fd);
            return None;
        }
        Some(Self {
            pool,
            buffer,
            mapped,
            fd,
            byte_len,
            marshal,
            destroy,
        })
    }

    #[inline]
    unsafe fn pixels_mut(&mut self) -> &mut [u32] {
        core::slice::from_raw_parts_mut(self.mapped.cast::<u32>(), self.byte_len / 4)
    }
}

impl Drop for ShmBuf {
    fn drop(&mut self) {
        // SAFETY: Destroys Wayland buffer, pool, unmaps shm, and closes memfd.
        unsafe {
            let _ = (self.marshal)(self.buffer, 0, ptr::null(), 1, 0);
            (self.destroy)(self.buffer);
            let _ = (self.marshal)(self.pool, 1, ptr::null(), 1, 0);
            (self.destroy)(self.pool);
            let _ = munmap(self.mapped, self.byte_len);
            let _ = close(self.fd);
        }
    }
}

fn evdev_hotkey_name(key: u32) -> Option<&'static str> {
    match key {
        99 => Some("PrintScreen"),
        59 => Some("F1"),
        60 => Some("F2"),
        61 => Some("F3"),
        62 => Some("F4"),
        63 => Some("F5"),
        64 => Some("F6"),
        65 => Some("F7"),
        66 => Some("F8"),
        67 => Some("F9"),
        68 => Some("F10"),
        87 => Some("F11"),
        88 => Some("F12"),
        16 => Some("Q"), 17 => Some("W"), 18 => Some("E"), 19 => Some("R"), 20 => Some("T"),
        21 => Some("Y"), 22 => Some("U"), 23 => Some("I"), 24 => Some("O"), 25 => Some("P"),
        30 => Some("A"), 31 => Some("S"), 32 => Some("D"), 33 => Some("F"), 34 => Some("G"),
        35 => Some("H"), 36 => Some("J"), 37 => Some("K"), 38 => Some("L"),
        44 => Some("Z"), 45 => Some("X"), 46 => Some("C"), 47 => Some("V"), 48 => Some("B"),
        49 => Some("N"), 50 => Some("M"),
        2 => Some("1"), 3 => Some("2"), 4 => Some("3"), 5 => Some("4"), 6 => Some("5"),
        7 => Some("6"), 8 => Some("7"), 9 => Some("8"), 10 => Some("9"), 11 => Some("0"),
        _ => None,
    }
}

// ===========================================================================
// 1. Native Wayland Floating Settings Bar & Compact Mode Picker Bar
// ===========================================================================

struct WlSettingsCtx<'a> {
    cfg: &'a mut AppConfig,
    bar: SettingsBarState,
    marshal: WlProxyMarshalFlagsFn,
    seat: *mut c_void,
    xdg_tl: *mut c_void,
    configured: bool,
    seat_caps: u32,
    ptr_x: i32,
    ptr_y: i32,
    mods_dep: u32,
    needs_redraw: bool,
    saved: bool,
    running: bool,
}

unsafe extern "C" fn st_seat_caps(d: *mut c_void, _s: *mut c_void, caps: u32) {
    (*(d.cast::<WlSettingsCtx<'_>>())).seat_caps = caps;
}
unsafe extern "C" fn st_wm_ping(d: *mut c_void, wm: *mut c_void, serial: u32) {
    let ctx = &*(d.cast::<WlSettingsCtx<'_>>());
    let _ = (ctx.marshal)(wm, 3, ptr::null(), 1, 0, serial);
}
unsafe extern "C" fn st_xs_cfg(d: *mut c_void, xs: *mut c_void, serial: u32) {
    let ctx = &mut *(d.cast::<WlSettingsCtx<'_>>());
    let _ = (ctx.marshal)(xs, 4, ptr::null(), 1, 0, serial);
    ctx.configured = true;
}
unsafe extern "C" fn st_ls_cfg(d: *mut c_void, ls: *mut c_void, serial: u32, _w: u32, _h: u32) {
    let ctx = &mut *(d.cast::<WlSettingsCtx<'_>>());
    let _ = (ctx.marshal)(ls, 6, ptr::null(), 1, 0, serial);
    ctx.configured = true;
}
unsafe extern "C" fn st_close(d: *mut c_void, _o: *mut c_void) {
    let ctx = &mut *(d.cast::<WlSettingsCtx<'_>>());
    ctx.saved = false;
    ctx.running = false;
}
unsafe extern "C" fn st_ptr_enter(d: *mut c_void, _p: *mut c_void, _s: u32, _sf: *mut c_void, sx: i32, sy: i32) {
    let ctx = &mut *(d.cast::<WlSettingsCtx<'_>>());
    ctx.ptr_x = sx >> 8;
    ctx.ptr_y = sy >> 8;
    if ctx.bar.handle_mouse_move(ctx.ptr_x, ctx.ptr_y, 1.0) {
        ctx.needs_redraw = true;
    }
}
unsafe extern "C" fn st_ptr_motion(d: *mut c_void, _p: *mut c_void, _t: u32, sx: i32, sy: i32) {
    let ctx = &mut *(d.cast::<WlSettingsCtx<'_>>());
    ctx.ptr_x = sx >> 8;
    ctx.ptr_y = sy >> 8;
    if ctx.bar.handle_mouse_move(ctx.ptr_x, ctx.ptr_y, 1.0) {
        ctx.needs_redraw = true;
    }
}
unsafe extern "C" fn st_ptr_button(d: *mut c_void, _p: *mut c_void, serial: u32, _t: u32, btn: u32, st: u32) {
    if btn != BTN_LEFT || st != 1 {
        return;
    }
    let ctx = &mut *(d.cast::<WlSettingsCtx<'_>>());
    if SettingsBarState::hit_test_for(ctx.bar.variant, ctx.ptr_x, ctx.ptr_y, 1.0) == SettingsHit::Drag {
        if !ctx.xdg_tl.is_null() {
            // xdg_toplevel::move (opcode 5)
            let _ = (ctx.marshal)(ctx.xdg_tl, 5, ptr::null(), 1, 0, ctx.seat, serial);
        }
        return;
    }
    match ctx.bar.handle_click(ctx.cfg, ctx.ptr_x, ctx.ptr_y, 1.0) {
        Some(SettingsOutcome::Save) => {
            ctx.saved = true;
            ctx.running = false;
        }
        Some(SettingsOutcome::Cancel) => {
            ctx.saved = false;
            ctx.running = false;
        }
        Some(SettingsOutcome::PickSaveDir) => {
            if let Some(dir) = pick_folder_linux(ctx.cfg.language) {
                ctx.cfg.save_dir = dir;
            }
            ctx.needs_redraw = true;
        }
        None => ctx.needs_redraw = true,
    }
}
unsafe extern "C" fn st_ptr_axis(_d: *mut c_void, _p: *mut c_void, _t: u32, _a: u32, _v: i32) {}
unsafe extern "C" fn st_kb_mods(d: *mut c_void, _k: *mut c_void, _s: u32, dep: u32, _l: u32, _lo: u32, _g: u32) {
    (*(d.cast::<WlSettingsCtx<'_>>())).mods_dep = dep;
}
unsafe extern "C" fn st_kb_key(d: *mut c_void, _k: *mut c_void, _s: u32, _t: u32, key: u32, st: u32) {
    if st != 1 {
        return;
    }
    let ctx = &mut *(d.cast::<WlSettingsCtx<'_>>());
    if key == 1 {
        // Esc
        if ctx.bar.handle_escape() == Some(SettingsOutcome::Cancel) {
            ctx.saved = false;
            ctx.running = false;
        }
        ctx.needs_redraw = true;
    } else if ctx.bar.listening.is_some() {
        if let Some(name) = evdev_hotkey_name(key) {
            let ctrl = (ctx.mods_dep & 4) != 0;
            let alt = (ctx.mods_dep & 8) != 0;
            let shift = (ctx.mods_dep & 1) != 0;
            let combo = SettingsBarState::format_hotkey(ctrl, alt, shift, name);
            if ctx.bar.record_hotkey(ctx.cfg, &combo) {
                ctx.needs_redraw = true;
            }
        }
    } else if key == 28 || key == 96 {
        // Enter
        if ctx.bar.handle_enter() == Some(SettingsOutcome::Save) {
            ctx.saved = true;
            ctx.running = false;
        }
    } else if key == 105 {
        ctx.bar.step_mode(ctx.cfg, -1);
        ctx.needs_redraw = true;
    } else if key == 106 {
        ctx.bar.step_mode(ctx.cfg, 1);
        ctx.needs_redraw = true;
    } else if (2..=4).contains(&key) && ctx.bar.select_mode_digit(ctx.cfg, (key - 1) as u8) {
        ctx.needs_redraw = true;
    }
}

/// Runs the Floating Minimal Settings Bar or Compact Mode Picker Bar natively on Wayland.
pub fn run_settings_bar_wayland(cfg: &mut AppConfig, variant: BarVariant) -> Result<bool, i32> {
    let wl = DynLib::open_any(&[b"libwayland-client.so.0\0", b"libwayland-client.so\0"])?;
    let (w, h) = SettingsBarState::physical_size_for(variant, 1.0);

    // SAFETY: Standard `libwayland-client.so.0` C ABI with deterministic proxy cleanup.
    unsafe {
        let connect: WlDisplayConnectFn = wl.symbol(b"wl_display_connect\0")?;
        let disconnect: WlDisplayDisconnectFn = wl.symbol(b"wl_display_disconnect\0")?;
        let get_fd: WlDisplayGetFdFn = wl.symbol(b"wl_display_get_fd\0")?;
        let roundtrip: WlDisplayRoundtripFn = wl.symbol(b"wl_display_roundtrip\0")?;
        let flush: WlDisplayFlushFn = wl.symbol(b"wl_display_flush\0")?;
        let dispatch: WlDisplayDispatchFn = wl.symbol(b"wl_display_dispatch\0")?;
        let dispatch_pending: WlDisplayDispatchPendingFn = wl.symbol(b"wl_display_dispatch_pending\0")?;
        let marshal: WlProxyMarshalFlagsFn = wl.symbol(b"wl_proxy_marshal_flags\0")?;
        let add_lis: WlProxyAddListenerFn = wl.symbol(b"wl_proxy_add_listener\0")?;
        let destroy: WlProxyDestroyFn = wl.symbol(b"wl_proxy_destroy\0")?;

        let reg_iface: *const WlInterface = wl.symbol(b"wl_registry_interface\0")?;
        let comp_iface: *const WlInterface = wl.symbol(b"wl_compositor_interface\0")?;
        let surf_iface: *const WlInterface = wl.symbol(b"wl_surface_interface\0")?;
        let shm_iface: *const WlInterface = wl.symbol(b"wl_shm_interface\0")?;
        let pool_iface: *const WlInterface = wl.symbol(b"wl_shm_pool_interface\0")?;
        let buf_iface: *const WlInterface = wl.symbol(b"wl_buffer_interface\0")?;
        let seat_iface: *const WlInterface = wl.symbol(b"wl_seat_interface\0")?;
        let ptr_iface: *const WlInterface = wl.symbol(b"wl_pointer_interface\0")?;
        let kb_iface: *const WlInterface = wl.symbol(b"wl_keyboard_interface\0")?;

        let display = connect(ptr::null());
        if display.is_null() {
            return Err(err::ERR_UNSUPPORTED);
        }
        let registry = marshal(display, 1, reg_iface, 1, 0, ptr::null_mut::<c_void>());
        if registry.is_null() {
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        let mut g = WlGlobals {
            compositor: None,
            shm: None,
            seat: None,
            layer_shell: None,
            xdg_wm_base: None,
            viewporter: None,
        };
        let reg_lis = WlRegistryListener {
            global: on_reg_global,
            global_remove: on_reg_remove,
        };
        let _ = add_lis(registry, (&reg_lis as *const WlRegistryListener).cast(), (&mut g as *mut WlGlobals).cast());
        let _ = roundtrip(display);

        let (Some(cn), Some(sn), Some(stn)) = (g.compositor, g.shm, g.seat) else {
            destroy(registry);
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        };
        if g.layer_shell.is_none() && g.xdg_wm_base.is_none() {
            destroy(registry);
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        let comp = marshal(registry, 0, comp_iface, 1, 0, cn, b"wl_compositor\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let shm = marshal(registry, 0, shm_iface, 1, 0, sn, b"wl_shm\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let seat = marshal(registry, 0, seat_iface, 1, 0, stn, b"wl_seat\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let surface = if !comp.is_null() {
            marshal(comp, 0, surf_iface, 1, 0, ptr::null_mut::<c_void>())
        } else {
            ptr::null_mut()
        };
        if comp.is_null() || shm.is_null() || seat.is_null() || surface.is_null() {
            if !surface.is_null() { destroy(surface); }
            if !seat.is_null() { destroy(seat); }
            if !shm.is_null() { destroy(shm); }
            if !comp.is_null() { destroy(comp); }
            destroy(registry);
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        let mut ctx = WlSettingsCtx {
            cfg,
            bar: SettingsBarState::for_variant(variant),
            marshal,
            seat,
            xdg_tl: ptr::null_mut(),
            configured: false,
            seat_caps: 0,
            ptr_x: 0,
            ptr_y: 0,
            mods_dep: 0,
            needs_redraw: true,
            saved: false,
            running: true,
        };
        let ctx_ptr = (&mut ctx as *mut WlSettingsCtx<'_>).cast::<c_void>();
        let seat_lis = WlSeatListener { capabilities: st_seat_caps, name: noop_seat_name };
        let _ = add_lis(seat, (&seat_lis as *const WlSeatListener).cast(), ctx_ptr);

        let mut layer_shell: *mut c_void = ptr::null_mut();
        let mut layer_surf: *mut c_void = ptr::null_mut();
        let mut xdg_wm: *mut c_void = ptr::null_mut();
        let mut xdg_surf: *mut c_void = ptr::null_mut();
        let mut xdg_tl: *mut c_void = ptr::null_mut();

        let ls_lis = LayerSurfaceListener { configure: st_ls_cfg, closed: st_close };
        let wm_lis = XdgWmBaseListener { ping: st_wm_ping };
        let xs_lis = XdgSurfaceListener { configure: st_xs_cfg };
        let tl_lis = XdgToplevelListener { configure: noop_tl_configure, close: st_close };

        if let Some(lsn) = g.layer_shell {
            layer_shell = marshal(registry, 0, &LAYER_SHELL_IFACE, 1, 0, lsn, b"zwlr_layer_shell_v1\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
            if !layer_shell.is_null() {
                layer_surf = marshal(layer_shell, 0, &LAYER_SURF_IFACE, 1, 0, ptr::null_mut::<c_void>(), surface, ptr::null_mut::<c_void>(), LAYER_OVERLAY, b"rustshot-bar\0".as_ptr().cast::<c_char>());
                if !layer_surf.is_null() {
                    let _ = add_lis(layer_surf, (&ls_lis as *const LayerSurfaceListener).cast(), ctx_ptr);
                    let _ = marshal(layer_surf, 0, ptr::null(), 1, 0, w, h);
                    let _ = marshal(layer_surf, 4, ptr::null(), 1, 0, KEYBOARD_INTERACTIVITY_EXCLUSIVE);
                }
            }
        } else if let Some(wmn) = g.xdg_wm_base {
            xdg_wm = marshal(registry, 0, &XDG_WM_BASE_IFACE, 1, 0, wmn, b"xdg_wm_base\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
            if !xdg_wm.is_null() {
                let _ = add_lis(xdg_wm, (&wm_lis as *const XdgWmBaseListener).cast(), ctx_ptr);
                xdg_surf = marshal(xdg_wm, 2, &XDG_SURF_IFACE, 1, 0, ptr::null_mut::<c_void>(), surface);
                if !xdg_surf.is_null() {
                    let _ = add_lis(xdg_surf, (&xs_lis as *const XdgSurfaceListener).cast(), ctx_ptr);
                    xdg_tl = marshal(xdg_surf, 1, &XDG_TOPLEVEL_IFACE, 1, 0, ptr::null_mut::<c_void>());
                    if !xdg_tl.is_null() {
                        ctx.xdg_tl = xdg_tl;
                        let _ = add_lis(xdg_tl, (&tl_lis as *const XdgToplevelListener).cast(), ctx_ptr);
                        let _ = marshal(xdg_tl, 2, ptr::null(), 1, 0, b"RustShot\0".as_ptr().cast::<c_char>());
                    }
                }
            }
        }

        let _ = marshal(surface, 6, ptr::null(), 1, 0);
        let _ = roundtrip(display);

        let mut pointer: *mut c_void = ptr::null_mut();
        let mut keyboard: *mut c_void = ptr::null_mut();
        let ptr_lis = WlPointerListener {
            enter: st_ptr_enter, leave: noop_ptr_leave, motion: st_ptr_motion, button: st_ptr_button,
            axis: st_ptr_axis, frame: noop_ptr_frame, axis_source: noop_ptr_axis_src,
            axis_stop: noop_ptr_axis_stop, axis_discrete: noop_ptr_axis_disc,
        };
        let kb_lis = WlKeyboardListener {
            keymap: noop_kb_keymap, enter: noop_kb_enter, leave: noop_kb_leave,
            key: st_kb_key, modifiers: st_kb_mods, repeat_info: noop_kb_repeat,
        };
        if (ctx.seat_caps & WL_SEAT_CAP_POINTER) != 0 {
            pointer = marshal(seat, 0, ptr_iface, 1, 0, ptr::null_mut::<c_void>());
            if !pointer.is_null() { let _ = add_lis(pointer, (&ptr_lis as *const WlPointerListener).cast(), ctx_ptr); }
        }
        if (ctx.seat_caps & WL_SEAT_CAP_KEYBOARD) != 0 {
            keyboard = marshal(seat, 1, kb_iface, 1, 0, ptr::null_mut::<c_void>());
            if !keyboard.is_null() { let _ = add_lis(keyboard, (&kb_lis as *const WlKeyboardListener).cast(), ctx_ptr); }
        }
        let _ = roundtrip(display);
        for _ in 0..6 {
            if ctx.configured || !ctx.running { break; }
            if dispatch(display) < 0 { break; }
        }

        let mut out_res = Err(err::ERR_UNSUPPORTED);
        if ctx.configured {
            if let Some(mut shm_buf) = ShmBuf::create(shm, w, h, pool_iface, buf_iface, marshal, destroy) {
                let fd = get_fd(display);
                while ctx.running {
                    let _ = dispatch_pending(display);
                    if !ctx.running { break; }
                    if ctx.needs_redraw {
                        let px = shm_buf.pixels_mut();
                        render_settings_bar(px, w, h, ctx.cfg, &ctx.bar, 1.0);
                        composite_labels_freetype(px, w, h, ctx.cfg, &ctx.bar);
                        apply_rounded_window_mask_premul(px, w, h, 12.0);
                        let _ = marshal(surface, 1, ptr::null(), 1, 0, shm_buf.buffer, 0i32, 0i32);
                        let _ = marshal(surface, 2, ptr::null(), 1, 0, 0i32, 0i32, w as i32, h as i32);
                        let _ = marshal(surface, 6, ptr::null(), 1, 0);
                        let _ = flush(display);
                        ctx.needs_redraw = false;
                    }
                    let mut pfd = PollFd { fd, events: POLLIN, revents: 0 };
                    if poll(&mut pfd, 1, -1) < 0 || dispatch(display) < 0 {
                        break;
                    }
                }
                out_res = Ok(ctx.saved);
            }
        }

        if !keyboard.is_null() { destroy(keyboard); }
        if !pointer.is_null() { destroy(pointer); }
        if !layer_surf.is_null() { let _ = marshal(layer_surf, 7, ptr::null(), 1, 0); destroy(layer_surf); }
        if !layer_shell.is_null() { destroy(layer_shell); }
        if !xdg_tl.is_null() { let _ = marshal(xdg_tl, 0, ptr::null(), 1, 0); destroy(xdg_tl); }
        if !xdg_surf.is_null() { let _ = marshal(xdg_surf, 0, ptr::null(), 1, 0); destroy(xdg_surf); }
        if !xdg_wm.is_null() { let _ = marshal(xdg_wm, 0, ptr::null(), 1, 0); destroy(xdg_wm); }
        let _ = marshal(surface, 0, ptr::null(), 1, 0);
        destroy(surface);
        destroy(seat);
        destroy(shm);
        destroy(comp);
        destroy(registry);
        disconnect(display);
        out_res
    }
}

// ===========================================================================
// 2. Native Wayland Pin Window (`xdg_toplevel` + `wp_viewporter` wheel zoom)
// ===========================================================================

struct WlPinCtx {
    marshal: WlProxyMarshalFlagsFn,
    seat: *mut c_void,
    xdg_tl: *mut c_void,
    viewport: *mut c_void,
    surface: *mut c_void,
    base_w: u32,
    base_h: u32,
    zoom_pct: u32,
    opacity_pct: u32,
    mods_dep: u32,
    needs_redraw: bool,
    configured: bool,
    seat_caps: u32,
    running: bool,
}

unsafe extern "C" fn pin_seat_caps(d: *mut c_void, _s: *mut c_void, caps: u32) {
    (*(d.cast::<WlPinCtx>())).seat_caps = caps;
}
unsafe extern "C" fn pin_wm_ping(d: *mut c_void, wm: *mut c_void, serial: u32) {
    let ctx = &*(d.cast::<WlPinCtx>());
    let _ = (ctx.marshal)(wm, 3, ptr::null(), 1, 0, serial);
}
unsafe extern "C" fn pin_xs_cfg(d: *mut c_void, xs: *mut c_void, serial: u32) {
    let ctx = &mut *(d.cast::<WlPinCtx>());
    let _ = (ctx.marshal)(xs, 4, ptr::null(), 1, 0, serial);
    ctx.configured = true;
}
unsafe extern "C" fn pin_close(d: *mut c_void, _o: *mut c_void) {
    (*(d.cast::<WlPinCtx>())).running = false;
}
unsafe extern "C" fn pin_ptr_enter(_d: *mut c_void, _p: *mut c_void, _s: u32, _sf: *mut c_void, _x: i32, _y: i32) {}
unsafe extern "C" fn pin_ptr_motion(_d: *mut c_void, _p: *mut c_void, _t: u32, _x: i32, _y: i32) {}
unsafe extern "C" fn pin_ptr_button(d: *mut c_void, _p: *mut c_void, serial: u32, _t: u32, btn: u32, st: u32) {
    if st != 1 { return; }
    let ctx = &mut *(d.cast::<WlPinCtx>());
    if btn == BTN_RIGHT {
        ctx.running = false;
    } else if btn == BTN_LEFT && !ctx.xdg_tl.is_null() {
        let _ = (ctx.marshal)(ctx.xdg_tl, 5, ptr::null(), 1, 0, ctx.seat, serial);
    }
}
unsafe extern "C" fn pin_ptr_axis(d: *mut c_void, _p: *mut c_void, _t: u32, axis: u32, val: i32) {
    if axis != 0 || val == 0 { return; }
    let ctx = &mut *(d.cast::<WlPinCtx>());
    if (ctx.mods_dep & 4) != 0 {
        // `Ctrl + Wheel` adjusts opacity (25%–100%) for transparent comparison.
        let next_op = if val < 0 {
            (ctx.opacity_pct + 10).min(100)
        } else {
            ctx.opacity_pct.saturating_sub(10).max(25)
        };
        if next_op != ctx.opacity_pct {
            ctx.opacity_pct = next_op;
            ctx.needs_redraw = true;
        }
        return;
    }
    if ctx.viewport.is_null() { return; }
    ctx.zoom_pct = if val < 0 {
        (ctx.zoom_pct + 10).min(400)
    } else {
        ctx.zoom_pct.saturating_sub(10).max(25)
    };
    let dw = ((ctx.base_w as u64 * ctx.zoom_pct as u64) / 100).max(32) as i32;
    let dh = ((ctx.base_h as u64 * ctx.zoom_pct as u64) / 100).max(32) as i32;
    let _ = (ctx.marshal)(ctx.viewport, 2, ptr::null(), 1, 0, dw, dh);
    let _ = (ctx.marshal)(ctx.surface, 6, ptr::null(), 1, 0);
}
unsafe extern "C" fn pin_kb_mods(d: *mut c_void, _k: *mut c_void, _s: u32, dp: u32, _l: u32, _lo: u32, _g: u32) {
    (*(d.cast::<WlPinCtx>())).mods_dep = dp;
}
unsafe extern "C" fn pin_kb_key(d: *mut c_void, _k: *mut c_void, _s: u32, _t: u32, key: u32, st: u32) {
    if st != 1 { return; }
    let ctx = &mut *(d.cast::<WlPinCtx>());
    if key == 1 {
        ctx.running = false;
    } else if key == 11 || key == 19 {
        // `0` (evdev 11) or `R` (evdev 19) resets zoom & opacity to 100%.
        ctx.zoom_pct = 100;
        ctx.opacity_pct = 100;
        ctx.needs_redraw = true;
        if !ctx.viewport.is_null() {
            let _ = (ctx.marshal)(ctx.viewport, 2, ptr::null(), 1, 0, ctx.base_w as i32, ctx.base_h as i32);
        }
    }
}

/// Opens a native Wayland floating Pin window (`xdg_toplevel` + `wp_viewporter` zoom).
pub fn open_pin_window_wayland(img: &RawImage) -> Result<(), i32> {
    if img.width == 0 || img.height == 0 {
        return Err(err::ERR_INVALID_ARG);
    }
    let wl = DynLib::open_any(&[b"libwayland-client.so.0\0", b"libwayland-client.so\0"])?;

    // SAFETY: Standard `libwayland-client.so.0` C ABI with deterministic cleanup.
    unsafe {
        let connect: WlDisplayConnectFn = wl.symbol(b"wl_display_connect\0")?;
        let disconnect: WlDisplayDisconnectFn = wl.symbol(b"wl_display_disconnect\0")?;
        let get_fd: WlDisplayGetFdFn = wl.symbol(b"wl_display_get_fd\0")?;
        let roundtrip: WlDisplayRoundtripFn = wl.symbol(b"wl_display_roundtrip\0")?;
        let flush: WlDisplayFlushFn = wl.symbol(b"wl_display_flush\0")?;
        let dispatch: WlDisplayDispatchFn = wl.symbol(b"wl_display_dispatch\0")?;
        let dispatch_pending: WlDisplayDispatchPendingFn = wl.symbol(b"wl_display_dispatch_pending\0")?;
        let marshal: WlProxyMarshalFlagsFn = wl.symbol(b"wl_proxy_marshal_flags\0")?;
        let add_lis: WlProxyAddListenerFn = wl.symbol(b"wl_proxy_add_listener\0")?;
        let destroy: WlProxyDestroyFn = wl.symbol(b"wl_proxy_destroy\0")?;

        let reg_iface: *const WlInterface = wl.symbol(b"wl_registry_interface\0")?;
        let comp_iface: *const WlInterface = wl.symbol(b"wl_compositor_interface\0")?;
        let surf_iface: *const WlInterface = wl.symbol(b"wl_surface_interface\0")?;
        let shm_iface: *const WlInterface = wl.symbol(b"wl_shm_interface\0")?;
        let pool_iface: *const WlInterface = wl.symbol(b"wl_shm_pool_interface\0")?;
        let buf_iface: *const WlInterface = wl.symbol(b"wl_buffer_interface\0")?;
        let seat_iface: *const WlInterface = wl.symbol(b"wl_seat_interface\0")?;
        let ptr_iface: *const WlInterface = wl.symbol(b"wl_pointer_interface\0")?;
        let kb_iface: *const WlInterface = wl.symbol(b"wl_keyboard_interface\0")?;

        let display = connect(ptr::null());
        if display.is_null() { return Err(err::ERR_UNSUPPORTED); }
        let registry = marshal(display, 1, reg_iface, 1, 0, ptr::null_mut::<c_void>());
        if registry.is_null() { disconnect(display); return Err(err::ERR_UNSUPPORTED); }

        let mut g = WlGlobals {
            compositor: None, shm: None, seat: None,
            layer_shell: None, xdg_wm_base: None, viewporter: None,
        };
        let reg_lis = WlRegistryListener { global: on_reg_global, global_remove: on_reg_remove };
        let _ = add_lis(registry, (&reg_lis as *const WlRegistryListener).cast(), (&mut g as *mut WlGlobals).cast());
        let _ = roundtrip(display);

        let (Some(cn), Some(sn), Some(stn), Some(wmn)) = (g.compositor, g.shm, g.seat, g.xdg_wm_base) else {
            destroy(registry); disconnect(display); return Err(err::ERR_UNSUPPORTED);
        };

        let comp = marshal(registry, 0, comp_iface, 1, 0, cn, b"wl_compositor\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let shm = marshal(registry, 0, shm_iface, 1, 0, sn, b"wl_shm\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let seat = marshal(registry, 0, seat_iface, 1, 0, stn, b"wl_seat\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let xdg_wm = marshal(registry, 0, &XDG_WM_BASE_IFACE, 1, 0, wmn, b"xdg_wm_base\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let surface = if !comp.is_null() { marshal(comp, 0, surf_iface, 1, 0, ptr::null_mut::<c_void>()) } else { ptr::null_mut() };
        if comp.is_null() || shm.is_null() || seat.is_null() || xdg_wm.is_null() || surface.is_null() {
            if !surface.is_null() { destroy(surface); }
            if !xdg_wm.is_null() { destroy(xdg_wm); }
            if !seat.is_null() { destroy(seat); }
            if !shm.is_null() { destroy(shm); }
            if !comp.is_null() { destroy(comp); }
            destroy(registry); disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        let viewporter = g.viewporter.map_or(ptr::null_mut(), |vn| {
            marshal(registry, 0, &WP_VIEWPORTER_IFACE, 1, 0, vn, b"wp_viewporter\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>())
        });
        let viewport = if !viewporter.is_null() {
            marshal(viewporter, 1, &WP_VIEWPORT_IFACE, 1, 0, ptr::null_mut::<c_void>(), surface)
        } else {
            ptr::null_mut()
        };

        let mut ctx = WlPinCtx {
            marshal, seat, xdg_tl: ptr::null_mut(), viewport, surface,
            base_w: img.width, base_h: img.height, zoom_pct: 100,
            opacity_pct: 100, mods_dep: 0, needs_redraw: true,
            configured: false, seat_caps: 0, running: true,
        };
        let ctx_ptr = (&mut ctx as *mut WlPinCtx).cast::<c_void>();
        let seat_lis = WlSeatListener { capabilities: pin_seat_caps, name: noop_seat_name };
        let wm_lis = XdgWmBaseListener { ping: pin_wm_ping };
        let xs_lis = XdgSurfaceListener { configure: pin_xs_cfg };
        let tl_lis = XdgToplevelListener { configure: noop_tl_configure, close: pin_close };
        let _ = add_lis(seat, (&seat_lis as *const WlSeatListener).cast(), ctx_ptr);
        let _ = add_lis(xdg_wm, (&wm_lis as *const XdgWmBaseListener).cast(), ctx_ptr);

        let xdg_surf = marshal(xdg_wm, 2, &XDG_SURF_IFACE, 1, 0, ptr::null_mut::<c_void>(), surface);
        let xdg_tl = if !xdg_surf.is_null() {
            let _ = add_lis(xdg_surf, (&xs_lis as *const XdgSurfaceListener).cast(), ctx_ptr);
            let tl = marshal(xdg_surf, 1, &XDG_TOPLEVEL_IFACE, 1, 0, ptr::null_mut::<c_void>());
            if !tl.is_null() {
                ctx.xdg_tl = tl;
                let _ = add_lis(tl, (&tl_lis as *const XdgToplevelListener).cast(), ctx_ptr);
                let _ = marshal(tl, 2, ptr::null(), 1, 0, b"RustShot Pin\0".as_ptr().cast::<c_char>());
            }
            tl
        } else {
            ptr::null_mut()
        };

        let _ = marshal(surface, 6, ptr::null(), 1, 0);
        let _ = roundtrip(display);

        let mut pointer: *mut c_void = ptr::null_mut();
        let mut keyboard: *mut c_void = ptr::null_mut();
        let ptr_lis = WlPointerListener {
            enter: pin_ptr_enter, leave: noop_ptr_leave, motion: pin_ptr_motion, button: pin_ptr_button,
            axis: pin_ptr_axis, frame: noop_ptr_frame, axis_source: noop_ptr_axis_src,
            axis_stop: noop_ptr_axis_stop, axis_discrete: noop_ptr_axis_disc,
        };
        let kb_lis = WlKeyboardListener {
            keymap: noop_kb_keymap, enter: noop_kb_enter, leave: noop_kb_leave,
            key: pin_kb_key, modifiers: pin_kb_mods, repeat_info: noop_kb_repeat,
        };
        if (ctx.seat_caps & WL_SEAT_CAP_POINTER) != 0 {
            pointer = marshal(seat, 0, ptr_iface, 1, 0, ptr::null_mut::<c_void>());
            if !pointer.is_null() { let _ = add_lis(pointer, (&ptr_lis as *const WlPointerListener).cast(), ctx_ptr); }
        }
        if (ctx.seat_caps & WL_SEAT_CAP_KEYBOARD) != 0 {
            keyboard = marshal(seat, 1, kb_iface, 1, 0, ptr::null_mut::<c_void>());
            if !keyboard.is_null() { let _ = add_lis(keyboard, (&kb_lis as *const WlKeyboardListener).cast(), ctx_ptr); }
        }
        let _ = roundtrip(display);
        for _ in 0..6 {
            if ctx.configured || !ctx.running { break; }
            if dispatch(display) < 0 { break; }
        }

        let mut out_res = Err(err::ERR_UNSUPPORTED);
        if ctx.configured {
            if let Some(mut shm_buf) = ShmBuf::create(shm, img.width, img.height, pool_iface, buf_iface, marshal, destroy) {
                let fd = get_fd(display);
                while ctx.running {
                    let _ = dispatch_pending(display);
                    if !ctx.running { break; }
                    if ctx.needs_redraw {
                        let dst = shm_buf.pixels_mut();
                        let a = ((ctx.opacity_pct * 255) / 100).clamp(64, 255);
                        let w = img.width as usize;
                        let h = img.height as usize;
                        for y in 0..h {
                            let row = y * w;
                            for x in 0..w {
                                let is_border = y == 0 || y + 1 == h || x == 0 || x + 1 == w;
                                let src = if is_border { COL_ORANGE_ARGB } else { img.pixels[row + x] };
                                if a == 255 {
                                    dst[row + x] = src | 0xFF00_0000;
                                } else {
                                    let pr = (((src >> 16) & 0xFF) * a + 127) / 255;
                                    let pg = (((src >> 8) & 0xFF) * a + 127) / 255;
                                    let pb = ((src & 0xFF) * a + 127) / 255;
                                    dst[row + x] = (a << 24) | (pr << 16) | (pg << 8) | pb;
                                }
                            }
                        }
                        let _ = marshal(surface, 1, ptr::null(), 1, 0, shm_buf.buffer, 0i32, 0i32);
                        let _ = marshal(surface, 2, ptr::null(), 1, 0, 0i32, 0i32, img.width as i32, img.height as i32);
                        let _ = marshal(surface, 6, ptr::null(), 1, 0);
                        ctx.needs_redraw = false;
                    }
                    let _ = flush(display);
                    let mut pfd = PollFd { fd, events: POLLIN, revents: 0 };
                    if poll(&mut pfd, 1, -1) < 0 || dispatch(display) < 0 { break; }
                }
                out_res = Ok(());
            }
        }

        if !keyboard.is_null() { destroy(keyboard); }
        if !pointer.is_null() { destroy(pointer); }
        if !viewport.is_null() { let _ = marshal(viewport, 0, ptr::null(), 1, 0); destroy(viewport); }
        if !viewporter.is_null() { let _ = marshal(viewporter, 0, ptr::null(), 1, 0); destroy(viewporter); }
        if !xdg_tl.is_null() { let _ = marshal(xdg_tl, 0, ptr::null(), 1, 0); destroy(xdg_tl); }
        if !xdg_surf.is_null() { let _ = marshal(xdg_surf, 0, ptr::null(), 1, 0); destroy(xdg_surf); }
        let _ = marshal(xdg_wm, 0, ptr::null(), 1, 0);
        destroy(xdg_wm);
        let _ = marshal(surface, 0, ptr::null(), 1, 0);
        destroy(surface);
        destroy(seat);
        destroy(shm);
        destroy(comp);
        destroy(registry);
        disconnect(display);
        out_res
    }
}

// ===========================================================================
// 3. Native Wayland Click-Through Recording Frame (`set_input_region` empty)
//    + Floating Mini Control Bar (`zwlr_layer_shell_v1` / `xdg_toplevel`)
// ===========================================================================

struct WlRecCtx {
    session: RecordSessionState,
    marshal: WlProxyMarshalFlagsFn,
    seat: *mut c_void,
    bar_xdg_tl: *mut c_void,
    border_surface: *mut c_void,
    bar_configured: bool,
    border_configured: bool,
    pointer_on_border: bool,
    seat_caps: u32,
    ptr_x: i32,
    ptr_y: i32,
    region_w: u32,
    region_h: u32,
    needs_redraw: bool,
    border_needs_redraw: bool,
    start_requested: bool,
    restart_requested: bool,
}

unsafe extern "C" fn rec_seat_caps(d: *mut c_void, _s: *mut c_void, caps: u32) {
    (*(d.cast::<WlRecCtx>())).seat_caps = caps;
}
unsafe extern "C" fn rec_wm_ping(d: *mut c_void, wm: *mut c_void, serial: u32) {
    let ctx = &*(d.cast::<WlRecCtx>());
    let _ = (ctx.marshal)(wm, 3, ptr::null(), 1, 0, serial);
}
unsafe extern "C" fn rec_bar_xs_cfg(d: *mut c_void, xs: *mut c_void, serial: u32) {
    let ctx = &mut *(d.cast::<WlRecCtx>());
    let _ = (ctx.marshal)(xs, 4, ptr::null(), 1, 0, serial);
    ctx.bar_configured = true;
}
unsafe extern "C" fn rec_bar_ls_cfg(d: *mut c_void, ls: *mut c_void, serial: u32, _w: u32, _h: u32) {
    let ctx = &mut *(d.cast::<WlRecCtx>());
    let _ = (ctx.marshal)(ls, 6, ptr::null(), 1, 0, serial);
    ctx.bar_configured = true;
}
unsafe extern "C" fn rec_border_ls_cfg(d: *mut c_void, ls: *mut c_void, serial: u32, _w: u32, _h: u32) {
    let ctx = &mut *(d.cast::<WlRecCtx>());
    let _ = (ctx.marshal)(ls, 6, ptr::null(), 1, 0, serial);
    ctx.border_configured = true;
}
unsafe extern "C" fn rec_close(d: *mut c_void, _o: *mut c_void) {
    (*(d.cast::<WlRecCtx>())).session.request_stop();
}
unsafe extern "C" fn rec_ptr_enter(d: *mut c_void, _p: *mut c_void, _s: u32, sf: *mut c_void, sx: i32, sy: i32) {
    let ctx = &mut *(d.cast::<WlRecCtx>());
    ctx.pointer_on_border = !ctx.border_surface.is_null() && sf == ctx.border_surface;
    ctx.ptr_x = sx >> 8;
    ctx.ptr_y = sy >> 8;
    if !ctx.pointer_on_border && ctx.session.handle_mouse_move(ctx.ptr_x, ctx.ptr_y) {
        ctx.needs_redraw = true;
    }
}
unsafe extern "C" fn rec_ptr_motion(d: *mut c_void, _p: *mut c_void, _t: u32, sx: i32, sy: i32) {
    let ctx = &mut *(d.cast::<WlRecCtx>());
    ctx.ptr_x = sx >> 8;
    ctx.ptr_y = sy >> 8;
    if ctx.pointer_on_border {
        if ctx
            .session
            .live_draw
            .handle_popup_color_drag(ctx.ptr_x - BORDER_PX, ctx.ptr_y - BORDER_PX)
        {
            ctx.border_needs_redraw = true;
            ctx.needs_redraw = true;
        } else if ctx.session.live_draw.drawing {
            ctx.session
                .live_draw
                .update_stroke(ctx.ptr_x - BORDER_PX, ctx.ptr_y - BORDER_PX);
            ctx.border_needs_redraw = true;
        }
    } else if ctx.session.handle_color_picker_drag(ctx.ptr_x, ctx.ptr_y) {
        ctx.needs_redraw = true;
        ctx.border_needs_redraw = true;
    } else if ctx.session.handle_mouse_move(ctx.ptr_x, ctx.ptr_y) {
        ctx.needs_redraw = true;
    }
}
unsafe extern "C" fn rec_ptr_button(d: *mut c_void, _p: *mut c_void, serial: u32, _t: u32, btn: u32, st: u32) {
    let ctx = &mut *(d.cast::<WlRecCtx>());
    if btn == BTN_RIGHT {
        if st == 1 && ctx.session.live_draw.enabled {
            if ctx.pointer_on_border {
                if ctx.session.live_draw.handle_right_click(
                    ctx.ptr_x - BORDER_PX,
                    ctx.ptr_y - BORDER_PX,
                    ctx.region_w,
                    ctx.region_h,
                ) {
                    ctx.border_needs_redraw = true;
                    ctx.needs_redraw = true;
                }
            } else {
                ctx.session.live_draw.color_picker_open =
                    !ctx.session.live_draw.color_picker_open;
                ctx.session.live_draw.popup_color_pos = None;
                ctx.session.live_draw.color_drag = shot_core::rec_ui::LiveColorDrag::None;
                ctx.needs_redraw = true;
                ctx.border_needs_redraw = true;
            }
        }
        return;
    }
    if btn != BTN_LEFT { return; }
    if st == 0 {
        ctx.session.end_color_picker_drag();
        if ctx.session.live_draw.drawing {
            ctx.session.live_draw.end_stroke();
            ctx.border_needs_redraw = true;
        }
        return;
    }
    if ctx.pointer_on_border {
        if ctx.session.live_draw.enabled {
            if ctx
                .session
                .live_draw
                .handle_popup_color_down(ctx.ptr_x - BORDER_PX, ctx.ptr_y - BORDER_PX)
            {
                ctx.border_needs_redraw = true;
                ctx.needs_redraw = true;
                return;
            }
            ctx.session
                .live_draw
                .begin_stroke(ctx.ptr_x - BORDER_PX, ctx.ptr_y - BORDER_PX);
            ctx.border_needs_redraw = true;
        }
        return;
    }
    if ctx.session.handle_color_picker_down(ctx.ptr_x, ctx.ptr_y) {
        ctx.needs_redraw = true;
        ctx.border_needs_redraw = true;
        return;
    }
    let hit = ctx.session.hit_test_for(ctx.ptr_x, ctx.ptr_y);
    if ctx.session.apply_fx_click(hit) {
        ctx.needs_redraw = true;
        ctx.border_needs_redraw = true;
        return;
    }
    match hit {
        RecBarHit::Drag => {
            if !ctx.bar_xdg_tl.is_null() {
                let _ = (ctx.marshal)(ctx.bar_xdg_tl, 5, ptr::null(), 1, 0, ctx.seat, serial);
            }
        }
        RecBarHit::ToggleFormat => {
            ctx.session.toggle_format();
            if ctx.session.phase != RecordPhase::Idle {
                ctx.restart_requested = true;
            }
            ctx.needs_redraw = true;
        }
        RecBarHit::ToggleSystemAudio => {
            ctx.session.toggle_system_audio();
            ctx.needs_redraw = true;
        }
        RecBarHit::ToggleMic => {
            ctx.session.toggle_mic();
            ctx.needs_redraw = true;
        }
        RecBarHit::PauseResume => {
            if ctx.session.phase == RecordPhase::Idle {
                ctx.start_requested = true;
            } else {
                ctx.session.toggle_pause(monotonic_micros());
            }
            ctx.needs_redraw = true;
        }
        RecBarHit::Stop => {
            ctx.session.request_stop();
        }
        _ => {}
    }
}
unsafe extern "C" fn rec_kb_mods(_d: *mut c_void, _k: *mut c_void, _s: u32, _dp: u32, _l: u32, _lo: u32, _g: u32) {}
unsafe extern "C" fn rec_kb_key(d: *mut c_void, _k: *mut c_void, _s: u32, _t: u32, key: u32, st: u32) {
    if st != 1 { return; }
    let ctx = &mut *(d.cast::<WlRecCtx>());
    if key == 1 {
        ctx.session.request_stop();
    } else if ctx.session.phase == RecordPhase::Idle && (key == 28 || key == 57) {
        ctx.start_requested = true;
        ctx.needs_redraw = true;
    }
}

/// Native Wayland Click-Through Recording Frame (`wl_surface::set_input_region` empty)
/// + Floating Mini Control Bar. Falls back to `record.rs` X11/XWayland on `ERR_UNSUPPORTED`.
pub fn run_recording_session_wayland(
    region: Rect,
    canvas_size: (u32, u32),
    output_base_no_ext: &str,
    initial_format: RecordFormat,
    fps: u32,
) -> Result<Option<String>, i32> {
    let region = align_even_rect(region).ok_or(err::ERR_INVALID_ARG)?;
    if region.w > u16::MAX as u32 || region.h > u16::MAX as u32 {
        return Err(err::ERR_INVALID_ARG);
    }
    let wl = DynLib::open_any(&[b"libwayland-client.so.0\0", b"libwayland-client.so\0"])?;

    // SAFETY: Standard `libwayland-client.so.0` C ABI with deterministic proxy cleanup.
    unsafe {
        let connect: WlDisplayConnectFn = wl.symbol(b"wl_display_connect\0")?;
        let disconnect: WlDisplayDisconnectFn = wl.symbol(b"wl_display_disconnect\0")?;
        let get_fd: WlDisplayGetFdFn = wl.symbol(b"wl_display_get_fd\0")?;
        let roundtrip: WlDisplayRoundtripFn = wl.symbol(b"wl_display_roundtrip\0")?;
        let flush: WlDisplayFlushFn = wl.symbol(b"wl_display_flush\0")?;
        let dispatch: WlDisplayDispatchFn = wl.symbol(b"wl_display_dispatch\0")?;
        let dispatch_pending: WlDisplayDispatchPendingFn = wl.symbol(b"wl_display_dispatch_pending\0")?;
        let marshal: WlProxyMarshalFlagsFn = wl.symbol(b"wl_proxy_marshal_flags\0")?;
        let add_lis: WlProxyAddListenerFn = wl.symbol(b"wl_proxy_add_listener\0")?;
        let destroy: WlProxyDestroyFn = wl.symbol(b"wl_proxy_destroy\0")?;

        let reg_iface: *const WlInterface = wl.symbol(b"wl_registry_interface\0")?;
        let comp_iface: *const WlInterface = wl.symbol(b"wl_compositor_interface\0")?;
        let surf_iface: *const WlInterface = wl.symbol(b"wl_surface_interface\0")?;
        let region_iface: *const WlInterface = wl.symbol(b"wl_region_interface\0")?;
        let shm_iface: *const WlInterface = wl.symbol(b"wl_shm_interface\0")?;
        let pool_iface: *const WlInterface = wl.symbol(b"wl_shm_pool_interface\0")?;
        let buf_iface: *const WlInterface = wl.symbol(b"wl_buffer_interface\0")?;
        let seat_iface: *const WlInterface = wl.symbol(b"wl_seat_interface\0")?;
        let ptr_iface: *const WlInterface = wl.symbol(b"wl_pointer_interface\0")?;
        let kb_iface: *const WlInterface = wl.symbol(b"wl_keyboard_interface\0")?;

        let display = connect(ptr::null());
        if display.is_null() { return Err(err::ERR_UNSUPPORTED); }
        let registry = marshal(display, 1, reg_iface, 1, 0, ptr::null_mut::<c_void>());
        if registry.is_null() { disconnect(display); return Err(err::ERR_UNSUPPORTED); }

        let mut g = WlGlobals {
            compositor: None, shm: None, seat: None,
            layer_shell: None, xdg_wm_base: None, viewporter: None,
        };
        let reg_lis = WlRegistryListener { global: on_reg_global, global_remove: on_reg_remove };
        let _ = add_lis(registry, (&reg_lis as *const WlRegistryListener).cast(), (&mut g as *mut WlGlobals).cast());
        let _ = roundtrip(display);

        // Require `zwlr_layer_shell_v1` for positioned click-through recording border; on GNOME/Cinnamon
        // without layer-shell, fall back cleanly to `record.rs` XWayland 4-strip border if DISPLAY exists,
        // or use `xdg_wm_base` floating control bar if running pure Wayland without XWayland.
        let (Some(cn), Some(sn), Some(stn)) = (g.compositor, g.shm, g.seat) else {
            destroy(registry); disconnect(display); return Err(err::ERR_UNSUPPORTED);
        };
        if g.layer_shell.is_none() && (super::has_env(b"DISPLAY\0") || g.xdg_wm_base.is_none()) {
            destroy(registry); disconnect(display); return Err(err::ERR_UNSUPPORTED);
        }

        let comp = marshal(registry, 0, comp_iface, 1, 0, cn, b"wl_compositor\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let shm = marshal(registry, 0, shm_iface, 1, 0, sn, b"wl_shm\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let seat = marshal(registry, 0, seat_iface, 1, 0, stn, b"wl_seat\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
        let bar_surface = if !comp.is_null() { marshal(comp, 0, surf_iface, 1, 0, ptr::null_mut::<c_void>()) } else { ptr::null_mut() };
        if comp.is_null() || shm.is_null() || seat.is_null() || bar_surface.is_null() {
            if !bar_surface.is_null() { destroy(bar_surface); }
            if !seat.is_null() { destroy(seat); }
            if !shm.is_null() { destroy(shm); }
            if !comp.is_null() { destroy(comp); }
            destroy(registry); disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        let mut ctx = WlRecCtx {
            session: RecordSessionState::idle(initial_format),
            marshal,
            seat,
            bar_xdg_tl: ptr::null_mut(),
            border_surface: ptr::null_mut(),
            bar_configured: false,
            border_configured: false,
            pointer_on_border: false,
            seat_caps: 0,
            ptr_x: 0,
            ptr_y: 0,
            region_w: region.w,
            region_h: region.h,
            needs_redraw: true,
            border_needs_redraw: true,
            start_requested: false,
            restart_requested: false,
        };
        let ctx_ptr = (&mut ctx as *mut WlRecCtx).cast::<c_void>();
        let seat_lis = WlSeatListener { capabilities: rec_seat_caps, name: noop_seat_name };
        let _ = add_lis(seat, (&seat_lis as *const WlSeatListener).cast(), ctx_ptr);

        let mut layer_shell: *mut c_void = ptr::null_mut();
        let mut bar_ls: *mut c_void = ptr::null_mut();
        let mut border_surface: *mut c_void = ptr::null_mut();
        let mut border_ls: *mut c_void = ptr::null_mut();
        let mut empty_region: *mut c_void = ptr::null_mut();
        let mut xdg_wm: *mut c_void = ptr::null_mut();
        let mut bar_xs: *mut c_void = ptr::null_mut();
        let mut bar_tl: *mut c_void = ptr::null_mut();

        let bar_ls_lis = LayerSurfaceListener { configure: rec_bar_ls_cfg, closed: rec_close };
        let border_ls_lis = LayerSurfaceListener { configure: rec_border_ls_cfg, closed: rec_close };
        let wm_lis = XdgWmBaseListener { ping: rec_wm_ping };
        let xs_lis = XdgSurfaceListener { configure: rec_bar_xs_cfg };
        let tl_lis = XdgToplevelListener { configure: noop_tl_configure, close: rec_close };

        let border_w = region.w + (BORDER_PX * 2) as u32;
        let border_h = region.h + (BORDER_PX * 2) as u32;

        if let Some(lsn) = g.layer_shell {
            layer_shell = marshal(registry, 0, &LAYER_SHELL_IFACE, 1, 0, lsn, b"zwlr_layer_shell_v1\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
            if !layer_shell.is_null() {
                // Click-through recording border strictly outside `region` with empty `wl_region`!
                border_surface = marshal(comp, 0, surf_iface, 1, 0, ptr::null_mut::<c_void>());
                ctx.border_surface = border_surface;
                empty_region = marshal(comp, 1, region_iface, 1, 0, ptr::null_mut::<c_void>());
                if !border_surface.is_null() && !empty_region.is_null() {
                    // wl_surface::set_input_region (opcode 5) = empty region -> 100% click-through!
                    let _ = marshal(border_surface, 5, ptr::null(), 1, 0, empty_region);
                    border_ls = marshal(layer_shell, 0, &LAYER_SURF_IFACE, 1, 0, ptr::null_mut::<c_void>(), border_surface, ptr::null_mut::<c_void>(), LAYER_OVERLAY, b"rustshot-border\0".as_ptr().cast::<c_char>());
                    if !border_ls.is_null() {
                        let _ = add_lis(border_ls, (&border_ls_lis as *const LayerSurfaceListener).cast(), ctx_ptr);
                        let _ = marshal(border_ls, 0, ptr::null(), 1, 0, border_w, border_h);
                        let _ = marshal(border_ls, 1, ptr::null(), 1, 0, ANCHOR_TOP_LEFT);
                        let _ = marshal(border_ls, 2, ptr::null(), 1, 0, -1i32);
                        // set_margin(top, right, bottom, left)
                        let _ = marshal(border_ls, 3, ptr::null(), 1, 0, (region.y - BORDER_PX).max(0), 0i32, 0i32, (region.x - BORDER_PX).max(0));
                        let _ = marshal(border_surface, 6, ptr::null(), 1, 0);
                    }
                }

                // Floating Mini Control Bar anchored at bottom center outside capture bounds.
                bar_ls = marshal(layer_shell, 0, &LAYER_SURF_IFACE, 1, 0, ptr::null_mut::<c_void>(), bar_surface, ptr::null_mut::<c_void>(), LAYER_OVERLAY, b"rustshot-recbar\0".as_ptr().cast::<c_char>());
                if !bar_ls.is_null() {
                    let _ = add_lis(bar_ls, (&bar_ls_lis as *const LayerSurfaceListener).cast(), ctx_ptr);
                    let _ = marshal(bar_ls, 0, ptr::null(), 1, 0, REC_BAR_W, REC_BAR_H);
                    let _ = marshal(bar_ls, 1, ptr::null(), 1, 0, ANCHOR_BOTTOM);
                    let _ = marshal(bar_ls, 3, ptr::null(), 1, 0, 0i32, 0i32, 24i32, 0i32);
                    let _ = marshal(bar_ls, 4, ptr::null(), 1, 0, KEYBOARD_INTERACTIVITY_EXCLUSIVE);
                }
            }
        } else if let Some(wmn) = g.xdg_wm_base {
            xdg_wm = marshal(registry, 0, &XDG_WM_BASE_IFACE, 1, 0, wmn, b"xdg_wm_base\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>());
            if !xdg_wm.is_null() {
                let _ = add_lis(xdg_wm, (&wm_lis as *const XdgWmBaseListener).cast(), ctx_ptr);
                bar_xs = marshal(xdg_wm, 2, &XDG_SURF_IFACE, 1, 0, ptr::null_mut::<c_void>(), bar_surface);
                if !bar_xs.is_null() {
                    let _ = add_lis(bar_xs, (&xs_lis as *const XdgSurfaceListener).cast(), ctx_ptr);
                    bar_tl = marshal(bar_xs, 1, &XDG_TOPLEVEL_IFACE, 1, 0, ptr::null_mut::<c_void>());
                    if !bar_tl.is_null() {
                        ctx.bar_xdg_tl = bar_tl;
                        let _ = add_lis(bar_tl, (&tl_lis as *const XdgToplevelListener).cast(), ctx_ptr);
                        let _ = marshal(bar_tl, 2, ptr::null(), 1, 0, b"RustShot Record\0".as_ptr().cast::<c_char>());
                    }
                }
            }
        }

        let _ = marshal(bar_surface, 6, ptr::null(), 1, 0);
        let _ = roundtrip(display);

        let mut pointer: *mut c_void = ptr::null_mut();
        let mut keyboard: *mut c_void = ptr::null_mut();
        let ptr_lis = WlPointerListener {
            enter: rec_ptr_enter, leave: noop_ptr_leave, motion: rec_ptr_motion, button: rec_ptr_button,
            axis: st_ptr_axis, frame: noop_ptr_frame, axis_source: noop_ptr_axis_src,
            axis_stop: noop_ptr_axis_stop, axis_discrete: noop_ptr_axis_disc,
        };
        let kb_lis = WlKeyboardListener {
            keymap: noop_kb_keymap, enter: noop_kb_enter, leave: noop_kb_leave,
            key: rec_kb_key, modifiers: rec_kb_mods, repeat_info: noop_kb_repeat,
        };
        if (ctx.seat_caps & WL_SEAT_CAP_POINTER) != 0 {
            pointer = marshal(seat, 0, ptr_iface, 1, 0, ptr::null_mut::<c_void>());
            if !pointer.is_null() { let _ = add_lis(pointer, (&ptr_lis as *const WlPointerListener).cast(), ctx_ptr); }
        }
        if (ctx.seat_caps & WL_SEAT_CAP_KEYBOARD) != 0 {
            keyboard = marshal(seat, 1, kb_iface, 1, 0, ptr::null_mut::<c_void>());
            if !keyboard.is_null() { let _ = add_lis(keyboard, (&kb_lis as *const WlKeyboardListener).cast(), ctx_ptr); }
        }
        let _ = roundtrip(display);
        for _ in 0..6 {
            if ctx.bar_configured || ctx.session.phase == RecordPhase::Finalizing { break; }
            if dispatch(display) < 0 { break; }
        }

        let canvas = Rect::new(
            0,
            0,
            if canvas_size.0 > 0 { canvas_size.0 } else { region.x.max(0) as u32 + region.w },
            if canvas_size.1 > 0 { canvas_size.1 } else { region.y.max(0) as u32 + region.h },
        );

        let mut enc: Option<LinuxEncoder> = None;
        let mut pw_reader: Option<PipeWireFrameReader> = None;
        let mut last_frame_elapsed_us: u64 = 0;

        let start_enc = |session: &mut RecordSessionState,
                         enc: &mut Option<LinuxEncoder>,
                         pw_reader: &mut Option<PipeWireFrameReader>,
                         last_frame_elapsed_us: &mut u64| {
            let want_fmt = session.format;
            let use_fps = if fps > 0 && want_fmt == RecordFormat::Mp4 {
                fps
            } else {
                want_fmt.default_fps()
            };
            *pw_reader = PipeWireFrameReader::try_open(region, canvas);
            let mut e = LinuxEncoder::open(
                output_base_no_ext,
                region,
                want_fmt,
                use_fps,
                session.capture_system_audio,
                session.capture_mic,
            );
            let actual = e.actual_format();
            session.format = actual;
            session.start_recording(monotonic_micros(), if actual == want_fmt { use_fps } else { 0 });
            *last_frame_elapsed_us = 0;
            if pw_reader.is_none() {
                if let Ok(first) = capture_record_frame(region, true) {
                    e.push_frame(&first.pixels, session.gif_delay_cs(), output_base_no_ext, region);
                    session.format = e.actual_format();
                }
            }
            *enc = Some(e);
        };

        let mut border_shm: Option<ShmBuf> = None;
        let mut draw_input_enabled = false;
        let mut draw_preview_buf =
            alloc::vec![0x0000_0000u32; (region.w as usize) * (region.h as usize)];
        if ctx.border_configured && !border_surface.is_null() {
            border_shm = ShmBuf::create(shm, border_w, border_h, pool_iface, buf_iface, marshal, destroy);
            ctx.border_needs_redraw = true;
        }

        let mut out_res = Err(err::ERR_UNSUPPORTED);
        if ctx.bar_configured {
            if let Some(mut bar_shm) = ShmBuf::create(shm, REC_BAR_W, REC_BAR_H, pool_iface, buf_iface, marshal, destroy) {
                let mut bar_h = REC_BAR_H;
                let mut fx_rt = MouseFxRuntime::new();
                let ptr_poller = LinuxPointerPoller::try_open();
                let click_sound = LinuxClickSound::new();
                let wl_fd = get_fd(display);
                while ctx.session.phase != RecordPhase::Finalizing {
                    let _ = dispatch_pending(display);
                    if ctx.session.phase == RecordPhase::Finalizing { break; }

                    if !border_surface.is_null() && ctx.session.live_draw.enabled != draw_input_enabled {
                        draw_input_enabled = ctx.session.live_draw.enabled;
                        let reg = if draw_input_enabled { ptr::null_mut() } else { empty_region };
                        let _ = marshal(border_surface, 5, ptr::null(), 1, 0, reg);
                        let _ = marshal(border_surface, 6, ptr::null(), 1, 0);
                        let _ = flush(display);
                    }

                    if ctx.border_needs_redraw && !border_surface.is_null() {
                        if let Some(ref mut bbuf) = border_shm {
                            let px = bbuf.pixels_mut();
                            px.fill(0x0000_0000);
                            if !ctx.session.live_draw.store.is_empty()
                                || ctx.session.live_draw.popup_color_pos.is_some()
                            {
                                draw_preview_buf.fill(0x0000_0000);
                                ctx.session.live_draw.render_preview_on_overlay(
                                    &mut draw_preview_buf,
                                    region.w,
                                    region.h,
                                );
                                let rw = region.w as usize;
                                let rh = region.h as usize;
                                let bw = border_w as usize;
                                let bp = BORDER_PX as usize;
                                for y in 0..rh {
                                    let srow = y * rw;
                                    let drow = (y + bp) * bw + bp;
                                    for x in 0..rw {
                                        let c = draw_preview_buf[srow + x];
                                        if c != 0 {
                                            px[drow + x] = c | 0xFF00_0000;
                                        }
                                    }
                                }
                            }
                            let bw = border_w as usize;
                            let bh = border_h as usize;
                            let bp = BORDER_PX as usize;
                            for y in 0..bh {
                                let row = y * bw;
                                if y < bp || y >= bh.saturating_sub(bp) {
                                    px[row..row + bw].fill(COL_ORANGE_ARGB);
                                } else {
                                    for x in 0..bp.min(bw) {
                                        px[row + x] = COL_ORANGE_ARGB;
                                        px[row + bw - 1 - x] = COL_ORANGE_ARGB;
                                    }
                                }
                            }
                            let _ = marshal(border_surface, 1, ptr::null(), 1, 0, bbuf.buffer, 0i32, 0i32);
                            let _ = marshal(border_surface, 2, ptr::null(), 1, 0, 0i32, 0i32, border_w as i32, border_h as i32);
                            let _ = marshal(border_surface, 6, ptr::null(), 1, 0);
                            let _ = flush(display);
                        }
                        ctx.border_needs_redraw = false;
                    }

                    if ctx.restart_requested {
                        ctx.restart_requested = false;
                        pw_reader = None;
                        enc = None;
                        start_enc(&mut ctx.session, &mut enc, &mut pw_reader, &mut last_frame_elapsed_us);
                        ctx.needs_redraw = true;
                    } else if ctx.start_requested {
                        ctx.start_requested = false;
                        start_enc(&mut ctx.session, &mut enc, &mut pw_reader, &mut last_frame_elapsed_us);
                        ctx.needs_redraw = true;
                    }

                    let want_h = ctx.session.bar_height();
                    if want_h != bar_h {
                        if let Some(new_shm) = ShmBuf::create(shm, REC_BAR_W, want_h, pool_iface, buf_iface, marshal, destroy) {
                            bar_shm = new_shm;
                            bar_h = want_h;
                            if !bar_ls.is_null() {
                                let _ = marshal(bar_ls, 0, ptr::null(), 1, 0, REC_BAR_W, bar_h);
                            }
                            ctx.needs_redraw = true;
                        }
                    }

                    if let Some(ref mut e) = enc {
                        e.sync_audio(ctx.session.capture_system_audio, ctx.session.capture_mic);
                    }
                    if ctx.needs_redraw {
                        let px = bar_shm.pixels_mut();
                        render_rec_bar(px, &ctx.session);
                        apply_rounded_window_mask_premul(px, REC_BAR_W, bar_h, 8.0);
                        let _ = marshal(bar_surface, 1, ptr::null(), 1, 0, bar_shm.buffer, 0i32, 0i32);
                        let _ = marshal(bar_surface, 2, ptr::null(), 1, 0, 0i32, 0i32, REC_BAR_W as i32, bar_h as i32);
                        let _ = marshal(bar_surface, 6, ptr::null(), 1, 0);
                        let _ = flush(display);
                        ctx.needs_redraw = false;
                    }

                    let timeout_ms = if ctx.session.phase == RecordPhase::Recording {
                        ctx.session.frame_interval_ms() as c_int
                    } else {
                        -1
                    };
                    let mut pfds = [
                        PollFd { fd: wl_fd, events: POLLIN, revents: 0 },
                        PollFd { fd: pw_reader.as_ref().map_or(-1, |pw| pw.stdout_fd), events: POLLIN, revents: 0 },
                    ];
                    let nfds: c_ulong = if pfds[1].fd >= 0 { 2 } else { 1 };
                    let _ = poll(pfds.as_mut_ptr(), nfds, timeout_ms);
                    if (pfds[0].revents & POLLIN) != 0 && dispatch(display) < 0 {
                        break;
                    }

                    let now = monotonic_micros();
                    if ctx.session.phase == RecordPhase::Recording && ctx.session.mouse_fx.any_enabled() {
                        if let Some(ref poller) = ptr_poller {
                            let newly = poller.poll_into(&mut fx_rt, now, 1, 1, 1, 1);
                            if newly != 0 && ctx.session.mouse_fx.click_sound {
                                click_sound.play((newly & MOUSE_BTN_RIGHT) != 0);
                            }
                        }
                    }
                    if let Some(ref mut pw) = pw_reader {
                        pw.drain_latest();
                        if pw.eof && !pw.has_frame {
                            pw_reader = None;
                        }
                    }
                    if ctx.session.tick(now) {
                        let mut captured: Option<alloc::vec::Vec<u32>> = if let Some(ref mut pw) = pw_reader {
                            pw.drain_latest();
                            if pw.has_frame { Some(pw.latest.clone()) } else { None }
                        } else {
                            capture_record_frame(region, true).ok().map(|f| f.pixels.into_vec())
                        };
                        if let (Some(ref mut pixels), Some(ref mut e)) = (&mut captured, &mut enc) {
                            ctx.session.live_draw.render_on_frame(pixels, region.w, region.h);
                            render_mouse_effects_on_frame(
                                pixels,
                                region.w,
                                region.h,
                                region.x,
                                region.y,
                                &ctx.session.mouse_fx,
                                &mut fx_rt,
                                now,
                                true,
                            );
                            let dt_us = ctx.session.elapsed_us.saturating_sub(last_frame_elapsed_us);
                            last_frame_elapsed_us = ctx.session.elapsed_us;
                            match e.actual_format() {
                                RecordFormat::Mp4 => {
                                    let interval = ctx.session.frame_interval_us().max(1);
                                    let repeats = ((dt_us + interval / 2) / interval).clamp(1, 30);
                                    for _ in 0..repeats {
                                        e.push_frame(pixels, ctx.session.gif_delay_cs(), output_base_no_ext, region);
                                        if e.actual_format() != RecordFormat::Mp4 { break; }
                                    }
                                }
                                RecordFormat::Gif => {
                                    let delay_cs = ((dt_us + 5_000) / 10_000).clamp(2, 500) as u16;
                                    e.push_frame(pixels, delay_cs, output_base_no_ext, region);
                                }
                            }
                            ctx.session.format = e.actual_format();
                        }
                        ctx.needs_redraw = true;
                    }
                }
                drop(pw_reader);
                out_res = match enc {
                    Some(e) => e.finish(),
                    None => Ok(None),
                };
            }
        }

        drop(border_shm);
        if !keyboard.is_null() { destroy(keyboard); }
        if !pointer.is_null() { destroy(pointer); }
        if !border_ls.is_null() { let _ = marshal(border_ls, 7, ptr::null(), 1, 0); destroy(border_ls); }
        if !empty_region.is_null() { let _ = marshal(empty_region, 0, ptr::null(), 1, 0); destroy(empty_region); }
        if !border_surface.is_null() { let _ = marshal(border_surface, 0, ptr::null(), 1, 0); destroy(border_surface); }
        if !bar_ls.is_null() { let _ = marshal(bar_ls, 7, ptr::null(), 1, 0); destroy(bar_ls); }
        if !layer_shell.is_null() { destroy(layer_shell); }
        if !bar_tl.is_null() { let _ = marshal(bar_tl, 0, ptr::null(), 1, 0); destroy(bar_tl); }
        if !bar_xs.is_null() { let _ = marshal(bar_xs, 0, ptr::null(), 1, 0); destroy(bar_xs); }
        if !xdg_wm.is_null() { let _ = marshal(xdg_wm, 0, ptr::null(), 1, 0); destroy(xdg_wm); }
        let _ = marshal(bar_surface, 0, ptr::null(), 1, 0);
        destroy(bar_surface);
        destroy(seat);
        destroy(shm);
        destroy(comp);
        destroy(registry);
        disconnect(display);
        out_res
    }
}
