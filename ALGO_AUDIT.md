# RustShot — Algorithmic & Code-Efficiency Audit (`ALGO_AUDIT.md`)

**Audit Mode:** Strictly read-only inspection (no source files modified).  
**Scope:** Full Rust workspace (`crates/shot-core`, `crates/shot-platform`, `crates/shot-app`; 59 `.rs` files; `target/` excluded).  
**Constraint Alignment:** Every proposed fix strictly obeys `AGENTS.md`:
- Zero forbidden crates (Windows: minimal `windows-sys` only; Linux: `dlopen` only; `shot-core`: `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`).
- Zero `core::fmt` / `std::fmt` bloat in release paths.
- `0.0%` idle CPU, `< 14 MB` 1080p capture RSS, and `release-min` binary size `<= 450 KB` (currently `~392.5 KB`).

## Executive Summary

| Priority | Count | Primary Impact Areas |
| --- | :---: | --- |
| **High** | 12 | Per-frame multi-MB clones & GDI/X11 teardown during recording/scroll, wasted `isqrt_u32` / border analysis in BG removal, `O(N^2)` toolbar layout scans, cache-hostile window detection, FreeType double rasterization, ONNX zero-copy decoding, wasted SHA-256 disk hashing |
| **Medium** | 15 | Redundant per-pixel SDF bounds checks, overlapping-disc ellipse overdraw, multi-pass GIF quantization, duplicate OBB/eraser & export/FFI boilerplate (directly inflating `release-min` binary size), dead `pub fn` code, per-frame `ScrollStitcher` re-hashing, uncached `preprocess_rgb_nchw` X-axis resampling |
| **Low** | 9 | Missing `Vec::with_capacity` / `String::with_capacity`, unnecessary `.clone()` on config/slice paths, heap-allocated static UTF-16 literals, uncached QPC frequency, pre-zeroed pixel buffers before overwrite, async-signal-safety between `fork()`/`execvp()` |
| **Total** | **36** | — |

---

## High Priority Findings

### OPT-01 — `High` — Unnecessary 8.3 MB/frame `.clone()` & Double `drain_latest()` in Linux PipeWire Recording/Scroll Loops
- **Category:** Rust-Specific Overhead / Redundant Logic
- **Location:**
  - `crates/shot-platform/src/linux/scroll.rs:360-377` (`run_scroll_capture_x11`)
  - `crates/shot-platform/src/linux/record.rs:1463-1479` (`run_recording_session_x11`)
  - `crates/shot-platform/src/linux/ui_wayland.rs:1694-1706` (`run_recording_session_wayland`)
- **Problem:**
  1. Both loops call `pw.drain_latest()` unconditionally before `if session.tick(now)` (or scroll interval) and then call `pw.drain_latest()` a **second time** immediately inside the branch.
  2. `pw.latest.clone()` allocates and copies an entire BGRA frame (~8.3 MB at 1080p) on every tick:
     - In `linux/scroll.rs:372-377`, `frame_px` is only borrowed read-only as `stitcher.push_frame(&px)` and immediately dropped — the 8.3 MB copy is 100% wasted.
     - In `linux/record.rs:1471` and `linux/ui_wayland.rs:1699`, at 30–60 FPS this causes **250–500 MB/s** of heap allocation and memcpy churn on top of `pw`'s internal `acc` + `latest` double-buffering.
- **Proposed Fix:**
  - Remove the redundant first `pw.drain_latest()` when about to tick, or gate it cleanly.
  - In `linux/scroll.rs`, pass `&pw.latest` directly to `stitcher.push_frame(&pw.latest)` without cloning.
  - In `linux/record.rs` and `linux/ui_wayland.rs`, keep a single reusable `scratch_frame: Vec<u32>` outside the loop (using `copy_from_slice` when live-draw/mouse-fx mutates the frame, or borrowing `&pw.latest` directly when no overlays are active).
- **Risk:** Low. Ensure `pw.latest` is not mutated in-place if a repeated tick needs the clean source frame before overlays are re-applied.

---

### OPT-02 — `High` — Per-Frame `dlopen` + `XOpenDisplay` + `shmget`/`XShmAttach` Teardown in Linux X11 Recording & Scroll
- **Category:** Redundant Logic / Rust-Specific Overhead
- **Location:**
  - `crates/shot-platform/src/linux/x11.rs:172-211` (`capture_region_x11`)
  - Called per frame from `crates/shot-platform/src/linux/record.rs:1173` (`capture_record_frame`) and `crates/shot-platform/src/linux/scroll.rs:374`
- **Problem:** Every recorded frame (up to 30 FPS) and every scroll frame opens `libX11.so.6` & `libXext.so.6`, opens a brand-new X11 server connection (`XOpenDisplay`), allocates a SysV shared-memory segment (`shmget` + `shmat` + `XShmAttach`), grabs one frame, allocates a fresh `Box<[u32]>`, and tears down the entire SHM segment and X11 connection (`XShmDetach` + `shmdt` + `shmctl` + `XCloseDisplay`).
- **Proposed Fix:** Introduce a persistent `X11RegionCapturer` struct inside `crates/shot-platform/src/linux/x11.rs` that holds the `Display*`, attached `XShmSegmentInfo` + `XImage*`, and a reusable output `Vec<u32>` across the entire recording/scroll session, tearing down once in `Drop`. Keep `capture_region_x11` as a thin one-shot wrapper.
- **Risk:** Medium. Handle `XShmGetImage` failures gracefully (e.g., monitor reconfiguration) by falling back to `XGetImage` or recreating the SHM segment.

---

### OPT-03 — `High` — Per-Frame Kernel GDI Object Churn & Redundant Alpha Pass in Windows Recording & Scroll
- **Category:** Redundant Logic / Algorithmic Complexity
- **Location:**
  - `crates/shot-platform/src/win32/capture.rs:670-762` (`capture_region_gdi_internal`)
  - Called per frame from `crates/shot-platform/src/win32/record.rs:1244` and `crates/shot-platform/src/win32/scroll.rs:321`
- **Problem:**
  1. Every frame invokes `GetDC`, `CreateCompatibleDC`, `CreateCompatibleBitmap`, `SelectObject`, `BitBlt`, allocates a new `Vec<u32>` (`Box<[u32]>`), calls `GetDIBits`, and destroys the bitmap & DCs (`30` kernel GDI alloc/destroy cycles per second).
  2. Lines `753-755` unconditionally iterate all `total_pixels` to execute `*p |= 0xFF00_0000`, even when the caller is MP4 NV12 conversion or GIF quantization (which both completely ignore the top alpha byte!).
- **Proposed Fix:**
  - Create a reusable `GdiRegionCapturer` in `crates/shot-platform/src/win32/capture.rs` holding a persistent `mem_dc`, `CreateDIBSection` (top-down 32-bit DIB mapped directly to a user-mode pixel pointer — eliminating both `GetDIBits` copy AND per-frame heap allocation!), and `ReleaseDC`/`DeleteObject` in `Drop`.
  - Add a `normalize_alpha: bool` flag (or skip alpha fixup in `GdiRegionCapturer::capture_into_slice`) when feeding MP4/GIF/scroll matchers that ignore alpha.
- **Risk:** Low. `CreateDIBSection` + `GdiFlush()` is standard Win32 GDI; remember to set alpha `0xFF` only when exporting PNG or compositing premultiplied overlays that read `alpha`.

---

### OPT-04 — `High` — Wasted `analyze_border_bg` Work & Per-Pixel `isqrt_u32` in Default BG Removal Algorithms
- **Category:** Algorithmic Complexity / Redundant Logic
- **Location:**
  - `crates/shot-core/src/filter.rs:2485-2532` (`compute_bg_remove_cbcr_chroma_key`)
  - `crates/shot-core/src/filter.rs:2547-2571` (`compute_bg_remove_rgb_soft_threshold`)
