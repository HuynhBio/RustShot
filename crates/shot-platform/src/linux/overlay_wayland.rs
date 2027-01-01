//! Native Linux Wayland borderless overlay (`zwlr_layer_shell_v1` + `xdg_shell` fallback).
//!
//! - Zero external binding crates: loads `libwayland-client.so.0` (and optional `libxkbcommon.so.0`)
//!   dynamically via `dlopen`.
//! - Supports `zwlr_layer_shell_v1` (KDE Plasma 6, Sway, Hyprland, River, Wayfire, LabWC, Niri, COSMIC)
//!   and `xdg_wm_base` fullscreen (`xdg_shell`, GNOME Mutter & Cinnamon Muffin).
//! - Uses `wp_viewporter` when available for crisp physical-pixel rendering under HiDPI scaling.
//! - 100% Event-Driven: sleeps in `poll()` on `wl_display_get_fd()` (`0.0%` idle CPU).
//! - Falls back cleanly to `overlay_x11.rs` (`ERR_UNSUPPORTED`) if compositor binding fails.

use alloc::vec;
use core::ffi::{c_char, c_int, c_short, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::compositor::composite_band;
use shot_core::{
    err, AppState, DirtyRegion, KeyCode, Modifiers, OverlayAction, RawImage, Rect,
    SCRATCH_BUF_PIXELS,
};

use super::dl::DynLib;
use super::freetype::rasterize_text_entry;

const POLLIN: c_short = 0x0001;
const MFD_CLOEXEC: c_uint = 0x0001;
const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const MAP_SHARED: c_int = 1;
const MAP_PRIVATE: c_int = 2;

const WL_SHM_FORMAT_ARGB8888: u32 = 0;
const WL_SEAT_CAP_POINTER: u32 = 1;
const WL_SEAT_CAP_KEYBOARD: u32 = 2;
const WL_KEYMAP_FORMAT_XKB_V1: u32 = 1;

const LAYER_OVERLAY: u32 = 3;
const ANCHOR_ALL: u32 = 1 | 2 | 4 | 8; // TOP | BOTTOM | LEFT | RIGHT
const KEYBOARD_INTERACTIVITY_EXCLUSIVE: u32 = 1;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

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

// ---------------------------------------------------------------------------
// Minimal Wayland wire protocol descriptors (`libwayland-client.so.0`)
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

// zwlr_layer_surface_v1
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

// xdg_toplevel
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

// xdg_surface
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

// xdg_wm_base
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

// wp_viewport & wp_viewporter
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

// Function pointer types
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

// Optional `libxkbcommon.so.0` for full keyboard layout + UTF-8 input
type XkbContextNewFn = unsafe extern "C" fn(u32) -> *mut c_void;
type XkbContextUnrefFn = unsafe extern "C" fn(*mut c_void);
type XkbKeymapNewFromStringFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, u32, u32) -> *mut c_void;
type XkbKeymapUnrefFn = unsafe extern "C" fn(*mut c_void);
type XkbStateNewFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type XkbStateUnrefFn = unsafe extern "C" fn(*mut c_void);
type XkbStateUpdateMaskFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32, u32) -> u32;
type XkbStateKeyGetOneSymFn = unsafe extern "C" fn(*mut c_void, u32) -> u32;
type XkbStateKeyGetUtf8Fn = unsafe extern "C" fn(*mut c_void, u32, *mut c_char, usize) -> c_int;
type XkbStateModNameIsActiveFn = unsafe extern "C" fn(*mut c_void, *const c_char, u32) -> c_int;

struct XkbHolder {
    _lib: DynLib,
    ctx: *mut c_void,
    keymap: *mut c_void,
    state: *mut c_void,
    ctx_unref: XkbContextUnrefFn,
    km_new_str: XkbKeymapNewFromStringFn,
    km_unref: XkbKeymapUnrefFn,
    st_new: XkbStateNewFn,
    st_unref: XkbStateUnrefFn,
    st_update_mask: XkbStateUpdateMaskFn,
    st_get_sym: XkbStateKeyGetOneSymFn,
    st_get_utf8: XkbStateKeyGetUtf8Fn,
    st_mod_active: XkbStateModNameIsActiveFn,
}

impl XkbHolder {
    unsafe fn try_new() -> Option<Self> {
        let lib = DynLib::open_any(&[b"libxkbcommon.so.0\0", b"libxkbcommon.so\0"]).ok()?;
        let ctx_new: XkbContextNewFn = lib.symbol(b"xkb_context_new\0").ok()?;
        let ctx_unref: XkbContextUnrefFn = lib.symbol(b"xkb_context_unref\0").ok()?;
        let km_new_str: XkbKeymapNewFromStringFn =
            lib.symbol(b"xkb_keymap_new_from_string\0").ok()?;
        let km_unref: XkbKeymapUnrefFn = lib.symbol(b"xkb_keymap_unref\0").ok()?;
        let st_new: XkbStateNewFn = lib.symbol(b"xkb_state_new\0").ok()?;
        let st_unref: XkbStateUnrefFn = lib.symbol(b"xkb_state_unref\0").ok()?;
        let st_update_mask: XkbStateUpdateMaskFn =
            lib.symbol(b"xkb_state_update_mask\0").ok()?;
        let st_get_sym: XkbStateKeyGetOneSymFn =
            lib.symbol(b"xkb_state_key_get_one_sym\0").ok()?;
        let st_get_utf8: XkbStateKeyGetUtf8Fn = lib.symbol(b"xkb_state_key_get_utf8\0").ok()?;
        let st_mod_active: XkbStateModNameIsActiveFn =
            lib.symbol(b"xkb_state_mod_name_is_active\0").ok()?;

        let ctx = ctx_new(0);
        if ctx.is_null() {
            return None;
        }
        Some(Self {
            _lib: lib,
            ctx,
            keymap: ptr::null_mut(),
            state: ptr::null_mut(),
            ctx_unref,
            km_new_str,
            km_unref,
            st_new,
            st_unref,
            st_update_mask,
            st_get_sym,
            st_get_utf8,
            st_mod_active,
        })
    }

