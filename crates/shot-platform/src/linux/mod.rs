//! Linux `PlatformBackend` implementation and raw POSIX I/O helpers.

pub(crate) mod clipboard;
pub(crate) mod dl;
pub(crate) mod freetype;
pub(crate) mod http;
pub(crate) mod ocr_dialog;
pub(crate) mod overlay_wayland;
pub(crate) mod overlay_x11;
pub(crate) mod pin;
pub(crate) mod png;
pub(crate) mod portal;
pub(crate) mod record;
pub(crate) mod scroll;
pub(crate) mod settings;
pub(crate) mod ui_wayland;
pub(crate) mod wayland;
pub(crate) mod wl_proto;
pub(crate) mod x11;

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long};
use core::ptr;
use shot_core::rec_ui::RecordInitOptions;
use shot_core::settings_bar::BarVariant;
use shot_core::{err, AppConfig, AppState, DefaultCaptureMode, Language, OverlayAction, RawImage, Rect};

use crate::PlatformBackend;

#[repr(C)]
struct Tm {
    tm_sec: c_int,
    tm_min: c_int,
    tm_hour: c_int,
    tm_mday: c_int,
    tm_mon: c_int,
    tm_year: c_int,
    tm_wday: c_int,
    tm_yday: c_int,
    tm_isdst: c_int,
    tm_gmtoff: c_long,
    tm_zone: *const c_char,
}

extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
    fn fork() -> c_int;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn pipe(fds: *mut c_int) -> c_int;
    fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut core::ffi::c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
    fn execlp(file: *const c_char, arg0: *const c_char, ...) -> c_int;
    fn time(tloc: *mut c_long) -> c_long;
    fn localtime_r(timep: *const c_long, result: *mut Tm) -> *mut Tm;
}

pub(super) fn has_env(name_nul: &[u8]) -> bool {
    // SAFETY: Caller passes NUL-terminated ASCII env var name.
    let ptr = unsafe { getenv(name_nul.as_ptr().cast::<c_char>()) };
    !ptr.is_null() && unsafe { *ptr != 0 }
}

pub struct LinuxBackend;

impl LinuxBackend {
    pub fn new() -> Result<Self, i32> {
        Ok(Self)
    }
}

impl PlatformBackend for LinuxBackend {
    fn capture_screen(&mut self, screen_index: Option<usize>) -> Result<RawImage, i32> {
        if has_env(b"WAYLAND_DISPLAY\0") {
            if let Ok(img) = wayland::capture_screen(screen_index) {
                return Ok(img);
            }
        }
        if has_env(b"DISPLAY\0") {
            return x11::capture_screen(screen_index);
        }
        Err(err::ERR_NO_DISPLAY)
    }

    fn encode_png(&self, img: &RawImage, crop: Rect) -> Result<Vec<u8>, i32> {
        png::encode_png(img, crop)
    }

    fn decode_png(&self, png_bytes: &[u8]) -> Result<RawImage, i32> {
        png::decode_png(png_bytes)
    }

    fn copy_to_clipboard(
        &self,
        _img: &RawImage,
        _crop: Rect,
        png_bytes: &[u8],
    ) -> Result<(), i32> {
        clipboard::copy_bytes_forked(b"image/png\0", png_bytes)
    }

    fn copy_png_bytes_to_clipboard(&self, png_bytes: &[u8]) -> Result<(), i32> {
        clipboard::copy_bytes_forked(b"image/png\0", png_bytes)
    }

    fn copy_text_to_clipboard(&self, text: &str) -> Result<(), i32> {
        clipboard::copy_bytes_forked(b"UTF8_STRING\0", text.as_bytes())
    }