- **Problem:**
  1. Both `compute_bg_remove_cbcr_chroma_key` (line `2485`) and `compute_bg_remove_rgb_soft_threshold` (line `2547`) call the full `analyze_border_bg(img, vis, tol).primary_rgb`, which allocates 6+ temporary buffers, searches for a secondary checkerboard peak (`find_best_cube(Some(p_anc))`), runs `verify_2d_checkerboard`, runs 2 bidirectional perimeter gradient passes, and solves a 24-iteration 16×16 Laplace `HarmonicBgGrid` — and then **immediately discards every field except `primary_rgb`**.
  2. `compute_bg_remove_rgb_soft_threshold` (the **default** BG removal engine) calls `isqrt_u32(dr*dr + dg*dg + db*db)` (~6–10 hardware divisions per pixel) on **100% of pixels** (~2M pixels at 1080p = ~16M divisions), even though ~98% of pixels satisfy `dist_sq <= d_low * d_low` (`alpha = 0`) or `dist_sq >= d_high * d_high` (`alpha = 255`) and never need a square root.
  3. `compute_bg_remove_cbcr_chroma_key` (line `2508`) unconditionally computes `d_chroma = isqrt_u32(dcb*dcb + dcr*dcr)` before the `if chromatic_bg` branch, even though when `proj` falls in the backdrop key range (lines `2517-2521`), `d_chroma` is **completely unused**!
- **Proposed Fix:**
  - Split `analyze_border_bg` into `estimate_primary_border_rgb(img, vis) -> (u8, u8, u8)` (called by `RgbSoftThreshold` & `CbCrChromaKey`) and full `analyze_border_bg` (called only by `MultiCueV3`).
  - In `compute_bg_remove_rgb_soft_threshold`, precompute `d_low_sq = d_low * d_low` and `d_high_sq = d_high * d_high`; short-circuit `0` / `255` on `dist_sq` and invoke `isqrt_u32` + `smoothstep_alpha` **only** inside the narrow `[d_low_sq, d_high_sq]` edge transition band (~1–3% of pixels).
  - In `compute_bg_remove_cbcr_chroma_key`, move `let d_chroma = isqrt_u32(...)` strictly into the two branches that actually read `d_chroma`, and add a fast squared-distance early check for the achromatic branch.
- **Risk:** Very Low. Bit-exact output for `RgbSoftThreshold` (`isqrt_u32(x) <= d` iff `x < (d+1)^2` — use `< (d_low + 1)^2` and `>= d_high^2` to preserve exact integer rounding boundaries).

---

### OPT-05 — `High` — Stage 3 & Stage 4 of `MultiCueV3` Call `isqrt_u32` + Bilinear Grid Sampling on 100% of Interior Foreground Pixels
- **Category:** Algorithmic Complexity / Redundant Logic
- **Location:**
  - `crates/shot-core/src/filter.rs:1805-1840` (`compute_bg_remove_mask`, Stage 3 counter-hole scan)
  - `crates/shot-core/src/filter.rs:1947-1996` (`compute_bg_remove_mask`, Stage 4 despeckle)
- **Problem:**
  1. In Stage 4 (`filter.rs:1954`), `matches_hole_bg(lx, ly, px_at(lx, ly), grad_tol_global)` (which performs `HarmonicBgGrid::sample` + `perceptual_bg_dist` -> `isqrt_u32`) is evaluated for **every single foreground pixel (`alpha == 255`) BEFORE** checking whether its 4 cardinal neighbors are `0`! Over 99.9% of foreground pixels are interior pixels that immediately fail the neighbor check, wasting millions of divisions and grid interpolations.
  2. In Stage 3 (`filter.rs:1805-1834`), `matches_hole_bg` calls `perceptual_bg_dist` (which executes `isqrt_u32`) on every foreground pixel even when `ok_start` is `false` (95%+ of pixels), when `perceptual_bg_within` (zero `isqrt`) already exists in the same file (`filter.rs:766`).
  3. Both the main BFS (`filter.rs:1703`) and counter-hole BFS (`filter.rs:1857`) compute `idx % w` and `idx / w` (2 integer divisions per popped pixel) and use `pop_wavefront` with periodic `copy_within` memmoves instead of `alloc::collections::VecDeque<(u16, u16)>` (or packed `(u16, u16)` ring buffer).
- **Proposed Fix:**
  - In Stage 4, check the cheap `alpha` neighbor patterns (`alpha[idx-1] == 0 && ...`) **first** and call `matches_hole_bg` only on the rare 1–2px isolated candidates.
  - In Stage 3, test `perceptual_bg_within(..., tol_h)` first (zero `isqrt`) and compute `perceptual_bg_dist` only for pixels that actually pass or sit on a candidate hole boundary.
  - Store packed `(u16, u16)` coordinates in `alloc::collections::VecDeque<(u16, u16)>` (available in `#![no_std]` + `alloc`) for both BFS queues, eliminating all `% w` / `/ w` divisions and `copy_within` shifts.
- **Risk:** Low. Behavior is identical; verify `u16` coordinate bounds (`w <= 65535 && h <= 65535`, already guaranteed by `RawImage` dimensions).

---

### OPT-06 — `High` — `O(N^2)` Button Layout Rescan on Every Mouse Move & Band Repaint in Toolbar
- **Category:** Algorithmic Complexity
- **Location:**
  - `crates/shot-core/src/toolbar.rs:441-460` (`button_rect`)
  - `crates/shot-core/src/toolbar.rs:482-502` (`hit_test_masked`)
  - `crates/shot-core/src/toolbar.rs:855-865` (`render_toolbar_band_full`)
- **Problem:** `button_rect(bar, target)` scans `BAR_BUTTONS` linearly from index `0` up to `target` summing widths and separator gaps. Both `hit_test_masked` (invoked on every `WM_MOUSEMOVE` / pointer motion) and `render_toolbar_band_full` (invoked on every dirty-band repaint) iterate `for &btn in &BAR_BUTTONS` and call `button_rect(bar, btn)` inside the loop, performing `24 * 25 / 2 = 300` loop iterations per hover/band instead of `24`.
- **Proposed Fix:** Either precompute a `const BUTTON_X_OFFSETS: [i32; BAR_BUTTONS.len()]` table at compile time (making `button_rect` pure `O(1)` lookup by enum discriminant!) or advance `x` incrementally inside `hit_test_masked` and `render_toolbar_band_full`. The compile-time `const` table makes **every** caller (`button_rect`, `hit_test_masked`, `render_toolbar_band_full`) `O(1)` / single-pass `O(N)` with zero extra binary size.
- **Risk:** Very Low. Keep `const` offset computation driven by the same `BAR_BUTTONS` / separator rule via a `const fn` so offsets cannot drift.

---

### OPT-07 — `High` — Loop-Invariant `hsv_to_rgb` & Per-Pixel Division in 18,924-Pixel Color Wheel SV Square
- **Category:** Redundant Logic / Algorithmic Complexity
- **Location:** `crates/shot-core/src/toolbar.rs:582-593` (`render_color_wheel_band`)
- **Problem:** Inside the `166 × 114 = 18,924`-pixel SV square loop, `let s = ((lx * 255) / (sv_w - 1)) as u8;` and `hsv_to_rgb(hue, s, v)` are called for every single pixel, even though `hue` is **loop-invariant** across the entire square. This executes `18,924` divisions by `60`, `18,924` divisions by `sv_w - 1`, and `18,924` 6-way hue-sector branches on every band repaint while dragging the color picker.
- **Proposed Fix:** Hoist `let pure = hsv_to_rgb(hue, 255, 255);` (one call outside the loop), extract `(pr, pg, pb)`, and interpolate directly in integer math per row/column:
  - Per row `ly`: `v = 255 - (ly * 255) / (sv_h - 1)`
  - Per pixel `lx`: `c = (v * (255 * 255 - s * (255 - pure_c))) >> 16` (or `((v * (255 - s) + ((v * s * pure_c) / 255)) / 255)` with `s` accumulated via fixed-point step `s_fp += step_s`).
