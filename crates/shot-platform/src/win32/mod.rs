//! Windows `PlatformBackend` implementation and minimal Win32 I/O helpers.

pub mod audio;
pub mod capture;
pub mod clipboard;
mod com;
pub mod dialog;
pub mod http;
pub mod mp4;
pub mod ocr_dialog;
pub mod ocr_winrt;
pub mod pin;
pub mod record;
pub mod scroll;
pub mod settings;
pub mod text;
pub mod wic;
pub mod window;

use alloc::string::String;
use alloc::vec::Vec;
use core::ptr;
use shot_core::rec_ui::RecordFormat;
use shot_core::{
    err, AiConfig, AppConfig, AppState, DefaultCaptureMode, Language, OcrEnginePref, OverlayAction,
    RawImage, Rect,
};
use windows_sys::Win32::Foundation::{FreeLibrary, HWND};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

use crate::PlatformBackend;

pub use capture::init_dpi_awareness;

#[repr(C)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

extern "system" {
    fn GetLocalTime(lp_system_time: *mut SystemTime);
}

type ShellExecuteWFn = unsafe extern "system" fn(
    HWND,
    *const u16,
    *const u16,
    *const u16,
    *const u16,
    i32,
) -> isize;

pub struct Win32Backend;

impl Win32Backend {
    pub fn new() -> Result<Self, i32> {
        Ok(Self)
    }
}

impl PlatformBackend for Win32Backend {
    fn capture_screen(&mut self, screen_index: Option<usize>) -> Result<RawImage, i32> {
        capture::capture_screen(screen_index)
    }

    fn encode_png(&self, img: &RawImage, crop: Rect) -> Result<Vec<u8>, i32> {
        wic::encode_png(img, crop)
    }

    fn copy_to_clipboard(&self, img: &RawImage, crop: Rect, png_bytes: &[u8]) -> Result<(), i32> {
        clipboard::copy_image(Some((img, crop)), png_bytes)
    }

    fn copy_png_bytes_to_clipboard(&self, png_bytes: &[u8]) -> Result<(), i32> {
        clipboard::copy_image(None, png_bytes)
    }

    fn copy_text_to_clipboard(&self, text: &str) -> Result<(), i32> {
        clipboard::copy_text(text)
    }

