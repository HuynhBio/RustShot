<div align="center">

<img src="assets/icons/128x128.png" alt="RustShot" width="128" />

# RustShot

An ultra-lightweight, native screenshot, annotation, and screen recording (MP4 / GIF + Audio) tool for Windows and Linux.<br />
No heavy GUI frameworks, no background daemon (`0 MB` idle RAM, `0.0%` idle CPU), built purely in Rust under a strict Zero-Bloat architecture.

<p>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20(Alpha)-0078D4?style=flat" alt="Platform: Windows | Linux (Alpha)" />
  <img src="https://img.shields.io/badge/release-v0.1.0-0EA5E9?style=flat" alt="Release: v0.1.0" />
  <img src="https://img.shields.io/badge/binary-434.5%20KB-EA580C?style=flat" alt="Binary size: 434.5 KB" />
  <img src="https://img.shields.io/badge/built%20with-Rust-CE422B?style=flat" alt="Built with Rust" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-22C55E?style=flat" alt="License: GPL-3.0" /></a>
</p>

<p>
  <a href="README.md">Tiếng Việt</a> ·
  <strong>English</strong> ·
  <a href="command.en.md">CLI &amp; 37 Shortcuts</a> ·
  <a href="CHANGELOG.en.md">Changelog</a> ·
  <a href="EDIT.MD">Editor Plan</a>
</p>

</div>

> [!NOTE]
> **Linux (Alpha) Notice:** The **Linux** build (Wayland & X11) is currently in **Alpha**. Core features (screenshots, annotations, PipeWire/X11 recording, pin windows, shortcuts) work, though behavior may vary across desktop environments/compositors (GNOME, KDE Plasma, Hyprland, Sway, Cinnamon, etc.). **Windows** is currently the most complete and battle-tested target.

### Screenshots

| Region Capture & SDF Annotation Toolbar | Click-Through Screen Recording (MP4 / GIF + Audio) |
| :---: | :---: |
| ![RustShot region capture and annotation toolbar](Screenshots/2.png) | ![RustShot click-through recording frame and floating control bar](Screenshots/1.png) |

---

## 1. Performance & KPI Targets

RustShot replaces heavy traditional screenshot tools by eliminating bloated GUI/codec/runtime crates and talking directly to native OS APIs.

| Metric | Target | Current Measurement |
| :--- | :--- | :--- |
| **Release-min binary size** | `< 1 MB` (`1024 KB`) | **`434.5 KB`** (`444,928 bytes`) |
| **Idle RAM** | `0 MB` (on-demand execution, exits immediately) | **`0 MB`** |
| **Idle CPU** | `0.0%` (100% event-driven, no 60/144Hz loop) | **`0.0%`** |
| **1080p capture/edit RAM** | `< 14 MB` (Single-Buffer + Dirty-Rect) | **`< 14 MB`** |
| **Cold start time** | `< 15 ms` | **`< 15 ms`** |
| **External dependencies (Zero-Bloat)** | Windows: minimal `windows-sys` only; Linux: `0` binding crates (`dlopen`) | **100% Compliant** |

### Workspace Layout

```text
RustShot/
├── .cargo/config.toml        # Size-optimized linker flags & `cargo check-linux` alias
├── rust-toolchain.toml       # Pinned Rust Nightly + `rust-src` component
├── Cargo.toml                # Workspace root & `release` / `release-min` profiles
├── scripts/
│   ├── build.ps1              # Automated dependency check & build script for Windows
│   ├── build.sh               # Automated dependency check & build script for Linux
│   └── install-deps-linux.sh  # Distro detector & missing Linux dependency installer
└── crates/
    ├── shot-core/            # `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`, 0 OS deps
    │                         # (State, DirtyRect, SDF 2D rasterizer, Pixelate/Blur, Toolbar, GIF LZW, INI)
    ├── shot-platform/        # OS backends & FFI isolated behind `#[cfg(windows)]` & `#[cfg(target_os = "linux")]`
    │                         # (Win32/DXGI/WIC/WASAPI/Media Foundation & Wayland/X11/libpng/FreeType/ffmpeg)
    └── shot-app/             # Entry point, manual zero-dep CLI parser, pin window
```

---

## 2. Key Features

### Multi-Mode Screen Capture
- **Region Capture:** Interactive drag-to-select with 1px keyboard nudging.
- **Window Capture:** Hover-to-snap window detection or instant active-window capture via `RustShot -s window`.
- **Fullscreen & Multi-Monitor:** Virtual desktop (`-s full` / `Ctrl+A`) and per-monitor capture (`-s screen -m <index>`), with full negative-coordinate and **HiDPI** support.
- **Scrolling Capture (Manual & Auto):** Built-in **Scroll** tool with both **`MANUAL`** (default: scroll manually, automatically ignores upward backtrack) and **`AUTO`** (auto-scrolls until page bottom), automatically removing sticky headers/footers.
- **Smart Background Removal (Transparent & White):**
  - Press **Remove BG** (`Ctrl+B`) to cycle **Transparent PNG (32-bit RGBA)** → **Pure White (`#FFFFFF`)** → **Off**.
  - Supports 3 selectable non-AI algorithms in Settings / CLI (`--bg-algo`): **RGB Soft Thresholding (`rgb`)**, **CbCr Chroma Keying (`cbcr`)**, and **Multi-Cue V3 (`v3`)** with adjustable tolerance (`8–120`).