- **Risk:** Very Low. Visually indistinguishable (at most `±1` LSB rounding difference vs `hsv_to_rgb`).

---

### OPT-08 — `High` — Cache-Hostile Column-Major Scan & Pre-Dedup `refine_rect` Inside `O(H^2)` Pairing in `detect_window_rects`
- **Category:** Algorithmic Complexity / Redundant Logic
- **Location:** `crates/shot-core/src/filter.rs:274-312, 475-508` (`detect_window_rects`)
- **Problem:**
  1. The vertical edge scan (`filter.rs:274-312`) iterates `for x in 1..w` on the outer loop and `while yy < h` on the inner loop, accessing `img.pixels[yy * w + x]` with a stride of `4 * 4 * 1920 = 30.7 KB` per step at 1080p — thrashing L1/L2 CPU caches (~518,400 cache-line misses per invocation).
  2. In step 3 (`filter.rs:475-508`), `h_segs` is sorted by `score` rather than `pos`, so the nested `O(H^2)` loop (up to `66 * 65 / 2 = 2,145` pairs) checks every pair and invokes `refine_rect` (`4 × 22 × 16 = 1,408` pixel reads per candidate) **before** deduplicating overlapping raw rects.
- **Proposed Fix:**
  - Process the vertical edge scan in L1-friendly horizontal column tiles (e.g., 64-column stripes or row-major `yy` pass tracking active vertical runs in a `Vec` of `w` compact run states) so memory access is strictly sequential in cache.
  - Deduplicate/cluster near-identical raw rects *before* running `refine_rect` (or refine only the top unique candidates), and sort `h_segs` by `pos` so `bot.pos - top.pos < MIN_WIN_H` skips quickly.
- **Risk:** Low. Existing unit tests (`detect_window_rects_finds_foreground_and_background_windows`, `detect_window_rects_ignores_gnome_soft_shadow_and_rounded_corners`) validate exact bounding accuracy.

---

### OPT-09 — `High` — Linux FreeType Double Glyph Rasterization & Repeated `dlopen` + `.ttf` Re-Parse on Every UI Hover
- **Category:** Redundant Logic / Algorithmic Complexity
- **Location:**
  - `crates/shot-platform/src/linux/freetype.rs:265-376` (`rasterize_text_entry`)
  - `crates/shot-platform/src/linux/settings.rs:360-412, 733-780` (`draw_settings_labels_freetype`, `draw_shortcuts_labels_freetype`)
- **Problem:**
  1. In `freetype.rs:316`, Pass 1 (width measurement) passes `FT_LOAD_RENDER` to `FT_Load_Char`, forcing FreeType to **rasterize every glyph bitmap** only to read `advance.x` and throw the bitmap away, then Pass 2 (line `332`) calls `FT_LOAD_RENDER` and rasterizes every glyph a **second time**.
  2. In `linux/settings.rs`, every hover redraw invokes `rasterize_text_entry` 10–30 times sequentially — and each call executes a full `dlopen("libfreetype.so.6")`, `FT_Init_FreeType`, disk `.ttf` scan & parse (`FT_New_Face`), and `FT_Done_FreeType`!
- **Proposed Fix:**
  - Change Pass 1 (`freetype.rs:316`) from `FT_LOAD_RENDER` to `FT_LOAD_DEFAULT` (`0`) — cutting glyph rasterization work by **50%**.
  - Add a scoped `FreeTypeSession` helper in `linux/freetype.rs` that opens `libfreetype.so.6` and caches `(FT_Library, FT_Face)` for a batch of labels (such as all labels in a Settings/Shortcuts repaint), dropping it once the repaint finishes (preserving `0 MB` idle RAM).
- **Risk:** Very Low. Ensure `FT_Set_Pixel_Sizes` is updated if a batch mixes font sizes.

---

### OPT-10 — `High` — Unnecessary Full-File SHA-256 Disk Read & Hashing When `expected_hex` Is Empty
- **Category:** Redundant Logic
- **Location:** `crates/shot-app/src/ai_cmd.rs:116-143` (`verify_file_sha256`)
- **Problem:** Currently every `ModelAsset` in `ocr_assets_for_profile` (`ai_cmd.rs:33-64`) has `sha256_hex: ""`. Yet `verify_file_sha256` opens the newly downloaded 10–15 MB `.onnx` file, reads every 64 KB chunk from disk, and runs the full pure-Rust `Sha256` compression loop across all megabytes **before** reaching `if expected_hex.is_empty() { return true; }` at line `138`!
- **Proposed Fix:** Check `if expected_hex.is_empty() { return file_exists_nonempty(path); }` at the **top** of `verify_file_sha256` (a single `stat()` syscall instead of reading & hashing 15+ MB).
- **Risk:** None. Semantics are 100% identical (`total > 0` iff `file_exists_nonempty`).

---

### OPT-11 — `High` — Multi-MB ONNX Output `.to_vec()` Copy, Heap-Allocated `dims`, & Double `onnxruntime` Load in OCR Pipeline
- **Category:** Rust-Specific Overhead / Redundant Logic
- **Location:**
  - `crates/shot-platform/src/ort.rs:561, 598-625` (`OrtSessionRunner::run_f32_1in_1out`)
  - `crates/shot-platform/src/ai_exec.rs:92-198` (`resolve_ocr_models`, `run_ai_ocr_onnx`)
- **Problem:**
  1. `ort.rs:561` heap-allocates `let mut dims = vec![0i64; ndims.min(8)];` on every inference call (once per detected text line) when `[0i64; 8]` on the stack holds up to 8 dimensions with zero heap allocation.
  2. `ort.rs:598-600` calls `.to_vec()` on the `ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT` output tensor, copying multi-MB CTC logits (e.g., `1 × 128 × 18,385 × 4 = ~9.4 MB` per text line for multilingual CJK) just for `ctc_greedy_decode_utf8` to perform one read-only scan and drop the `Vec`.
  3. `ai_exec.rs:150-169` loads `onnxruntime.dll`/`libonnxruntime.so` and initializes `OrtEnv` for `det_runner`, unloads the DLL completely, and immediately reloads it for `rec_runner`.
  4. `ai_exec.rs:98-101` eagerly calls `find_model_file` for **both** `multi_pair` and `vien_pair` (`4` `current_exe()` + filesystem `stat` sequences) instead of short-circuiting with `.or_else(...)`.
- **Proposed Fix:**
  - Add `run_f32_1in_1out_with<R>(&mut self, shape: &[i64], input: &mut [f32], f: impl FnOnce(&[i64], &[f32]) -> R) -> Result<R, i32>` in `ort.rs` that passes a zero-copy `&[f32]` slice directly into `extract_dbnet_text_boxes` / `ctc_greedy_decode_utf8` before calling `ReleaseValue(out_val)`, using a stack `[i64; 8]` for dims.
  - Reuse a single `OrtRuntime` (`DynLib` + `OrtEnv`) across detection and recognition in `run_ai_ocr_onnx`, dropping it as soon as OCR returns.
  - Make `resolve_ocr_models` lazily evaluate the fallback pair via `.or_else(...)` and pass a pre-resolved `dirs = candidate_models_dirs(cfg)` slice so `std::env::current_exe()` is called once instead of 5–7 times.
