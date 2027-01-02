# Complete RustShot CLI & Shortcuts Reference

> **Language:** [Tiếng Việt](command.md) | **English**

Complete reference for the `RustShot` command-line interface (`crates/shot-app/src/cli.rs`) and all 36 customizable shortcuts (`crates/shot-core/src/shortcuts.rs`).

---

## 1. General Syntax

```text
RustShot [ACTION] [OPTIONS]
```

- Running with **no arguments** (`RustShot`) executes `default_mode` from `rustshot.ini` (default: `-s region`).
- Every command uses **`--`** or **`-`** flags, and each flag accepts **at most 1 value**.

---

## 2. Group A — Primary Actions *(pick one)*

| Short | Long | Value | Description |
| :--- | :--- | :--- | :--- |
| `-s` | `--screenshot` | `region \| full \| window \| screen` | Capture screenshot: `region` (interactive), `full` (virtual desktop; also accepts `fullscreen`), `window` (active window), or `screen` (single monitor via `-m`). |
| `-g` | `--gui` | — | Open the compact Mode Picker bar (`Region` / `Fullscreen` / `Window`). |
| — | `--record` | `[mp4 \| gif]` | Select a region and start **Screen Recording** (default: `mp4`, or inferred from `-o` extension). Supports all Recording & Mouse FX flags (Section 3B). |
| — | `--scroll` | — | Select a region and start **Scrolling Capture**. Combine with `--last` to reuse the previous region immediately. |
| — | `--ocr` | `[copy \| preview \| stdout]` | Select a region and run **OCR**: `copy` (default — clipboard + stdout), `preview` (open edit/save dialog), or `stdout` (plain UTF-8 to stdout or `-o <file.txt>`). |
| — | `--pin` | `[file.png]` | Pin an existing PNG file (`--pin file.png`), or act as an output modifier on `-s` / `--scroll` to pin the captured result immediately. |
| — | `--settings` | `[general \| shortcut]` | Open **Settings** (`--settings` or `--settings general`), or open the **36 Shortcuts** editor (`--settings shortcut`). |
| — | `--config` | `list \| get <k> \| set <k=v> \| reset` | Read/write any setting or shortcut in `rustshot.ini` directly from the CLI without opening a GUI. |
| — | `--ai` | `status \| install \| remove` | Manage ONNX Runtime and **AI OCR** models (see Section 4). |

---

## 3. Group B — Options by Category

### 3A. Output, Capture & Background Removal *(shared)*

| Short | Long | Value | Description |
| :--- | :--- | :--- | :--- |
| `-o` | `--output` | `<file>` | Output file path (`.png`, `.mp4`, `.gif`, or `.txt` for `--ocr`). |
| `-m` | `--monitor` | `<index>` | 0-based monitor index (`0`, `1`, ...) for `-s screen` (implies `-s screen` if used standalone). |
| `-c` | `--clipboard` | — | Copy PNG (or saved video path for `--record`) to the system clipboard. |
| `-r` | `--raw` | — | Write raw PNG bytes to `stdout` (for pipes/scripts). |
| — | `--upload` | — | Upload captured PNG to Imgur, copy URL to clipboard, and print URL to `stdout`. |
| — | `--open` | — | Open the saved image/video in the OS default application. |
| `-d` | `--delay` | `<ms>` | Delay before capture in milliseconds (e.g., `2000` = 2 seconds). |
| — | `--auto` | — | Accept (save/copy) immediately on mouse release. |
| — | `--last` | — | Restore the previous selection rectangle. |
| — | `--bg-remove` | `off \| transparent \| white` | Background removal mode: `off`, `transparent` (32-bit RGBA PNG), or `white` (`#FFFFFF`). |
| — | `--bg-algo` | `rgb \| cbcr \| v3` | Background removal algorithm: `rgb` (RGB Soft Threshold), `cbcr` (CbCr Chroma Key), or `v3` (Multi-Cue V3). |
| — | `--bg-tol` | `8..120` | Color tolerance for background removal (default: `32`). |
| — | `--profile` | `lite \| standard \| multilingual` | AI OCR model profile for `--ai install`. |
| `-l` | `--lang` | `en \| vi` | Override UI language (`en`: English, `vi`: Vietnamese). |
| `-v` | `--version` | — | Print version (`RustShot 0.1.0`). |
| `-h` | `--help` | — | Print help text in the active language. |

