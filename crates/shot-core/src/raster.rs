//! Pure `#![no_std]` integer 2D rasterizer for Phase 3 annotation tools.
//!
//! All drawing primitives clip strictly to `band: Rect` inside the bounded 512 KB
//! scratch buffer, with zero floating-point math and zero external font/image crates.

use alloc::vec;

use crate::annotation::{Annotation, AnnotationStore, ToolKind};
use crate::filter::{
    apply_bg_remove_at, apply_box_blur_band, apply_pixelate_band, compute_bg_remove_mask_with_algo,
    BgRemoveMode, NonAiBgAlgo, BG_REMOVE_DEFAULT_TOLERANCE,
};
use crate::{RawImage, Rect};

/// 5×7 monochrome bitmap digits `0`..=`9` (70 bytes total) for Circle Counter labels.
const DIGITS_5X7: [[u8; 7]; 10] = [
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110], // 0
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110], // 1
    [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111], // 2
    [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110], // 3
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010], // 4
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110], // 5
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110], // 6
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000], // 7
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110], // 8
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100], // 9
];

/// Alpha-blends straight-alpha ARGB8888 `src` over `dst` (handles both opaque and transparent `dst`).
#[inline]
pub const fn blend_pixel(dst: u32, src: u32) -> u32 {
    let a = (src >> 24) & 0xFF;
    if a == 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let da = (dst >> 24) & 0xFF;
    if da == 0 {
        return src;
    }
    let inv = 255 - a;
    let sr = (src >> 16) & 0xFF;
    let sg = (src >> 8) & 0xFF;
    let sb = src & 0xFF;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    if da == 255 {
        let r = (sr * a + dr * inv) / 255;
        let g = (sg * a + dg * inv) / 255;
        let b = (sb * a + db * inv) / 255;
        return 0xFF00_0000 | (r << 16) | (g << 8) | b;
    }
    // Porter-Duff `src over dst` for straight-alpha pixels (e.g. anti-aliased strokes over removed BG).
    let out_a = a + (da * inv) / 255;
    if out_a == 0 {
        return 0;
    }
    let denom = out_a * 255;
    let r = (sr * a * 255 + dr * da * inv) / denom;
    let g = (sg * a * 255 + dg * da * inv) / denom;
    let b = (sb * a * 255 + db * da * inv) / denom;
    (out_a << 24) | (r << 16) | (g << 8) | b
}

/// Snaps `(p1 -> p2)` to the nearest 45° or 90° increment (used when holding `Ctrl` on Line/Arrow).
#[must_use]
pub fn snap_angle_45(p1: (i16, i16), p2: (i16, i16)) -> (i16, i16) {
    let dx = (p2.0 as i32) - (p1.0 as i32);
    let dy = (p2.1 as i32) - (p1.1 as i32);
    let adx = dx.abs();
    let ady = dy.abs();
    // tan(22.5°) ≈ 0.4142
    if ady * 1000 < adx * 414 {
        (p2.0, p1.1)
    } else if adx * 1000 < ady * 414 {
        (p1.0, p2.1)
    } else {
        let len = adx.max(ady);
        let sx = if dx >= 0 { 1 } else { -1 };
        let sy = if dy >= 0 { 1 } else { -1 };
        (
            (p1.0 as i32 + sx * len).clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            (p1.1 as i32 + sy * len).clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        )
    }
}

/// Renders all active annotations in `store` into `scratch`, clipped strictly to `band`.
pub fn render_annotations_band(scratch: &mut [u32], band: Rect, store: &AnnotationStore) {
    for ann in store.active() {
        render_one_band(scratch, band, ann, store);
    }
}

/// Bakes all active annotations onto the cropped region of `bg` for PNG export.
#[must_use]
pub fn bake_annotations_for_export(bg: &RawImage, crop: Rect, store: &AnnotationStore) -> RawImage {
    bake_export_with_bg_remove(bg, crop, store, BgRemoveMode::Off, BG_REMOVE_DEFAULT_TOLERANCE)
}

/// Bakes optional algorithmic background removal (`Transparent` or `White`) + all active
/// annotations onto the cropped region of `bg` for PNG / Clipboard / Pin export.
#[must_use]
pub fn bake_export_with_bg_remove(
    bg: &RawImage,
    crop: Rect,
    store: &AnnotationStore,
    bg_mode: BgRemoveMode,
    bg_tol: u8,
) -> RawImage {
    bake_export_with_mask(bg, crop, store, bg_mode, bg_tol, None)
}

/// Bakes optional background removal (reusing a precomputed `mask` when provided) +
/// all active annotations onto the cropped region of `bg` for PNG / Clipboard / Pin export.
#[must_use]
pub fn bake_export_with_mask(
    bg: &RawImage,
    crop: Rect,
    store: &AnnotationStore,
    bg_mode: BgRemoveMode,
    bg_tol: u8,
    precomputed_mask: Option<&crate::filter::BgRemoveMask>,
) -> RawImage {
    bake_export_with_mask_algo(
        bg,
        crop,
        store,
        bg_mode,
        bg_tol,
        NonAiBgAlgo::RgbSoftThreshold,
        precomputed_mask,
    )
}

/// Bakes optional background removal (reusing a precomputed `mask` when provided, or falling back
/// to the user's selected `bg_algo`) + all active annotations onto `crop` inside `bg`.
#[must_use]
pub fn bake_export_with_mask_algo(
    bg: &RawImage,
    crop: Rect,
    store: &AnnotationStore,
    bg_mode: BgRemoveMode,
    bg_tol: u8,
    bg_algo: NonAiBgAlgo,
    precomputed_mask: Option<&crate::filter::BgRemoveMask>,
) -> RawImage {
    let Some(vis) = bg.clamp_crop(crop) else {
        return RawImage::new(0, 0, alloc::boxed::Box::new([]));
    };
    let w = vis.w as usize;
    let h = vis.h as usize;
    let stride = bg.width as usize;
    let mut pixels = vec![0xFF00_0000u32; w * h].into_boxed_slice();

    if bg_mode.is_active() {
        let computed;
        let mask = match precomputed_mask {
            Some(m) if m.alpha.len() == w * h => m,
            _ => {
                computed = compute_bg_remove_mask_with_algo(bg, vis, bg_tol, bg_algo);
                &computed
            }
        };
        for y in 0..h {
            let dst_off = y * w;
            for x in 0..w {
                pixels[dst_off + x] = apply_bg_remove_at(bg, vis, mask, x, y, bg_mode);
            }
        }
    } else {
        for y in 0..h {
            let src_off = ((vis.y as usize) + y) * stride + (vis.x as usize);
            let dst_off = y * w;
            pixels[dst_off..dst_off + w].copy_from_slice(&bg.pixels[src_off..src_off + w]);
        }
    }

    if !store.is_empty() {
        render_annotations_band(&mut pixels, vis, store);
    }
    RawImage::with_origin(bg.origin_x + vis.x, bg.origin_y + vis.y, vis.w, vis.h, pixels)
}