- **Risk:** Low. The callback lifetime ensures the borrowed `&[f32]` cannot outlive `ReleaseValue(out_val)`.

---

### OPT-12 — `High` — Repeated `preprocess_rgb_nchw` X-Axis Math Inside Inner Row Loop + Per-Box Allocation
- **Category:** Algorithmic Complexity / Rust-Specific Overhead
- **Location:**
  - `crates/shot-core/src/ai.rs:259-340` (`preprocess_rgb_nchw`)
  - `crates/shot-core/src/ai.rs:344-435` (`extract_dbnet_text_boxes`)
- **Problem:**
  1. In `preprocess_rgb_nchw`, `fx`, `x_lo`, `x_hi`, `wx`, and `inv_wx` depend **only on `dx`**, yet are recomputed inside the `for dy in 0..dh { for dx in 0..dw { ... } }` inner loop (`960 × 960 = 921,600` redundant float multiplies, clamps, and casts instead of `960`). Furthermore, `run_ai_ocr_onnx` calls `preprocess_rgb_nchw` inside `for b in boxes`, allocating a fresh `Vec<f32>` on every detected text line.
  2. In `extract_dbnet_text_boxes`, the BFS loop allocates a `921 KB` `visited: Vec<u8>` and performs `idx % mw` and `idx / mw` (2 integer divisions per visited pixel) instead of storing `(u16, u16)` in `queue`.
- **Proposed Fix:**
  - Precompute `x_lut: Vec<(usize, usize, f32)>` of length `dw` once before the `dy` loop, and expose `preprocess_rgb_nchw_into(..., out: &mut Vec<f32>)` so `run_ai_ocr_onnx` reuses one `rec_in` buffer across all text boxes.
  - Store `(u16, u16)` in `extract_dbnet_text_boxes`'s BFS queue to eliminate `% mw` and `/ mw` divisions.
- **Risk:** Very Low. Output floats are mathematically identical.

---

## Medium Priority Findings

### OPT-13 — `Medium` — Per-Pixel Bounds Checks & Stride Multiplies in Every SDF Primitive + Duplicated `put_blend`/`fill_disc`
- **Category:** Redundant Logic / Algorithmic Complexity
- **Location:**
  - `crates/shot-core/src/theme.rs:44-50, 171-183` (`put_blend`, `fill_circle_clipped`)
  - `crates/shot-core/src/raster.rs:173-198, 220-350, 960-1430` (`put_blend`, `fill_disc`, `blend_cov`, `draw_capsule_aa`, `draw_circle_ring_aa`, `draw_circle_fill_aa`, `draw_arc_aa`, `draw_rounded_rect_aa_inner`, `draw_oriented_rect_aa`, `draw_oriented_ellipse_aa`)
- **Problem:**
  1. `put_blend` (`theme.rs:44` vs `raster.rs:173`) and `fill_circle_clipped` (`theme.rs:171`) vs `fill_disc` (`raster.rs:185`) are verbatim duplicates.
  2. Every SDF rasterizer already clamps `min_x..=max_x` and `min_y..=max_y` strictly inside `band`, yet inside the inner `for x` loop calls `blend_cov` -> `put_blend`, which repeats **4 bounds comparisons** (`x < band.x || y < band.y || ...`) AND recomputes `((y - band.y) as usize) * stride` on **every single covered pixel**.
- **Proposed Fix:**
  - Unify `put_blend` / `fill_disc` into one `pub(crate)` helper in `raster.rs`.
  - Compute `let row_off = ((y - band.y) as usize) * stride;` once per scanline `y` in the clipped SDF loops and write `let slot = &mut scratch[row_off + (x - band.x) as usize];` using an unchecked-bounds-free `blend_cov_slot(slot, color, cov)`.
- **Risk:** Very Low. Clipping bounds `min_x >= band.x && max_x < band.x + band.w` are already established before the loop; assert `scratch.len() >= (band.w * band.h) as usize` once up front so LLVM elides slice bounds checks too.

---

### OPT-14 — `Medium` — `O(perimeter × R^2)` Disc-Stamping Overdraw in `draw_ellipse_outline`
- **Category:** Algorithmic Complexity / Redundant Logic
- **Location:** `crates/shot-core/src/raster.rs:408-466` (`draw_ellipse_outline`)
- **Problem:** Unrotated `Circle` outlines (`rot_deg == 0`) still stamp `fill_disc` at every 1px midpoint step across all 4 quadrants, overdrawing interior stroke pixels `O(thickness)` times with hard aliased edges, even though `draw_oriented_ellipse_aa` (`raster.rs:1330+`) already implements a clean, single-pass, anti-aliased gradient-normalized ellipse SDF.
- **Proposed Fix:** Route `Circle` (`rot_deg == 0`) through a single-pass axis-aligned AA ellipse SDF (or share the core with `draw_oriented_ellipse_aa` skipping `sin`/`cos` when `rot_deg == 0`), removing `draw_ellipse_outline` (~58 lines) and eliminating both overdraw and jagged edges.
- **Risk:** Low. Visual output improves (smooth AA consistent with rotated ellipses); verify any pixel-exact unit tests in `raster.rs` / `compositor.rs`.

---

### OPT-15 — `Medium` — Two-Pass Full-Frame Quantization & Delta BBox Scan in `GifEncoder::push_frame_bgra`
- **Category:** Algorithmic Complexity
- **Location:** `crates/shot-core/src/gif.rs:106-140` (`GifEncoder::push_frame_bgra`, `quantize_bgra`)
- **Problem:** Every GIF frame runs two separate full-frame loops: first `quantize_bgra` writes `curr_indices[0..N]`, then a second full-frame loop re-reads both `curr_indices` and `prev_indices` to find the changed bounding box `(min_x..=max_x, min_y..=max_y)`. Fusing quantization and delta-bbox tracking into a single pass halves memory traffic on `curr_indices` per frame.
- **Proposed Fix:** Fuse `quantize_bgra` with the `prev_indices` comparison inside `push_frame_bgra` (when `self.has_prev` is true, compare newly quantized `idx` against `prev_indices[pos]` inline and update `min_x/max_x/min_y/max_y` in the same loop).
- **Risk:** None. Bit-for-bit identical GIF output.

---

### OPT-16 — `Medium` — `ScrollStitcher::push_frame` Recomputes `prev_sig` and Allocates Two `Vec`s Every Frame
- **Category:** Redundant Logic / Rust-Specific Overhead
- **Location:** `crates/shot-core/src/scroll.rs:145-175` (`ScrollStitcher::push_frame`)
- **Problem:** On every scroll frame, `push_frame` allocates two new `Vec<[u8; 3]>` (`prev_sig` and `curr_sig`) AND recomputes `prev_sig` from `self.prev_frame` even though `prev_sig` was **already computed** as `curr_sig` on the immediately preceding accepted frame!
- **Proposed Fix:** Store `prev_sig: Vec<[u8; 3]>` and `curr_sig: Vec<[u8; 3]>` as reusable fields on `ScrollStitcher`, write into `self.curr_sig` via `compute_row_signatures_into(&mut self.curr_sig, ...)`, and `core::mem::swap(&mut self.prev_sig, &mut self.curr_sig)` whenever a frame is accepted. Eliminates 50% of signature CPU work and 100% of per-frame signature allocations.
- **Risk:** None. Exact same signatures and overlap offsets.

---