### 3B. Recording & Mouse FX (`--record`)

| Long | Value | Description |
| :--- | :--- | :--- |
| `--fps` | `5..60` | Target recording framerate (default: MP4 = `30`, GIF = `12`). |
| `--audio` / `--no-audio` | — | Enable or disable system audio loopback (default: off). |
| `--mic` / `--no-mic` | — | Enable or disable microphone capture (default: off). |
| `--fx` | `spotlight,cursor,ripple,hud,sound,magnifier \| all \| none` | Comma-separated list of Mouse FX to enable on start, `all`, or `none`. |
| `--cursor-shape` | `arrow \| hand` | Large cursor shape (`arrow` or `hand`). |
| `--cursor-color` | `0..5` | Large cursor color preset index (`0..5`). |
| `--draw` | — | Enable the live on-screen drawing toolbar immediately when recording starts. |

### 3C. Initial Drawing Defaults (`-s region` / `--record --draw`)

| Long | Value | Description |
| :--- | :--- | :--- |
| `--tool` | `pencil \| line \| arrow \| dimension \| marker \| rect \| rect-filled \| circle \| circle-filled \| blur \| counter \| text \| eraser` | Pre-select the initial drawing tool. |
| `--color` | `#RRGGBB` | Initial tool color (e.g., `#FF3300` or `FF3300`). |
| `--size` | `1..96` | Initial stroke thickness (`1..24`), font size (`10..96`), or eraser radius (`4..48`). |
| `--stroke` | `solid \| dashed \| dotted \| dashdot` | Initial stroke pattern. |
| `--caption-pos` | `top \| mid \| bot \| start \| end` | Initial shape caption position preset. |

---

## 4. AI OCR (`--ai`) & Config (`--config`) Management

OCR models are stored in **`models/ocr/`** next to the `RustShot` executable (`onnxruntime` library sits in `models/`).

| Command | Description |
| :--- | :--- |
| `RustShot --ai status` | Show ONNX Runtime and OCR model installation status in `models/ocr/`. |
| `RustShot --ai install` | Download ONNX Runtime and OCR models using the profile configured in `rustshot.ini`. |
| `RustShot --ai install --profile lite` | Install the **Lite** CPU profile (fastest). |
| `RustShot --ai install --profile standard` | Install the **Standard** CPU profile (balanced). |
| `RustShot --ai install --profile multilingual` | Install the **Multilingual** CPU profile (extended Latin/Vietnamese/CJK). |
| `RustShot --ai remove` | Remove downloaded AI models to free disk space. |
| `RustShot --config list` | Print the full `rustshot.ini` configuration to `stdout`. |
| `RustShot --config get <key>` | Print the value of a single config key or shortcut (e.g., `language`, `save_dir`, `key_ocr`). |
| `RustShot --config set <key=val>` | Update a config key or shortcut and save `rustshot.ini`. |
| `RustShot --config reset` | Reset `rustshot.ini` to factory defaults. |

---

## 5. Practical Examples

```powershell
# Interactive region capture with pre-selected arrow, red color, and dashed stroke
RustShot
RustShot -s region --tool arrow --color "#FF3300" --size 5 --stroke dashed --caption-pos mid

# Restore last region, auto-save with transparent background removal (V3)
RustShot -s region --last --auto --bg-remove transparent --bg-algo v3 --bg-tol 36 -o cut.png

# Fullscreen after 2s, copy to clipboard, and upload to Imgur
RustShot -s full -d 2000 -c --upload

# Capture active window and pin it (or pin an existing PNG file)
RustShot -s window --pin
RustShot --pin .\diagram.png

# Capture monitor 1 (second screen) and pipe raw PNG to stdout
RustShot -s screen -m 1 -r > monitor2.png

# Record MP4 at 60 FPS with audio, mic, mouse FX, and live drawing enabled
RustShot --record mp4 --fps 60 --audio --mic --fx spotlight,ripple,hud --draw --tool arrow -o demo.mp4
RustShot --record gif --fps 15 --fx cursor --cursor-shape hand --cursor-color 2 -o clip.gif

# Scrolling capture & OCR (copy / preview / save text to file)
RustShot --scroll -o page.png
RustShot --ocr copy
RustShot --ocr preview
RustShot --ocr stdout -o extracted.txt

# Script configuration & shortcuts without GUI
RustShot --config list
RustShot --config get language
RustShot --config set language=en
RustShot --config set key_ocr=Ctrl+Shift+O
RustShot --config reset

# Settings, Shortcuts, and AI OCR management
RustShot --settings -l en
RustShot --settings shortcut
RustShot --ai status
RustShot --ai install --profile standard
```