    unsafe fn load_keymap_fd(&mut self, fd: c_int, size: u32) {
        if size == 0 {
            return;
        }
        let mapped = mmap(ptr::null_mut(), size as usize, PROT_READ, MAP_PRIVATE, fd, 0);
        if mapped as isize == -1 {
            return;
        }
        let km = (self.km_new_str)(self.ctx, mapped.cast::<c_char>(), 1, 0);
        let _ = munmap(mapped, size as usize);
        if km.is_null() {
            return;
        }
        let st = (self.st_new)(km);
        if st.is_null() {
            (self.km_unref)(km);
            return;
        }
        if !self.state.is_null() {
            (self.st_unref)(self.state);
        }
        if !self.keymap.is_null() {
            (self.km_unref)(self.keymap);
        }
        self.keymap = km;
        self.state = st;
    }

    unsafe fn update_mods(&mut self, dep: u32, lat: u32, locked: u32, group: u32) {
        if !self.state.is_null() {
            let _ = (self.st_update_mask)(self.state, dep, lat, locked, 0, 0, group);
        }
    }

    unsafe fn modifiers(&self) -> Modifiers {
        if self.state.is_null() {
            return Modifiers::default();
        }
        // XKB_STATE_MODS_EFFECTIVE = 1 << 3 = 8
        let shift =
            (self.st_mod_active)(self.state, b"Shift\0".as_ptr().cast(), 8) > 0;
        let ctrl =
            (self.st_mod_active)(self.state, b"Control\0".as_ptr().cast(), 8) > 0;
        Modifiers { shift, ctrl }
    }

    unsafe fn key_sym(&self, xkb_keycode: u32) -> u32 {
        if self.state.is_null() {
            return 0;
        }
        (self.st_get_sym)(self.state, xkb_keycode)
    }

    unsafe fn key_utf8(&self, xkb_keycode: u32, buf: &mut [u8]) -> usize {
        if self.state.is_null() {
            return 0;
        }
        let n = (self.st_get_utf8)(
            self.state,
            xkb_keycode,
            buf.as_mut_ptr().cast::<c_char>(),
            buf.len(),
        );
        if n > 0 { n as usize } else { 0 }
    }
}

impl Drop for XkbHolder {
    fn drop(&mut self) {
        // SAFETY: Frees XKB handles in reverse creation order.
        unsafe {
            if !self.state.is_null() {
                (self.st_unref)(self.state);
            }
            if !self.keymap.is_null() {
                (self.km_unref)(self.keymap);
            }
            if !self.ctx.is_null() {
                (self.ctx_unref)(self.ctx);
            }
        }
    }
}

// Listener structs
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

struct RegGlobals {
    compositor: Option<u32>,
    shm: Option<u32>,
    seat: Option<u32>,
    layer_shell: Option<u32>,
    xdg_wm_base: Option<u32>,
    viewporter: Option<u32>,
}

struct WlOverlayCtx<'a> {
    bg: &'a RawImage,
    state: &'a mut AppState,
    marshal_flags: WlProxyMarshalFlagsFn,
    configured: bool,
    surface_w: u32,
    surface_h: u32,
    seat_caps: u32,
    ptr_x: i32,
    ptr_y: i32,
    mods: Modifiers,
    xkb: Option<XkbHolder>,
    result: OverlayAction,
    running: bool,
}

impl<'a> WlOverlayCtx<'a> {
    #[inline]
    fn scale_pt(&self, fixed_x: i32, fixed_y: i32) -> (i32, i32) {
        let lx = fixed_x >> 8;
        let ly = fixed_y >> 8;
        if self.surface_w > 0 && self.surface_h > 0
            && (self.surface_w != self.bg.width || self.surface_h != self.bg.height)
        {
            let bx = ((lx as i64) * (self.bg.width as i64) / (self.surface_w as i64)) as i32;
            let by = ((ly as i64) * (self.bg.height as i64) / (self.surface_h as i64)) as i32;
            (bx, by)
        } else {
            (lx, ly)
        }
    }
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

unsafe extern "C" fn reg_global(
    data: *mut c_void,
    _reg: *mut c_void,
    name: u32,
    iface: *const c_char,
    _ver: u32,
) {
    let g = &mut *(data.cast::<RegGlobals>());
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

unsafe extern "C" fn reg_remove(_d: *mut c_void, _r: *mut c_void, _n: u32) {}

unsafe extern "C" fn seat_caps(data: *mut c_void, _seat: *mut c_void, caps: u32) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    ctx.seat_caps = caps;
}
unsafe extern "C" fn on_seat_name(_d: *mut c_void, _s: *mut c_void, _n: *const c_char) {}

unsafe extern "C" fn layer_configure(
    data: *mut c_void,
    ls: *mut c_void,
    serial: u32,
    w: u32,
    h: u32,
) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    if w > 0 && h > 0 {
        ctx.surface_w = w;
        ctx.surface_h = h;
    }
    // ack_configure (opcode 6)
    let _ = (ctx.marshal_flags)(ls, 6, ptr::null(), 1, 0, serial);
    ctx.configured = true;
}