    fn run_overlay(&mut self, bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32> {
        if has_env(b"WAYLAND_DISPLAY\0") {
            if let Ok(action) = overlay_wayland::run_overlay(bg, state) {
                return Ok(action);
            }
        }
        if has_env(b"DISPLAY\0") {
            return overlay_x11::run_overlay(bg, state);
        }
        Err(err::ERR_NO_DISPLAY)
    }

    fn open_pin_window(&self, img: RawImage, pos: (i32, i32)) -> Result<(), i32> {
        if has_env(b"WAYLAND_DISPLAY\0") {
            if ui_wayland::open_pin_window_wayland(&img).is_ok() {
                return Ok(());
            }
        }
        if has_env(b"DISPLAY\0") {
            return pin::open_pin_window(img, pos);
        }
        Err(err::ERR_NO_DISPLAY)
    }

    fn upload_imgur(&self, png_bytes: &[u8], client_id: &str) -> Result<String, i32> {
        http::upload_imgur(png_bytes, client_id)
    }

    fn open_external(&self, path: &str) -> Result<(), i32> {
        let mut cpath = Vec::with_capacity(path.len() + 1);
        cpath.extend_from_slice(path.as_bytes());
        cpath.push(0);

        // SAFETY: Forks and execs `xdg-open <path>` without blocking the parent.
        unsafe {
            let pid = fork();
            if pid < 0 {
                return Err(err::ERR_IO_FAILED);
            }
            if pid == 0 {
                let cmd = b"xdg-open\0".as_ptr().cast::<c_char>();
                execlp(cmd, cmd, cpath.as_ptr().cast::<c_char>(), ptr::null::<c_char>());
                _exit(127);
            }
        }
        Ok(())
    }

    fn pick_save_as_path(
        &self,
        default_name: &str,
        default_dir: &str,
    ) -> Result<Option<String>, i32> {
        let mut full = Vec::with_capacity(default_dir.len() + default_name.len() + 2);
        if !default_dir.is_empty() {
            full.extend_from_slice(default_dir.as_bytes());
            if !default_dir.ends_with('/') {
                full.push(b'/');
            }
        }
        full.extend_from_slice(default_name.as_bytes());
        full.push(0);

        let mut arg_fn = Vec::with_capacity(12 + full.len());
        arg_fn.extend_from_slice(b"--filename=");
        arg_fn.extend_from_slice(&full);

        // Try `zenity` first (GTK/GNOME/wlroots); returns Ok(None) on cancel, Err if unavailable.
        // SAFETY: Standard POSIX pipe + fork + execlp + read + waitpid.
        unsafe {
            let mut fds = [0 as c_int; 2];
            if pipe(fds.as_mut_ptr()) != 0 {
                return Err(err::ERR_IO_FAILED);
            }
            let pid = fork();
            if pid < 0 {
                let _ = close(fds[0]);
                let _ = close(fds[1]);
                return Err(err::ERR_IO_FAILED);
            }
            if pid == 0 {
                let _ = close(fds[0]);
                let _ = dup2(fds[1], 1);
                let _ = close(fds[1]);
                let cmd = b"zenity\0".as_ptr().cast::<c_char>();
                execlp(
                    cmd,
                    cmd,
                    b"--file-selection\0".as_ptr().cast::<c_char>(),
                    b"--save\0".as_ptr().cast::<c_char>(),
                    b"--confirm-overwrite\0".as_ptr().cast::<c_char>(),
                    arg_fn.as_ptr().cast::<c_char>(),
                    b"--file-filter=PNG | *.png\0".as_ptr().cast::<c_char>(),
                    ptr::null::<c_char>(),
                );
                // Fallback to `kdialog` (KDE) if `zenity` is not installed.
                let kcmd = b"kdialog\0".as_ptr().cast::<c_char>();
                execlp(
                    kcmd,
                    kcmd,
                    b"--getsavefilename\0".as_ptr().cast::<c_char>(),
                    full.as_ptr().cast::<c_char>(),
                    b"*.png\0".as_ptr().cast::<c_char>(),
                    ptr::null::<c_char>(),
                );
                _exit(127);
            }

            let _ = close(fds[1]);
            let mut out = Vec::new();
            let mut chunk = [0u8; 512];
            loop {
                let n = read(fds[0], chunk.as_mut_ptr().cast::<core::ffi::c_void>(), chunk.len());
                if n <= 0 {
                    break;
                }
                out.extend_from_slice(&chunk[..n as usize]);
                if out.len() > 4096 {
                    break;
                }
            }
            let _ = close(fds[0]);
            let mut status: c_int = 0;
            let _ = waitpid(pid, &mut status, 0);
            let exit_code = (status >> 8) & 0xFF;
            if exit_code == 127 {
                return Err(err::ERR_UNSUPPORTED);
            }
            if exit_code != 0 {
                return Ok(None);
            }
            while matches!(out.last(), Some(b'\n' | b'\r')) {
                out.pop();
            }
            if out.is_empty() {
                Ok(None)
            } else {
                String::from_utf8(out).map(Some).map_err(|_| err::ERR_IO_FAILED)
            }
        }
    }

    fn local_timestamp(&self) -> (u16, u8, u8, u8, u8, u8) {
        // SAFETY: Standard POSIX `time` + `localtime_r`.
        unsafe {
            let now = time(ptr::null_mut());
            let mut tm: Tm = core::mem::zeroed();
            if localtime_r(&now, &mut tm).is_null() {
                return (2027, 1, 1, 0, 0, 0);
            }
            (
                (tm.tm_year + 1900) as u16,
                (tm.tm_mon + 1) as u8,
                tm.tm_mday as u8,
                tm.tm_hour as u8,
                tm.tm_min as u8,
                tm.tm_sec as u8,
            )
        }
    }

    fn enumerate_windows(&self) -> Vec<Rect> {
        if has_env(b"WAYLAND_DISPLAY\0") {
            // Never fall back to XWayland `XQueryTree` on Wayland: XWayland only sees
            // X11 clients and compositor fullscreen guard windows, which hijack clicks as fullscreen.
            return wayland::enumerate_wl_windows();
        }
        if has_env(b"DISPLAY\0") {
            return x11::enumerate_windows();
        }
        Vec::new()
    }

    fn active_window_rect(&self) -> Option<Rect> {
        if has_env(b"DISPLAY\0") {
            return x11::active_window_rect();
        }
        None
    }

    fn capture_window_direct(&mut self) -> Result<Option<RawImage>, i32> {
        if has_env(b"WAYLAND_DISPLAY\0") {
            match portal::capture_active_window_silent() {
                Ok(img) => return Ok(Some(img)),
                Err(code) if code == err::ERR_CANCELLED => return Err(err::ERR_CANCELLED),
                // On non-Cinnamon Wayland (Hyprland, Sway, KDE, GNOME), return ERR_UNSUPPORTED
                // so `shot-app` opens RustShot's own 1-click hover-to-snap overlay instead of
                // blindly capturing the focused terminal or popping up an OS dialog.
                Err(_) => return Err(err::ERR_UNSUPPORTED),
            }
        }
        if has_env(b"DISPLAY\0") {
            // Pure X11 (GNOME/KDE/XFCE/MATE/i3): use RustShot's interactive hover-to-snap
            // overlay powered by EWMH `_NET_CLIENT_LIST_STACKING` + `_GTK_FRAME_EXTENTS`
            // so the user sees the crisp orange focus frame over each window before clicking.
            return Err(err::ERR_UNSUPPORTED);
        }
        Ok(None)
    }

    fn run_settings_dialog(&self, cfg: &mut AppConfig) -> Result<bool, i32> {
        if has_env(b"WAYLAND_DISPLAY\0") {
            if let Ok(saved) =
                ui_wayland::run_settings_bar_wayland(cfg, BarVariant::FullSettings)
            {
                return Ok(saved);
            }
        }
        if has_env(b"DISPLAY\0") {
            return settings::run_settings_dialog(cfg);
        }
        Err(err::ERR_NO_DISPLAY)
    }

    fn run_shortcuts_dialog(&self, cfg: &mut AppConfig) -> Result<bool, i32> {
        if has_env(b"DISPLAY\0") {
            return settings::run_shortcuts_dialog(cfg);
        }
        Err(err::ERR_NO_DISPLAY)
    }

    fn run_mode_picker(&self, cfg: &mut AppConfig) -> Result<Option<DefaultCaptureMode>, i32> {
        if has_env(b"WAYLAND_DISPLAY\0") {
            if let Ok(confirmed) =
                ui_wayland::run_settings_bar_wayland(cfg, BarVariant::CompactMode)
            {
                return Ok(if confirmed {
                    Some(cfg.default_mode)
                } else {
                    None
                });
            }
        }
        if has_env(b"DISPLAY\0") {
            return settings::run_mode_picker(cfg);
        }
        Err(err::ERR_NO_DISPLAY)
    }

    fn run_recording_session(
        &mut self,
        region_virtual: Rect,
        canvas_size: (u32, u32),
        output_base_no_ext: &str,
        init: &RecordInitOptions,
    ) -> Result<Option<String>, i32> {
        if has_env(b"WAYLAND_DISPLAY\0") {
            if let Ok(res) = ui_wayland::run_recording_session_wayland(
                region_virtual,
                canvas_size,
                output_base_no_ext,
                init,
            ) {
                return Ok(res);
            }
        }
        if has_env(b"DISPLAY\0") {
            return record::run_recording_session(
                region_virtual,
                canvas_size,
                output_base_no_ext,
                init,
            );
        }
        Err(err::ERR_NO_DISPLAY)
    }

    fn run_scroll_capture(
        &mut self,
        region_virtual: Rect,
        canvas_size: (u32, u32),
    ) -> Result<Option<RawImage>, i32> {
        if has_env(b"DISPLAY\0") {
            return scroll::run_scroll_capture(region_virtual, canvas_size);
        }
        Err(err::ERR_NO_DISPLAY)
    }

    fn run_ocr_preview_dialog(
        &self,
        initial_text: &str,
        default_dir: &str,
        lang: Language,
    ) -> Result<(), i32> {
        ocr_dialog::run_ocr_preview_dialog(initial_text, default_dir, lang)
    }

    fn download_url_to_file(
        &self,
        url: &str,
        dest_path: &str,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), i32> {
        http::download_url_to_file(url, dest_path, on_progress)
    }
}

/// Zero-`fmt` POSIX I/O and monotonic timing helpers.
pub mod io {
    use alloc::vec::Vec;
    use core::ffi::{c_char, c_int, c_long, c_void};
    use shot_core::err;