---

## 6. All 36 Customizable Shortcuts (`RustShot --settings shortcut`)

All 36 shortcuts can be rebound in `RustShot --settings shortcut` or via `RustShot --config set <ini_key>=<combo>` (stored under `[Shortcuts]` in `rustshot.ini`).

### Column 1 — Capture, Export, Recording & History

| Default | INI Key | Action |
| :--- | :--- | :--- |
| `PrintScreen` | `hotkey_region` | Capture region |
| `Ctrl+PrintScreen` | `hotkey_fullscreen` | Capture fullscreen |
| `Alt+PrintScreen` | `hotkey_window` | Capture active window |
| `Ctrl+S` | `key_save` | Quick save PNG |
| `Ctrl+Shift+S` | `key_save_as` | Save As dialog |
| `Ctrl+C` | `key_copy` | Copy to clipboard |
| `Ctrl+P` | `key_pin` | Pin image on screen |
| `Ctrl+U` | `key_upload` | Upload to Imgur |
| `Ctrl+O` | `key_open` | Open in external app |
| `Ctrl+Shift+R` | `key_record` | Start screen recording (MP4 / GIF) |
| `Ctrl+L` | `key_scroll` | Start scrolling capture |
| `Ctrl+A` | `key_select_all` | Select full screen |
| `Ctrl+Z` | `key_undo` | Undo |
| `Ctrl+Shift+Z` | `key_redo` | Redo |
| `K` | `key_color_picker` | Open active tool's color & style picker |
| `Ctrl+B` | `key_remove_bg` | Cycle background removal (transparent / white / off) |
| `1` | `key_tool_pencil` | Tool: Pencil |
| `2` | `key_tool_line` | Tool: Line |

### Column 2 — Drawing Tools, Editing, Styles & OCR

| Default | INI Key | Action |
| :--- | :--- | :--- |
| `3` | `key_tool_arrow` | Tool: Arrow |
| `4` | `key_tool_dimension` | Tool: Dimension Arrow |
| `5` | `key_tool_marker` | Tool: Highlighter / Marker |
| `6` | `key_tool_rect` | Tool: Hollow Rectangle |
| `7` | `key_tool_rect_filled` | Tool: Filled Rectangle |
| `8` | `key_tool_circle` | Tool: Hollow Circle / Ellipse |
| `9` | `key_tool_circle_filled` | Tool: Filled Circle / Ellipse |
| `0` | `key_tool_counter` | Tool: Counter |
| `B` | `key_tool_blur` | Tool: Blur / Redact |
| `T` | `key_tool_text` | Tool: Text |
| `E` | `key_tool_eraser` | Tool: Eraser (partial stroke / object removal) |
| `R` *(+ `Shift+R`)* | `key_rotate` | Rotate selected object `+15°` / `-15°` (bound caption rotates with it) |
| `Delete` | `key_delete` | Delete selected object (and its bound caption) |
| `G` | `key_eyedropper` | Eyedropper color picker |
| `Ctrl+E` | `key_ocr` | OCR scan (`Ctrl+Shift+E`: open preview/edit dialog) |
| `D` | `key_stroke_style` | Cycle stroke style (`Solid → Dashed → Dotted → DashDot`) |
| `P` | `key_caption_pos` | Cycle caption position (`TOP / MID / BOT / START / END`) |
| `V` | `key_tool_select` | Tool: Select / Move cursor |

---

## 7. Build & Verification Commands (Developers)

```powershell
# Windows: Zero-Bloat check, unit tests, and release-min build (KPI <= 1024 KB)
.\scripts\build.ps1
.\scripts\build.ps1 -Profile release
.\scripts\build.ps1 -SkipTests -MaxSizeKB 1024

# Linux: Zero-Bloat check, unit tests, and release-min build
./scripts/build.sh
./scripts/build.sh --profile release

# Cargo workspace checks
cargo test --workspace
cargo clippy --workspace --all-targets -- -W clippy::perf -D warnings
cargo check-linux
```

