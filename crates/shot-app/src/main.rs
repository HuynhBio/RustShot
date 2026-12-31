//! RustShot entry point (Phase 1 CLI capture + Phase 2 interactive overlay).
//!
//! Avoids `std::fmt` / `println!` / `eprintln!` completely to keep binary size minimal.

mod cli;

use cli::{parse_args, CliOptions, Command, USAGE_BYTES};
use shot_core::fmt_ascii::format_i32;
use shot_core::raster::bake_annotations_for_export;
use shot_core::{AppState, OverlayAction, OverlayConfig, RawImage, Rect};
use shot_platform::io::{sleep_ms, write_file_bytes, write_stderr, write_stdout};
use shot_platform::{create_backend, init_dpi_awareness, PlatformBackend};

fn write_err_code(prefix: &[u8], code: i32) {
    let mut num_buf = [0u8; 12];
    let num = format_i32(code, &mut num_buf);
    let _ = write_stderr(prefix);
    let _ = write_stderr(num);
    let _ = write_stderr(b"\n");
}

fn last_region_path() -> String {
    #[cfg(windows)]
    {
        if let Ok(mut tmp) = std::env::var("TEMP") {
            if !tmp.ends_with('\\') && !tmp.ends_with('/') {
                tmp.push('\\');
            }
            tmp.push_str("rustshot.last");
            return tmp;
        }
        String::from("rustshot.last")
    }
    #[cfg(not(windows))]
    {
        String::from("/tmp/rustshot.last")
    }
}

fn load_last_region() -> Option<Rect> {
    let data = std::fs::read(last_region_path()).ok()?;
    if data.len() != 16 {
        return None;
    }
    let x = i32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let y = i32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let w = u32::from_le_bytes([data[8], data[9], data[10], data[11]]);
    let h = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
    let r = Rect::new(x, y, w, h);
    if r.is_empty() { None } else { Some(r) }
}

fn save_last_region(r: Rect) {
    let mut buf = [0u8; 16];
    buf[0..4].copy_from_slice(&r.x.to_le_bytes());
    buf[4..8].copy_from_slice(&r.y.to_le_bytes());
    buf[8..12].copy_from_slice(&r.w.to_le_bytes());
    buf[12..16].copy_from_slice(&r.h.to_le_bytes());
    let _ = write_file_bytes(&last_region_path(), &buf);
}

fn export_capture(
    backend: &impl PlatformBackend,
    img: &RawImage,
    crop: Rect,
    opts: &CliOptions,
    force_clipboard: bool,
) -> i32 {
    let png = match backend.encode_png(img, crop) {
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

    if opts.clipboard || force_clipboard {
        if let Err(code) = backend.copy_to_clipboard(img, crop, &png) {
            write_err_code(b"error: clipboard failed: ", code);
            return 1;
        }
    }

    if !opts.raw_stdout && opts.path.is_none() && !opts.clipboard && !force_clipboard {
        if let Err(code) = write_file_bytes("rustshot.png", &png) {
            write_err_code(b"error: file write failed: ", code);
            return 1;
        }
    }

    0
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

    if opts.command == Command::Help {
        let _ = write_stdout(USAGE_BYTES);
        return 0;
    }

    if opts.delay_ms > 0 {
        sleep_ms(opts.delay_ms);
    }

    let mut backend = match create_backend() {
        Ok(b) => b,
        Err(code) => {
            write_err_code(b"error: backend init failed: ", code);
            return 1;
        }
    };

    match opts.command {
        Command::Help => 0,
        Command::Gui => {
            let bg = match backend.capture_screen(None) {
                Ok(i) => i,
                Err(code) => {
                    write_err_code(b"error: capture failed: ", code);
                    return 1;
                }
            };

            let cfg = OverlayConfig {
                accept_on_select: opts.accept_on_select,
                accept_as_copy: opts.clipboard,
                last_region: if opts.last_region {
                    load_last_region()
                } else {
                    None
                },
            };
            let mut state = AppState::with_config(cfg, bg.width, bg.height);

            let action = match backend.run_overlay(&bg, &mut state) {
                Ok(a) => a,
                Err(code) => {
                    write_err_code(b"error: overlay failed: ", code);
                    return 1;
                }
            };

            if let Some(last) = state.config.last_region {
                save_last_region(last);
            }

            match action {
                OverlayAction::Cancel => 0,
                OverlayAction::Save(rect) => {
                    if state.store.is_empty() {
                        export_capture(&backend, &bg, rect, &opts, false)
                    } else {
                        let baked = bake_annotations_for_export(&bg, rect, &state.store);
                        export_capture(&backend, &baked, baked.full_rect(), &opts, false)
                    }
                }
                OverlayAction::Copy(rect) => {
                    if state.store.is_empty() {
                        export_capture(&backend, &bg, rect, &opts, true)
                    } else {
                        let baked = bake_annotations_for_export(&bg, rect, &state.store);
                        export_capture(&backend, &baked, baked.full_rect(), &opts, true)
                    }
                }
                OverlayAction::Pin(_rect) => {
                    let _ = write_stderr(b"pin window is implemented in Phase 4\n");
                    1
                }
            }
        }
        Command::Full | Command::Screen { .. } => {
            let screen_index = match opts.command {
                Command::Screen { index } => Some(index),
                _ => None,
            };

            let img = match backend.capture_screen(screen_index) {
                Ok(i) => i,
                Err(code) => {
                    write_err_code(b"error: capture failed: ", code);
                    return 1;
                }
            };

            export_capture(&backend, &img, img.full_rect(), &opts, false)
        }
    }
}

fn main() {
    let code = run();
    if code != 0 {
        std::process::exit(code);
    }
}