unsafe extern "C" fn layer_closed(data: *mut c_void, _ls: *mut c_void) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    ctx.result = OverlayAction::Cancel;
    ctx.running = false;
}

unsafe extern "C" fn xdg_wm_ping(data: *mut c_void, wm: *mut c_void, serial: u32) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    // pong (opcode 3)
    let _ = (ctx.marshal_flags)(wm, 3, ptr::null(), 1, 0, serial);
}

unsafe extern "C" fn xdg_surf_configure(data: *mut c_void, xs: *mut c_void, serial: u32) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    // ack_configure (opcode 4)
    let _ = (ctx.marshal_flags)(xs, 4, ptr::null(), 1, 0, serial);
    ctx.configured = true;
}

unsafe extern "C" fn xdg_tl_configure(
    data: *mut c_void,
    _tl: *mut c_void,
    w: i32,
    h: i32,
    _states: *mut c_void,
) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    if w > 0 && h > 0 {
        ctx.surface_w = w as u32;
        ctx.surface_h = h as u32;
    }
}

unsafe extern "C" fn xdg_tl_close(data: *mut c_void, _tl: *mut c_void) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    ctx.result = OverlayAction::Cancel;
    ctx.running = false;
}

unsafe extern "C" fn ptr_enter(
    data: *mut c_void,
    _p: *mut c_void,
    _serial: u32,
    _surf: *mut c_void,
    sx: i32,
    sy: i32,
) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    let (x, y) = ctx.scale_pt(sx, sy);
    ctx.ptr_x = x;
    ctx.ptr_y = y;
    ctx.state
        .handle_mouse_move_with_mods(x, y, ctx.mods, ctx.bg.width, ctx.bg.height);
}

unsafe extern "C" fn ptr_leave(_d: *mut c_void, _p: *mut c_void, _s: u32, _sf: *mut c_void) {}

unsafe extern "C" fn ptr_motion(
    data: *mut c_void,
    _p: *mut c_void,
    _time: u32,
    sx: i32,
    sy: i32,
) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    let (x, y) = ctx.scale_pt(sx, sy);
    ctx.ptr_x = x;
    ctx.ptr_y = y;
    ctx.state
        .handle_mouse_move_with_mods(x, y, ctx.mods, ctx.bg.width, ctx.bg.height);
}

unsafe extern "C" fn ptr_button(
    data: *mut c_void,
    _p: *mut c_void,
    _serial: u32,
    _time: u32,
    button: u32,
    state: u32,
) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    let (x, y) = (ctx.ptr_x, ctx.ptr_y);
    let pressed = state == 1;
    if button == BTN_RIGHT && pressed {
        if let Some(act) = ctx.state.handle_right_click(x, y, ctx.bg.width, ctx.bg.height) {
            ctx.result = act;
            ctx.running = false;
        }
    } else if button == BTN_LEFT {
        if pressed {
            if !ctx.state.pick_color_at(ctx.bg, x, y) {
                if let Some(act) = ctx.state.handle_mouse_down_with_mods(
                    x,
                    y,
                    ctx.mods,
                    ctx.bg.width,
                    ctx.bg.height,
                ) {
                    ctx.result = act;
                    ctx.running = false;
                }
            }
        } else if let Some(act) = ctx.state.handle_mouse_up(x, y, ctx.bg.width, ctx.bg.height) {
            ctx.result = act;
            ctx.running = false;
        }
    }
}

unsafe extern "C" fn ptr_axis(
    data: *mut c_void,
    _p: *mut c_void,
    _time: u32,
    axis: u32,
    value: i32,
) {
    if axis == 0 && value != 0 {
        let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
        ctx.state.handle_mouse_wheel(if value < 0 { 120 } else { -120 });
    }
}

unsafe extern "C" fn ptr_frame(_d: *mut c_void, _p: *mut c_void) {}
unsafe extern "C" fn ptr_axis_source(_d: *mut c_void, _p: *mut c_void, _s: u32) {}
unsafe extern "C" fn ptr_axis_stop(_d: *mut c_void, _p: *mut c_void, _t: u32, _a: u32) {}
unsafe extern "C" fn ptr_axis_discrete(_d: *mut c_void, _p: *mut c_void, _a: u32, _d2: i32) {}

fn map_xkb_sym(sym: u32) -> Option<KeyCode> {
    match sym {
        0xff1b => Some(KeyCode::Escape),
        0xff0d | 0xff8d => Some(KeyCode::Enter),
        0xff08 => Some(KeyCode::Backspace),
        0xffff => Some(KeyCode::Delete),
        0xff09 => Some(KeyCode::Tab),
        0xff51 => Some(KeyCode::Left),
        0xff52 => Some(KeyCode::Up),
        0xff53 => Some(KeyCode::Right),
        0xff54 => Some(KeyCode::Down),
        0x30..=0x39 | 0x41..=0x5A | 0x61..=0x7A => KeyCode::from_ascii(sym as u8),
        _ => None,
    }
}