### OPT-17 — `Medium` — `apply_box_blur_band` Allocates 4 Heap Buffers Per Dirty Band & Divides Per Pixel on Constant-Width Interior
- **Category:** Rust-Specific Overhead / Algorithmic Complexity
- **Location:** `crates/shot-core/src/filter.rs:78-174` (`apply_box_blur_band`)
- **Problem:**
  1. Every dirty-band repaint while dragging or resizing a Blur annotation allocates 4 fresh `Vec<u32>` buffers (`tmp` up to ~512 KB + `col_r`/`col_g`/`col_b`).
  2. Both horizontal and vertical sliding-window passes execute 3 integer divisions per pixel (`sr / count`, `sg / count`, `sb / count`), even though across the entire interior `[r .. vw - r)` and `[r .. vh - r)`, `count` is a loop-invariant constant `k = 2*r + 1`.
- **Proposed Fix:**
  - In Pass 1 & Pass 2, split `[0..r)`, `[r..len-r)`, `[len-r..len)` (or compute `inv = ((1u32 << 16) + k - 1) / k` once for `count == k`) and replace `sum / k` with `(sum * inv) >> 16` across the interior (exact for `sum <= 255 * 41 = 10,455` and `k <= 41`!).
  - Optionally allow passing a reusable blur scratch struct from `compositor.rs` / platform repaint loop to eliminate per-band heap allocs.
- **Risk:** Very Low. Verify exact rounding for all `r in 1..=20` with a unit test comparing `(s * inv) >> 16` vs `s / k` over `0..=255*41`.

---

### OPT-18 — `Medium` — Unnecessary Per-Pixel `approx_sqrt` & Duplicated Effect Rendering in `mouse_fx.rs`
- **Category:** Algorithmic Complexity / Redundant Logic
- **Location:**
  - `crates/shot-core/src/mouse_fx.rs:318-360` (`render_magnifier_standalone`)
  - `crates/shot-core/src/mouse_fx.rs:390-415, 530-555` (`render_mouse_effects_on_frame` vs `render_mouse_effects_overlay_premul`)
- **Problem:**
  1. `render_magnifier_standalone` evaluates `approx_sqrt(d2)` (6 float divisions per pixel) on all `136 × 136 = 18,496` pixels every frame, even though `d2 > (r + 1.5)^2` (outside) and `d2 < (r - 3.5)^2` (solid interior, ~80% of the disc) need **zero** square roots!
  2. Spotlight glow math, click-ripple progress/radius math, and Mouse Button HUD rendering are duplicated across `render_mouse_effects_on_frame` and `render_mouse_effects_overlay_premul`.
- **Proposed Fix:**
  - Guard `approx_sqrt(d2)` in `render_magnifier_standalone` so it only runs inside the narrow border ring `(r - 3.5)^2 <= d2 <= (r + 1.5)^2`, cutting `approx_sqrt` calls by ~85%.
  - Parameterize the shared blend sink (`blend_opaque` vs `blend_premul`) via a small generic/inline closure so spotlight, ripple, and HUD logic exist once.
- **Risk:** Very Low. Existing `render_mouse_effects_modifies_frame_for_all_visual_effects` test verifies both opaque and premultiplied invariants.

---

### OPT-19 — `Medium` — Redundant 2×2×2 Anchor Re-Evaluation in `analyze_border_bg::find_best_cube`
- **Category:** Algorithmic Complexity
- **Location:** `crates/shot-core/src/filter.rs:1143-1182` (`analyze_border_bg`)
- **Problem:** For every occupied bin in `occupied`, `find_best_cube` evaluates up to `8` overlapping `2×2×2` anchor cubes, and each `cube_score` performs `8` lookups (`64` lookups per occupied bin). Neighboring occupied bins re-evaluate the **exact same** anchor `(sr, sg, sb)` up to 8 times, and this runs twice (primary + secondary peak).
- **Proposed Fix:** Accumulate each occupied bin's `counts[bin]` once into a `cube_sums` array for the `<= 8` anchors containing it (or track a `touched` list / 1-pass prefix scatter), performing 8 adds per occupied bin instead of 64 lookups — an **~8× reduction** in histogram peak finding.
- **Risk:** None. Identical peak anchor and score.

---

### OPT-20 — `Medium` — Nested `Vec<Vec<(i16, i16)>>` Heap Allocations & Unreclaimed Ranges in Partial Vector Eraser
- **Category:** Rust-Specific Overhead
- **Location:** `crates/shot-core/src/annotation.rs:580-650, 1660-1745` (`erase_partial_at`, `split_polyline_outside_circle`)
- **Problem:** During an eraser drag, `erase_sweep` calls `erase_partial_at` every 4px (up to 64 steps per `WM_MOUSEMOVE`). For each intersected stroke, `split_polyline_outside_circle` allocates an outer `Vec` plus a heap `Vec<(i16, i16)>` per surviving fragment (`Vec<Vec<_>>`), then copies every fragment into `self.pencil_points` while leaving the erased stroke's old slice stranded in `pencil_points`/`pencil_ranges` (which is indexed by `u16`).
- **Proposed Fix:**
  - Quick-reject strokes whose segment-distance never enters `radius` before allocating anything.
  - Flatten the splitter output into a single scratch `(Vec<(i16, i16)>, Vec<(usize, usize)>)` (or write directly into `pencil_points` and record `(start, len)` spans), eliminating nested `Vec<Vec<_>>` heap allocations.
  - When a stroke trims into `1` fragment whose length `<= old_len`, overwrite the existing `pencil_points[old_start..old_start + new_len]` slice in-place and update `pencil_ranges[idx]` instead of appending dead garbage.
