//! OS abstraction layer for RustShot.
//!
//! All platform-specific and `unsafe` code is isolated behind `#[cfg(windows)]`
//! (`win32`) and `#[cfg(target_os = "linux")]` (`linux`).

extern crate alloc;

use alloc::vec::Vec;
use shot_core::{AppState, OverlayAction, RawImage, Rect};

#[cfg(windows)]
pub mod win32;

#[cfg(target_os = "linux")]
pub mod linux;

/// Core OS backend contract (see `rustshot.md` Section 5.3).
pub trait PlatformBackend {
    /// Captures the entire virtual desktop (`None`) or a specific monitor (`Some(index)`).
    fn capture_screen(&mut self, screen_index: Option<usize>) -> Result<RawImage, i32>;

    /// Encodes the cropped region of `img` to PNG bytes using the OS-native codec.
    fn encode_png(&self, img: &RawImage, crop: Rect) -> Result<Vec<u8>, i32>;

    /// Copies the image to the system clipboard (Phase 4).
    fn copy_to_clipboard(&self, img: &RawImage, crop: Rect, png_bytes: &[u8]) -> Result<(), i32>;

    /// Runs the borderless interactive overlay window (Phase 2).
    fn run_overlay(&mut self, bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32>;

    /// Opens an always-on-top pinned image window (Phase 4).
    fn open_pin_window(&self, img: RawImage, pos: (i32, i32)) -> Result<(), i32>;
}

#[cfg(windows)]
pub type NativeBackend = win32::Win32Backend;

#[cfg(target_os = "linux")]
pub type NativeBackend = linux::LinuxBackend;

/// Initializes HiDPI awareness before any screen queries or window creation.
pub fn init_dpi_awareness() {
    #[cfg(windows)]
    win32::init_dpi_awareness();
}

/// Constructs the native OS backend.
pub fn create_backend() -> Result<NativeBackend, i32> {
    #[cfg(windows)]
    {
        win32::Win32Backend::new()
    }
    #[cfg(target_os = "linux")]
    {
        linux::LinuxBackend::new()
    }
}

/// Minimal OS-native I/O & timing helpers (avoids `std::fmt` bloat in `shot-app`).
pub mod io {
    #[cfg(windows)]
    pub use crate::win32::io::{
        monotonic_micros, sleep_ms, write_file_bytes, write_stderr, write_stdout,
    };

    #[cfg(target_os = "linux")]
    pub use crate::linux::io::{
        monotonic_micros, sleep_ms, write_file_bytes, write_stderr, write_stdout,
    };
}

