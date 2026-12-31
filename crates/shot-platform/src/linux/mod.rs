//! Linux `PlatformBackend` implementation and raw POSIX I/O helpers.

pub mod dl;
pub mod freetype;
pub mod overlay_wayland;
pub mod overlay_x11;
pub mod png;
pub mod portal;
pub mod wayland;
pub mod x11;

use alloc::vec::Vec;
use core::ffi::c_char;
use shot_core::{err, AppState, OverlayAction, RawImage, Rect};

use crate::PlatformBackend;

extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
}

fn has_env(name_nul: &[u8]) -> bool {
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

    fn copy_to_clipboard(
        &self,
        _img: &RawImage,
        _crop: Rect,
        _png_bytes: &[u8],
    ) -> Result<(), i32> {
        // Implemented in Phase 4.
        Err(err::ERR_UNSUPPORTED)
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

    fn open_pin_window(&self, _img: RawImage, _pos: (i32, i32)) -> Result<(), i32> {
        // Implemented in Phase 4.
        Err(err::ERR_UNSUPPORTED)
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

