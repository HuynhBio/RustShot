# RustShot — Agent Constraints

Mandatory rules for every task in this repository. Consult [EDIT.MD](EDIT.MD) when working on the integrated Editor and [command.md](command.md) when changing CLI flags or shortcuts.

## 1. Zero-Bloat Dependency Policy

- **Allowed external dependencies only:**
  - **Windows:** `windows-sys` with only the exact minimal features needed.
  - **Linux:** zero binding crates; declare minimal `extern "C"` items and load system libraries dynamically via `dlopen` (`libwayland-client.so.0`, `libX11.so.6`, `libXext.so.6`, `libXtst.so.6`, `libdbus-1.so.3`, `libxkbcommon.so.0`, `libpng16.so`, `libfreetype.so.6`, optional `libwebp.so.7`).
  - **CPU OCR (Windows & Linux):** dynamic `onnxruntime` loading only (`crates/shot-platform/src/ort.rs`), zero Rust ML crates.
- **Forbidden crates (never add):**
  - GUI / windowing / rendering: `egui`, `iced`, `slint`, `gpui`, `gtk-rs`, `tauri`, `winit`, `wgpu`, `pixels`, `softbuffer`, or any GUI framework.
  - Async / networking: `tokio`, `async-std`, `reqwest`, `ureq`, `hyper`, `rustls`.
  - Parsing / CLI / images / fonts: `serde`, `toml`, `clap`, `structopt`, `regex`, `image`, `png`, `jpeg-decoder`, `ab_glyph`, `fontdue`.

## 2. Crate Boundaries & Dual-Platform Discipline

- **`crates/shot-core`:** Strictly `#![no_std]` + `extern crate alloc`, `#![forbid(unsafe_code)]`, zero OS dependencies. Holds all platform-independent logic: `DrawCanvas` (`canvas.rs`), `AnnotationStore` (`annotation.rs`), `Rect`/`RawImage`, `DirtyRegion`, SDF 2D rasterizer (`raster.rs`), integer filters (`filter.rs`), vector toolbar/UI (`toolbar.rs`, `rec_ui.rs`, `settings_bar.rs`), `mouse_fx.rs`, `compositor.rs`, GIF LZW, `.ini` parser, and shortcuts.
- **`crates/shot-platform`:** Isolates 100% of OS-specific and `unsafe` code behind `#[cfg(windows)]` (`win32/`) and `#[cfg(target_os = "linux")]` (`linux/`) exposing `PlatformBackend`.
  - Wrap every OS resource (Win32 GDI/HWND/COM, X11 `Display*`/`XShmSegmentInfo`/`XGrabKeyboard`, Wayland handles, `fork`/`pipe` FDs) in an RAII `Drop` guard and annotate every `unsafe` block with a concise `// SAFETY:` invariant.
  - Never break compilation on the other OS: keep shared traits/types OS-agnostic and guard every platform import/call with `#[cfg(...)]`.
- **`crates/shot-app`:** Entry point, zero-dep CLI parser (`cli.rs`), AI model CLI (`ai_cmd.rs`), and pin window coordination.

## 3. No `fmt` Machinery in Release Paths

- Avoid `core::fmt` / `std::fmt` macros (`format!`, `println!`, `eprintln!`) in release code paths.
- Format numbers/text with small custom ASCII helpers (`shot_core::fmt_ascii`) and write directly to `stdout`/`stderr` via OS APIs or syscalls.

## 4. Hardware & Runtime Architecture

- **100% Event-Driven (`0.0%` idle CPU):** Sleep in `GetMessageW` (Windows) or `poll()` (Linux) when idle; never add a 60/144 Hz polling loop.
- **Single-Buffer + Dirty-Rect (`< 14 MB` at 1080p in Screenshot Overlay):** Keep one captured screen buffer (`RawImage`, BGRA8888 `Box<[u32]>`) and composite dimming/overlays on-the-fly over `DirtyRect` (Windows/X11 bounded ~512 KB scratch; Wayland `wl_shm` + `wp_viewporter`). In standalone **Editor** mode, bounded image undo snapshots (max 3–5 states) and pasted image layers are permitted and must be freed on exit.
- **On-Demand Execution (`0 MB` idle RAM):** No resident daemon; exit immediately after capture/save/copy (on Linux clipboard copy, encode PNG, drop `RawImage`, and `fork()` a `< 1 MB` clipboard-holder child).