- **Risk:** Low. Verify Undo/Redo snapshots (`AnnotationSnapshot` restores full `pencil_points`/`pencil_ranges` or ensures in-place reuse doesn't corrupt historical snapshots if snapshots share `pencil_points` — only overwrite in-place when snapshots clone or keep separate storage).

---

### OPT-21 — `Medium` — Dead Unreferenced `pub fn`s Inflating `release-min` Binary Size
- **Category:** Redundant Logic (Dead Code)
- **Location:**
  - `crates/shot-platform/src/linux/portal.rs:1554-1715` (`capture_area_silent`, 162 lines)
  - `crates/shot-platform/src/linux/overlay_wayland.rs:893-917` (`compute_dim_curtains`, 25 lines)
  - `crates/shot-platform/src/ort.rs:212, 390-396, 413-424` (`input_fixed_wh`, `input_dims` — leftover from removed AI BG removal)
- **Problem:** Because these modules are declared `pub mod`, `rustc` never emits `dead_code` warnings for unused `pub fn` items, and several remain compiled into the workspace crate graph (and bloat maintenance/review surface).
- **Proposed Fix:** Delete `capture_area_silent`, `compute_dim_curtains`, and unused `OrtSessionRunner::input_fixed_wh` / `input_dims` (plus narrow internal `shot-platform` submodules to `pub(crate)` where not called by `shot-app` so `rustc`'s `dead_code` lint catches future orphans automatically).
- **Risk:** Very Low. Grep workspace before deletion to confirm zero call sites (including tests).

---

### OPT-22 — `Medium` — Duplicated `#![no_std]` Math Helpers Across `shot-core`
- **Category:** Redundant Logic (Duplication)
- **Location:**
  - `sqrt_approx` (`crates/shot-core/src/annotation.rs`) vs `sqrt_f32` (`crates/shot-core/src/raster.rs`) vs `approx_sqrt` (`crates/shot-core/src/mouse_fx.rs:823`)
  - `floor_i32` / `ceil_i32` (`annotation.rs`, `raster.rs`, `mouse_fx.rs:817`)
  - `cos_sin_deg` (`annotation.rs:59`) vs `sin_cos_deg` (`raster.rs:830`)
- **Problem:** Three separate implementations of Newton-Raphson `sqrt`, `floor_i32`, and degree trig polynomials exist across `shot-core` with slightly different iteration counts and signatures, creating duplicate codegen in `release-min`.
- **Proposed Fix:** Consolidate into a tiny internal `crates/shot-core/src/math.rs` (`pub(crate) fn sqrt_f32`, `floor_i32`, `ceil_i32`, `sin_cos_deg`) imported by `annotation.rs`, `raster.rs`, and `mouse_fx.rs`.
- **Risk:** Very Low. Ensure `sqrt_f32` preserves full `f32` precision (5–6 Newton iterations or `f32::from_bits` fast seed + 2 Newton steps).

---

### OPT-23 — `Medium` — Duplicated OBB Hit-Test, Resize, Rotate-Origin & Eraser Logic Between `state.rs` and `rec_ui.rs`
- **Category:** Redundant Logic (Duplication)
- **Location:**
  - `crates/shot-core/src/state.rs` (`RotateOrigin`, `hit_test_obb_handle`, `hit_test_rotate_handle`, `apply_obb_resize`, `round_deg`, `is_box_resizable`, `erase_sweep`)
  - `crates/shot-core/src/rec_ui.rs` (`LiveRotateOrigin`, `live_hit_obb_handle`, `live_hit_rotate_handle`, `live_apply_resize`, `live_round_deg`, `live_is_box_shape`, `erase_sweep`)
- **Problem:** Screenshot annotation editing (`AppState`) and live-recording annotation editing (`LiveDrawState`) maintain two near-identical ~200-line copies of OBB handle hit-testing, opposite-edge resize math, rotation-origin snapshotting, and 4px eraser sweeping. Bugs or UX tweaks must be patched twice and binary size pays for both copies.
- **Proposed Fix:** Extract shared `RotateOrigin`, `hit_test_obb_handle`, `hit_test_rotate_handle`, `apply_obb_resize`, `is_box_resizable`, and `AnnotationStore::erase_sweep_line(...)` onto `crates/shot-core/src/annotation.rs`, and delegate from both `state.rs` and `rec_ui.rs`.
- **Risk:** Low. Keep recording coordinate space (`0..region.w`) vs screenshot coordinate space (`0..img.w`) handled identically by passing local `(x, y)` coordinates.

---

### OPT-24 — `Medium` — 5× Copy-Pasted Export-Bake Branches & 5× Duplicate `join_path` in `shot-app`
- **Category:** Redundant Logic (Duplication)
- **Location:**
  - `crates/shot-app/src/main.rs:395-645` (`Save`, `SaveAs`, `Copy`, `Upload`, `OpenExternal` match arms)
  - `crates/shot-app/src/main.rs`, `crates/shot-platform/src/ort.rs`, `crates/shot-platform/src/ai_exec.rs` (`join_path` / `join_native_path`)
- **Problem:** Five match arms in `main.rs` repeat the exact same 14-line `if state.store.is_empty() && !state.bg_remove_mode.is_active() { ... } else { bake_export_with_mask_algo(...) }` branching + `cached_mask(rect)` dance, and `main.rs:422` clones `opts` (`opts.clone()`) solely to override `path`/`clipboard`/`raw_stdout`. Meanwhile `join_path` is reimplemented in multiple files.
- **Proposed Fix:** Add a small helper `bake_or_pass_bg(...) -> (RawImage, Rect)` (and `encode_baked_png(...)` for `Upload`/`OpenExternal`) in `crates/shot-app/src/main.rs`, and reuse `shot_platform::ort::join_native_path` everywhere.
- **Risk:** None. Pure structural refactor that also shrinks `release-min` codegen.

---

### OPT-25 — `Medium` — Duplicate Color-Decontamination Block & 4× Copy-Pasted Tangent Diff Blocks in `filter.rs`
- **Category:** Redundant Logic (Duplication)
- **Location:**
  - `crates/shot-core/src/filter.rs:2127-2167` (`apply_bg_remove_pixel`)
  - `crates/shot-core/src/filter.rs:1443-1555` (`crosses_contour_barrier`)
- **Problem:**
  1. `apply_bg_remove_pixel` duplicates the exact same 14-line decontaminate-RGB formula in both `BgRemoveMode::Transparent` and `BgRemoveMode::White` arms.
  2. `crosses_contour_barrier` repeats four nearly identical 20-line bounds-checked `(r1-r0, g1-g0, b1-b0)` blocks (`dm`, `dp`, `sm`, `sp`).
- **Proposed Fix:**
  - Collapse `BgRemoveMode::Transparent | BgRemoveMode::White` in `apply_bg_remove_pixel` with only the `alpha == 0` branch differentiating `0x0000_0000` vs `0xFFFF_FFFF`.
  - Extract a local `#[inline] let diff_pair = |x0, y0, x1, y1| -> (i32, i32, i32)` closure inside `crosses_contour_barrier`.
- **Risk:** None. Pure deduplication, smaller binary.

---

### OPT-26 — `Medium` — Massive Duplicated Win32 & Linux FFI Boilerplate Inflating `release-min` Binary Size
- **Category:** Redundant Logic (Duplication)
- **Location:**
  - **Windows (`crates/shot-platform/src/win32/`):**
    - 9× duplicated UTF-16 `encode_utf16().collect::<Vec<u16>>()` + `push(0)` helpers across `mod.rs`, `dialog.rs`, `http.rs`, `ocr.rs`, `mp4.rs`, `settings.rs`, `window.rs`, `pin.rs`, `record.rs` (also under-allocates ~3× on ASCII because `encode_utf16()` has `size_hint = (0, None)`!).
    - 11× duplicated `BITMAPINFO` / `BITMAPINFOHEADER` construction across `capture.rs`, `window.rs`, `pin.rs`, `record.rs`, `scroll.rs`, `settings.rs`.
    - Duplicate `border_wnd_proc` (`win32/scroll.rs` & `win32/record.rs`), `WM_CHAR` UTF-16 surrogate pair decoder (`win32/window.rs` & `win32/record.rs`), `dwmapi` loader (`win32/capture.rs`), `WinHttpApi` wrapper (`win32/http.rs`), and GDI label painting (`win32/settings.rs`).
  - **Linux (`crates/shot-platform/src/linux/`):**
    - ~1,000+ lines of duplicated Wayland `WlInterface` `.rodata` tables across `overlay_wayland.rs`, `ui_wayland.rs`, `wayland.rs`, `clipboard.rs`.
    - 6× duplicated X11 `dlsym` symbol loader structs, 5× duplicated D-Bus `dlsym` tables in `portal.rs`, and duplicated 4-strip border window / recording loop logic between `linux/record.rs` and `linux/ui_wayland.rs`.
    - `crates/shot-platform/src/linux/ocr_dialog.rs:16-18` duplicates clipboard text helper with `text/plain;charset=utf-8` instead of sharing `linux/mod.rs:103` (`UTF8_STRING`).
- **Proposed Fix:**
  - On Windows: add `win32::to_wide_null(s: &str) -> Vec<u16>` (preallocating `Vec::with_capacity(s.len() + 1)`!), `win32::top_down_bmi(w: u32, h: u32) -> BITMAPINFO`, and shared `decode_utf16_char` / `border_wnd_proc` in a small `win32::util` module.
  - On Linux: centralize Wayland `WlInterface` tables into `linux/wl_proto.rs` and X11/D-Bus loader structs into `linux/x11_api.rs` / `linux/dbus_api.rs`, and share `copy_text_to_clipboard` from `linux/mod.rs`.
- **Risk:** Low–Medium (touches many platform files, so do in isolated per-OS batches and verify with both Windows build and `cargo check-linux`). Expected binary size savings: **~15–30 KB** on Windows and **~40–70 KB** on Linux!

---

### OPT-27 — `Medium` — Eager Full-Buffer Allocations in Linux Wayland Live-Draw Preview & Pin Window
- **Category:** Rust-Specific Overhead
- **Location:**
  - `crates/shot-platform/src/linux/ui_wayland.rs:1544` (`run_recording_session_wayland`)
  - `crates/shot-platform/src/linux/pin.rs:270` (`run_pin_window_x11`)
  - `crates/shot-platform/src/linux/ui_wayland.rs:1096-1116` (`render_pin_wayland`)
- **Problem:**
  1. `ui_wayland.rs:1544` eagerly allocates an 8.3 MB `draw_preview_buf` at recording startup even when the user never enables Live Draw.
  2. `linux/pin.rs:270` eagerly keeps a full duplicate copy of the pinned pixels even at `100%` zoom (where the source buffer already matches display dimensions).
  3. `ui_wayland.rs:1096-1116` checks the 1px border condition (`x == 0 || y == 0 || x == w-1 || y == h-1`) inside the inner per-pixel copy loop instead of blitting the interior and drawing the 4 border edges separately.
- **Proposed Fix:** Lazily allocate `draw_preview_buf` on first Live Draw activation; skip the scaled buffer copy in `pin.rs` at 100% zoom; hoist the 4 border edges outside the Pin pixel blit loop.
- **Risk:** Low.

---

## Low Priority Findings

### OPT-28 — `Low` — Missing `String::with_capacity` / `Vec::with_capacity` in `ini.rs`, `ai.rs`, and `filter.rs`
- **Category:** Rust-Specific Overhead
- **Location:**
  - `crates/shot-core/src/ini.rs:274` (`AppConfig::to_ini_string` — reserves `320` bytes while writing `~1,150+` bytes across 33 `[Shortcuts]` lines, triggering 2–3 reallocations)
  - `crates/shot-core/src/ai.rs:455-513` (`join_ocr_lines`, `ctc_greedy_decode_utf8` — `String::new()` without capacity)
  - `crates/shot-core/src/filter.rs:226-227, 1998, 2060, 2425` (`h_segs`, `v_segs`, `ring1`, `next_ring`, `flips` — `Vec::new()` without capacity)
- **Proposed Fix:**
  - `ini.rs:274`: bump `String::with_capacity(320)` to `String::with_capacity(1400)`.
  - `ai.rs`: `String::with_capacity(time_steps)` in `ctc_greedy_decode_utf8` and `String::with_capacity(items.iter().map(|(_, s)| s.len() + 1).sum())` in `join_ocr_lines`.
  - `filter.rs`: preallocate modest initial capacities (`Vec::with_capacity(128)` for `h_segs`/`v_segs`, `Vec::with_capacity((w + h) * 2)` for `ring1`).
- **Risk:** None.

---

### OPT-29 — `Low` — Unnecessary `.clone()` on Disjoint Fields in `AppConfig::sync_shortcuts_from_hotkeys`
- **Category:** Rust-Specific Overhead
- **Location:** `crates/shot-core/src/ini.rs:144-150` (`AppConfig::sync_shortcuts_from_hotkeys`)
- **Problem:** Clones `self.hotkey_region`, `self.hotkey_full`, and `self.hotkey_window` into 3 temporary `String`s before calling `self.shortcuts.set(...)`, even though Rust allows borrowing disjoint struct fields simultaneously (`self.shortcuts.set(ShortcutAction::CaptureRegion, &self.hotkey_region)`).
- **Proposed Fix:** Borrow `&self.hotkey_*` directly without `.clone()`.
- **Risk:** None.

---

### OPT-30 — `Low` — Redundant Pre-Zeroing of Full-Image Pixel Buffers Immediately Before Overwrite
- **Category:** Rust-Specific Overhead
- **Location:**
  - `crates/shot-core/src/filter.rs:2496, 2557` (`compute_bg_remove_cbcr_chroma_key`, `compute_bg_remove_rgb_soft_threshold` — `vec![255u8; total]` overwritten completely)
  - `crates/shot-platform/src/linux/png.rs:256-277` (`decode_png`)
  - `crates/shot-platform/src/win32/wic.rs:297-298` (`decode_png_wic`)
  - `crates/shot-platform/src/linux/x11.rs:347-357`, `crates/shot-platform/src/linux/wayland.rs:695-717`
- **Problem:** Allocates and fills multi-MB pixel/alpha buffers with `0` or `255` immediately before overwriting 100% of elements.
- **Proposed Fix:**
  - In `shot-core` (`#![forbid(unsafe_code)]`), use `Vec::with_capacity(total)` + `.push(...)` (or `extend` per row) for `RgbSoftThreshold` and `CbCrChromaKey` so no redundant initial `memset` occurs.
  - In `shot-platform` (`unsafe` FFI targets like `wic.rs`/`png.rs`), follow the exact pattern already used in `win32/capture.rs:708-749`: `Vec::with_capacity(n)` + `set_len(n)` only after verifying the OS call filled all rows.
- **Risk:** Low (ensure `set_len` in `shot-platform` is strictly gated on a full-buffer write success return code).

---

### OPT-31 — `Low` — Redundant Full-Buffer Fill Followed Immediately by Full-Rect AA Fill in `settings_bar.rs`
- **Category:** Redundant Logic
- **Location:** `crates/shot-core/src/settings_bar.rs:582-598` (`render_settings_bar`)
- **Problem:** Manual loop fills every pixel with `0xFF18_1A1F` (prefer `buf.fill(0xFF18_1A1F)`) and then immediately calls `draw_rounded_rect_fill_aa` over the entire `(w-1) × (h-1)` bar with `COL_BAR_BG = 0xF518_1A1F` — blending `#181A1F` over `#181A1F` is a mathematical no-op across all ~98% interior pixels!
- **Proposed Fix:** Replace the manual loop with `buf.fill(0xFF18_1A1F)` and drop the redundant `draw_rounded_rect_fill_aa` (keeping only `draw_rounded_rect_stroke_aa` for the 1px border), or clear to `0x0000_0000` if true rounded transparent corners are intended.
- **Risk:** Low. Verify whether Win32/Linux settings bar uses a rounded window region (`SetWindowRgn`) or layered alpha; if opaque window region, the `fill` alone produces identical pixels faster.

---

### OPT-32 — `Low` — Heap-Allocating Static ASCII UTF-16 Literals, `48×48` Cursor Buffer, & Per-Paint GDI Objects on Win32
- **Category:** Rust-Specific Overhead
- **Location:**
  - `crates/shot-platform/src/win32/dialog.rs:71-74`, `crates/shot-platform/src/win32/http.rs:90-93` (static ASCII strings converted via heap `Vec<u16>`)
  - `crates/shot-platform/src/win32/record.rs:119` (`vec![0u32; 48 * 48]` heap-allocated for a fixed 9 KB cursor bitmap)
  - `crates/shot-platform/src/win32/settings.rs:134, 175` (allocates a fresh `Vec<u16>` per label and creates/destroys a compatible DC + DIB on every `WM_PAINT`)
  - `crates/shot-platform/src/win32/mod.rs:332-347` (`QueryPerformanceFrequency` syscall invoked on every `monotonic_micros()` call despite frequency being fixed for the OS boot)
- **Proposed Fix:**
  - Use `const` UTF-16 arrays (`const fn` or `[u16; N]`) for static Win32 literals (`dialog.rs`, `http.rs`).
  - Use a stack array `[0u32; 48 * 48]` in `win32/record.rs:119`.
  - Cache `QueryPerformanceFrequency` in an `AtomicU64` (initialized once on first call).
  - Reuse a stack `[u16; 128]` scratch buffer when drawing short labels in `win32/settings.rs`.
- **Risk:** None.

---

### OPT-33 — `Low` — Scalar `Vec::push` Loop in Windows Audio Capture Callback
- **Category:** Rust-Specific Overhead
- **Location:** `crates/shot-platform/src/win32/audio.rs:254-258` (`capture_wasapi_loop`)
- **Problem:** Copies WASAPI PCM audio frames into the capture buffer via an element-by-element scalar `for` loop with `push()` instead of a single `extend_from_slice` over `core::slice::from_raw_parts`.
- **Proposed Fix:** Construct `&[i16]` / `&[f32]` via `from_raw_parts` (bounded by `num_frames * channels`) and call `buf.extend_from_slice(slice)`.
- **Risk:** Very Low. Verify slice alignment before `from_raw_parts`.

---

### OPT-34 — `Low` — Unnecessary `.collect::<Vec<u8>>()` & Per-Entry `to_ascii_lowercase()` in Linux Platform Helpers
- **Category:** Rust-Specific Overhead
- **Location:**
  - `crates/shot-platform/src/linux/portal.rs:536-546` (collects URI bytes into a temporary `Vec<u8>` unnecessarily)
  - `crates/shot-platform/src/linux/freetype.rs:57` (`to_ascii_lowercase()` allocates a `String` for every directory entry while scanning `/usr/share/fonts`)
- **Proposed Fix:**
  - Stream/borrow bytes directly in `portal.rs` without intermediate `.collect()`.
  - Use `eq_ignore_ascii_case` / ASCII byte suffix matching in `freetype.rs:57` (zero heap allocations per font file).
- **Risk:** None.

---

### OPT-35 — `Low` — Owned Parameters (`Vec<T>`, `String`) Where Slices (`&[T]`, `&str`) Suffice
- **Category:** Rust-Specific Overhead
- **Location:**
  - `crates/shot-platform/src/ai_exec.rs:64-85` (`find_ort_library`, `find_model_file` recompute and own `Vec<String>` from `candidate_models_dirs` on every call)
  - `crates/shot-core/src/settings_bar.rs:274` (`format_hotkey` allocates a `String` even when callers could format into a `&mut String` or stack buffer)
  - `crates/shot-app/src/main.rs:422` (`opts.clone()` in `SaveAs` arm solely to pass modified save path to `export_capture`)
- **Proposed Fix:**
  - Add internal `find_file_in_dirs(dirs: &[String], filename: &str) -> Option<String>` in `ai_exec.rs`.
  - Pass `&export_path` override or mutate `opts` directly (since `OverlayAction::SaveAs` exits immediately after `export_capture` and `opts` is never used again!).
- **Risk:** None.

---

### OPT-36 — `Low` — Heap Allocations Between `fork()` and `execvp()` in Linux Recorder (Async-Signal-Safety)
- **Category:** Rust-Specific Overhead / Correctness & Safety
- **Location:** `crates/shot-platform/src/linux/record.rs:248-300, 535-552` (FFmpeg / `pw-record` child spawning)
- **Problem:** Building `CString` / `Vec<*const c_char>` argument vectors **after** `fork()` inside the child process executes heap allocations (`malloc`) in a post-fork multithreaded environment, which is not async-signal-safe and wastes work in the child.
- **Proposed Fix:** Construct all `CString` arguments and the `argv: Vec<*const c_char>` pointer array **before** calling `fork()`, so the child executes strictly async-signal-safe syscalls (`dup2`, `close`, `execvp`, `_exit`).
- **Risk:** Low. Standard POSIX best practice; improves both safety and spawn latency.

---

## Prioritized Execution Plan (Safe, Independent Batches)

Each batch is self-contained, independently testable, and preserves all `AGENTS.md` gates (`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -W clippy::perf -D warnings`, `cargo check-linux`, and `release-min` binary size `<= 450 KB`).

### Batch 1 — Zero-Risk Quick Wins & Dead Code Cleanup (`~1–2 hours`)
- **Items:** `OPT-10`, `OPT-21`, `OPT-28`, `OPT-29`, `OPT-31`, `OPT-32`, `OPT-33`, `OPT-34`, `OPT-35`
- **Impact:** Eliminates wasted 15 MB SHA-256 disk hashing during AI model installs, removes ~200 lines of dead code, fixes config/OCR buffer reallocations, caches QPC frequency, and cuts Win32/Linux micro-allocations.
- **Verification:** `cargo test --workspace`, `cargo clippy -- -W clippy::perf -D warnings`, `cargo check-linux`, `.\scripts\build.ps1`.

### Batch 2 — `shot-core` Algorithmic Hot-Paths: BG Removal & Window Detection (`~3–4 hours`)
- **Items:** `OPT-04`, `OPT-05`, `OPT-08`, `OPT-17`, `OPT-19`, `OPT-25`, `OPT-30` (`filter.rs` portion)
- **Impact:** **10–20× speedup** on default `RgbSoftThreshold` & `CbCrChromaKey` BG removal, eliminates 99.9% of wasted `isqrt_u32` calls in `MultiCueV3` Stage 3–4, fixes L1 cache thrashing in `detect_window_rects`, and accelerates `apply_box_blur_band` interior divisions.
- **Verification:** All existing `filter::tests::*` tests + benchmark 1080p runtime for all 3 BG removal algorithms & `detect_window_rects`.

### Batch 3 — `shot-core` UI, Rasterizer, GIF, Scroll & Eraser Optimizations (`~3–4 hours`)
- **Items:** `OPT-06`, `OPT-07`, `OPT-13`, `OPT-14`, `OPT-15`, `OPT-16`, `OPT-18`, `OPT-20`, `OPT-22`, `OPT-23`
- **Impact:** Eliminates `O(N^2)` toolbar layout rescans, cuts SV color-wheel & magnifier math by ~85%, removes per-pixel bounds checks in all SDF primitives, eliminates `draw_ellipse_outline` overdraw, fuses GIF quantization + delta bbox into 1 pass, halves `ScrollStitcher` work with 0 per-frame allocs, and deduplicates OBB/math helpers.
- **Verification:** `cargo test -p shot-core`, visual sanity check of toolbar/color-wheel/circle/OBB/eraser/magnifier, `release-min` size check.

### Batch 4 — Zero-Copy Recording, Scroll Capture, FreeType & ONNX OCR Pipeline (`~4–6 hours`)
- **Items:** `OPT-01`, `OPT-02`, `OPT-03`, `OPT-09`, `OPT-11`, `OPT-12`, `OPT-27`, `OPT-36`
- **Impact:** Eliminates **250–500 MB/s** PipeWire clone churn on Linux, stops 30 FPS X11/SHM & Win32 GDI kernel teardown churn, cuts Linux FreeType rasterization by >50%+, eliminates multi-MB ONNX output `.to_vec()` copies & double DLL loads, and makes Linux `fork()`/`execvp()` async-signal-safe.
- **Verification:** Windows 1080p MP4/GIF recording + scroll capture + ONNX OCR smoke tests; Linux `cargo check-linux` + Wayland/X11 verification.

### Batch 5 — Binary-Size Deduplication Across `shot-app` & `shot-platform` (`~3–4 hours`)
- **Items:** `OPT-24`, `OPT-26`, `OPT-30` (`shot-platform` portion)
- **Impact:** Consolidates 5× export-bake branches in `main.rs`, 9× Win32 UTF-16 & 11× `BITMAPINFO` helpers, and ~1,000+ lines of duplicated Wayland/X11/D-Bus FFI boilerplate. Expected **~15–30 KB** `RustShot.exe` size reduction (well below `450 KB` gate) and **~40–70 KB** Linux binary size reduction.
- **Verification:** Full `cargo test --workspace`, `cargo clippy -- -W clippy::perf -D warnings`, `cargo check-linux`, and before/after `release-min` binary size comparison.

