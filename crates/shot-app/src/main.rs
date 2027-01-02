#![cfg_attr(windows, windows_subsystem = "windows")]

//! RustShot entry point (Phase 1–4: CLI, Overlay, Annotations, Clipboard, Pin, Imgur, INI).
//!
//! Avoids `std::fmt` / `println!` / `eprintln!` completely to keep binary size minimal.

mod ai_cmd;
mod cli;
mod pin;

use cli::{parse_args, usage_bytes, CliOptions, Command, VERSION_BYTES};
use shot_core::filter::detect_window_rects;
use shot_core::fmt_ascii::format_i32;
use shot_core::ini::{format_timestamp_filename, AppConfig};
use shot_core::raster::bake_export_with_mask_algo;
use shot_core::rec_ui::RecordFormat;
use shot_core::{AppState, DefaultCaptureMode, OverlayAction, OverlayConfig, RawImage, Rect};
use shot_platform::io::{sleep_ms, write_file_bytes, write_stderr, write_stdout};
use shot_platform::{create_backend, init_dpi_awareness, PlatformBackend};

fn write_err_code(prefix: &[u8], code: i32) {
    let mut num_buf = [0u8; 12];
    let num = format_i32(code, &mut num_buf);
    let _ = write_stderr(prefix);
    let _ = write_stderr(num);
    let _ = write_stderr(b"\n");
}

fn exe_dir() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?;
    Some(parent.to_string_lossy().into_owned())
}

fn join_path(dir: &str, file: &str) -> String {
    if dir.is_empty() {
        return String::from(file);
    }
    let mut out = String::with_capacity(dir.len() + file.len() + 1);
    out.push_str(dir);
    if !out.ends_with('\\') && !out.ends_with('/') {
        #[cfg(windows)]
        out.push('\\');
        #[cfg(not(windows))]
        out.push('/');
    }
    out.push_str(file);
    out
}

fn save_app_config(cfg: &AppConfig) -> Result<(), i32> {
    let text = cfg.to_ini_string();
    if let Some(dir) = exe_dir() {
        let portable_ini = join_path(&dir, "rustshot.ini");
        if write_file_bytes(&portable_ini, text.as_bytes()).is_ok() {
            return Ok(());
        }
    }
    write_file_bytes("rustshot.ini", text.as_bytes())
}

fn load_app_config() -> AppConfig {
    if let Some(dir) = exe_dir() {
        let portable_ini = join_path(&dir, "rustshot.ini");
        if let Ok(text) = std::fs::read_to_string(&portable_ini) {
            return AppConfig::parse(&text);
        }
    }
    if let Ok(text) = std::fs::read_to_string("rustshot.ini") {
        return AppConfig::parse(&text);
    }
    AppConfig::default()
}

fn last_region_path(cfg: &AppConfig) -> String {
    if cfg.portable {
        if let Some(dir) = exe_dir() {
            return join_path(&dir, "rustshot.last");
        }
    }
    #[cfg(windows)]
    {
        if let Ok(tmp) = std::env::var("TEMP") {
            return join_path(&tmp, "rustshot.last");
        }
        String::from("rustshot.last")
    }
    #[cfg(not(windows))]
    {
        String::from("/tmp/rustshot.last")
    }
}

fn history_file_path(cfg: &AppConfig) -> String {
    if cfg.portable {
        if let Some(dir) = exe_dir() {
            return join_path(&dir, "rustshot_history.txt");
        }
    }
    join_path(&cfg.save_dir, "rustshot_history.txt")
}

fn append_history_line(cfg: &AppConfig, line: &str) {
    use std::io::Write;
    let path = history_file_path(cfg);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
        let _ = f.write_all(b"\n");
    }
}

