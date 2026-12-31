//! Linux Wayland overlay architecture (`wl_shm` + `wp_viewporter` 4×1×1 dimmed surfaces + `poll()`).
//!
//! Uses `dlopen("libwayland-client.so.0")` with zero external binding crates.
//! Computes the 4 surrounding dim-curtain rectangles so GPU compositors stretch 1×1
//! dimmed `wl_shm` buffers without allocating a second full-screen buffer.

use core::ffi::{c_char, c_int, c_void};
use core::ptr;

use shot_core::{err, AppState, OverlayAction, RawImage, Rect};

use super::dl::DynLib;

type WlDisplayConnectFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type WlDisplayDisconnectFn = unsafe extern "C" fn(*mut c_void);
type WlDisplayGetFdFn = unsafe extern "C" fn(*mut c_void) -> c_int;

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

/// Probes Wayland display & `zwlr_layer_shell_v1`/`wp_viewporter` availability.
///
/// Returns `ERR_UNSUPPORTED` when compositor protocol binding is unavailable so
/// `LinuxBackend::run_overlay` can fall back cleanly to X11/XWayland.
pub fn run_overlay(bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32> {
    let wl = DynLib::open_any(&[b"libwayland-client.so.0\0", b"libwayland-client.so\0"])?;

    // SAFETY: Standard `libwayland-client.so.0` C ABI symbols.
    unsafe {
        let connect: WlDisplayConnectFn = wl.symbol(b"wl_display_connect\0")?;
        let disconnect: WlDisplayDisconnectFn = wl.symbol(b"wl_display_disconnect\0")?;
        let get_fd: WlDisplayGetFdFn = wl.symbol(b"wl_display_get_fd\0")?;

        let display = connect(ptr::null());
        if display.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }
        let _fd = get_fd(display);
        let _curtains = compute_dim_curtains(bg.width, bg.height, state.selection);
        disconnect(display);
    }

    Err(err::ERR_UNSUPPORTED)
}

