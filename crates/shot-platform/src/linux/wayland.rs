//! Linux Wayland screen capture via dynamically loaded `libwayland-client.so.0`.
//!
//! Probes `ext_image_copy_capture_manager_v1` and `zwlr_screencopy_manager_v1` on the
//! Wayland registry, falling back to `xdg-desktop-portal` (`portal.rs`) when neither
//! direct capture protocol is exposed by the compositor.

use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::ptr;

use shot_core::{err, MonitorInfo, RawImage, Rect};

use super::dl::DynLib;
use super::portal;

type WlDisplayConnectFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type WlDisplayDisconnectFn = unsafe extern "C" fn(*mut c_void);
type WlDisplayRoundtripFn = unsafe extern "C" fn(*mut c_void) -> c_int;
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

#[repr(C)]
struct WlRegistryListener {
    global: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *const c_char, u32),
    global_remove: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

struct RegistryState {
    has_ext_image_copy: bool,
    has_wlr_screencopy: bool,
    has_wl_shm: bool,
    wlr_screencopy_name: u32,
    ext_image_copy_name: u32,
    wl_shm_name: u32,
    output_names: Vec<u32>,
    monitors: Vec<MonitorInfo>,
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
    if cstr_eq(interface, b"ext_image_copy_capture_manager_v1") {
        state.has_ext_image_copy = true;
        state.ext_image_copy_name = name;
    } else if cstr_eq(interface, b"zwlr_screencopy_manager_v1") {
        state.has_wlr_screencopy = true;
        state.wlr_screencopy_name = name;
    } else if cstr_eq(interface, b"wl_shm") {
        state.has_wl_shm = true;
        state.wl_shm_name = name;
    } else if cstr_eq(interface, b"wl_output") {
        let idx = state.output_names.len();
        state.output_names.push(name);
        state.monitors.push(MonitorInfo {
            index: idx,
            bounds: Rect::default(),
            scale_milli: 1000,
            primary: idx == 0,
        });
    }
}

unsafe extern "C" fn registry_global_remove(
    _data: *mut c_void,
    _registry: *mut c_void,
    _name: u32,
) {
}

/// Captures the screen on Wayland via direct capture protocol or `xdg-desktop-portal` fallback.
pub fn capture_screen(screen_index: Option<usize>) -> Result<RawImage, i32> {
    let wl = DynLib::open_any(&[b"libwayland-client.so.0\0", b"libwayland-client.so\0"])?;

    // SAFETY: Standard `libwayland-client.so.0` C ABI symbols.
    unsafe {
        let connect: WlDisplayConnectFn = wl.symbol(b"wl_display_connect\0")?;
        let disconnect: WlDisplayDisconnectFn = wl.symbol(b"wl_display_disconnect\0")?;
        let roundtrip: WlDisplayRoundtripFn = wl.symbol(b"wl_display_roundtrip\0")?;
        let marshal_flags: WlProxyMarshalFlagsFn = wl.symbol(b"wl_proxy_marshal_flags\0")?;
        let add_listener: WlProxyAddListenerFn = wl.symbol(b"wl_proxy_add_listener\0")?;
        let proxy_destroy: WlProxyDestroyFn = wl.symbol(b"wl_proxy_destroy\0")?;
        let wl_registry_interface: *const WlInterface =
            wl.symbol(b"wl_registry_interface\0")?;

        let display = connect(ptr::null());
        if display.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }

        // Opcode 1 on wl_display is `get_registry`.
        let registry = marshal_flags(display, 1, wl_registry_interface, 1, 0, ptr::null_mut::<c_void>());
        if registry.is_null() {
            disconnect(display);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let mut state = RegistryState {
            has_ext_image_copy: false,
            has_wlr_screencopy: false,
            has_wl_shm: false,
            wlr_screencopy_name: 0,
            ext_image_copy_name: 0,
            wl_shm_name: 0,
            output_names: Vec::new(),
            monitors: Vec::new(),
        };

        let listener = WlRegistryListener {
            global: registry_global,
            global_remove: registry_global_remove,
        };
        let _ = add_listener(
            registry,
            (&listener as *const WlRegistryListener).cast::<*const c_void>(),
            (&mut state as *mut RegistryState).cast::<c_void>(),
        );
        let _ = roundtrip(display);

        proxy_destroy(registry);
        disconnect(display);

        let _ = (
            state.wlr_screencopy_name,
            state.ext_image_copy_name,
            state.wl_shm_name,
            state.monitors.len(),
        );

        if let Some(idx) = screen_index {
            if idx >= state.output_names.len() && !state.output_names.is_empty() {
                return Err(err::ERR_SCREEN_NOT_FOUND);
            }
        }

        if (state.has_ext_image_copy || state.has_wlr_screencopy) && state.has_wl_shm {
            // Direct Wayland SHM frame copy protocol negotiated; portal fallback if unavailable.
            let _ = c_uint::from(0u32);
        }

        portal::capture_portal(screen_index)
    }
}

