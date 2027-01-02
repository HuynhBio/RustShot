# Changelog

> **Language:** [Tiếng Việt](CHANGELOG.md) | **English**

All notable changes to **RustShot** are documented in this file following [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

---

## [Unreleased]

### Added
- **Freehand Blur Brush (`ToolKind::Blur`):** Smooth 2-pass separable box blur brush with analytical SDF mask (`Shift+B`, `--tool blur-brush`), shared across Screenshot and Record modes.
- **Auto Shaft Gap for Center Captions (`<--- text --->`) & Double-Headed Arrows (`<--->`):** Placing a caption at **`MID`** (or dragging it onto the shaft) on `Line`, `Arrow`, or `Dimension` automatically splits the shaft cleanly around the text at any angle and stroke style; `Arrow`'s Style Picker adds a single-head (`--->`) vs double-head (`<--->`) toggle.
- **Linux X11 32-bit ARGB Live Overlay (`X11LiveOverlay`) & Real Live Blur:** Displays live annotations, Mouse FX, and real on-screen `Pixelate` / `Blur` while recording on both Windows (`UpdateLayeredWindow` + custom SDF tool cursors) and Linux X11 (from a clean desktop snapshot matching Screenshot mode).
- **Explicit `Select` Mode & Cursor Priority in Record:** Dedicated sky-blue `#38BDF8` `Select` button + `SELECT` badge with strict priority order: `Active Drawing Tool > Large Cursor FX > Select`.
- **Default `output/` Save Directory:** When `save_dir` in `rustshot.ini` is empty, captures and recordings save to `<exe_dir>/output/` (falling back to `~/Pictures` / `%USERPROFILE%\Pictures`).
- **`--fresh` / `-Fresh` Build Option:** `scripts/build.sh --fresh` and `scripts/build.ps1 -Fresh` automatically `git fetch` & `git pull --ff-only` before building.
- **Integrated Image Editor Design ([EDIT.MD](EDIT.MD)):** 5-phase architecture and roadmap for the built-in RustShot Editor reusing `DrawCanvas`.

### Changed
- **Unified `DrawCanvas` Core (`crates/shot-core/src/canvas.rs`):** Consolidated all 15 drawing tools 1:1 between Screenshot and Record (removing >1,100 duplicated lines), bringing `Shift` 45°/15° angle & rotation snapping, context-sensitive dynamic cursors, the floating Text Edit mini-toolbar (`Font | POS | B | I | Color`), arrow-key text nudging (`±2px` / `Shift ±10px`), and single-key tool shortcuts to Record on both Windows and Linux.
- **Shared Blur & Pixelate Engine:** Unified Screenshot and Record onto `apply_pixelate_band_from_slice` and `draw_blur_brush_from_bg_slice` (eliminating double-premultiplication and dark edge fringes on transparent overlays).
- **Redesigned Settings Card (`--settings`):** Reorganized into 3 clean sections with a dedicated **Shortcuts (37)...** footer button.

### Fixed
- **Continuous 360° Caption Orbit:** Fixed manually dragged shape captions jumping 180° when rotating the parent shape past `±90°` by separating the continuous 360° position frame from the upright `(-90°, +90°]` glyph angle and eliminating cumulative drag rounding drift.
- **Linux X11 Record Keyboard Focus:** Automatically acquires `XGrabKeyboard` while Live Draw is active (and releases via `XUngrabKeyboard` immediately when disabled/exiting) with `XLookupString` shifted text input so caption typing no longer leaks into the launching terminal.
- **Linux X11 Recording & Window Capture Stability (Debian GNOME X11):**
  - Fixed `BadShmSeg (X_ShmGetImage)` by heap-boxing `Box<XShmSegmentInfo>`.
  - Eliminated FFmpeg 2-pipe freeze & `packet size 65536 < expected frame_size` via single-pipe video-only mode when audio is muted, `-probesize 32 -analyzeduration 0`, 1 MB pipe buffers, and non-blocking `poll(POLLOUT)` writes.
  - Restored interactive hover-to-snap window selection on Windows, Wayland, and Linux X11 (EWMH `_NET_CLIENT_LIST_STACKING` + `_GTK_FRAME_EXTENTS` shadow stripping).
- **Dirty-Rect Blur Invariance:** Eliminated cursor hover seam artifacts over `Pixelate` and overlapping `Blur` brush strokes.

---

## [0.1.0] - 2027-01-01

Initial release of **RustShot** — an ultra-lightweight, cross-platform (**Windows & Linux**) screenshot, visual annotation, and screen recording tool built under a strict Zero-Bloat architecture (`< 1 MB` `release-min` binary, `0 MB` idle RAM, `0.0%` idle CPU).

### Added

#### Screen Capture, CLI & Export
- **Cross-platform & multi-monitor capture:**
  - Windows: DXGI Desktop Duplication (with BitBlt fallback) and WIC (`windowscodecs.dll`) PNG encoding/decoding.
  - Linux: dynamic `dlopen` backends for Wayland (`zwlr_screencopy`, `org.cinnamon.Screenshot`, KDE `spectacle`, and `org.freedesktop.portal.Screenshot` via `libdbus-1.so.3`), X11 (`XShmGetImage` / `XGetImage`), and `libpng16`.
  - Full negative-coordinate multi-monitor and HiDPI support.
- **Native Wayland support (with automatic XWayland/X11 fallback):**
  - Wayland clipboard (`ext_data_control_manager_v1` / `zwlr_data_control_manager_v1`) and multi-output stitching (`zwlr_screencopy_manager_v1` + `zxdg_output_manager_v1`).
  - Native Wayland overlay (`overlay_wayland.rs`) using `zwlr_layer_shell_v1` / `xdg_shell` fullscreen, `wp_viewporter` HiDPI scaling, and UTF-8 keyboard input via `libxkbcommon.so.0`.
  - Native Wayland floating UI (`ui_wayland.rs`) for Settings, Mode Picker, Pin Window (with scroll zoom), and click-through recording border.
- **Single-click window capture across DEs/WMs:** Windows, Cinnamon (`SelectWindow`), KDE Plasma Wayland (`spectacle`), Hyprland (`hyprctl`), Sway (`swaymsg`), X11 (`XGrabPointer`), and pure `#![no_std]` edge-based window detection (`detect_window_rects`) for GNOME Wayland.
- **Full flag-only zero-dependency CLI (`cli.rs`):**
  - Actions: `-s/--screenshot <region|full|window|screen>`, `-g/--gui`, `--record [mp4|gif]`, `--scroll`, `--ocr [copy|preview|stdout]`, `--pin [file.png]`, `--settings [general|shortcut]`, `--config <list|get|set|reset>`, `--ai <status|install|remove>`.
  - Shared & recording/drawing modifiers: `-o`, `-m`, `-c`, `-r`, `--upload`, `--open`, `-d`, `--auto`, `--last`, `--bg-remove`, `--bg-algo`, `--bg-tol`, `--fps`, `--audio`/`--no-audio`, `--mic`/`--no-mic`, `--fx`, `--cursor-shape`, `--cursor-color`, `--draw`, `--tool`, `--color`, `--size`, `--stroke`, `--caption-pos`, `-l`, `-v`, `-h`.
- **Scrolling Capture (`ScrollStitcher`):** Both `MANUAL` and `AUTO` scrolling modes with automatic sticky header/footer removal.
- **Smart Background Removal & Multilingual OCR:**
  - Non-AI background removal (`RGB Soft Threshold`, `CbCr Chroma Key`, `Multi-Cue V3`) supporting transparent PNG and pure white backgrounds.
  - CPU ONNX OCR (`models/ocr/`) with `lite`, `standard`, and `multilingual` profiles plus Windows Native OCR fallback and preview/edit dialog.
- **Export, Clipboard, Pin & Imgur:** Quick Save (`Ctrl+S`), native Save As (`Ctrl+Shift+S`), Clipboard (`Ctrl+C`, `< 1 MB` forked holder on Linux), Always-on-Top Pin Window (`Ctrl+P` / `--pin`, zoom `25%–400%`, opacity `25%–100%`), and Imgur upload (`Ctrl+U`).

#### Visual Annotations & UI
- **SDF Anti-Aliased Annotation Engine (`shot-core`, `#![no_std]`):** Pencil, Line, Arrow, Dimension Arrow, Translucent Highlighter/Marker, Hollow & Filled Rectangles, Hollow & Filled Circles/Ellipses, Counter, Pixelate/Blur Redact, UTF-8 Text, and partial-stroke Eraser, with Undo/Redo.
- **Per-Tool Independent Styles:** Independent color, size, stroke style (`Solid`, `Dashed`, `Dotted`, `DashDot`), and text typography (`Sans`/`Serif`/`Mono`, Bold, Italic) per tool, with colored tool icons.
- **Bound Shape Captions & Non-Destructive Transform:** Instant post-draw UTF-8 captions with 5 position presets (`TOP`/`MID`/`BOT`/`START`/`END`) that move, rotate, resize, and delete together with their parent shape; 8-point OBB resize and distortion-free rotation (`R`/`Shift+R` or mouse handle).
- **36 Customizable Shortcuts & Bilingual UI (`EN`/`VI`):** Full shortcut editor (`--settings shortcut`), compact Settings bar (`--settings`), and `rustshot.ini` (including Portable mode).

#### Screen Recording (MP4 / GIF + Audio + Mouse FX + Live Drawing)
- **Click-Through Frame & Floating Control Bar:** Orange border drawn outside the capture area, built-in `#![no_std]` **GIF89a + LZW** encoder, and live `MP4`/`GIF` + audio toggles.
- **Hardware MP4 & Live Audio:**
  - Windows: **Media Foundation** H.264 (`IMFSinkWriter` + NV12) + **WASAPI** Loopback/Mic AAC 128 kbps with PTS sync across Pause/Resume.
  - Linux: **PipeWire** (`Muffin`/`Mutter`/`xdg-desktop-portal` + `gst-launch-1.0 pipewiresrc`), `zwlr_screencopy`, and X11 `XShmGetImage` piped to `ffmpeg` with live `parec` audio mixing (and automatic GIF fallback).
- **6 Mouse FX & Live Drawing:** Spotlight, Large Cursor (`Arrow`/`Hand`, 6 colors), Click Ripple, Mouse HUD, Click Sound, `2×` Magnifier (`Ctrl`), and full live on-screen annotation toolbar while recording.

### Changed
- Migrated overlay rendering to **Single-Buffer + Dirty-Rect** architecture with `#EA580C` L-brackets and live dimension badges.
- Replaced fixed color wheel with an interactive **16.7M-color HSV picker** per tool.

### Fixed & Performance
- Fixed WIC PNG stride/pixel-format negotiation on Windows (`32bppBGRA`) and single-pass translucent SDF rendering for Highlighter.
- Eliminated redundant zero-fill on Win32 BitBlt capture buffers to maintain `< 15 ms` cold start.
- Hardened COM/Win32/X11/Wayland RAII cleanup, `RTLD_NODELETE` for `libXext` on Linux, heap-allocated `XShmSegmentInfo` + MIT-SHM error trap on XWayland, premultiplied alpha rounded masks on Wayland, and X11 SHAPE rounded corners.
- Completed full algorithmic & Rust allocation audit (`ALGO_AUDIT.md`) eliminating redundant passes and hot-loop allocations across `shot-core`, `shot-platform`, and `shot-app`.

### Build & Tooling
- Pinned Rust Nightly (`rust-toolchain.toml`) and added `cargo check-linux` alias in `.cargo/config.toml`.
- Added automated Zero-Bloat check, test, and `release-min` build scripts for Windows (`scripts/build.ps1`), Linux (`scripts/build.sh`), and Linux distro dependency installer (`scripts/install-deps-linux.sh`).