fn load_last_region(cfg: &AppConfig) -> Option<Rect> {
    let data = std::fs::read(last_region_path(cfg)).ok()?;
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

fn save_last_region(cfg: &AppConfig, r: Rect) {
    let mut buf = [0u8; 16];
    buf[0..4].copy_from_slice(&r.x.to_le_bytes());
    buf[4..8].copy_from_slice(&r.y.to_le_bytes());
    buf[8..12].copy_from_slice(&r.w.to_le_bytes());
    buf[12..16].copy_from_slice(&r.h.to_le_bytes());
    let _ = write_file_bytes(&last_region_path(cfg), &buf);
}

fn resolve_save_dir(cfg: &AppConfig) -> String {
    if !cfg.save_dir.is_empty() {
        let _ = std::fs::create_dir_all(&cfg.save_dir);
        return cfg.save_dir.clone();
    }
    #[cfg(windows)]
    {
        if let Ok(home) = std::env::var("USERPROFILE") {
            let pics = join_path(&home, "Pictures");
            if std::path::Path::new(&pics).is_dir() {
                return pics;
            }
            return home;
        }
        String::new()
    }
    #[cfg(not(windows))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let pics = join_path(&home, "Pictures");
            if std::path::Path::new(&pics).is_dir() {
                return pics;
            }
            return home;
        }
        String::new()
    }
}

fn auto_save_path(backend: &impl PlatformBackend, cfg: &AppConfig) -> String {
    let (y, mo, d, h, mi, s) = backend.local_timestamp();
    let name = format_timestamp_filename(y, mo, d, h, mi, s);
    join_path(&resolve_save_dir(cfg), &name)
}

fn export_capture(
    backend: &impl PlatformBackend,
    img: RawImage,
    crop: Rect,
    opts: &CliOptions,
    cfg: &AppConfig,
    force_clipboard: bool,
) -> i32 {
    let png = match backend.encode_png(&img, crop) {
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
        #[cfg(target_os = "linux")]
        {
            // Release full-screen `RawImage` BEFORE `fork()` so clipboard holder stays < 1 MB RAM.
            drop(img);
            if let Err(code) = backend.copy_png_bytes_to_clipboard(&png) {
                write_err_code(b"error: clipboard failed: ", code);
                return 1;
            }
            return 0;
        }
        #[cfg(not(target_os = "linux"))]
        {
            if let Err(code) = backend.copy_to_clipboard(&img, crop, &png) {
                write_err_code(b"error: clipboard failed: ", code);
                return 1;
            }
            return 0;
        }
    }

    if !opts.raw_stdout && opts.path.is_none() {
        let out_path = auto_save_path(backend, cfg);
        if let Err(code) = write_file_bytes(&out_path, &png) {
            write_err_code(b"error: file write failed: ", code);
            return 1;
        }
        let _ = write_stdout(out_path.as_bytes());
        let _ = write_stdout(b"\n");
    }

    0
}

