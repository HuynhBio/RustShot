//! Linux Settings dialog via `zenity --forms` (zero-bloat native GTK form, EN/VI).

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::ptr;

use shot_core::{err, AppConfig, DefaultCaptureMode, Language};

extern "C" {
    fn fork() -> c_int;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn pipe(fds: *mut c_int) -> c_int;
    fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
    fn execlp(file: *const c_char, arg0: *const c_char, ...) -> c_int;
}

/// Opens a native Linux `zenity --forms` settings dialog; returns `Ok(true)` if saved.
pub fn run_settings_dialog(cfg: &mut AppConfig) -> Result<bool, i32> {
    let mut fds = [0 as c_int; 2];
    // SAFETY: Standard POSIX pipe + fork + execlp("zenity").
    unsafe {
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

            let (title, f_mode, f_lang, f_reg, f_full, f_win) = match cfg.language {
                Language::Vi => (
                    b"--title=Cai dat RustShot\0".as_ptr(),
                    b"--add-combo=Che do mac dinh\0".as_ptr(),
                    b"--add-combo=Ngon ngu\0".as_ptr(),
                    b"--add-entry=Phim tat chup vung\0".as_ptr(),
                    b"--add-entry=Phim tat toan man hinh\0".as_ptr(),
                    b"--add-entry=Phim tat cua so\0".as_ptr(),
                ),
                Language::En => (
                    b"--title=RustShot Settings\0".as_ptr(),
                    b"--add-combo=Default mode\0".as_ptr(),
                    b"--add-combo=Language\0".as_ptr(),
                    b"--add-entry=Region hotkey\0".as_ptr(),
                    b"--add-entry=Fullscreen hotkey\0".as_ptr(),
                    b"--add-entry=Window hotkey\0".as_ptr(),
                ),
            };
            let cmd = b"zenity\0".as_ptr().cast::<c_char>();
            execlp(
                cmd,
                cmd,
                b"--forms\0".as_ptr().cast::<c_char>(),
                title.cast::<c_char>(),
                f_mode.cast::<c_char>(),
                b"--combo-values=region|full|window\0".as_ptr().cast::<c_char>(),
                f_lang.cast::<c_char>(),
                b"--combo-values=en|vi\0".as_ptr().cast::<c_char>(),
                f_reg.cast::<c_char>(),
                f_full.cast::<c_char>(),
                f_win.cast::<c_char>(),
                ptr::null::<c_char>(),
            );
            _exit(127);
        }

        let _ = close(fds[1]);
        let mut out = Vec::new();
        let mut buf = [0u8; 256];
        loop {
            let n = read(fds[0], buf.as_mut_ptr().cast::<c_void>(), buf.len());
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        let _ = close(fds[0]);
        let mut status: c_int = 0;
        let _ = waitpid(pid, &mut status, 0);
        let code = (status >> 8) & 0xFF;
        if code == 127 {
            return Err(err::ERR_UNSUPPORTED);
        }
        if code != 0 {
            return Ok(false);
        }
        while matches!(out.last(), Some(b'\n' | b'\r')) {
            out.pop();
        }
        let Ok(line) = String::from_utf8(out) else {
            return Err(err::ERR_IO_FAILED);
        };
        let mut parts = line.split('|');
        if let Some(m) = parts.next().and_then(DefaultCaptureMode::parse) {
            cfg.default_mode = m;
        }
        if let Some(l) = parts.next().and_then(Language::parse) {
            cfg.language = l;
        }
        if let Some(hk) = parts.next() {
            if !hk.is_empty() {
                cfg.hotkey_region = String::from(hk);
            }
        }
        if let Some(hk) = parts.next() {
            if !hk.is_empty() {
                cfg.hotkey_full = String::from(hk);
            }
        }
        if let Some(hk) = parts.next() {
            if !hk.is_empty() {
                cfg.hotkey_window = String::from(hk);
            }
        }
        Ok(true)
    }
}