fn map_evdev_key(key: u32) -> Option<KeyCode> {
    match key {
        1 => Some(KeyCode::Escape),
        28 | 96 => Some(KeyCode::Enter),
        14 => Some(KeyCode::Backspace),
        111 => Some(KeyCode::Delete),
        15 => Some(KeyCode::Tab),
        105 => Some(KeyCode::Left),
        103 => Some(KeyCode::Up),
        106 => Some(KeyCode::Right),
        108 => Some(KeyCode::Down),
        2 => Some(KeyCode::Digit1),
        3 => Some(KeyCode::Digit2),
        4 => Some(KeyCode::Digit3),
        5 => Some(KeyCode::Digit4),
        6 => Some(KeyCode::Digit5),
        7 => Some(KeyCode::Digit6),
        8 => Some(KeyCode::Digit7),
        9 => Some(KeyCode::Digit8),
        10 => Some(KeyCode::Digit9),
        11 => Some(KeyCode::Digit0),
        16 => Some(KeyCode::KeyQ),
        17 => Some(KeyCode::KeyW),
        18 => Some(KeyCode::KeyE),
        19 => Some(KeyCode::KeyR),
        20 => Some(KeyCode::KeyT),
        21 => Some(KeyCode::KeyY),
        22 => Some(KeyCode::KeyU),
        23 => Some(KeyCode::KeyI),
        24 => Some(KeyCode::KeyO),
        25 => Some(KeyCode::KeyP),
        30 => Some(KeyCode::KeyA),
        31 => Some(KeyCode::KeyS),
        32 => Some(KeyCode::KeyD),
        33 => Some(KeyCode::KeyF),
        34 => Some(KeyCode::KeyG),
        35 => Some(KeyCode::KeyH),
        36 => Some(KeyCode::KeyJ),
        37 => Some(KeyCode::KeyK),
        38 => Some(KeyCode::KeyL),
        44 => Some(KeyCode::KeyZ),
        45 => Some(KeyCode::KeyX),
        46 => Some(KeyCode::KeyC),
        47 => Some(KeyCode::KeyV),
        48 => Some(KeyCode::KeyB),
        49 => Some(KeyCode::KeyN),
        50 => Some(KeyCode::KeyM),
        _ => None,
    }
}

unsafe extern "C" fn kb_keymap(
    data: *mut c_void,
    _kb: *mut c_void,
    format: u32,
    fd: c_int,
    size: u32,
) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    if format == WL_KEYMAP_FORMAT_XKB_V1 {
        if let Some(ref mut xkb) = ctx.xkb {
            xkb.load_keymap_fd(fd, size);
        }
    }
    let _ = close(fd);
}

unsafe extern "C" fn kb_enter(
    _d: *mut c_void,
    _kb: *mut c_void,
    _s: u32,
    _sf: *mut c_void,
    _k: *mut c_void,
) {
}
unsafe extern "C" fn kb_leave(_d: *mut c_void, _kb: *mut c_void, _s: u32, _sf: *mut c_void) {}

unsafe extern "C" fn kb_modifiers(
    data: *mut c_void,
    _kb: *mut c_void,
    _serial: u32,
    dep: u32,
    lat: u32,
    locked: u32,
    group: u32,
) {
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    if let Some(ref mut xkb) = ctx.xkb {
        xkb.update_mods(dep, lat, locked, group);
        ctx.mods = xkb.modifiers();
    } else {
        ctx.mods = Modifiers {
            shift: (dep & 1) != 0,
            ctrl: (dep & 4) != 0,
        };
    }
}

unsafe extern "C" fn kb_repeat(_d: *mut c_void, _kb: *mut c_void, _r: i32, _del: i32) {}