    const O_WRONLY: c_int = 1;
    const O_CREAT: c_int = 0o100;
    const O_TRUNC: c_int = 0o1000;
    const CLOCK_MONOTONIC: c_int = 1;

    #[repr(C)]
    struct Timespec {
        tv_sec: c_long,
        tv_nsec: c_long,
    }

    extern "C" {
        fn open(path: *const c_char, oflag: c_int, ...) -> c_int;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
        fn nanosleep(req: *const Timespec, rem: *mut Timespec) -> c_int;
        fn clock_gettime(clk_id: c_int, tp: *mut Timespec) -> c_int;
    }

    fn write_fd_all(fd: c_int, mut data: &[u8]) -> Result<(), i32> {
        while !data.is_empty() {
            // SAFETY: Valid file descriptor and byte slice.
            let n = unsafe { write(fd, data.as_ptr().cast::<c_void>(), data.len()) };
            if n <= 0 {
                return Err(err::ERR_IO_FAILED);
            }
            data = &data[n as usize..];
        }
        Ok(())
    }

    pub fn write_stdout(data: &[u8]) -> Result<(), i32> {
        write_fd_all(1, data)
    }

    pub fn write_stderr(data: &[u8]) -> Result<(), i32> {
        write_fd_all(2, data)
    }

    pub fn write_file_bytes(path: &str, data: &[u8]) -> Result<(), i32> {
        let mut cpath = Vec::with_capacity(path.len() + 1);
        cpath.extend_from_slice(path.as_bytes());
        cpath.push(0);
        // SAFETY: Null-terminated path passed to POSIX `open`.
        let fd = unsafe {
            open(
                cpath.as_ptr().cast::<c_char>(),
                O_WRONLY | O_CREAT | O_TRUNC,
                0o644 as c_int,
            )
        };
        if fd < 0 {
            return Err(err::ERR_IO_FAILED);
        }
        let res = write_fd_all(fd, data);
        // SAFETY: Valid fd opened above.
        unsafe {
            close(fd);
        }
        res
    }

    pub fn sleep_ms(ms: u32) {
        if ms == 0 {
            return;
        }
        let req = Timespec {
            tv_sec: (ms / 1000) as c_long,
            tv_nsec: ((ms % 1000) as c_long) * 1_000_000,
        };
        // SAFETY: Valid timespec passed to `nanosleep`.
        unsafe {
            nanosleep(&req, core::ptr::null_mut());
        }
    }

    pub fn monotonic_micros() -> u64 {
        let mut ts = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: Valid timespec out-pointer.
        if unsafe { clock_gettime(CLOCK_MONOTONIC, &mut ts) } != 0 {
            return 0;
        }
        (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1000
    }
}
