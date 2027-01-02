# RustShot — Agent Constraints

Mandatory rules for every task in this repository. Before designing or implementing any phase, read [rustshot.md](rustshot.md) for the full technical spec, build profiles, linker flags, core traits, and Phase 1–5 gates (if a `PLAN.md` exists, check its KPI gates as well).

## 1. Zero-Bloat Dependency Policy

- **Allowed external dependencies only:**
  - **Windows:** `windows-sys` with only the exact minimal features needed.
  - **Linux:** zero binding crates; declare minimal `extern "C"` items and load system libraries dynamically via `dlopen` (`libwayland-client.so.0`, `libX11.so.6`, `libXext.so.6`, `libpng16.so`, `libfreetype.so.6`).
- **Forbidden crates (never add):**
  - GUI / windowing / rendering: `egui`, `iced`, `slint`, `gpui`, `gtk-rs`, `tauri`, `winit`, `wgpu`, `pixels`, `softbuffer`, or any GUI framework.
  - Async / networking: `tokio`, `async-std`, `reqwest`, `ureq`, `hyper`, `rustls`.
  - Parsing / CLI / images / fonts: `serde`, `toml`, `clap`, `structopt`, `regex`, `image`, `png`, `jpeg-decoder`, `ab_glyph`, `fontdue`.

## 2. `shot-core` Isolation

- `crates/shot-core` must remain strictly `#![no_std]` + `extern crate alloc`, with `#![forbid(unsafe_code)]` and zero OS dependencies.
- Keep all platform-independent logic here: state, `Rect`, `RawImage`, flat `Vec<Annotation>` undo/redo, `DirtyRect`, 2D rasterizer, integer-only filters, vector toolbar, and `.ini` parser.

## 3. No `fmt` Machinery in Release Paths

- Avoid `core::fmt` / `std::fmt` macros (`format!`, `println!`, `eprintln!`) in release code paths to prevent tens of KB of binary bloat.
- Use small custom ASCII/integer formatting helpers and write directly to `stdout`/`stderr` via OS APIs or syscalls.

## 4. Hardware & Runtime Architecture

- **100% Event-Driven (`0.0%` idle CPU):** Sleep in `GetMessageW` (Windows) or `poll()` (Linux) when idle. Never introduce a 60/144Hz render or polling loop.
- **Single-Buffer + Dirty-Rect (`< 14 MB` at 1080p in Screenshot Overlay):** In Screenshot Overlay mode, keep exactly one captured screen buffer (`RawImage`, BGRA8888 `Box<[u32]>`); never clone the full framebuffer and composite dimming/overlays on-the-fly over `DirtyRect` (Windows/X11 bounded ~512 KB scratch buffer; Wayland `wl_shm` + `wp_viewporter` 1×1 dimmed surfaces). In standalone **Editor** mode, bounded image undo snapshots (max 3–5 states) and pasted image layers are permitted and must be freed on exit.
- **On-Demand Execution (`0 MB` idle RAM):** No resident background daemon. Exit immediately after capture/save/copy (on Linux clipboard copy, encode PNG, drop `RawImage`, and `fork()` a `< 1 MB` clipboard-holder child).

## 5. Dual-Platform Discipline

- Isolate 100% of OS-specific and `unsafe` code inside `crates/shot-platform` behind clean `#[cfg(windows)]` (`win32/`) and `#[cfg(target_os = "linux")]` (`linux/`) modules exposing the `PlatformBackend` trait.
- Never break compilation on the other OS: keep shared traits/types OS-agnostic and guard every platform import and call behind `#[cfg(...)]`.

## 6. Workspace Layout

```text
rustshot/
├── .cargo/config.toml        # Windows/Linux size-optimized linker flags
├── Cargo.toml                # Workspace root + release / release-min profiles
└── crates/
    ├── shot-core/            # #![no_std] + alloc, #![forbid(unsafe_code)], pure Rust
    ├── shot-platform/        # OS traits + #[cfg(windows)] win32/ & #[cfg(target_os = "linux")] linux/
    └── shot-app/             # Entry point, manual CLI parser, pin window
```

## 7. Phase Verification & KPI Gate

Every phase is incomplete until all of the following pass:

1. Build and tests pass cleanly (including verifying no cross-OS `cfg` breakage).
2. `release-min` binary size is measured and meets the active KPI ceiling:
   - **Active KPI Ceiling:** `release-min` binary `<= 1024 KB` (`1 MB`), idle RAM `0 MB`, Screenshot 1080p RAM `< 14 MB`, idle CPU `0.0%`, cold start `< 15 ms`.
   - *(Historical Phase 1–4 milestones: `< 150 KB`, `< 220 KB`, `< 340 KB`, `< 450 KB`.)*