    fn run_overlay(&mut self, bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32> {
        window::run_overlay(bg, state)
    }

    fn open_pin_window(&self, img: RawImage, pos: (i32, i32)) -> Result<(), i32> {
        pin::open_pin_window(img, pos)
    }

    fn upload_imgur(&self, png_bytes: &[u8], client_id: &str) -> Result<String, i32> {
        http::upload_imgur(png_bytes, client_id)
    }

    fn open_external(&self, path: &str) -> Result<(), i32> {
        let mut wide_path: Vec<u16> = path.encode_utf16().collect();
        wide_path.push(0);
        let verb: [u16; 5] = [b'o' as u16, b'p' as u16, b'e' as u16, b'n' as u16, 0];

        // SAFETY: Dynamically loads `shell32.dll` for `ShellExecuteW` and frees module.
        unsafe {
            let dll = LoadLibraryA(c"shell32.dll".as_ptr().cast());
            if dll.is_null() {
                return Err(err::ERR_LIBRARY_LOAD);
            }
            let ok = match GetProcAddress(dll, c"ShellExecuteW".as_ptr().cast()) {
                Some(sym) => {
                    let shell_exec: ShellExecuteWFn = core::mem::transmute(sym);
                    let ret = shell_exec(
                        ptr::null_mut(),
                        verb.as_ptr(),
                        wide_path.as_ptr(),
                        ptr::null(),
                        ptr::null(),
                        1, // SW_SHOWNORMAL
                    );
                    ret > 32
                }
                None => false,
            };
            FreeLibrary(dll);
            if ok {
                Ok(())
            } else {
                Err(err::ERR_IO_FAILED)
            }
        }
    }

    fn pick_save_as_path(
        &self,
        default_name: &str,
        default_dir: &str,
    ) -> Result<Option<String>, i32> {
        dialog::pick_save_as_path(default_name, default_dir)
    }

    fn local_timestamp(&self) -> (u16, u8, u8, u8, u8, u8) {
        let mut st = SystemTime {
            year: 2027,
            month: 1,
            day_of_week: 0,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        // SAFETY: Standard Win32 `GetLocalTime` query.
        unsafe {
            GetLocalTime(&mut st);
        }
        (
            st.year,
            st.month as u8,
            st.day as u8,
            st.hour as u8,
            st.minute as u8,
            st.second as u8,
        )
    }

    fn enumerate_windows(&self) -> Vec<Rect> {
        capture::enumerate_windows()
    }

    fn active_window_rect(&self) -> Option<Rect> {
        capture::active_window_rect()
    }

    fn run_settings_dialog(&self, cfg: &mut AppConfig) -> Result<bool, i32> {
        settings::run_settings_dialog(cfg)
    }

    fn run_shortcuts_dialog(&self, cfg: &mut AppConfig) -> Result<bool, i32> {
        settings::run_shortcuts_dialog(cfg)
    }

    fn run_mode_picker(&self, cfg: &mut AppConfig) -> Result<Option<DefaultCaptureMode>, i32> {
        settings::run_mode_picker(cfg)
    }

    fn run_recording_session(
        &mut self,
        region_virtual: Rect,
        _canvas_size: (u32, u32),
        output_base_no_ext: &str,
        initial_format: RecordFormat,
        fps: u32,
    ) -> Result<Option<String>, i32> {
        record::run_recording_session(region_virtual, output_base_no_ext, initial_format, fps)
    }

    fn run_scroll_capture(
        &mut self,
        region_virtual: Rect,
        _canvas_size: (u32, u32),
    ) -> Result<Option<RawImage>, i32> {
        scroll::run_scroll_capture(region_virtual)
    }

    fn recognize_text(&self, img: &RawImage, crop: Rect, cfg: &AiConfig) -> Result<String, i32> {
        if cfg.ocr_engine != OcrEnginePref::OsNative {
            if let Ok(Some(text)) = crate::ai_exec::run_ai_ocr_onnx(img, crop, cfg) {
                return Ok(text);
            }
        }
        ocr_winrt::recognize_text_winrt(img, crop)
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

/// Zero-`fmt` Win32 I/O and monotonic timing helpers.
pub mod io {
    use alloc::vec::Vec;
    use core::ptr;
    use core::sync::atomic::{AtomicBool, Ordering};
    use shot_core::err;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, WriteFile, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
    };
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    use windows_sys::Win32::System::Threading::Sleep;

    static CONSOLE_ATTACH_TRIED: AtomicBool = AtomicBool::new(false);

    fn std_handle_or_attach(kind: u32) -> windows_sys::Win32::Foundation::HANDLE {
        // SAFETY: Standard Win32 handle lookup; lazily attaches to parent console only when
        // launched interactively from a terminal under `windows_subsystem = "windows"` without
        // disturbing redirected pipes (`RustShot full -r > out.png`).
        unsafe {
            let h = GetStdHandle(kind);
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                return h;
            }
            if !CONSOLE_ATTACH_TRIED.swap(true, Ordering::Relaxed) {
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            }
            GetStdHandle(kind)
        }
    }

    fn write_handle_all(
        handle: windows_sys::Win32::Foundation::HANDLE,
        mut data: &[u8],
    ) -> Result<(), i32> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(err::ERR_IO_FAILED);
        }
        while !data.is_empty() {
            let chunk = data.len().min(u32::MAX as usize) as u32;
            let mut written = 0u32;
            // SAFETY: Valid Win32 handle and valid byte slice.
            let ok = unsafe { WriteFile(handle, data.as_ptr(), chunk, &mut written, ptr::null_mut()) };
            if ok == 0 || written == 0 {
                return Err(err::ERR_IO_FAILED);
            }
            data = &data[written as usize..];
        }
        Ok(())
    }

    pub fn write_stdout(data: &[u8]) -> Result<(), i32> {
        let handle = std_handle_or_attach(STD_OUTPUT_HANDLE);
        write_handle_all(handle, data)
    }

    pub fn write_stderr(data: &[u8]) -> Result<(), i32> {
        let handle = std_handle_or_attach(STD_ERROR_HANDLE);
        write_handle_all(handle, data)
    }

    pub fn write_file_bytes(path: &str, data: &[u8]) -> Result<(), i32> {
        let mut wide: Vec<u16> = path.encode_utf16().collect();
        wide.push(0);
        // SAFETY: Null-terminated UTF-16 path passed to `CreateFileW`.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ,
                ptr::null(),
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(err::ERR_IO_FAILED);
        }
        let res = write_handle_all(handle, data);
        // SAFETY: Valid file handle opened above.
        unsafe {
            CloseHandle(handle);
        }
        res
    }

    pub fn sleep_ms(ms: u32) {
        if ms > 0 {
            // SAFETY: Standard Win32 thread sleep.
            unsafe { Sleep(ms) };
        }
    }

    pub fn monotonic_micros() -> u64 {
        let mut freq = 0i64;
        let mut counter = 0i64;
        // SAFETY: Standard Win32 high-resolution timer queries.
        unsafe {
            QueryPerformanceFrequency(&mut freq);
            QueryPerformanceCounter(&mut counter);
        }
        if freq <= 0 || counter <= 0 {
            return 0;
        }
        ((counter as u128 * 1_000_000u128) / (freq as u128)) as u64
    }
}