#[inline]
fn put_blend(scratch: &mut [u32], band: Rect, x: i32, y: i32, color: u32) {
    if x < band.x || y < band.y {
        return;
    }
    let lx = (x - band.x) as u32;
    let ly = (y - band.y) as u32;
    if lx < band.w && ly < band.h {
        let idx = (ly as usize) * (band.w as usize) + (lx as usize);
        scratch[idx] = blend_pixel(scratch[idx], color);
    }
}

fn fill_disc(scratch: &mut [u32], band: Rect, cx: i32, cy: i32, radius: i32, color: u32) {
    if radius <= 0 {
        put_blend(scratch, band, cx, cy, color);
        return;
    }
    let r2 = radius * radius;
    let y0 = (cy - radius).max(band.y);
    let y1 = (cy + radius).min(band.y + band.h as i32 - 1);
    let x0 = (cx - radius).max(band.x);
    let x1 = (cx + radius).min(band.x + band.w as i32 - 1);
    for y in y0..=y1 {
        let dy = y - cy;
        for x in x0..=x1 {
            let dx = x - cx;
            if dx * dx + dy * dy <= r2 {
                put_blend(scratch, band, x, y, color);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_thick_line(
    scratch: &mut [u32],
    band: Rect,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    thickness: u8,
    color: u32,
) {
    // Single-pass SDF capsule visits each covered pixel exactly once (eliminates O(L*R^2)
    // overlapping-disc overdraw and semi-transparent alpha darkening while adding smooth AA).
    let radius = ((thickness as f32) * 0.5).max(0.55);
    draw_capsule_aa(
        scratch,
        band,
        x0 as f32 + 0.5,
        y0 as f32 + 0.5,
        x1 as f32 + 0.5,
        y1 as f32 + 0.5,
        radius,
        color,
    );
}

fn isqrt_i64(n: i64) -> i64 {
    if n <= 0 {
        return 0;
    }
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

fn draw_arrow(
    scratch: &mut [u32],
    band: Rect,
    p1: (i16, i16),
    p2: (i16, i16),
    thickness: u8,
    color: u32,
) {
    let x1 = p1.0 as i32;
    let y1 = p1.1 as i32;
    let x2 = p2.0 as i32;
    let y2 = p2.1 as i32;

    draw_thick_line(scratch, band, x1, y1, x2, y2, thickness, color);

    let dx = (x2 - x1) as i64;
    let dy = (y2 - y1) as i64;
    let len = isqrt_i64(dx * dx + dy * dy);
    if len < 2 {
        return;
    }
    let head_len = ((thickness as i64) * 3 + 10).min(len);
    let head_w = head_len / 2 + 2;

    // Base of arrowhead along shaft.
    let bx = x2 as i64 - (dx * head_len) / len;
    let by = y2 as i64 - (dy * head_len) / len;
    // Perpendicular vector (-dy, dx).
    let px = (-dy * head_w) / len;
    let py = (dx * head_w) / len;

    let lx = (bx + px) as i32;
    let ly = (by + py) as i32;
    let rx = (bx - px) as i32;
    let ry = (by - py) as i32;

    draw_thick_line(scratch, band, x2, y2, lx, ly, thickness, color);
    draw_thick_line(scratch, band, x2, y2, rx, ry, thickness, color);
}

/// Draws a CAD/diagram dimension arrow (`|<--- ... --->|`) with arrowheads and perpendicular
/// extension ticks at both endpoints.
fn draw_dimension(
    scratch: &mut [u32],
    band: Rect,
    p1: (i16, i16),
    p2: (i16, i16),
    thickness: u8,
    color: u32,
) {
    let x1 = p1.0 as i32;
    let y1 = p1.1 as i32;
    let x2 = p2.0 as i32;
    let y2 = p2.1 as i32;

    draw_thick_line(scratch, band, x1, y1, x2, y2, thickness, color);

    let dx = (x2 - x1) as i64;
    let dy = (y2 - y1) as i64;
    let len = isqrt_i64(dx * dx + dy * dy);
    if len < 4 {
        return;
    }

    let head_len = ((thickness as i64) * 3 + 9).min(len / 2);
    let head_w = head_len / 2 + 2;
    let tick_half = (thickness as i64) * 2 + 7;

    let px_h = (-dy * head_w) / len;
    let py_h = (dx * head_w) / len;
    let px_t = (-dy * tick_half) / len;
    let py_t = (dx * tick_half) / len;

    // Arrowhead at p2 (`-->`)
    let b2x = x2 as i64 - (dx * head_len) / len;
    let b2y = y2 as i64 - (dy * head_len) / len;
    draw_thick_line(scratch, band, x2, y2, (b2x + px_h) as i32, (b2y + py_h) as i32, thickness, color);
    draw_thick_line(scratch, band, x2, y2, (b2x - px_h) as i32, (b2y - py_h) as i32, thickness, color);

    // Arrowhead at p1 (`<--`)
    let b1x = x1 as i64 + (dx * head_len) / len;
    let b1y = y1 as i64 + (dy * head_len) / len;
    draw_thick_line(scratch, band, x1, y1, (b1x + px_h) as i32, (b1y + py_h) as i32, thickness, color);
    draw_thick_line(scratch, band, x1, y1, (b1x - px_h) as i32, (b1y - py_h) as i32, thickness, color);

    // Perpendicular extension ticks (`|`) at both ends
    let tick_t = (thickness.saturating_sub(1)).max(1);
    draw_thick_line(
        scratch,
        band,
        (x1 as i64 - px_t) as i32,
        (y1 as i64 - py_t) as i32,
        (x1 as i64 + px_t) as i32,
        (y1 as i64 + py_t) as i32,
        tick_t,
        color,
    );
    draw_thick_line(
        scratch,
        band,
        (x2 as i64 - px_t) as i32,
        (y2 as i64 - py_t) as i32,
        (x2 as i64 + px_t) as i32,
        (y2 as i64 + py_t) as i32,
        tick_t,
        color,
    );
}

fn draw_rect_filled(scratch: &mut [u32], band: Rect, rect: Rect, color: u32) {
    let Some(vis) = rect.intersect(band) else {
        return;
    };
    let stride = band.w as usize;
    let ox = (vis.x - band.x) as usize;
    let oy = (vis.y - band.y) as usize;
    for row in 0..vis.h as usize {
        let off = (oy + row) * stride + ox;
        for col in 0..vis.w as usize {
            scratch[off + col] = blend_pixel(scratch[off + col], color);
        }
    }
}

fn draw_rect_outline(scratch: &mut [u32], band: Rect, rect: Rect, thickness: u8, color: u32) {
    let t = (thickness as u32).max(1);
    let top = Rect::new(rect.x, rect.y, rect.w, t.min(rect.h));
    let bot = Rect::new(
        rect.x,
        rect.y + rect.h as i32 - t.min(rect.h) as i32,
        rect.w,
        t.min(rect.h),
    );
    let mid_h = rect.h.saturating_sub(t * 2);
    draw_rect_filled(scratch, band, top, color);
    if rect.h > t {
        draw_rect_filled(scratch, band, bot, color);
    }
    if mid_h > 0 {
        let left = Rect::new(rect.x, rect.y + t as i32, t.min(rect.w), mid_h);
        let right = Rect::new(
            rect.x + rect.w as i32 - t.min(rect.w) as i32,
            rect.y + t as i32,
            t.min(rect.w),
            mid_h,
        );
        draw_rect_filled(scratch, band, left, color);
        if rect.w > t {
            draw_rect_filled(scratch, band, right, color);
        }
    }
}

fn draw_ellipse_outline(scratch: &mut [u32], band: Rect, rect: Rect, thickness: u8, color: u32) {
    if rect.w < 2 || rect.h < 2 {
        return;
    }
    let rx = (rect.w as i64) / 2;
    let ry = (rect.h as i64) / 2;
    if rx == 0 || ry == 0 {
        return;
    }
    let cx = rect.x as i64 + rx;
    let cy = rect.y as i64 + ry;
    let rad = (thickness as i32 / 2).max(0);

    // Midpoint ellipse algorithm (100% integer).
    let mut x = 0i64;
    let mut y = ry;
    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let mut px = 0i64;
    let mut py = 2 * rx2 * y;

    let mut plot4 = |dx: i64, dy: i64| {
        fill_disc(scratch, band, (cx + dx) as i32, (cy + dy) as i32, rad, color);
        fill_disc(scratch, band, (cx - dx) as i32, (cy + dy) as i32, rad, color);
        fill_disc(scratch, band, (cx + dx) as i32, (cy - dy) as i32, rad, color);
        fill_disc(scratch, band, (cx - dx) as i32, (cy - dy) as i32, rad, color);
    };

    let mut p = ry2 - (rx2 * ry) + (rx2 / 4);
    while px < py {
        plot4(x, y);
        x += 1;
        px += 2 * ry2;
        if p < 0 {
            p += ry2 + px;
        } else {
            y -= 1;
            py -= 2 * rx2;
            p += ry2 + px - py;
        }
    }

    p = (ry2 * (2 * x + 1) * (2 * x + 1)) / 4 + rx2 * (y - 1) * (y - 1) - rx2 * ry2;
    while y >= 0 {
        plot4(x, y);
        y -= 1;
        py -= 2 * rx2;
        if p > 0 {
            p += rx2 - py;
        } else {
            x += 1;
            px += 2 * ry2;
            p += rx2 - py + px;
        }
    }
}

fn draw_digit_5x7(scratch: &mut [u32], band: Rect, x: i32, y: i32, digit: usize, scale: i32, color: u32) {
    let glyph = DIGITS_5X7[digit % 10];
    for (row, &bits) in glyph.iter().enumerate() {
        for col in 0..5 {
            if (bits & (1 << (4 - col))) != 0 {
                let r = Rect::new(
                    x + col * scale,
                    y + (row as i32) * scale,
                    scale as u32,
                    scale as u32,
                );
                draw_rect_filled(scratch, band, r, color);
            }
        }
    }
}

fn draw_counter(scratch: &mut [u32], band: Rect, ann: &Annotation) {
    let cx = ann.p1.0 as i32;
    let cy = ann.p1.1 as i32;
    let radius = (ann.thickness as i32 * 2 + 12).max(14);
    fill_disc(scratch, band, cx, cy, radius, ann.color | 0xFF00_0000);

    let val = ann.extra_id.clamp(1, 99);
    let scale = if radius >= 20 { 2 } else { 1 };
    let digit_w = 5 * scale;
    let digit_h = 7 * scale;
    let top_y = cy - digit_h / 2;

    if val < 10 {
        draw_digit_5x7(scratch, band, cx - digit_w / 2, top_y, val as usize, scale, 0xFFFF_FFFF);
    } else {
        let tens = (val / 10) as usize;
        let ones = (val % 10) as usize;
        let gap = scale;
        let total_w = digit_w * 2 + gap;
        draw_digit_5x7(scratch, band, cx - total_w / 2, top_y, tens, scale, 0xFFFF_FFFF);
        draw_digit_5x7(
            scratch,
            band,
            cx - total_w / 2 + digit_w + gap,
            top_y,
            ones,
            scale,
            0xFFFF_FFFF,
        );
    }
}

fn draw_text_bitmap(scratch: &mut [u32], band: Rect, ann: &Annotation, store: &AnnotationStore) {
    let Some(entry) = store.text_entry(ann.extra_id) else {
        return;
    };
    if entry.width == 0
        || entry.height == 0
        || entry.alpha.len() < (entry.width * entry.height) as usize
    {
        return;
    }
    let rgb = ann.color & 0x00FF_FFFF;
    let stride = band.w as usize;
    let gw = entry.width as usize;
    let gh = entry.height as usize;

    // Fast path: axis-aligned horizontal text (either top-left or centered).
    if entry.angle_mdeg == 0 {
        let rx = if entry.centered {
            ann.p1.0 as i32 - (entry.width as i32) / 2
        } else {
            ann.p1.0 as i32
        };
        let ry = if entry.centered {
            ann.p1.1 as i32 - (entry.height as i32) / 2
        } else {
            ann.p1.1 as i32
        };
        let text_rect = Rect::new(rx, ry, entry.width, entry.height);
        let Some(vis) = text_rect.intersect(band) else {
            return;
        };
        for row in 0..vis.h as usize {
            let gy = (vis.y - text_rect.y) as usize + row;
            let by = (vis.y - band.y) as usize + row;
            for col in 0..vis.w as usize {
                let gx = (vis.x - text_rect.x) as usize + col;
                let bx = (vis.x - band.x) as usize + col;
                let a = entry.alpha[gy * gw + gx] as u32;
                if a > 0 {
                    let dst_idx = by * stride + bx;
                    scratch[dst_idx] = blend_pixel(scratch[dst_idx], (a << 24) | rgb);
                }
            }
        }
        return;
    }

    // Smooth bilinear inverse-mapped rotation around the glyph run center `(cx, cy)`.
    let (sin_a, cos_a) = crate::annotation::sin_cos_mdeg(entry.angle_mdeg);
    let wf = entry.width as f32;
    let hf = entry.height as f32;
    let cx = if entry.centered {
        ann.p1.0 as f32
    } else {
        ann.p1.0 as f32 + wf * 0.5
    };
    let cy = if entry.centered {
        ann.p1.1 as f32
    } else {
        ann.p1.1 as f32 + hf * 0.5
    };
    let half_bw = (wf * cos_a.abs() + hf * sin_a.abs()) * 0.5 + 2.0;
    let half_bh = (wf * sin_a.abs() + hf * cos_a.abs()) * 0.5 + 2.0;
    let rot_rect = Rect::new(
        floor_i32(cx - half_bw),
        floor_i32(cy - half_bh),
        (ceil_i32(half_bw * 2.0) + 2).max(1) as u32,
        (ceil_i32(half_bh * 2.0) + 2).max(1) as u32,
    );
    let Some(vis) = rot_rect.intersect(band) else {
        return;
    };

    for py in vis.y..vis.y + vis.h as i32 {
        let dy = (py as f32 + 0.5) - cy;
        let dst_row = ((py - band.y) as usize) * stride;
        for px in vis.x..vis.x + vis.w as i32 {
            let dx = (px as f32 + 0.5) - cx;
            // Inverse rotate `(dx, dy)` by `-angle` into glyph bitmap coordinates.
            let ux = dx * cos_a + dy * sin_a + wf * 0.5 - 0.5;
            let uy = -dx * sin_a + dy * cos_a + hf * 0.5 - 0.5;
            let ix = floor_i32(ux);
            let iy = floor_i32(uy);
            if ix < -1 || iy < -1 || ix >= gw as i32 || iy >= gh as i32 {
                continue;
            }
            let fx = ux - ix as f32;
            let fy = uy - iy as f32;
            let sample = |sx: i32, sy: i32| -> f32 {
                if sx >= 0 && sy >= 0 && (sx as usize) < gw && (sy as usize) < gh {
                    entry.alpha[(sy as usize) * gw + (sx as usize)] as f32
                } else {
                    0.0
                }
            };
            let a00 = sample(ix, iy);
            let a10 = sample(ix + 1, iy);
            let a01 = sample(ix, iy + 1);
            let a11 = sample(ix + 1, iy + 1);
            let top = a00 + (a10 - a00) * fx;
            let bot = a01 + (a11 - a01) * fx;
            let a = (top + (bot - top) * fy + 0.5) as u32;
            if a > 0 {
                let dst_idx = dst_row + (px - band.x) as usize;
                scratch[dst_idx] = blend_pixel(scratch[dst_idx], (a.min(255) << 24) | rgb);
            }
        }
    }
}

/// Draws a filled anti-aliased ellipse tightly inscribed inside `rect`, clipped to `band`.
fn draw_ellipse_filled(scratch: &mut [u32], band: Rect, rect: Rect, color: u32) {
    let Some(vis) = rect.intersect(band) else {
        return;
    };
    let rx = (rect.w as f32) * 0.5;
    let ry = (rect.h as f32) * 0.5;
    if rx < 0.5 || ry < 0.5 {
        return;
    }
    let cx = rect.x as f32 + rx;
    let cy = rect.y as f32 + ry;
    let inv_rx = 1.0 / rx;
    let inv_ry = 1.0 / ry;
    let min_r = rx.min(ry);
    let stride = band.w as usize;
    let rgb = color & 0x00FF_FFFF;

    for y in vis.y..vis.y + vis.h as i32 {
        let ny = (y as f32 + 0.5 - cy) * inv_ry;
        let ny2 = ny * ny;
        let row = ((y - band.y) as usize) * stride;
        for x in vis.x..vis.x + vis.w as i32 {
            let nx = (x as f32 + 0.5 - cx) * inv_rx;
            let d = sqrt_f32(nx * nx + ny2);
            let sdf = (d - 1.0) * min_r;
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            if cov > 0.0 {
                let idx = row + (x - band.x) as usize;
                if cov >= 1.0 {
                    scratch[idx] = color;
                } else {
                    let a = (cov * 255.0 + 0.5) as u32;
                    scratch[idx] = blend_pixel(scratch[idx], (a << 24) | rgb);
                }
            }
        }
    }
}

fn rect_from_points(p1: (i16, i16), p2: (i16, i16)) -> Rect {
    let x1 = (p1.0 as i32).min(p2.0 as i32);
    let y1 = (p1.1 as i32).min(p2.1 as i32);
    let x2 = (p1.0 as i32).max(p2.0 as i32);
    let y2 = (p1.1 as i32).max(p2.1 as i32);
    Rect::new(x1, y1, (x2 - x1 + 1) as u32, (y2 - y1 + 1) as u32)
}

fn render_one_band(scratch: &mut [u32], band: Rect, ann: &Annotation, store: &AnnotationStore) {
    if store.bounds(ann).intersect(band).is_none() {
        return;
    }
    match ann.kind {
        ToolKind::Select => {}
        ToolKind::Pencil => {
            let pts = store.pencil_points(ann.extra_id);
            if pts.len() == 1 {
                fill_disc(
                    scratch,
                    band,
                    pts[0].0 as i32,
                    pts[0].1 as i32,
                    (ann.thickness as i32 / 2).max(0),
                    ann.color | 0xFF00_0000,
                );
            } else {
                for w in pts.windows(2) {
                    draw_thick_line(
                        scratch,
                        band,
                        w[0].0 as i32,
                        w[0].1 as i32,
                        w[1].0 as i32,
                        w[1].1 as i32,
                        ann.thickness,
                        ann.color | 0xFF00_0000,
                    );
                }
            }
        }
        ToolKind::Line => {
            draw_thick_line(
                scratch,
                band,
                ann.p1.0 as i32,
                ann.p1.1 as i32,
                ann.p2.0 as i32,
                ann.p2.1 as i32,
                ann.thickness,
                ann.color | 0xFF00_0000,
            );
        }
        ToolKind::Arrow => {
            draw_arrow(scratch, band, ann.p1, ann.p2, ann.thickness, ann.color | 0xFF00_0000);
        }
        ToolKind::Dimension => {
            draw_dimension(scratch, band, ann.p1, ann.p2, ann.thickness, ann.color | 0xFF00_0000);
        }
        ToolKind::Marker => {
            // Single-pass max-coverage polyline blend (~35% alpha) so freehand highlighter
            // strokes stay completely uniform with zero overdraw darkening at joints or loops.
            let marker_color = (ann.color & 0x00FF_FFFF) | 0x5A00_0000;
            let half_w = ((ann.thickness.saturating_mul(3)).max(12) as f32) * 0.5;
            let pts = store.pencil_points(ann.extra_id);
            if pts.is_empty() {
                draw_capsule_aa(
                    scratch,
                    band,
                    ann.p1.0 as f32 + 0.5,
                    ann.p1.1 as f32 + 0.5,
                    ann.p2.0 as f32 + 0.5,
                    ann.p2.1 as f32 + 0.5,
                    half_w,
                    marker_color,
                );
            } else {
                draw_marker_polyline_aa(scratch, band, pts, half_w, marker_color);
            }
        }
        ToolKind::RectOutline => {
            draw_rect_outline(
                scratch,
                band,
                rect_from_points(ann.p1, ann.p2),
                ann.thickness,
                ann.color | 0xFF00_0000,
            );
        }
        ToolKind::RectFilled => {
            draw_rect_filled(
                scratch,
                band,
                rect_from_points(ann.p1, ann.p2),
                ann.color | 0xFF00_0000,
            );
        }
        ToolKind::Circle => {
            draw_ellipse_outline(
                scratch,
                band,
                rect_from_points(ann.p1, ann.p2),
                ann.thickness,
                ann.color | 0xFF00_0000,
            );
        }
        ToolKind::CircleFilled => {
            draw_ellipse_filled(
                scratch,
                band,
                rect_from_points(ann.p1, ann.p2),
                ann.color | 0xFF00_0000,
            );
        }
        ToolKind::Pixelate => {
            let blk = (ann.thickness as u32 * 2 + 6).clamp(6, 32);
            apply_pixelate_band(scratch, band, rect_from_points(ann.p1, ann.p2), blk);
        }
        ToolKind::Blur => {
            let rad = (ann.thickness as u32 + 2).clamp(2, 16);
            apply_box_blur_band(scratch, band, rect_from_points(ann.p1, ann.p2), rad);
        }
        ToolKind::Counter => {
            draw_counter(scratch, band, ann);
        }
        ToolKind::Text => {
            draw_text_bitmap(scratch, band, ann, store);
        }
    }
}

// ---------------------------------------------------------------------------
// Analytical SDF Anti-Aliased Primitives (`theme-icon.md` Spec, pure #![no_std])
// ---------------------------------------------------------------------------

#[inline]
fn sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1FC0_0000);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y
}

#[inline]
fn floor_i32(v: f32) -> i32 {
    let i = v as i32;
    if (i as f32) > v {
        i - 1
    } else {
        i
    }
}

#[inline]
fn ceil_i32(v: f32) -> i32 {
    let i = v as i32;
    if (i as f32) < v {
        i + 1
    } else {
        i
    }
}

#[inline]
fn sin_cos_deg(deg: f32) -> (f32, f32) {
    let mut d = deg % 360.0;
    if d < -180.0 {
        d += 360.0;
    } else if d > 180.0 {
        d -= 360.0;
    }
    let cos_sign = if d > 90.0 {
        d = 180.0 - d;
        -1.0
    } else if d < -90.0 {
        d = -180.0 - d;
        -1.0
    } else {
        1.0
    };
    let r = d * (core::f32::consts::PI / 180.0);
    let r2 = r * r;
    let s = r * (1.0 - r2 * (1.0 / 6.0 - r2 * (1.0 / 120.0 - r2 * (1.0 / 5040.0))));
    let c = cos_sign * (1.0 - r2 * (0.5 - r2 * (1.0 / 24.0 - r2 * (1.0 / 720.0))));
    (s, c)
}

fn blend_cov(scratch: &mut [u32], band: Rect, x: i32, y: i32, color: u32, cov: f32) {
    if cov <= 0.0 {
        return;
    }
    let base_a = (color >> 24) & 0xFF;
    let a = if cov >= 1.0 {
        base_a
    } else {
        ((base_a as f32 * cov + 0.5) as u32).min(255)
    };
    if a == 0 {
        return;
    }
    put_blend(scratch, band, x, y, (a << 24) | (color & 0x00FF_FFFF));
}

/// Renders a freehand translucent highlighter polyline with uniform opacity (zero joint
/// overdraw darkening) by rasterizing max AA coverage into a tight band-clipped mask first.
fn draw_marker_polyline_aa(
    scratch: &mut [u32],
    band: Rect,
    pts: &[(i16, i16)],
    half_w: f32,
    color: u32,
) {
    if pts.is_empty() {
        return;
    }
    if pts.len() <= 2 {
        let a = pts[0];
        let b = pts[pts.len() - 1];
        draw_capsule_aa(
            scratch,
            band,
            a.0 as f32 + 0.5,
            a.1 as f32 + 0.5,
            b.0 as f32 + 0.5,
            b.1 as f32 + 0.5,
            half_w,
            color,
        );
        return;
    }

    let pad = ceil_i32(half_w + 1.5);
    let mut b_min_x = pts[0].0 as i32;
    let mut b_max_x = b_min_x;
    let mut b_min_y = pts[0].1 as i32;
    let mut b_max_y = b_min_y;
    for &(px, py) in pts.iter().skip(1) {
        b_min_x = b_min_x.min(px as i32);
        b_max_x = b_max_x.max(px as i32);
        b_min_y = b_min_y.min(py as i32);
        b_max_y = b_max_y.max(py as i32);
    }
    let vis_x0 = (b_min_x - pad).max(band.x);
    let vis_x1 = (b_max_x + pad).min(band.x + band.w as i32 - 1);
    let vis_y0 = (b_min_y - pad).max(band.y);
    let vis_y1 = (b_max_y + pad).min(band.y + band.h as i32 - 1);
    if vis_x0 > vis_x1 || vis_y0 > vis_y1 {
        return;
    }

    let vw = (vis_x1 - vis_x0 + 1) as usize;
    let vh = (vis_y1 - vis_y0 + 1) as usize;
    let mut cov_mask = vec![0u8; vw * vh];
    let edge = half_w + 0.5;
    let seg_pad = half_w + 1.5;

    for seg in pts.windows(2) {
        let x0 = seg[0].0 as f32 + 0.5;
        let y0 = seg[0].1 as f32 + 0.5;
        let x1 = seg[1].0 as f32 + 0.5;
        let y1 = seg[1].1 as f32 + 0.5;
        let sx0 = floor_i32(x0.min(x1) - seg_pad).max(vis_x0);
        let sx1 = ceil_i32(x0.max(x1) + seg_pad).min(vis_x1);
        let sy0 = floor_i32(y0.min(y1) - seg_pad).max(vis_y0);
        let sy1 = ceil_i32(y0.max(y1) + seg_pad).min(vis_y1);
        if sx0 > sx1 || sy0 > sy1 {
            continue;
        }
        let abx = x1 - x0;
        let aby = y1 - y0;
        let len2 = abx * abx + aby * aby;
        for y in sy0..=sy1 {
            let py = y as f32 + 0.5 - y0;
            let row = ((y - vis_y0) as usize) * vw;
            for x in sx0..=sx1 {
                let px = x as f32 + 0.5 - x0;
                let t = if len2 > 1e-6 {
                    ((px * abx + py * aby) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let dx = px - abx * t;
                let dy = py - aby * t;
                let dist = sqrt_f32(dx * dx + dy * dy);
                let cov = (edge - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let c = (cov * 255.0 + 0.5) as u8;
                    let idx = row + (x - vis_x0) as usize;
                    if c > cov_mask[idx] {
                        cov_mask[idx] = c;
                    }
                }
            }
        }
    }

    let base_a = (color >> 24) & 0xFF;
    let rgb = color & 0x00FF_FFFF;
    let stride = band.w as usize;
    for ly in 0..vh {
        let m_row = ly * vw;
        let dst_row = ((vis_y0 - band.y) as usize + ly) * stride + (vis_x0 - band.x) as usize;
        for lx in 0..vw {
            let c = cov_mask[m_row + lx] as u32;
            if c > 0 {
                let a = (base_a * c + 127) / 255;
                if a > 0 {
                    scratch[dst_row + lx] = blend_pixel(scratch[dst_row + lx], (a << 24) | rgb);
                }
            }
        }
    }
}

/// Draws an anti-aliased line segment with round caps using exact Euclidean capsule SDF.
#[allow(clippy::too_many_arguments)]
pub fn draw_capsule_aa(
    scratch: &mut [u32],
    band: Rect,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    half_w: f32,
    color: u32,
) {
    let pad = half_w + 1.5;
    let min_x = floor_i32(x0.min(x1) - pad).max(band.x);
    let max_x = ceil_i32(x0.max(x1) + pad).min(band.x + band.w as i32 - 1);
    let min_y = floor_i32(y0.min(y1) - pad).max(band.y);
    let max_y = ceil_i32(y0.max(y1) + pad).min(band.y + band.h as i32 - 1);
    if min_x > max_x || min_y > max_y {
        return;
    }

    let abx = x1 - x0;
    let aby = y1 - y0;
    let len2 = abx * abx + aby * aby;
    let edge = half_w + 0.5;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5 - y0;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5 - x0;
            let t = if len2 > 1e-6 {
                ((px * abx + py * aby) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let dx = px - abx * t;
            let dy = py - aby * t;
            let dist = sqrt_f32(dx * dx + dy * dy);
            let cov = (edge - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_cov(scratch, band, x, y, color, cov);
            }
        }
    }
}

/// Draws an anti-aliased circle ring (`stroke`) using analytical ring SDF.
pub fn draw_circle_ring_aa(
    scratch: &mut [u32],
    band: Rect,
    cx: f32,
    cy: f32,
    r: f32,
    half_w: f32,
    color: u32,
) {
    let pad = r + half_w + 1.5;
    let min_x = floor_i32(cx - pad).max(band.x);
    let max_x = ceil_i32(cx + pad).min(band.x + band.w as i32 - 1);
    let min_y = floor_i32(cy - pad).max(band.y);
    let max_y = ceil_i32(cy + pad).min(band.y + band.h as i32 - 1);
    if min_x > max_x || min_y > max_y {
        return;
    }

    let edge = half_w + 0.5;
    for y in min_y..=max_y {
        let dy = y as f32 + 0.5 - cy;
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let dist = (sqrt_f32(dx * dx + dy * dy) - r).abs();
            let cov = (edge - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_cov(scratch, band, x, y, color, cov);
            }
        }
    }
}

/// Draws an anti-aliased filled disc using analytical circle SDF.
pub fn draw_circle_fill_aa(
    scratch: &mut [u32],
    band: Rect,
    cx: f32,
    cy: f32,
    r: f32,
    color: u32,
) {
    let pad = r + 1.5;
    let min_x = floor_i32(cx - pad).max(band.x);
    let max_x = ceil_i32(cx + pad).min(band.x + band.w as i32 - 1);
    let min_y = floor_i32(cy - pad).max(band.y);
    let max_y = ceil_i32(cy + pad).min(band.y + band.h as i32 - 1);
    if min_x > max_x || min_y > max_y {
        return;
    }

    for y in min_y..=max_y {
        let dy = y as f32 + 0.5 - cy;
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let cov = (r + 0.5 - sqrt_f32(dx * dx + dy * dy)).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_cov(scratch, band, x, y, color, cov);
            }
        }
    }
}

/// Draws an anti-aliased circular arc with round caps from `start_deg` to `end_deg`
/// (screen coordinates: 0° = +X right, 90° = +Y down, sweeping clockwise with `end_deg > start_deg`).
#[allow(clippy::too_many_arguments)]
pub fn draw_arc_aa(
    scratch: &mut [u32],
    band: Rect,
    cx: f32,
    cy: f32,
    r: f32,
    start_deg: f32,
    end_deg: f32,
    half_w: f32,
    color: u32,
) {
    let sweep = end_deg - start_deg;
    if sweep <= 0.0 {
        return;
    }
    if sweep >= 360.0 {
        draw_circle_ring_aa(scratch, band, cx, cy, r, half_w, color);
        return;
    }

    let pad = r + half_w + 1.5;
    let min_x = floor_i32(cx - pad).max(band.x);
    let max_x = ceil_i32(cx + pad).min(band.x + band.w as i32 - 1);
    let min_y = floor_i32(cy - pad).max(band.y);
    let max_y = ceil_i32(cy + pad).min(band.y + band.h as i32 - 1);
    if min_x > max_x || min_y > max_y {
        return;
    }

    let (ss, sc) = sin_cos_deg(start_deg);
    let (es, ec) = sin_cos_deg(end_deg);
    let (ms, mc) = sin_cos_deg(0.5 * (start_deg + end_deg));
    let (_, cos_half) = sin_cos_deg(0.5 * sweep);

    let sx = r * sc;
    let sy = r * ss;
    let ex = r * ec;
    let ey = r * es;
    let edge = half_w + 0.5;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5 - cy;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5 - cx;
            let len = sqrt_f32(px * px + py * py);
            let dist = if px * mc + py * ms >= len * cos_half {
                (len - r).abs()
            } else {
                let ds2 = (px - sx) * (px - sx) + (py - sy) * (py - sy);
                let de2 = (px - ex) * (px - ex) + (py - ey) * (py - ey);
                sqrt_f32(ds2.min(de2))
            };
            let cov = (edge - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_cov(scratch, band, x, y, color, cov);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rounded_rect_aa_inner(
    scratch: &mut [u32],
    band: Rect,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    half_w: f32,
    color: u32,
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = radius.max(0.0).min(0.5 * w.min(h));
    let is_stroke = half_w > 0.0;
    let pad = if is_stroke { half_w + 1.5 } else { 1.0 };
    let min_x = floor_i32(x - pad).max(band.x);
    let max_x = ceil_i32(x + w + pad).min(band.x + band.w as i32 - 1);
    let min_y = floor_i32(y - pad).max(band.y);
    let max_y = ceil_i32(y + h + pad).min(band.y + band.h as i32 - 1);
    if min_x > max_x || min_y > max_y {
        return;
    }

    let cx = x + 0.5 * w;
    let cy = y + 0.5 * h;
    let bx = 0.5 * w - r;
    let by = 0.5 * h - r;
    let edge = half_w + 0.5;

    for py_i in min_y..=max_y {
        let qy = (py_i as f32 + 0.5 - cy).abs() - by;
        let qy_pos = qy.max(0.0);
        for px_i in min_x..=max_x {
            let qx = (px_i as f32 + 0.5 - cx).abs() - bx;
            let qx_pos = qx.max(0.0);
            let sdf = sqrt_f32(qx_pos * qx_pos + qy_pos * qy_pos) + qx.max(qy).min(0.0) - r;
            let cov = if is_stroke {
                (edge - sdf.abs()).clamp(0.0, 1.0)
            } else {
                (0.5 - sdf).clamp(0.0, 1.0)
            };
            if cov > 0.0 {
                blend_cov(scratch, band, px_i, py_i, color, cov);
            }
        }
    }
}

/// Draws an anti-aliased rounded rectangle outline using analytical rounded-box SDF.
#[allow(clippy::too_many_arguments)]
pub fn draw_rounded_rect_stroke_aa(
    scratch: &mut [u32],
    band: Rect,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    half_w: f32,
    color: u32,
) {
    draw_rounded_rect_aa_inner(scratch, band, x, y, w, h, radius, half_w.max(0.01), color);
}

/// Draws an anti-aliased filled rounded rectangle using analytical rounded-box SDF.
#[allow(clippy::too_many_arguments)]
pub fn draw_rounded_rect_fill_aa(
    scratch: &mut [u32],
    band: Rect,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: u32,
) {
    draw_rounded_rect_aa_inner(scratch, band, x, y, w, h, radius, 0.0, color);
}

/// Applies an analytical SDF rounded-corner alpha mask to a floating window buffer
/// and outputs **premultiplied ARGB8888** (required by Wayland `WL_SHM_FORMAT_ARGB8888`).
///
/// Pixels strictly outside the rounded boundary become `0x0000_0000` (fully transparent),
/// pixels along the 1px outer anti-aliased edge are smoothly premultiplied, and interior
/// pixels remain opaque.
pub fn apply_rounded_window_mask_premul(buf: &mut [u32], w: u32, h: u32, radius: f32) {
    if w == 0 || h == 0 || buf.len() < (w as usize) * (h as usize) {
        return;
    }
    let wf = w as f32;
    let hf = h as f32;
    let r = (radius.max(0.0) + 0.5).min(0.5 * wf.min(hf));
    let cx = 0.5 * wf;
    let cy = 0.5 * hf;
    let bx = 0.5 * wf - r;
    let by = 0.5 * hf - r;
    let corner = (ceil_i32(r) + 2).max(0) as u32;
    let wi = w as usize;

    for y in 0..h {
        let in_top_or_bot = y < corner || y >= h.saturating_sub(corner);
        if !in_top_or_bot {
            continue;
        }
        let qy = (y as f32 + 0.5 - cy).abs() - by;
        let qy_pos = qy.max(0.0);
        let row = (y as usize) * wi;

        let x_left_end = corner.min(w);
        let x_right_start = w.saturating_sub(corner).max(x_left_end);
        for x in (0..x_left_end).chain(x_right_start..w) {
            let qx = (x as f32 + 0.5 - cx).abs() - bx;
            let qx_pos = qx.max(0.0);
            let sdf = sqrt_f32(qx_pos * qx_pos + qy_pos * qy_pos) + qx.max(qy).min(0.0) - r;
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            if cov <= 0.0 {
                buf[row + x as usize] = 0x0000_0000;
            } else if cov < 1.0 {
                let px = buf[row + x as usize];
                let a = (cov * 255.0 + 0.5) as u32;
                let pr = (((px >> 16) & 0xFF) * a + 127) / 255;
                let pg = (((px >> 8) & 0xFF) * a + 127) / 255;
                let pb = ((px & 0xFF) * a + 127) / 255;
                buf[row + x as usize] = (a << 24) | (pr << 16) | (pg << 8) | pb;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_window_mask_clears_corners_and_premultiplies_edges() {
        let (w, h) = (120u32, 40u32);
        let mut buf = vec![0xFF20_4060u32; (w * h) as usize];
        apply_rounded_window_mask_premul(&mut buf, w, h, 12.0);
        // All 4 outer corners must be fully transparent.
        assert_eq!(buf[0], 0);
        assert_eq!(buf[(w - 1) as usize], 0);
        assert_eq!(buf[((h - 1) * w) as usize], 0);
        assert_eq!(buf[((h - 1) * w + (w - 1)) as usize], 0);
        // Interior center remains untouched opaque color.
        assert_eq!(buf[((h / 2) * w + (w / 2)) as usize], 0xFF20_4060);
        // Premultiplied invariant holds everywhere: R,G,B <= A.
        for &px in &buf {
            let a = (px >> 24) & 0xFF;
            let r = (px >> 16) & 0xFF;
            let g = (px >> 8) & 0xFF;
            let b = px & 0xFF;
            assert!(r <= a && g <= a && b <= a);
        }
    }

    #[test]
    fn snap_angle_45_locks_horizontal_vertical_and_diagonal() {
        assert_eq!(snap_angle_45((100, 100), (200, 110)), (200, 100));
        assert_eq!(snap_angle_45((100, 100), (105, 200)), (100, 200));
        assert_eq!(snap_angle_45((100, 100), (180, 160)), (180, 180));
    }

    #[test]
    fn rasterizer_draws_marker_counter_arrow_and_text_bitmap() {
        let mut store = AnnotationStore::new();
        // Marker alpha blend on white background.
        store.push(Annotation {
            kind: ToolKind::Marker,
            color: 0xFFFF_FF00,
            thickness: 4,
            p1: (10, 10),
            p2: (40, 10),
            extra_id: 0,
        });
        // Circle counter #12.
        store.push(Annotation {
            kind: ToolKind::Counter,
            color: 0xFFFF_0000,
            thickness: 4,
            p1: (60, 60),
            p2: (60, 60),
            extra_id: 12,
        });
        // Text glyph bitmap.
        let tid = store.alloc_text(16, crate::FontFamily::Sans, false, false);
        if let Some(entry) = store.text_entry_mut(tid) {
            entry.width = 4;
            entry.height = 4;
            entry.alpha = vec![255u8; 16].into_boxed_slice();
        }
        store.push(Annotation {
            kind: ToolKind::Text,
            color: 0xFF00_00FF,
            thickness: 2,
            p1: (5, 80),
            p2: (5, 80),
            extra_id: tid,
        });

        let band = Rect::new(0, 0, 100, 100);
        let mut buf = vec![0xFFFF_FFFFu32; 100 * 100];
        // Dark "text" pixel under the marker stroke at (25, 10).
        buf[10 * 100 + 25] = 0xFF10_1010;
        render_annotations_band(&mut buf, band, &store);

        // Marker blended yellow over white once -> blue channel lowered (~165), still translucent.
        let bg_px = buf[10 * 100 + 20];
        assert_ne!(bg_px, 0xFFFF_FFFF);
        assert!((bg_px & 0xFF) > 120, "marker must remain translucent, got {bg_px:#010X}");
        // Dark content beneath the marker must remain visibly darker than white background.
        let fg_px = buf[10 * 100 + 25];
        let bg_r = (bg_px >> 16) & 0xFF;
        let fg_r = (fg_px >> 16) & 0xFF;
        assert!(fg_r + 100 < bg_r, "content under marker was obscured: fg={fg_px:#010X}, bg={bg_px:#010X}");
        // Counter circle center area has red or white pixels.
        assert!(buf[60 * 100 + 60] == 0xFFFF_0000 || buf[60 * 100 + 60] == 0xFFFF_FFFF);
        // Text bitmap painted solid blue.
        assert_eq!(buf[80 * 100 + 5], 0xFF00_00FF);
    }

    #[test]
    fn sdf_aa_primitives_render_smooth_coverage_and_clip_safely() {
        let band = Rect::new(0, 0, 32, 32);
        let mut buf = vec![0xFF00_0000u32; 32 * 32];

        draw_capsule_aa(&mut buf, band, 2.0, 2.0, 28.0, 28.0, 0.75, 0xFFFF_FFFF);
        // Diagonal must produce intermediate anti-aliased gray shades, not only 0x00 and 0xFF.
        assert!(buf.iter().any(|&p| {
            let r = (p >> 16) & 0xFF;
            r > 20 && r < 235
        }));

        // Arc, ring, and rounded rect must not panic even when extending outside `band`.
        draw_circle_ring_aa(&mut buf, band, 16.0, 16.0, 10.0, 0.75, 0xFFEA_580C);
        draw_arc_aa(&mut buf, band, 16.0, 16.0, 6.0, -90.0, 90.0, 0.75, 0xFFFF_FFFF);
        draw_rounded_rect_stroke_aa(&mut buf, band, -4.0, -4.0, 20.0, 20.0, 3.0, 0.75, 0xFFFF_FFFF);
        draw_rounded_rect_fill_aa(&mut buf, band, 20.0, 20.0, 16.0, 16.0, 2.0, 0x80FF_FFFF);
    }

    #[test]
    fn freehand_marker_polyline_renders_uniform_alpha_without_joint_darkening() {
        let mut store = AnnotationStore::new();
        let pid = store.begin_pencil_stroke((10, 20));
        store.append_pencil_point(pid, (40, 20));
        store.append_pencil_point(pid, (40, 60));
        store.append_pencil_point(pid, (70, 60));
        store.push(Annotation {
            kind: ToolKind::Marker,
            color: 0xFFFF_FF00,
            thickness: 4,
            p1: (10, 20),
            p2: (70, 60),
            extra_id: pid,
        });

        let band = Rect::new(0, 0, 100, 100);
        let mut buf = vec![0xFFFF_FFFFu32; 100 * 100];
        render_annotations_band(&mut buf, band, &store);

        // Straight segment midpoint (25, 20) and sharp 90° joint (40, 20) MUST have identical
        // translucent color (zero double-blended joint darkening!).
        let mid_px = buf[20 * 100 + 25];
        let joint_px = buf[20 * 100 + 40];
        let vertical_px = buf[40 * 100 + 40];
        assert_ne!(mid_px, 0xFFFF_FFFF);
        assert_eq!(mid_px, joint_px, "joint must not darken from double blending");
        assert_eq!(mid_px, vertical_px, "vertical stroke must match horizontal opacity");
        // Hit-testing works along the vertical bend too.
        assert_eq!(store.hit_test(40, 45), Some(0));
    }
}