## 5. Reuse-First & Anti-Duplication Policy

- **Inspect before writing:** Check `graphify-out/` or existing `shot-core` / `shot-platform` modules before implementing any tool, filter, widget, cursor helper, codec, text rasterizer, or OS helper.
- **Single source of truth across modes (Screenshot, Record, Editor, Pin):** Route all drawing state, hit-testing, transforms, text mini-toolbar, and tool shortcuts through `DrawCanvas` and shared `shot-core` engines — compose or parameterize instead of copy-pasting.
- **Promote instead of cloning platform helpers:** Widen existing private helpers (e.g., `ToolCursorCache`, `x11_cursor_glyph_for_kind`, XIM/XIC `Xutf8LookupString`, `decode_png`/`encode_png`, `rasterize_text_entry`) to `pub(crate)` or move them to a shared internal module instead of duplicating them.
- **Avoid over-coupling:** Parameterize minor differences (e.g., opaque frame vs. transparent overlay, 1:1 vs. zoomed viewport) with a lightweight parameter/enum; keep functions separate only when core responsibilities genuinely diverge.

## 6. Rust Performance & Binary-Size Rules (Hot Paths)

Apply strictly on **hot paths** (per-pixel loops, 30–60 FPS recording loops, `DirtyRect` repaints); keep one-shot cold paths (CLI parsing, `.ini` loading, window setup) clear and simple:

- **Zero-allocation hot paths:** Reuse persistent scratch buffers (`clear()` + `resize()`, `BlurScratch`, `frame_scratch`) and pre-size with `Vec::with_capacity` / `String::with_capacity`; never allocate or `.clone()` large buffers inside hot loops.
- **Borrow-first APIs:** Accept slices (`&[T]`, `&mut [T]`, `&str`) instead of owned `Vec<T>` / `String` when ownership is unnecessary.
- **Prevent monomorphization bloat & enable LLVM SIMD:** Prefer small `enum` modes or non-generic inner functions over generic wrappers around large renderers. Slice rows once outside inner pixel loops (`let row = &mut buf[off..off + w];`) for bounds-check elision and SIMD; use `saturating_*`, `checked_*`, `.clamp()`, or `.get()` instead of `.unwrap()`/`.expect(...)`.
- **Loop fusion & integer/LUT math:** Fuse multi-pass pixel work into a single cache-friendly pass where practical, avoid avoidable $O(n^2)$ scans, and prefer integer/fixed-point (`>> 8`, `>> 16`) and `[u8; 256]` LUTs over per-pixel `f32` trig/sqrt/divisions.

## 7. Bilingual (`EN`/`VI`) Consistency

- When adding or renaming UI labels, tooltips, shortcuts, or CLI flags, update both `Language::En` and `Language::Vi` in code and keep paired docs (`README.md`/`README.en.md`, `CHANGELOG.md`/`CHANGELOG.en.md`, `command.md`/`command.en.md`) in sync when documenting changes.

## 8. Verification, KPI Gate & Auto-Commit Workflow

- **Active KPI Ceiling:** `release-min` binary `<= 1024 KB` (`1 MB`), idle RAM `0 MB`, Screenshot 1080p RAM `< 14 MB`, idle CPU `0.0%`, cold start `< 15 ms`.
- Whenever a task is **fully complete** and modifies tracked files, automatically stage only the intended project files, create a concise conventional commit, and push to `origin main` without asking:
  - **Code/build changes (`.rs`, `Cargo.toml`, `.cargo/`, `scripts/`):** must pass all gates first — never commit or push failing/half-finished code:
    1. `cargo test --workspace`
    2. `cargo clippy --workspace --all-targets -- -W clippy::perf -D warnings`
    3. `cargo check-linux`
    4. `cargo build --profile release-min --target-dir target-min` (verify binary `<= 1024 KB`)
    5. `graphify update .` (keeps `graphify-out/` current; never stage `graphify-out/`)
  - **Docs-only changes (`.md`):** skip Rust rebuilds and commit/push directly.
- Never stage untracked local/agent artifacts (`.agents/`, `graphify-out/`, `Screenshots/desktop.ini`, scratch files) or unrelated working-tree changes.
- Skip commit/push for pure Q&A or read-only tasks.
