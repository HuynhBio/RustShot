//! Shared Wayland C ABI protocol interface descriptors (`wl_message`, `wl_interface`)
//! for `zwlr_layer_shell_v1`, `xdg_shell`, and `wp_viewporter`.
//!
//! Centralizing these tables avoids duplicating static `.rodata` descriptors across
//! `overlay_wayland`, `ui_wayland`, `wayland`, and `clipboard`.

use core::ffi::{c_char, c_int};
use core::ptr;

#[repr(C)]
pub(crate) struct WlMessage {
    pub(crate) name: *const c_char,
    pub(crate) signature: *const c_char,
    pub(crate) types: *const *const WlInterface,
}

#[repr(C)]
pub(crate) struct WlInterface {
    pub(crate) name: *const c_char,
    pub(crate) version: c_int,
    pub(crate) method_count: c_int,
    pub(crate) methods: *const WlMessage,
    pub(crate) event_count: c_int,
    pub(crate) events: *const WlMessage,
}

// SAFETY: `WlMessage` and `WlInterface` hold only static immutable protocol descriptors.
unsafe impl Sync for WlMessage {}
unsafe impl Sync for WlInterface {}

#[repr(transparent)]
pub(crate) struct SyncIfacePtr(pub(crate) *const WlInterface);
// SAFETY: Points only to static immutable `WlInterface` protocol descriptors.
unsafe impl Sync for SyncIfacePtr {}

pub(crate) static NULL_TYPES: [SyncIfacePtr; 8] = [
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
pub(crate) static LAYER_SURF_IFACE: WlInterface = WlInterface {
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
pub(crate) static LAYER_SHELL_IFACE: WlInterface = WlInterface {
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
pub(crate) static XDG_TOPLEVEL_IFACE: WlInterface = WlInterface {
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
pub(crate) static XDG_SURF_IFACE: WlInterface = WlInterface {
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
pub(crate) static XDG_WM_BASE_IFACE: WlInterface = WlInterface {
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
pub(crate) static WP_VIEWPORT_IFACE: WlInterface = WlInterface {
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
pub(crate) static WP_VIEWPORTER_IFACE: WlInterface = WlInterface {
    name: b"wp_viewporter\0".as_ptr().cast(),
    version: 1,
    method_count: 2,
    methods: WP_VIEWPORTER_METHODS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