- **Multilingual OCR (`Ctrl+E`):**
  - Press **OCR** (`Ctrl+E`) to extract UTF-8 text straight to Clipboard and exit (`0 MB` idle RAM); hold **`Shift` + click** (or `Ctrl+Shift+E`) to open the **OCR Preview & Edit** window (`Copy` / `Save .txt`).
  - Supports 3 CPU ONNX model profiles (`lite`, `standard`, `multilingual`) stored in `models/ocr/` next to the executable, plus **Windows Native OCR (`Windows.Media.Ocr`)** fallback.
- **Save, Save As, Clipboard, Imgur & Pin:** Native PNG encoding/decoding via WIC (Windows) and `libpng` (Linux), direct clipboard copy (`Ctrl+C`), raw PNG stdout (`-r`), Imgur upload (`Ctrl+U`), and **Always-on-Top Pin Window (`Ctrl+P` / `--pin`)** with 1px orange border, zoom (`25%–400%`), opacity (`Ctrl + Scroll`, `25%–100%`), and instant `100%` reset.

### Sharp SDF Anti-Aliased Annotation Suite (Shared `DrawCanvas` Engine)
- **Full 15-Tool Set:** Select (`V`), Pencil, Line, Arrow (**single-head `--->` & double-head `<--->`**), **Dimension Arrow (`|<-- 1200 mm -->|`)**, Translucent Highlighter/Marker, Hollow & Filled Rectangles, Hollow & Filled Circles/Ellipses, Auto-Increment **Counter**, **Pixelate Redact**, **Freehand Blur Brush (`Shift+B`)**, **UTF-8 Text**, and **Eraser** (partial stroke splitting & object removal).
- **Per-Tool Independent Color, Size, Stroke & Typography:** Each tool remembers its own color, thickness/size, stroke style (`Solid`, `Dashed`, `Dotted`, `DashDot`), arrow head style (`--->` / `<--->`), and text typography (`Sans` / `Serif` / `Mono`, **Bold**, *Italic*). Right-clicking opens its dedicated style popup.
- **Bound Shape Captions & `<--- text --->` Auto Shaft Gap:** After drawing an Arrow, Dimension, Line, Rectangle, or Circle, start typing immediately to attach a UTF-8 caption with 5 position presets (`TOP / MID / BOT / START / END`). Setting **`MID`** on linear tools automatically splits the shaft cleanly around the text (`--- text ---`, `<--- text --->`). Captions orbit smoothly across all `360°` and stay bound to their parent shape on move, rotate, resize, and delete.
- **Non-Destructive Transform & Undo/Redo:** In `Select` mode (`V`), move objects, resize via 8-point OBB handles or 2 endpoints, rotate cleanly via mouse handle or `R` / `Shift+R` (`±15°`) without cumulative distortion, scroll to adjust stroke/font size, and Undo/Redo (`Ctrl+Z` / `Ctrl+Shift+Z`).

### Screen Recording (Hardware MP4 & Built-In GIF + Audio + Mouse FX + Live Drawing)
- **Click-Through Orange Frame:** Recording frame draws outside the capture region so mouse clicks pass through naturally and the border never appears in the video.
- **Floating Mini Control Bar:**
  - Switch **`MP4` / `GIF`**, toggle **System Audio** and **Microphone** at any time (before, during, or while paused).
  - **6 Mouse FX:** Spotlight, Large Cursor (`Arrow` / `Hand`, 6 color presets), Click Ripple, Mouse HUD, Click Sound, and `2×` Magnifier (`Ctrl`).
  - **Live On-Screen Drawing (100% shared `DrawCanvas` with Screenshot):** Full 15-tool annotation suite including explicit `Select` mode (prioritized below Large Cursor FX), real on-screen `Pixelate` & `Blur Brush` on both Windows and Linux X11, `Shift` 45°/15° snapping, context-sensitive cursors, floating Text mini-toolbar (`Font | POS | B | I | Color`), `<--- text --->` center captions, arrow-key text nudging, single-key tool shortcuts, Undo/Redo, and right-click HSV style picker.
- **Native Encoders:**
  - **Windows:** Hardware-accelerated H.264 MP4 via **Windows Media Foundation** (`IMFSinkWriter` + NV12) + **WASAPI** Loopback/Mic AAC 128 kbps audio.
  - **Linux (Alpha):** **PipeWire** (`Muffin` / `Mutter` / `xdg-desktop-portal` + `gst-launch-1.0 pipewiresrc`), `zwlr_screencopy`, or X11 `XShmGetImage` piped to `ffmpeg`, with automatic fallback to the built-in `#![no_std]` **GIF89a + LZW** encoder.

