//! RustShot entry point (Phase 1: CLI capture & native PNG export).
//!
//! Avoids `std::fmt` / `println!` / `eprintln!` completely to keep binary size minimal.

mod cli;

use cli::{parse_args, Command, USAGE_BYTES};
use shot_core::fmt_ascii::format_i32;
use shot_platform::io::{sleep_ms, write_file_bytes, write_stderr, write_stdout};
use shot_platform::{create_backend, init_dpi_awareness, PlatformBackend};

fn write_err_code(prefix: &[u8], code: i32) {
    let mut num_buf = [0u8; 12];
    let num = format_i32(code, &mut num_buf);
    let _ = write_stderr(prefix);
    let _ = write_stderr(num);
    let _ = write_stderr(b"\n");
}

fn run() -> i32 {
    init_dpi_awareness();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = match parse_args(&args) {
        Ok(o) => o,
        Err(e) => {
            let _ = write_stderr(e.as_bytes());
            return 2;
        }
    };

    match opts.command {
        Command::Help => {
            let _ = write_stdout(USAGE_BYTES);
            0
        }
        Command::Gui => {
            let _ = write_stderr(b"gui overlay is implemented in Phase 2; use `full` or `screen`\n");
            1
        }
        Command::Full | Command::Screen { .. } => {
            if opts.delay_ms > 0 {
                sleep_ms(opts.delay_ms);
            }

            let screen_index = match opts.command {
                Command::Screen { index } => Some(index),
                _ => None,
            };

            let mut backend = match create_backend() {
                Ok(b) => b,
                Err(code) => {
                    write_err_code(b"error: backend init failed: ", code);
                    return 1;
                }
            };

            let img = match backend.capture_screen(screen_index) {
                Ok(i) => i,
                Err(code) => {
                    write_err_code(b"error: capture failed: ", code);
                    return 1;
                }
            };

            let png = match backend.encode_png(&img, img.full_rect()) {
                Ok(p) => p,
                Err(code) => {
                    write_err_code(b"error: png encode failed: ", code);
                    return 1;
                }
            };

            if opts.raw_stdout {
                if let Err(code) = write_stdout(&png) {
                    write_err_code(b"error: stdout write failed: ", code);
                    return 1;
                }
            }

            if let Some(ref path) = opts.path {
                if let Err(code) = write_file_bytes(path, &png) {
                    write_err_code(b"error: file write failed: ", code);
                    return 1;
                }
            }

            if opts.clipboard {
                if let Err(code) = backend.copy_to_clipboard(&img, img.full_rect(), &png) {
                    write_err_code(b"error: clipboard failed: ", code);
                    return 1;
                }
            }

            if !opts.raw_stdout && opts.path.is_none() && !opts.clipboard {
                if let Err(code) = write_file_bytes("rustshot.png", &png) {
                    write_err_code(b"error: file write failed: ", code);
                    return 1;
                }
            }

            0
        }
    }
}

fn main() {
    let code = run();
    if code != 0 {
        std::process::exit(code);
    }
}

