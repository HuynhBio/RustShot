//! Linux `xdg-desktop-portal` Screenshot fallback (for GNOME / KDE Wayland compositors
//! that do not expose `zwlr_screencopy_manager_v1` or `ext_image_copy_capture_manager_v1`).

use shot_core::{err, RawImage};

/// Attempts to capture a screenshot via `xdg-desktop-portal`.
///
/// Full interactive D-Bus portal signal handling is deferred until portal sessions are
/// exercised on GNOME/KDE; Phase 1 detects availability and returns `ERR_UNSUPPORTED`
/// cleanly if no portal service is reachable.
pub fn capture_portal(_screen_index: Option<usize>) -> Result<RawImage, i32> {
    // Verify `libdbus-1.so.3` presence dynamically without linking it at compile time.
    let _dbus = super::dl::DynLib::open_any(&[b"libdbus-1.so.3\0", b"libdbus-1.so\0"])?;
    Err(err::ERR_UNSUPPORTED)
}