unsafe extern "C" fn kb_key(
    data: *mut c_void,
    _kb: *mut c_void,
    _serial: u32,
    _time: u32,
    key: u32,
    state: u32,
) {
    if state != 1 {
        return;
    }
    let ctx = &mut *(data.cast::<WlOverlayCtx<'_>>());
    let xkb_code = key + 8;
    let sym = ctx.xkb.as_ref().map_or(0, |x| x.key_sym(xkb_code));
    let kc = if sym != 0 {
        map_xkb_sym(sym)
    } else {
        map_evdev_key(key)
    };

    if ctx.state.can_accept_text_input()
        && !ctx.mods.ctrl
        && !matches!(
            kc,
            Some(
                KeyCode::Escape
                    | KeyCode::Enter
                    | KeyCode::Backspace
                    | KeyCode::Tab
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Up
                    | KeyCode::Down
            )
        )
    {
        if let Some(ref xkb) = ctx.xkb {
            let mut buf = [0u8; 64];
            let n = xkb.key_utf8(xkb_code, &mut buf);
            if n > 0 {
                if let Ok(s) = core::str::from_utf8(&buf[..n]) {
                    ctx.state.handle_text_input(s);
                }
            }
        }
        return;
    }

    if let Some(code) = kc {
        if let Some(act) = ctx
            .state
            .handle_key_down(code, ctx.mods, ctx.bg.width, ctx.bg.height)
        {
            ctx.result = act;
            ctx.running = false;
        }
    }
}

/// Computes the 4 surrounding dimmed curtain rects (top, bottom, left, right) around `sel`
/// for `wp_viewporter` 1×1 GPU-scaled surfaces.
#[must_use]
pub fn compute_dim_curtains(screen_w: u32, screen_h: u32, sel: Option<Rect>) -> [Rect; 4] {
    let Some(s) = sel.filter(|r| !r.is_empty()) else {
        return [
            Rect::new(0, 0, screen_w, screen_h),
            Rect::default(),
            Rect::default(),
            Rect::default(),
        ];
    };
    let sw = screen_w as i32;
    let sh = screen_h as i32;
    let x1 = s.x.clamp(0, sw);
    let y1 = s.y.clamp(0, sh);
    let x2 = (s.x + s.w as i32).clamp(0, sw);
    let y2 = (s.y + s.h as i32).clamp(0, sh);

    let top = Rect::new(0, 0, screen_w, y1.max(0) as u32);
    let bottom = Rect::new(0, y2, screen_w, (sh - y2).max(0) as u32);
    let mid_h = (y2 - y1).max(0) as u32;
    let left = Rect::new(0, y1, x1.max(0) as u32, mid_h);
    let right = Rect::new(x2, y1, (sw - x2).max(0) as u32, mid_h);
    [top, bottom, left, right]
}

/// Runs the Native Wayland fullscreen overlay (`zwlr_layer_shell_v1` preferred, `xdg_shell`
/// fallback for GNOME/Cinnamon). Returns `ERR_UNSUPPORTED` on protocol unavailability so
/// `LinuxBackend::run_overlay` falls back cleanly to X11/XWayland.
pub fn run_overlay(bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32> {
    if bg.width == 0 || bg.height == 0 {
        return Err(err::ERR_INVALID_ARG);
    }

    let wl = DynLib::open_any(&[b"libwayland-client.so.0\0", b"libwayland-client.so\0"])?;

    // SAFETY: Standard `libwayland-client.so.0` C ABI; every proxy, fd, and mmap is released.
    unsafe {
        let connect: WlDisplayConnectFn = wl.symbol(b"wl_display_connect\0")?;
        let disconnect: WlDisplayDisconnectFn = wl.symbol(b"wl_display_disconnect\0")?;
        let get_fd: WlDisplayGetFdFn = wl.symbol(b"wl_display_get_fd\0")?;
        let roundtrip: WlDisplayRoundtripFn = wl.symbol(b"wl_display_roundtrip\0")?;
        let flush: WlDisplayFlushFn = wl.symbol(b"wl_display_flush\0")?;
        let dispatch: WlDisplayDispatchFn = wl.symbol(b"wl_display_dispatch\0")?;
        let dispatch_pending: WlDisplayDispatchPendingFn =
            wl.symbol(b"wl_display_dispatch_pending\0")?;
        let marshal_flags: WlProxyMarshalFlagsFn = wl.symbol(b"wl_proxy_marshal_flags\0")?;
        let add_listener: WlProxyAddListenerFn = wl.symbol(b"wl_proxy_add_listener\0")?;
        let proxy_destroy: WlProxyDestroyFn = wl.symbol(b"wl_proxy_destroy\0")?;

        let wl_registry_iface: *const WlInterface = wl.symbol(b"wl_registry_interface\0")?;
        let wl_compositor_iface: *const WlInterface = wl.symbol(b"wl_compositor_interface\0")?;
        let wl_surface_iface: *const WlInterface = wl.symbol(b"wl_surface_interface\0")?;
        let wl_shm_iface: *const WlInterface = wl.symbol(b"wl_shm_interface\0")?;
        let wl_shm_pool_iface: *const WlInterface = wl.symbol(b"wl_shm_pool_interface\0")?;
        let wl_buffer_iface: *const WlInterface = wl.symbol(b"wl_buffer_interface\0")?;
        let wl_seat_iface: *const WlInterface = wl.symbol(b"wl_seat_interface\0")?;
        let wl_pointer_iface: *const WlInterface = wl.symbol(b"wl_pointer_interface\0")?;
        let wl_keyboard_iface: *const WlInterface = wl.symbol(b"wl_keyboard_interface\0")?;

        let display = connect(ptr::null());
        if display.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }

        let registry = marshal_flags(display, 1, wl_registry_iface, 1, 0, ptr::null_mut::<c_void>());
        if registry.is_null() {
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        let mut globals = RegGlobals {
            compositor: None,
            shm: None,
            seat: None,
            layer_shell: None,
            xdg_wm_base: None,
            viewporter: None,
        };
        let reg_lis = WlRegistryListener {
            global: reg_global,
            global_remove: reg_remove,
        };
        let _ = add_listener(
            registry,
            (&reg_lis as *const WlRegistryListener).cast::<*const c_void>(),
            (&mut globals as *mut RegGlobals).cast::<c_void>(),
        );
        let _ = roundtrip(display);

        let (Some(comp_name), Some(shm_name), Some(seat_name)) =
            (globals.compositor, globals.shm, globals.seat)
        else {
            proxy_destroy(registry);
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        };
        if globals.layer_shell.is_none() && globals.xdg_wm_base.is_none() {
            proxy_destroy(registry);
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        let compositor = marshal_flags(
            registry, 0, wl_compositor_iface, 1, 0, comp_name,
            b"wl_compositor\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>(),
        );
        let shm = marshal_flags(
            registry, 0, wl_shm_iface, 1, 0, shm_name,
            b"wl_shm\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>(),
        );
        let seat = marshal_flags(
            registry, 0, wl_seat_iface, 1, 0, seat_name,
            b"wl_seat\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>(),
        );
        if compositor.is_null() || shm.is_null() || seat.is_null() {
            if !seat.is_null() { proxy_destroy(seat); }
            if !shm.is_null() { proxy_destroy(shm); }
            if !compositor.is_null() { proxy_destroy(compositor); }
            proxy_destroy(registry);
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        let surface = marshal_flags(compositor, 0, wl_surface_iface, 1, 0, ptr::null_mut::<c_void>());
        if surface.is_null() {
            proxy_destroy(seat);
            proxy_destroy(shm);
            proxy_destroy(compositor);
            proxy_destroy(registry);
            disconnect(display);
            return Err(err::ERR_UNSUPPORTED);
        }

        // Optional `wp_viewporter` for crisp HiDPI physical-pixel scaling.
        let viewporter = globals.viewporter.map_or(ptr::null_mut(), |vn| {
            marshal_flags(
                registry, 0, &WP_VIEWPORTER_IFACE as *const WlInterface, 1, 0, vn,
                b"wp_viewporter\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>(),
            )
        });
        let viewport = if !viewporter.is_null() {
            marshal_flags(
                viewporter, 1, &WP_VIEWPORT_IFACE as *const WlInterface, 1, 0,
                ptr::null_mut::<c_void>(), surface,
            )
        } else {
            ptr::null_mut()
        };

        let mut ctx = WlOverlayCtx {
            bg,
            state,
            marshal_flags,
            configured: false,
            surface_w: bg.width,
            surface_h: bg.height,
            seat_caps: 0,
            ptr_x: 0,
            ptr_y: 0,
            mods: Modifiers::default(),
            xkb: XkbHolder::try_new(),
            result: OverlayAction::Cancel,
            running: true,
        };
        let ctx_ptr = (&mut ctx as *mut WlOverlayCtx<'_>).cast::<c_void>();

        let seat_lis = WlSeatListener {
            capabilities: seat_caps,
            name: on_seat_name,
        };
        let _ = add_listener(
            seat,
            (&seat_lis as *const WlSeatListener).cast::<*const c_void>(),
            ctx_ptr,
        );

        // Bind either `zwlr_layer_shell_v1` (KDE/Sway/Hyprland/wlroots) or `xdg_wm_base` (GNOME/Cinnamon).
        let mut layer_shell: *mut c_void = ptr::null_mut();
        let mut layer_surf: *mut c_void = ptr::null_mut();
        let mut xdg_wm: *mut c_void = ptr::null_mut();
        let mut xdg_surf: *mut c_void = ptr::null_mut();
        let mut xdg_tl: *mut c_void = ptr::null_mut();

        let ls_lis = LayerSurfaceListener {
            configure: layer_configure,
            closed: layer_closed,
        };
        let wm_lis = XdgWmBaseListener { ping: xdg_wm_ping };
        let xs_lis = XdgSurfaceListener { configure: xdg_surf_configure };
        let tl_lis = XdgToplevelListener {
            configure: xdg_tl_configure,
            close: xdg_tl_close,
        };

        if let Some(ls_name) = globals.layer_shell {
            layer_shell = marshal_flags(
                registry, 0, &LAYER_SHELL_IFACE as *const WlInterface, 1, 0, ls_name,
                b"zwlr_layer_shell_v1\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>(),
            );
            if !layer_shell.is_null() {
                layer_surf = marshal_flags(
                    layer_shell, 0, &LAYER_SURF_IFACE as *const WlInterface, 1, 0,
                    ptr::null_mut::<c_void>(), surface, ptr::null_mut::<c_void>(),
                    LAYER_OVERLAY, b"rustshot\0".as_ptr().cast::<c_char>(),
                );
                if !layer_surf.is_null() {
                    let _ = add_listener(
                        layer_surf,
                        (&ls_lis as *const LayerSurfaceListener).cast::<*const c_void>(),
                        ctx_ptr,
                    );
                    let _ = marshal_flags(layer_surf, 1, ptr::null(), 1, 0, ANCHOR_ALL);
                    let _ = marshal_flags(layer_surf, 2, ptr::null(), 1, 0, -1i32);
                    let _ = marshal_flags(layer_surf, 4, ptr::null(), 1, 0, KEYBOARD_INTERACTIVITY_EXCLUSIVE);
                    let _ = marshal_flags(layer_surf, 0, ptr::null(), 1, 0, 0u32, 0u32);
                }
            }
        } else if let Some(wm_name) = globals.xdg_wm_base {
            xdg_wm = marshal_flags(
                registry, 0, &XDG_WM_BASE_IFACE as *const WlInterface, 1, 0, wm_name,
                b"xdg_wm_base\0".as_ptr().cast::<c_char>(), 1u32, ptr::null_mut::<c_void>(),
            );
            if !xdg_wm.is_null() {
                let _ = add_listener(
                    xdg_wm,
                    (&wm_lis as *const XdgWmBaseListener).cast::<*const c_void>(),
                    ctx_ptr,
                );
                xdg_surf = marshal_flags(
                    xdg_wm, 2, &XDG_SURF_IFACE as *const WlInterface, 1, 0,
                    ptr::null_mut::<c_void>(), surface,
                );
                if !xdg_surf.is_null() {
                    let _ = add_listener(
                        xdg_surf,
                        (&xs_lis as *const XdgSurfaceListener).cast::<*const c_void>(),
                        ctx_ptr,
                    );
                    xdg_tl = marshal_flags(
                        xdg_surf, 1, &XDG_TOPLEVEL_IFACE as *const WlInterface, 1, 0,
                        ptr::null_mut::<c_void>(),
                    );
                    if !xdg_tl.is_null() {
                        let _ = add_listener(
                            xdg_tl,
                            (&tl_lis as *const XdgToplevelListener).cast::<*const c_void>(),
                            ctx_ptr,
                        );
                        let _ = marshal_flags(
                            xdg_tl, 2, ptr::null(), 1, 0, b"RustShot\0".as_ptr().cast::<c_char>(),
                        );
                        let _ = marshal_flags(xdg_tl, 11, ptr::null(), 1, 0, ptr::null_mut::<c_void>());
                    }
                }
            }
        }

        // Initial empty commit to trigger compositor configure.
        let _ = marshal_flags(surface, 6, ptr::null(), 1, 0);
        let _ = roundtrip(display);

        // Attach pointer & keyboard from `wl_seat`.
        let mut pointer: *mut c_void = ptr::null_mut();
        let mut keyboard: *mut c_void = ptr::null_mut();
        let ptr_lis = WlPointerListener {
            enter: ptr_enter,
            leave: ptr_leave,
            motion: ptr_motion,
            button: ptr_button,
            axis: ptr_axis,
            frame: ptr_frame,
            axis_source: ptr_axis_source,
            axis_stop: ptr_axis_stop,
            axis_discrete: ptr_axis_discrete,
        };
        let kb_lis = WlKeyboardListener {
            keymap: kb_keymap,
            enter: kb_enter,
            leave: kb_leave,
            key: kb_key,
            modifiers: kb_modifiers,
            repeat_info: kb_repeat,
        };
        if (ctx.seat_caps & WL_SEAT_CAP_POINTER) != 0 {
            pointer = marshal_flags(seat, 0, wl_pointer_iface, 1, 0, ptr::null_mut::<c_void>());
            if !pointer.is_null() {
                let _ = add_listener(
                    pointer,
                    (&ptr_lis as *const WlPointerListener).cast::<*const c_void>(),
                    ctx_ptr,
                );
            }
        }
        if (ctx.seat_caps & WL_SEAT_CAP_KEYBOARD) != 0 {
            keyboard = marshal_flags(seat, 1, wl_keyboard_iface, 1, 0, ptr::null_mut::<c_void>());
            if !keyboard.is_null() {
                let _ = add_listener(
                    keyboard,
                    (&kb_lis as *const WlKeyboardListener).cast::<*const c_void>(),
                    ctx_ptr,
                );
            }
        }
        let _ = roundtrip(display);

        // Wait briefly for initial configure if not yet received.
        for _ in 0..8 {
            if ctx.configured || !ctx.running {
                break;
            }
            if dispatch(display) < 0 {
                break;
            }
        }

        let buf_bytes = (bg.width as usize)
            .checked_mul(bg.height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or(err::ERR_ALLOC_FAILED)?;
        let shm_fd = memfd_create(b"rustshot-ovl\0".as_ptr().cast::<c_char>(), MFD_CLOEXEC);
        let mapped = if shm_fd >= 0 && ftruncate(shm_fd, buf_bytes as i64) == 0 {
            mmap(ptr::null_mut(), buf_bytes, PROT_READ | PROT_WRITE, MAP_SHARED, shm_fd, 0)
        } else {
            (-1isize) as *mut c_void
        };

        let mut pool: *mut c_void = ptr::null_mut();
        let mut buffer: *mut c_void = ptr::null_mut();
        let mut out_res = Err(err::ERR_UNSUPPORTED);

        if ctx.configured && mapped as isize != -1 {
            pool = marshal_flags(
                shm, 0, wl_shm_pool_iface, 1, 0, ptr::null_mut::<c_void>(), shm_fd, buf_bytes as i32,
            );
            if !pool.is_null() {
                buffer = marshal_flags(
                    pool, 0, wl_buffer_iface, 1, 0, ptr::null_mut::<c_void>(),
                    0i32, bg.width as i32, bg.height as i32, (bg.width * 4) as i32,
                    WL_SHM_FORMAT_ARGB8888,
                );
            }
            if !buffer.is_null() {
                if !viewport.is_null() && ctx.surface_w > 0 && ctx.surface_h > 0 {
                    let _ = marshal_flags(
                        viewport, 2, ptr::null(), 1, 0, ctx.surface_w as i32, ctx.surface_h as i32,
                    );
                }

                let shm_pixels = core::slice::from_raw_parts_mut(
                    mapped.cast::<u32>(),
                    (bg.width as usize) * (bg.height as usize),
                );
                let mut scratch = vec![0u32; SCRATCH_BUF_PIXELS].into_boxed_slice();
                ctx.state.dirty.mark_full(bg.width, bg.height);

                let flush_dirty = |ctx: &mut WlOverlayCtx<'_>,
                                   shm_pixels: &mut [u32],
                                   scratch: &mut [u32]| {
                    if ctx.state.bg_remove_needs_ai {
                        if let Some(sel) = ctx.state.selection {
                            let mask =
                                crate::ai_exec::run_ai_remove_bg(bg, sel, &ctx.state.ai_config)
                                    .ok()
                                    .flatten();
                            ctx.state.apply_ai_bg_remove_mask(sel, mask, bg);
                        } else {
                            ctx.state.bg_remove_needs_ai = false;
                        }
                    }
                    if let Some(tid) = ctx.state.text_needs_raster.take() {
                        ctx.state.mark_text_dirty(tid);
                        if let Some(entry) = ctx.state.store.text_entry_mut(tid) {
                            rasterize_text_entry(entry);
                        }
                        ctx.state.mark_text_dirty(tid);
                    }
                    if let Some(dirty) = ctx.state.dirty.take_clamped(bg.width, bg.height) {
                        ctx.state.sync_bg_remove_cache(bg);
                        DirtyRegion::for_each_band(dirty, SCRATCH_BUF_PIXELS, |band| {
                            composite_band(bg, ctx.state, band, scratch);
                            let bw = band.w as usize;
                            let bh = band.h as usize;
                            let stride = bg.width as usize;
                            for row in 0..bh {
                                let dst_off =
                                    ((band.y as usize) + row) * stride + (band.x as usize);
                                let src_off = row * bw;
                                shm_pixels[dst_off..dst_off + bw]
                                    .copy_from_slice(&scratch[src_off..src_off + bw]);
                            }
                        });
                        // attach (1), damage (2), commit (6)
                        let _ = marshal_flags(surface, 1, ptr::null(), 1, 0, buffer, 0i32, 0i32);
                        let _ = marshal_flags(
                            surface, 2, ptr::null(), 1, 0, dirty.x, dirty.y, dirty.w as i32,
                            dirty.h as i32,
                        );
                        let _ = marshal_flags(surface, 6, ptr::null(), 1, 0);
                        let _ = flush(display);
                    }
                };

                flush_dirty(&mut ctx, shm_pixels, &mut scratch);

                let fd = get_fd(display);
                while ctx.running {
                    let _ = dispatch_pending(display);
                    if !ctx.running {
                        break;
                    }
                    flush_dirty(&mut ctx, shm_pixels, &mut scratch);
                    let _ = flush(display);

                    // 100% Event-Driven: sleep indefinitely in `poll()` until Wayland input arrives.
                    let mut pfd = PollFd {
                        fd,
                        events: POLLIN,
                        revents: 0,
                    };
                    if poll(&mut pfd, 1, -1) < 0 {
                        break;
                    }
                    if dispatch(display) < 0 {
                        break;
                    }
                }
                out_res = Ok(ctx.result);
            }
        }

        // Strict deterministic cleanup of all Wayland proxies, mmap, and memfd.
        if !buffer.is_null() {
            let _ = marshal_flags(buffer, 0, ptr::null(), 1, 0);
            proxy_destroy(buffer);
        }
        if !pool.is_null() {
            let _ = marshal_flags(pool, 1, ptr::null(), 1, 0);
            proxy_destroy(pool);
        }
        if mapped as isize != -1 {
            let _ = munmap(mapped, buf_bytes);
        }
        if shm_fd >= 0 {
            let _ = close(shm_fd);
        }
        if !keyboard.is_null() { proxy_destroy(keyboard); }
        if !pointer.is_null() { proxy_destroy(pointer); }
        if !viewport.is_null() {
            let _ = marshal_flags(viewport, 0, ptr::null(), 1, 0);
            proxy_destroy(viewport);
        }
        if !viewporter.is_null() {
            let _ = marshal_flags(viewporter, 0, ptr::null(), 1, 0);
            proxy_destroy(viewporter);
        }
        if !layer_surf.is_null() {
            let _ = marshal_flags(layer_surf, 7, ptr::null(), 1, 0);
            proxy_destroy(layer_surf);
        }
        if !layer_shell.is_null() { proxy_destroy(layer_shell); }
        if !xdg_tl.is_null() {
            let _ = marshal_flags(xdg_tl, 0, ptr::null(), 1, 0);
            proxy_destroy(xdg_tl);
        }
        if !xdg_surf.is_null() {
            let _ = marshal_flags(xdg_surf, 0, ptr::null(), 1, 0);
            proxy_destroy(xdg_surf);
        }
        if !xdg_wm.is_null() {
            let _ = marshal_flags(xdg_wm, 0, ptr::null(), 1, 0);
            proxy_destroy(xdg_wm);
        }
        let _ = marshal_flags(surface, 0, ptr::null(), 1, 0);
        proxy_destroy(surface);
        proxy_destroy(seat);
        proxy_destroy(shm);
        proxy_destroy(compositor);
        proxy_destroy(registry);
        disconnect(display);

        out_res
    }
}
