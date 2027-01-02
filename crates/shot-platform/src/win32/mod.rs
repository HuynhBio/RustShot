//! Windows `PlatformBackend` implementation and minimal Win32 I/O helpers.

pub(crate) mod audio;
pub(crate) mod capture;
pub(crate) mod clipboard;
mod com;
pub(crate) mod dialog;
pub(crate) mod http;
pub(crate) mod mp4;
pub(crate) mod ocr_dialog;
pub(crate) mod ocr_winrt;
pub(crate) mod pin;
pub(crate) mod record;
pub(crate) mod scroll;
pub(crate) mod settings;
pub(crate) mod text;
pub(crate) mod wic;
pub(crate) mod window;

use alloc::string::String;
use alloc::vec::Vec;
use core::ptr;
use shot_core::rec_ui::RecordInitOptions;
use shot_core::{
    err, AiConfig, AppConfig, AppState, DefaultCaptureMode, Language, OcrEnginePref, OverlayAction,
    RawImage, Rect,
};
use windows_sys::Win32::Foundation::{FreeLibrary, HWND};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

use crate::PlatformBackend;

pub use capture::init_dpi_awareness;

/// Encodes UTF-8 `s` to a UTF-16 `Vec<u16>` (no trailing NUL) with preallocated capacity.
#[inline]
pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    let mut wide = Vec::with_capacity(s.len());
    wide.extend(s.encode_utf16());
    wide
}

/// Encodes UTF-8 `s` to a NUL-terminated UTF-16 `Vec<u16>` with exact preallocated capacity.
#[inline]
pub(crate) fn to_wide_nul(s: &str) -> Vec<u16> {
    let mut wide = Vec::with_capacity(s.len() + 1);
    wide.extend(s.encode_utf16());
    wide.push(0);
    wide
}

pub(crate) const BORDER_PX: i32 = 2;
pub(crate) const KEY_MAGENTA: u32 = 0x00FF_00FF;
pub(crate) const COL_ORANGE_REF: u32 = 0x000C_58EA; // #EA580C in COLORREF (0x00BBGGRR)

/// Shared `WndProc` for the click-through orange region border frame used by Scroll & Record modes.
pub(crate) unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, PAINTSTRUCT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetWindowRect, WM_ERASEBKGND, WM_PAINT,
    };
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let mut rc: RECT = core::mem::zeroed();
                GetWindowRect(hwnd, &mut rc);
                let w = (rc.right - rc.left).max(0);
                let h = (rc.bottom - rc.top).max(0);
                let br_orange = CreateSolidBrush(COL_ORANGE_REF);
                let br_key = CreateSolidBrush(KEY_MAGENTA);
                let outer = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                let inner = RECT {
                    left: BORDER_PX,
                    top: BORDER_PX,
                    right: (w - BORDER_PX).max(BORDER_PX),
                    bottom: (h - BORDER_PX).max(BORDER_PX),
                };
                FillRect(hdc, &outer, br_orange);
                FillRect(hdc, &inner, br_key);
                DeleteObject(br_orange);
                DeleteObject(br_key);
                EndPaint(hwnd, &ps);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Builds a standard 32-bit top-down BGRA `BITMAPINFO` matching `RawImage` row layout.
#[inline]
pub(crate) fn top_down_bmi(w: u32, h: u32) -> windows_sys::Win32::Graphics::Gdi::BITMAPINFO {
    use windows_sys::Win32::Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER, BI_RGB};
    // SAFETY: `BITMAPINFO` is a plain C struct with valid all-zero representation.
    let mut bmi: BITMAPINFO = unsafe { core::mem::zeroed() };
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w as i32,
        biHeight: -(h as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    bmi
}

/// Decodes a Win32 `WM_CHAR` UTF-16 code unit (joining UTF-16 surrogate pairs for emoji/SMP).
#[inline]
pub(crate) fn decode_utf16_char(code: u16, pending_high: &mut Option<u16>) -> Option<char> {
    if (0xD800..=0xDBFF).contains(&code) {
        *pending_high = Some(code);
        None
    } else if (0xDC00..=0xDFFF).contains(&code) {
        let hi = pending_high.take()?;
        let cp = 0x1_0000 + ((((hi - 0xD800) as u32) << 10) | ((code - 0xDC00) as u32));
        char::from_u32(cp)
    } else {
        *pending_high = None;
        char::from_u32(code as u32)
    }
}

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

    fn decode_png(&self, png_bytes: &[u8]) -> Result<RawImage, i32> {
        wic::decode_png(png_bytes)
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
        let wide_path = to_wide_nul(path);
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
        init: &RecordInitOptions,
    ) -> Result<Option<String>, i32> {
        record::run_recording_session(region_virtual, output_base_no_ext, init)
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
        let wide = super::to_wide_nul(path);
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
        use core::sync::atomic::{AtomicI64, Ordering};
        static QPC_FREQ: AtomicI64 = AtomicI64::new(0);

        let mut freq = QPC_FREQ.load(Ordering::Relaxed);
        if freq == 0 {
            // SAFETY: Standard Win32 high-resolution frequency query (constant per boot).
            unsafe {
                QueryPerformanceFrequency(&mut freq);
            }
            if freq > 0 {
                QPC_FREQ.store(freq, Ordering::Relaxed);
            }
        }
        let mut counter = 0i64;
        // SAFETY: Standard Win32 high-resolution timer query.
        unsafe {
            QueryPerformanceCounter(&mut counter);
        }
        if freq <= 0 || counter <= 0 {
            return 0;
        }
        ((counter as u128 * 1_000_000u128) / (freq as u128)) as u64
    }
}
