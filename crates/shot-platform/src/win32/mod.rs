//! Windows `PlatformBackend` implementation and minimal Win32 I/O helpers.

pub mod capture;
mod com;
pub mod wic;

use alloc::vec::Vec;
use shot_core::{err, AppState, OverlayAction, RawImage, Rect};

use crate::PlatformBackend;

pub use capture::init_dpi_awareness;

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

    fn copy_to_clipboard(
        &self,
        _img: &RawImage,
        _crop: Rect,
        _png_bytes: &[u8],
    ) -> Result<(), i32> {
        // Implemented in Phase 4.
        Err(err::ERR_UNSUPPORTED)
    }

    fn run_overlay(&mut self, _bg: &RawImage, _state: &mut AppState) -> Result<OverlayAction, i32> {
        // Implemented in Phase 2.
        Err(err::ERR_UNSUPPORTED)
    }

    fn open_pin_window(&self, _img: RawImage, _pos: (i32, i32)) -> Result<(), i32> {
        // Implemented in Phase 4.
        Err(err::ERR_UNSUPPORTED)
    }
}

/// Zero-`fmt` Win32 I/O and monotonic timing helpers.
pub mod io {
    use alloc::vec::Vec;
    use core::ptr;
    use shot_core::err;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, WriteFile, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
    };
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    use windows_sys::Win32::System::Threading::Sleep;

    fn write_handle_all(handle: windows_sys::Win32::Foundation::HANDLE, mut data: &[u8]) -> Result<(), i32> {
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
        // SAFETY: Standard Win32 stdout handle lookup.
        let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        write_handle_all(handle, data)
    }

    pub fn write_stderr(data: &[u8]) -> Result<(), i32> {
        // SAFETY: Standard Win32 stderr handle lookup.
        let handle = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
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