### Settings, 36 Customizable Shortcuts & Scripting
- **`RustShot --settings`:** Compact native settings dialog for default capture mode, language (`EN`/`VI`), save directory, and AI OCR engine.
- **`RustShot --settings shortcut`:** Customize all **36 shortcuts** (stored in `[Shortcuts]` in `rustshot.ini`).
- **`RustShot --config`:** Scriptable `list`, `get <key>`, `set <key=val>`, and `reset` for every setting and shortcut without opening a GUI.

---

## 3. Usage Guide

### 3.1. Command-Line Interface (CLI)

```text
RustShot [ACTION] [OPTIONS]
```

> See the complete CLI reference and all 36 shortcuts in **[command.en.md](command.en.md)** (Vietnamese: [command.md](command.md)).

| Flag | Description |
| :--- | :--- |
| *(no arguments)* | Runs `default_mode` from `rustshot.ini` (default: `-s region`) |
| `-s, --screenshot <region\|full\|window\|screen>` | Capture region, full virtual desktop, active window, or a single monitor |
| `-g, --gui` | Open the compact Mode Picker bar |
| `--record [mp4\|gif]` | Select region and start screen recording (`--fps`, `--audio`/`--no-audio`, `--mic`/`--no-mic`, `--fx`, `--cursor-shape`, `--cursor-color`, `--draw`) |
| `--scroll` | Select region and start scrolling capture |
| `--ocr [copy\|preview\|stdout]` | Select region and run OCR (`copy`, `preview` dialog, or `stdout` / `-o`) |
| `--pin [file.png]` | Pin an existing PNG file, or pin the captured result when combined with `-s` / `--scroll` |
| `--settings [general\|shortcut]` | Open Settings (`--settings`) or 36 Shortcuts (`--settings shortcut`) |
| `--config <list\|get <k>\|set <k=v>\|reset>` | Read/write any `rustshot.ini` setting or shortcut from the CLI |
| `--ai <status\|install\|remove>` | Manage AI OCR models (use `--profile <lite\|standard\|multilingual>` with `install`) |
| `-o, --output <file>` | Save output to a specific file path |
| `-m, --monitor <index>` | 0-based monitor index for `-s screen` |
| `-d, --delay <ms>` | Delay before capture in milliseconds |
| `-c, --clipboard` / `-r, --raw` | Copy PNG to clipboard (`-c`) or write raw PNG bytes to stdout (`-r`) |
| `--upload` / `--open` | Upload PNG to Imgur (`--upload`) or open saved file in default app (`--open`) |
| `--auto` / `--last` | Accept immediately on mouse release (`--auto`) / restore previous selection (`--last`) |
| `--bg-remove` / `--bg-algo` / `--bg-tol` | Background removal (`off\|transparent\|white`), algorithm (`rgb\|cbcr\|v3`), tolerance (`8..120`) |
| `--tool` / `--color` / `--size` / `--stroke` / `--caption-pos` | Initial drawing tool, `#RRGGBB` color, size, stroke style, and caption position |
| `-l, --lang <en\|vi>` | Override UI language (`en` or `vi`) |
| `-v, --version` / `-h, --help` | Print version / help text |

#### Examples

```powershell
# Interactive region capture with pre-selected arrow tool, color, and dashed stroke
RustShot -s region --tool arrow --color "#FF3300" --size 5 --stroke dashed

# Fullscreen after 2s, copy to clipboard, and upload to Imgur
RustShot -s full -d 2000 -c --upload

# Capture active window and pin it immediately (or pin an existing PNG)
RustShot -s window --pin
RustShot --pin .\diagram.png

# Record MP4 at 60 FPS with system audio, mic, mouse FX, and live drawing enabled
RustShot --record mp4 --fps 60 --audio --mic --fx spotlight,ripple,hud --draw -o demo.mp4

# OCR directly to a text file
RustShot --ocr stdout -o extracted.txt

# Script configuration without GUI
RustShot --config set language=en
RustShot --config set key_ocr=Ctrl+Shift+O
```

---

## 4. Building from Source

### Prerequisites
- **Windows:** [Rustup](https://rustup.rs) (automatically uses `rust-toolchain.toml`: `nightly-2026-12-29` + `rust-src`) and **Visual Studio Build Tools (C++ / MSVC)** with Windows 10/11 SDK.
- **Linux:** [Rustup](https://rustup.rs), `gcc`/`clang`, and runtime libraries loaded via `dlopen` (`libpng16`, `libfreetype6`, `libx11`/`libxext` or `libwayland-client`/`libdbus-1`, plus optional `ffmpeg` & `gstreamer` PipeWire plugins). Run `./scripts/install-deps-linux.sh` to auto-detect your distro and install missing packages.

### Automated Build Scripts (Recommended)

```powershell
# Windows: Zero-Bloat check + unit tests + release-min build (KPI <= 1024 KB)
.\scripts\build.ps1
.\scripts\build.ps1 -Profile release
```

```bash
# Linux: Zero-Bloat check + unit tests + release-min build
./scripts/build.sh
./scripts/build.sh --profile release
```

### Manual Cargo Commands

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -W clippy::perf -D warnings
cargo check-linux   # Cross-check Linux compilation from Windows
```

---

## 5. License

Licensed under **GNU General Public License v3.0 (`GPL-3.0-only`)**. See [LICENSE](LICENSE) for details.