## 8. Auto-Commit & Push Workflow

- Whenever a task is **fully complete** and modifies tracked files, automatically stage only the intended project files, create a concise conventional commit, and push to `origin main` without asking for confirmation:
  - **Code/build changes (`.rs`, `Cargo.toml`, `.cargo/`, `scripts/`):** must pass all verification gates first (`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -W clippy::perf -D warnings`, `cargo check-linux`, and `release-min` KPI build) — never commit or push half-finished/failing code.
  - **Docs-only changes (`.md`):** may skip Rust rebuilds and commit/push directly.
- Never stage untracked local/agent artifacts (such as `.agents/`, `graphify-out/`, `Screenshots/desktop.ini`, or temporary scratch files).
- Skip commit/push for pure Q&A or read-only tasks with no source/doc changes.

## 9. Reuse-First & Anti-Duplication Policy

- **Search before writing:** Before implementing any drawing tool, filter, UI widget, cursor helper, image codec, text rasterizer, or OS helper, inspect existing modules (`graphify-out/` or `crates/shot-core/src/`, `crates/shot-platform/src/`) to check whether it already exists.
- **Single source of truth across modes (Screenshot, Record, Editor, Pin):**
  - All drawing/annotation state, hit-testing, transforms, text mini-toolbar, and tool shortcuts must go through shared core engines (`shot-core`: `canvas.rs` `DrawCanvas`, `annotation.rs`, `raster.rs`, `filter.rs`, `toolbar.rs`, `mouse_fx.rs`, `compositor.rs`).
  - Never copy-paste a drawing tool, filter, color picker, or state machine into a second mode (`rec_ui.rs`, `editor.rs`, etc.). Embed `DrawCanvas` via composition or extract a shared function in `shot-core`.
- **Promote instead of cloning platform helpers:** If a platform helper already exists as private inside another file (e.g., `ToolCursorCache` in `win32/record.rs`, `x11_cursor_glyph_for_kind` in `linux/record.rs`, XIM/XIC `Xutf8LookupString` in `linux/overlay_x11.rs`, `decode_png`/`encode_png` in `win32/wic.rs` & `linux/png.rs`, `rasterize_text_entry` in `win32/text.rs` & `linux/freetype.rs`), widen its visibility to `pub(crate)` or move it to a shared internal helper rather than duplicating it.
- **Parameterize minor differences (without over-coupling):** When two modes share most logic and differ slightly (e.g., opaque background vs. transparent overlay, or 1:1 vs. zoomed viewport), add a lightweight parameter or enum mode instead of cloning; only keep functions separate when their core responsibilities genuinely diverge.

## 10. Rust Performance & Binary-Size Rules

Apply these rules strictly on **hot paths** (per-pixel loops, 30–60 FPS recording loops, `DirtyRect` repaints) while keeping one-shot cold paths (CLI parsing, `.ini` loading, window setup) clear and simple:

- **Zero-allocation hot paths:** Never allocate on the heap (`Vec::new`, `vec![]`, `.clone()`, `.collect()`) inside per-pixel loops, 30–60 FPS recording loops, or `DirtyRect` repaint handlers. Always reuse persistent scratch buffers (`clear()` + `resize()`, `BlurScratch`, `frame_scratch`) and pre-size with `Vec::with_capacity` / `String::with_capacity` when length is known.
- **Borrow-first APIs:** Accept slices (`&[T]`, `&mut [T]`, `&str`) instead of owned `Vec<T>` / `String` whenever ownership is not required. Never `.clone()` large image buffers (`RawImage`) unnecessarily.
- **Prevent monomorphization bloat & enable LLVM SIMD:**
  - Avoid generic `<T>` / `impl Fn` wrappers around large pixel-rendering routines (which duplicate machine code per instantiation); prefer a small `enum` mode or a non-generic inner function.
  - Slice rows once outside inner pixel loops (`let row = &mut buf[off..off + w];`) so LLVM elides per-pixel bounds checks and auto-vectorizes (SIMD). Avoid `.unwrap()` / `.expect("...")` with verbose panic strings in release hot paths; prefer `saturating_*`, `checked_*`, `.clamp()`, or `.get()`.
- **Loop fusion & algorithmic discipline:** Fuse multi-pass operations over the same pixel buffer into a single cache-friendly pass where practical (e.g. fused 2-row `bgra_to_nv12`), and avoid avoidable $O(n^2)$ nested scans.
- **Integer, fixed-point & LUT pixel math:** In hot pixel loops, prefer integer / fixed-point arithmetic (`>> 8`, `>> 16`) and precomputed lookup tables (`[u8; 256]`) over repeated per-pixel floating-point `sqrt`, `sin`/`cos`, or divisions.