fn run() -> i32 {
    // Parse CLI arguments BEFORE touching DPI/disk config so `--version` / invalid args
    // exit in minimal time with zero unnecessary filesystem I/O.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = match parse_args(&args) {
        Ok(o) => o,
        Err(e) => {
            let _ = write_stderr(e.as_bytes());
            return 2;
        }
    };

    if opts.command == Command::Version {
        let _ = write_stdout(VERSION_BYTES);
        return 0;
    }

    init_dpi_awareness();
    let cfg = load_app_config();
    let active_lang = opts.language.unwrap_or(cfg.language);

    if opts.command == Command::Help {
        let _ = write_stdout(usage_bytes(active_lang));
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

    let effective_cmd = match opts.command {
        Command::Default => match cfg.default_mode {
            DefaultCaptureMode::Region => Command::Gui,
            DefaultCaptureMode::Fullscreen => Command::Full,
            DefaultCaptureMode::Window => Command::Window,
        },
        Command::Gui => {
            // Explicit `gui` / `--gui`: open the ultra-compact Mode Picker Bar (`theme-gui.md`).
            let mut mode_cfg = cfg.clone();
            mode_cfg.language = active_lang;
            match backend.run_mode_picker(&mut mode_cfg) {
                Ok(Some(mode)) => {
                    // Let compositor finish unmapping Mode Picker & restoring window focus.
                    sleep_ms(180);
                    match mode {
                        DefaultCaptureMode::Region => Command::Gui,
                        DefaultCaptureMode::Fullscreen => Command::Full,
                        DefaultCaptureMode::Window => Command::Window,
                    }
                }
                Ok(None) => return 0,
                Err(code) => {
                    write_err_code(b"error: mode picker failed: ", code);
                    return 1;
                }
            }
        }
        other => other,
    };

    match effective_cmd {
        Command::Help | Command::Version | Command::Default => 0,
        Command::Settings => {
            let mut edit_cfg = cfg.clone();
            edit_cfg.language = active_lang;
            match backend.run_settings_dialog(&mut edit_cfg) {
                Ok(true) => {
                    if let Err(code) = save_app_config(&edit_cfg) {
                        write_err_code(b"error: save config failed: ", code);
                        return 1;
                    }
                    // When AI is enabled in Settings, automatically download any missing runtime/models
                    // for the chosen AI profile (`lite` / `standard` / `multilingual`).
                    if edit_cfg.ai.enabled {
                        let _ = ai_cmd::ensure_ai_models_installed(&backend, &edit_cfg);
                    }
                    0
                }
                Ok(false) => 0,
                Err(code) => {
                    write_err_code(b"error: settings dialog failed: ", code);
                    1
                }
            }
        }
        Command::Shortcuts => {
            let mut edit_cfg = cfg.clone();
            edit_cfg.language = active_lang;
            match backend.run_shortcuts_dialog(&mut edit_cfg) {
                Ok(true) => {
                    if let Err(code) = save_app_config(&edit_cfg) {
                        write_err_code(b"error: save config failed: ", code);
                        return 1;
                    }
                    0
                }
                Ok(false) => 0,
                Err(code) => {
                    write_err_code(b"error: shortcuts dialog failed: ", code);
                    1
                }
            }
        }
        Command::Ai(action) => ai_cmd::run_ai_command(&backend, action, &cfg),
        Command::Gui => {
            // Enumerate visible windows BEFORE opening the overlay so hover-to-select snaps cleanly.
            let raw_windows = backend.enumerate_windows();
            let bg = match backend.capture_screen(None) {
                Ok(i) => i,
                Err(code) => {
                    write_err_code(b"error: capture failed: ", code);
                    return 1;
                }
            };
            let full_local = bg.full_rect();
            let mut local_windows: Vec<Rect> = raw_windows
                .into_iter()
                .filter_map(|r| {
                    Rect::new(r.x - bg.origin_x, r.y - bg.origin_y, r.w, r.h).intersect(full_local)
                })
                .collect();
            if local_windows.is_empty() {
                local_windows = detect_window_rects(&bg);
            }

            let ovl_cfg = OverlayConfig {
                accept_on_select: opts.accept_on_select || cfg.accept_on_select,
                accept_as_copy: opts.clipboard,
                last_region: if opts.last_region {
                    load_last_region(&cfg)
                } else {
                    None
                },
                dim_alpha: cfg.dim_alpha,
                hidden_buttons_mask: cfg.hidden_buttons_mask,
                enter_uploads: cfg.enter_uploads,
                language: active_lang,
            };
            let mut state = AppState::with_config(ovl_cfg, bg.width, bg.height);
            state.shortcuts = cfg.shortcuts.clone();
            state.ai_config = cfg.ai.clone();
            state.set_window_rects(local_windows);
            state.active_color = cfg.default_color;
            state.thickness = cfg.default_thickness;
            state.text_font_size = cfg.default_font_size;
            state.text_font_family = cfg.default_font;

            let action = match backend.run_overlay(&bg, &mut state) {
                Ok(a) => a,
                Err(code) => {
                    write_err_code(b"error: overlay failed: ", code);
                    return 1;
                }
            };

            if let Some(last) = state.config.last_region {
                save_last_region(&cfg, last);
            }

            let cached_mask = |rect: Rect| -> Option<&shot_core::filter::BgRemoveMask> {
                if state.bg_remove_mode.is_active() && state.bg_remove_cache_rect == Some(rect) {
                    Some(&state.bg_remove_mask)
                } else {
                    None
                }
            };

            let bg_algo = state.ai_config.bg_engine.non_ai_algo();

            match action {
                OverlayAction::Cancel => 0,
                OverlayAction::Save(rect) => {
                    if state.store.is_empty() && !state.bg_remove_mode.is_active() {
                        export_capture(&backend, bg, rect, &opts, &cfg, false)
                    } else {
                        let baked = bake_export_with_mask_algo(
                            &bg,
                            rect,
                            &state.store,
                            state.bg_remove_mode,
                            state.bg_remove_tolerance,
                            bg_algo,
                            cached_mask(rect),
                        );
                        drop(bg);
                        let full = baked.full_rect();
                        export_capture(&backend, baked, full, &opts, &cfg, false)
                    }
                }
                OverlayAction::SaveAs(rect) => {
                    let (y, mo, d, h, mi, s) = backend.local_timestamp();
                    let default_name = format_timestamp_filename(y, mo, d, h, mi, s);
                    let default_dir = resolve_save_dir(&cfg);
                    let chosen = match backend.pick_save_as_path(&default_name, &default_dir) {
                        Ok(Some(p)) => p,
                        Ok(None) => return 0,
                        Err(_) => auto_save_path(&backend, &cfg),
                    };
                    let mut save_opts = opts.clone();
                    save_opts.path = Some(chosen);
                    save_opts.clipboard = false;
                    save_opts.raw_stdout = false;
                    if state.store.is_empty() && !state.bg_remove_mode.is_active() {
                        export_capture(&backend, bg, rect, &save_opts, &cfg, false)
                    } else {
                        let baked = bake_export_with_mask_algo(
                            &bg,
                            rect,
                            &state.store,
                            state.bg_remove_mode,
                            state.bg_remove_tolerance,
                            bg_algo,
                            cached_mask(rect),
                        );
                        drop(bg);
                        let full = baked.full_rect();
                        export_capture(&backend, baked, full, &save_opts, &cfg, false)
                    }
                }
                OverlayAction::Copy(rect) => {
                    if state.store.is_empty() && !state.bg_remove_mode.is_active() {
                        export_capture(&backend, bg, rect, &opts, &cfg, true)
                    } else {
                        let baked = bake_export_with_mask_algo(
                            &bg,
                            rect,
                            &state.store,
                            state.bg_remove_mode,
                            state.bg_remove_tolerance,
                            bg_algo,
                            cached_mask(rect),
                        );
                        drop(bg);
                        let full = baked.full_rect();
                        export_capture(&backend, baked, full, &opts, &cfg, true)
                    }
                }
                OverlayAction::Pin(rect) => {
                    if let Err(code) = pin::open_pinned_region(
                        &backend,
                        bg,
                        rect,
                        &state.store,
                        state.bg_remove_mode,
                        state.bg_remove_tolerance,
                        bg_algo,
                        cached_mask(rect),
                    ) {
                        write_err_code(b"error: pin window failed: ", code);
                        return 1;
                    }
                    0
                }
                OverlayAction::Record(rect) => {
                    let virt = Rect::new(
                        bg.origin_x + rect.x,
                        bg.origin_y + rect.y,
                        rect.w,
                        rect.h,
                    );
                    let canvas_size = (bg.width, bg.height);
                    // Free frozen full-screen screenshot BEFORE recording starts.
                    drop(bg);
                    let (base_no_ext, init_fmt) = if let Some(ref p) = opts.path {
                        if let Some(stem) = p.strip_suffix(".gif").or_else(|| p.strip_suffix(".GIF")) {
                            (String::from(stem), RecordFormat::Gif)
                        } else if let Some(stem) = p.strip_suffix(".mp4").or_else(|| p.strip_suffix(".MP4")) {
                            (String::from(stem), RecordFormat::Mp4)
                        } else {
                            (p.clone(), RecordFormat::Mp4)
                        }
                    } else {
                        let (y, mo, d, h, mi, s) = backend.local_timestamp();
                        let name_png = format_timestamp_filename(y, mo, d, h, mi, s);
                        let stem = name_png.strip_suffix(".png").unwrap_or(&name_png);
                        (join_path(&resolve_save_dir(&cfg), stem), RecordFormat::Mp4)
                    };
                    match backend.run_recording_session(
                        virt,
                        canvas_size,
                        &base_no_ext,
                        init_fmt,
                        init_fmt.default_fps(),
                    ) {
                        Ok(Some(saved_path)) => {
                            if opts.clipboard {
                                let _ = backend.copy_text_to_clipboard(&saved_path);
                            }
                            let _ = write_stdout(saved_path.as_bytes());
                            let _ = write_stdout(b"\n");
                            0
                        }
                        Ok(None) => 0,
                        Err(code) => {
                            write_err_code(b"error: recording failed: ", code);
                            1
                        }
                    }
                }
                OverlayAction::Scroll(rect) => {
                    let virt = Rect::new(
                        bg.origin_x + rect.x,
                        bg.origin_y + rect.y,
                        rect.w,
                        rect.h,
                    );
                    let canvas_size = (bg.width, bg.height);
                    // Free frozen screenshot BEFORE scrolling capture starts.
                    drop(bg);
                    match backend.run_scroll_capture(virt, canvas_size) {
                        Ok(Some(stitched)) => {
                            let full = stitched.full_rect();
                            export_capture(&backend, stitched, full, &opts, &cfg, opts.clipboard)
                        }
                        Ok(None) => 0,
                        Err(code) => {
                            write_err_code(b"error: scroll capture failed: ", code);
                            1
                        }
                    }
                }
                OverlayAction::Ocr { rect, preview } => {
                    let ocr_res = backend.recognize_text(&bg, rect, &cfg.ai);
                    drop(bg);
                    match ocr_res {
                        Ok(text) => {
                            if preview {
                                let dir = resolve_save_dir(&cfg);
                                let _ = backend.run_ocr_preview_dialog(&text, &dir, active_lang);
                            } else if !text.is_empty() {
                                let _ = backend.copy_text_to_clipboard(&text);
                                let _ = write_stdout(text.as_bytes());
                                let _ = write_stdout(b"\n");
                            }
                            0
                        }
                        Err(code) => {
                            write_err_code(
                                b"error: ocr failed (run `RustShot ai install` for ONNX models): ",
                                code,
                            );
                            1
                        }
                    }
                }
                OverlayAction::Upload(rect) => {
                    let png = if state.store.is_empty() && !state.bg_remove_mode.is_active() {
                        backend.encode_png(&bg, rect)
                    } else {
                        let baked = bake_export_with_mask_algo(
                            &bg,
                            rect,
                            &state.store,
                            state.bg_remove_mode,
                            state.bg_remove_tolerance,
                            bg_algo,
                            cached_mask(rect),
                        );
                        backend.encode_png(&baked, baked.full_rect())
                    };
                    drop(bg);
                    let png = match png {
                        Ok(p) => p,
                        Err(code) => {
                            write_err_code(b"error: png encode failed: ", code);
                            return 1;
                        }
                    };
                    let client_id = if cfg.imgur_client_id.is_empty() {
                        "546c25a59c58ad7"
                    } else {
                        &cfg.imgur_client_id
                    };
                    match backend.upload_imgur(&png, client_id) {
                        Ok(url) => {
                            let _ = backend.copy_text_to_clipboard(&url);
                            append_history_line(&cfg, &url);
                            let _ = write_stdout(url.as_bytes());
                            let _ = write_stdout(b"\n");
                            0
                        }
                        Err(code) => {
                            write_err_code(b"error: imgur upload failed: ", code);
                            1
                        }
                    }
                }
                OverlayAction::OpenExternal(rect) => {
                    let png = if state.store.is_empty() && !state.bg_remove_mode.is_active() {
                        backend.encode_png(&bg, rect)
                    } else {
                        let baked = bake_export_with_mask_algo(
                            &bg,
                            rect,
                            &state.store,
                            state.bg_remove_mode,
                            state.bg_remove_tolerance,
                            bg_algo,
                            cached_mask(rect),
                        );
                        backend.encode_png(&baked, baked.full_rect())
                    };
                    drop(bg);
                    let png = match png {
                        Ok(p) => p,
                        Err(code) => {
                            write_err_code(b"error: png encode failed: ", code);
                            return 1;
                        }
                    };
                    let path = opts
                        .path
                        .clone()
                        .unwrap_or_else(|| auto_save_path(&backend, &cfg));
                    if let Err(code) = write_file_bytes(&path, &png) {
                        write_err_code(b"error: file write failed: ", code);
                        return 1;
                    }
                    if let Err(code) = backend.open_external(&path) {
                        write_err_code(b"error: open external failed: ", code);
                        return 1;
                    }
                    0
                }
            }
        }
        Command::Window => {
            match backend.capture_window_direct() {
                Ok(Some(img)) => {
                    let full = img.full_rect();
                    return export_capture(&backend, img, full, &opts, &cfg, false);
                }
                Err(code) if code == shot_core::err::ERR_CANCELLED => return 0,
                Err(code) if code == shot_core::err::ERR_UNSUPPORTED => {
                    // On Wayland DEs/WMs without a native click-to-pick window D-Bus call
                    // (Hyprland, Sway, KDE, GNOME), open RustShot's own 1-click hover-to-snap
                    // overlay so the user picks the target window directly (zero OS dialog).
                    let raw_windows = backend.enumerate_windows();
                    let bg = match backend.capture_screen(None) {
                        Ok(i) => i,
                        Err(c) => {
                            write_err_code(b"error: capture failed: ", c);
                            return 1;
                        }
                    };
                    let full_local = bg.full_rect();
                    let mut local_windows: Vec<Rect> = raw_windows
                        .into_iter()
                        .filter_map(|r| {
                            Rect::new(r.x - bg.origin_x, r.y - bg.origin_y, r.w, r.h)
                                .intersect(full_local)
                        })
                        .collect();
                    if local_windows.is_empty() {
                        local_windows = detect_window_rects(&bg);
                    }
                    let ovl_cfg = OverlayConfig {
                        accept_on_select: true,
                        accept_as_copy: opts.clipboard,
                        last_region: None,
                        dim_alpha: cfg.dim_alpha,
                        hidden_buttons_mask: cfg.hidden_buttons_mask,
                        enter_uploads: cfg.enter_uploads,
                        language: active_lang,
                    };
                    let mut state = AppState::with_config(ovl_cfg, bg.width, bg.height);
                    state.set_window_rects(local_windows);
                    return match backend.run_overlay(&bg, &mut state) {
                        Ok(OverlayAction::Save(r)) => {
                            export_capture(&backend, bg, r, &opts, &cfg, false)
                        }
                        Ok(OverlayAction::Copy(r)) => {
                            export_capture(&backend, bg, r, &opts, &cfg, true)
                        }
                        Ok(OverlayAction::Cancel) => 0,
                        Ok(_) => 0,
                        Err(c) => {
                            write_err_code(b"error: overlay failed: ", c);
                            1
                        }
                    };
                }
                Ok(None) | Err(_) => {}
            }
            let active = backend.active_window_rect();
            let img = match backend.capture_screen(None) {
                Ok(i) => i,
                Err(code) => {
                    write_err_code(b"error: capture failed: ", code);
                    return 1;
                }
            };
            let full = img.full_rect();
            let crop = active
                .and_then(|r| {
                    Rect::new(r.x - img.origin_x, r.y - img.origin_y, r.w, r.h).intersect(full)
                })
                .unwrap_or(full);
            export_capture(&backend, img, crop, &opts, &cfg, false)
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
            let full = img.full_rect();
            export_capture(&backend, img, full, &opts, &cfg, false)
        }
    }
}

fn main() {
    let code = run();
    if code != 0 {
        std::process::exit(code);
    }
}
