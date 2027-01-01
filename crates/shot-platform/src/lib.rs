//! OS abstraction layer for RustShot.
//!
//! All platform-specific and `unsafe` code is isolated behind `#[cfg(windows)]`
//! (`win32`) and `#[cfg(target_os = "linux")]` (`linux`).

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use shot_core::filter::BgRemoveMask;
use shot_core::rec_ui::RecordFormat;
use shot_core::{AiConfig, AppConfig, AppState, DefaultCaptureMode, Language, OverlayAction, RawImage, Rect};

pub mod ai_exec;
pub mod ort;

#[cfg(windows)]
pub mod win32;

#[cfg(target_os = "linux")]
pub mod linux;

/// Core OS backend contract (see `rustshot.md` Section 5.3 + Phase 4 extensions).
pub trait PlatformBackend {
    /// Captures the entire virtual desktop (`None`) or a specific monitor (`Some(index)`).
    fn capture_screen(&mut self, screen_index: Option<usize>) -> Result<RawImage, i32>;

    /// Encodes the cropped region of `img` to PNG bytes using the OS-native codec.
    fn encode_png(&self, img: &RawImage, crop: Rect) -> Result<Vec<u8>, i32>;

    /// Copies the image (`CF_DIB` + `PNG` on Win32 / forked `image/png` holder on Linux).
    fn copy_to_clipboard(&self, img: &RawImage, crop: Rect, png_bytes: &[u8]) -> Result<(), i32>;

    /// Copies PNG bytes directly to clipboard after `RawImage` has been dropped (Linux `< 1 MB` fork).
    fn copy_png_bytes_to_clipboard(&self, png_bytes: &[u8]) -> Result<(), i32>;

    /// Copies UTF-8 text (e.g., Imgur URL) to the system clipboard.
    fn copy_text_to_clipboard(&self, text: &str) -> Result<(), i32>;

    /// Runs the borderless interactive overlay window.
    fn run_overlay(&mut self, bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32>;

    /// Opens an always-on-top pinned image window.
    fn open_pin_window(&self, img: RawImage, pos: (i32, i32)) -> Result<(), i32>;

    /// Uploads PNG bytes to Imgur and returns the resulting public URL.
    fn upload_imgur(&self, png_bytes: &[u8], client_id: &str) -> Result<String, i32>;

    /// Opens a saved image file in the OS default external application.
    fn open_external(&self, path: &str) -> Result<(), i32>;

    /// Opens the OS-native Save As file dialog; returns `Ok(None)` if user cancelled.
    fn pick_save_as_path(&self, default_name: &str, default_dir: &str) -> Result<Option<String>, i32>;

    /// Returns local wall-clock `(year, month, day, hour, minute, second)` for auto-naming.
    fn local_timestamp(&self) -> (u16, u8, u8, u8, u8, u8);

    /// Enumerates visible top-level windows in top-to-bottom Z-order (virtual desktop coords).
    fn enumerate_windows(&self) -> Vec<Rect> {
        Vec::new()
    }

    /// Returns the bounding rect of the currently focused foreground window (virtual desktop coords).
    fn active_window_rect(&self) -> Option<Rect> {
        None
    }

    /// Captures a single window directly via compositor/portal interactive picker when supported
    /// (e.g. Linux Wayland where clients cannot enumerate native Wayland window geometries).
    fn capture_window_direct(&mut self) -> Result<Option<RawImage>, i32> {
        Ok(None)
    }

    /// Opens a compact native Settings dialog; returns `Ok(true)` if user saved changes.
    fn run_settings_dialog(&self, _cfg: &mut AppConfig) -> Result<bool, i32> {
        Err(shot_core::err::ERR_UNSUPPORTED)
    }

    /// Opens the Keyboard Shortcuts configuration window (`RustShot shortcut`); returns `Ok(true)` on Save.
    fn run_shortcuts_dialog(&self, _cfg: &mut AppConfig) -> Result<bool, i32> {
        Err(shot_core::err::ERR_UNSUPPORTED)
    }

    /// Opens the ultra-compact 3-group Mode Picker Bar (`theme-gui.md`); returns `Ok(Some(mode))` on OK.
    fn run_mode_picker(&self, _cfg: &mut AppConfig) -> Result<Option<DefaultCaptureMode>, i32> {
        Err(shot_core::err::ERR_UNSUPPORTED)
    }

    /// Runs click-through border + Mini Control Bar recording session (MP4 or GIF).
    /// `canvas_size` is the full desktop capture dimensions in which `region_virtual` was selected.
    /// Returns `Ok(Some(saved_path))` on save, or `Ok(None)` if no frames were recorded.
    fn run_recording_session(
        &mut self,
        _region_virtual: Rect,
        _canvas_size: (u32, u32),
        _output_base_no_ext: &str,
        _initial_format: RecordFormat,
        _fps: u32,
    ) -> Result<Option<String>, i32> {
        Err(shot_core::err::ERR_UNSUPPORTED)
    }

    /// Runs an interactive scrolling capture session (auto-scroll + manual scroll) over
    /// `region_virtual` and returns the stitched tall `RawImage`, or `Ok(None)` if cancelled.
    fn run_scroll_capture(
        &mut self,
        _region_virtual: Rect,
        _canvas_size: (u32, u32),
    ) -> Result<Option<RawImage>, i32> {
        Err(shot_core::err::ERR_UNSUPPORTED)
    }

    /// Returns `true` if ONNX Runtime and a compatible AI Remove-Background model are installed.
    fn has_ai_bg_model(&self, cfg: &AiConfig) -> bool {
        ai_exec::has_ai_bg_model(cfg)
    }

    /// Runs CPU AI background removal on `crop` inside `img`; returns `Ok(None)` when unavailable.
    fn ai_remove_background(
        &self,
        img: &RawImage,
        crop: Rect,
        cfg: &AiConfig,
    ) -> Result<Option<BgRemoveMask>, i32> {
        ai_exec::run_ai_remove_bg(img, crop, cfg)
    }

    /// Runs OCR text recognition on `crop` inside `img` (ONNX CPU or OS native fallback).
    fn recognize_text(&self, img: &RawImage, crop: Rect, cfg: &AiConfig) -> Result<String, i32> {
        match ai_exec::run_ai_ocr_onnx(img, crop, cfg)? {
            Some(text) => Ok(text),
            None => Err(shot_core::err::ERR_LIBRARY_LOAD),
        }
    }

    /// Opens a compact native UTF-8 OCR preview/edit window (`Copy`, `Save .txt`, `Close`).
    fn run_ocr_preview_dialog(
        &self,
        _initial_text: &str,
        _default_dir: &str,
        _lang: Language,
    ) -> Result<(), i32> {
        Err(shot_core::err::ERR_UNSUPPORTED)
    }

    /// Streams an HTTPS URL directly to a local file in chunks (used by `RustShot ai install`).
    fn download_url_to_file(
        &self,
        _url: &str,
        _dest_path: &str,
        _on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), i32> {
        Err(shot_core::err::ERR_UNSUPPORTED)
    }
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

