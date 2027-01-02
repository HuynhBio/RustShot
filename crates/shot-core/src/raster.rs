//! Pure `#![no_std]` integer 2D rasterizer for Phase 3 annotation tools.
//!
//! All drawing primitives clip strictly to `band: Rect` inside the bounded 512 KB
//! scratch buffer, with zero floating-point math and zero external font/image crates.

use alloc::vec;

use crate::annotation::{cos_sin_deg, Annotation, AnnotationStore, OrientedBox, StrokeStyle, ToolKind};
use crate::filter::{
    apply_bg_remove_at, apply_box_blur_band_with_scratch, apply_pixelate_band_from_slice,
    apply_pixelate_band_with_bg, compute_bg_remove_mask_with_algo, BgRemoveMode, BlurScratch,
    NonAiBgAlgo, BG_REMOVE_DEFAULT_TOLERANCE,
};
use crate::math::{ceil_i32, floor_i32, sin_cos_deg, sqrt_f32};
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
    render_annotations_band_with_bg(scratch, band, store, None);
}

/// Renders ONLY `Pixelate` and `Blur` annotations onto a transparent `0x0000_0000` straight-ARGB
/// overlay buffer (`dst`) using the **exact same Screenshot blur & pixelate algorithms** sampling
/// real screen pixels from `bg_pixels` (`w × h`). Pixels outside blurred/mosaic regions remain
/// `0x0000_0000`.
pub fn render_filters_onto_transparent_overlay(
    dst: &mut [u32],
    bg_pixels: &[u32],
    w: u32,
    h: u32,
    store: &AnnotationStore,
) {
    let need = (w as usize).saturating_mul(h as usize);
    if w == 0 || h == 0 || dst.len() < need || bg_pixels.len() < need {
        return;
    }
    let band = Rect::new(0, 0, w, h);
    let mut blur_scratch = BlurScratch::default();

    for ann in store.active() {
        match ann.kind {
            ToolKind::Pixelate => {
                let reg = rect_from_points(ann.p1, ann.p2);
                let blk = (ann.thickness as u32 * 2 + 6).clamp(6, 32);
                apply_pixelate_band_from_slice(dst, band, reg, blk, Some((bg_pixels, w, h)));
            }
            ToolKind::Blur => {
                let half_w = ((ann.thickness.saturating_mul(3)).max(12) as f32) * 0.5;
                let rad = ((ann.thickness as u32) / 2 + 5).clamp(5, 14);
                let pts = store.pencil_points(ann.extra_id);
                let fallback = [ann.p1, ann.p2];
                let slice = if pts.is_empty() { &fallback[..] } else { pts };
                draw_blur_brush_from_bg_slice(
                    dst,
                    band,
                    slice,
                    half_w,
                    rad,
                    bg_pixels,
                    w,
                    h,
                    &mut blur_scratch,
                );
            }
            _ => {}
        }
    }
}

/// Shared Screenshot & Record freehand Blur Brush engine: runs 2-pass separable integer box blur
/// on a `±2*rad` halo sampled strictly from `bg_pixels` (`bg_w × bg_h`) and composites through
/// an analytical SDF polyline coverage mask onto either an opaque Screenshot buffer or a
/// transparent straight-ARGB Record overlay.
#[allow(clippy::too_many_arguments)]
fn draw_blur_brush_from_bg_slice(
    scratch: &mut [u32],
    band: Rect,
    pts: &[(i16, i16)],
    half_w: f32,
    blur_radius: u32,
    bg_pixels: &[u32],
    bg_w_u32: u32,
    bg_h_u32: u32,
    blur_scratch: &mut BlurScratch,
) {
    if pts.is_empty() || bg_w_u32 == 0 || bg_h_u32 == 0 {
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
    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }

    let halo = (blur_radius * 2) as i32;
    let bg_w = bg_w_u32 as i32;
    let bg_h = bg_h_u32 as i32;
    let bg_stride = bg_w_u32 as usize;

    let sx0 = (vis_x0 - halo).max(0);
    let sx1 = (vis_x1 + halo).min(bg_w - 1);
    if sx0 > sx1 {
        return;
    }
    let sw = (sx1 - sx0 + 1) as usize;
    let max_ext_h = (crate::SCRATCH_BUF_PIXELS / sw.max(1)).max((halo * 2 + 1) as usize);
    let max_strip_h = max_ext_h.saturating_sub((halo * 2) as usize).max(1).min(vh);

    let mut y_off = 0usize;
    while y_off < vh {
        let sh = max_strip_h.min(vh - y_off);
        let strip_y0 = vis_y0 + y_off as i32;
        let strip_y1 = strip_y0 + sh as i32 - 1;

        let sy0 = (strip_y0 - halo).max(0);
        let sy1 = (strip_y1 + halo).min(bg_h - 1);
        let sh_ext = (sy1 - sy0 + 1) as usize;
        let ext_count = sw * sh_ext;
        if blur_scratch.halo_buf.len() < ext_count {
            blur_scratch.halo_buf.resize(ext_count, 0);
        }

        // Fill halo buffer purely from `bg_pixels` so overlapping blur strokes never create
        // band-boundary discontinuities when a cursor dirty rect passes over them.
        for hy in 0..sh_ext {
            let iy = sy0 + hy as i32;
            let dst_row = hy * sw;
            let bg_row = (iy as usize) * bg_stride + (sx0 as usize);
            for hx in 0..sw {
                blur_scratch.halo_buf[dst_row + hx] = bg_pixels[bg_row + hx] | 0xFF00_0000;
            }
        }

        let count = vw * sh;
        if blur_scratch.cov_mask.len() < count {
            blur_scratch.cov_mask.resize(count, 0);
        }
        blur_scratch.cov_mask[..count].fill(0);
        rasterize_polyline_cov_mask(
            pts,
            vis_x0,
            strip_y0,
            vw,
            sh,
            half_w,
            &mut blur_scratch.cov_mask[..count],
        );

        // 2-pass separable integer box blur over the halo-expanded buffer.
        let src_rect = Rect::new(sx0, sy0, sw as u32, sh_ext as u32);
        let mut halo_buf = core::mem::take(&mut blur_scratch.halo_buf);
        apply_box_blur_band_with_scratch(&mut halo_buf, src_rect, src_rect, blur_radius, blur_scratch);
        apply_box_blur_band_with_scratch(&mut halo_buf, src_rect, src_rect, blur_radius, blur_scratch);

        // Composite blurred inner `strip_rect` pixels into `scratch` strictly through `cov_mask`.
        let inner_dx = (vis_x0 - sx0) as usize;
        let inner_dy = (strip_y0 - sy0) as usize;
        for ly in 0..sh {
            let m_row = ly * vw;
            let h_row = (inner_dy + ly) * sw + inner_dx;
            let dst_row = ((strip_y0 - band.y) as usize + ly) * stride + (vis_x0 - band.x) as usize;
            for lx in 0..vw {
                let c = blur_scratch.cov_mask[m_row + lx] as u32;
                if c == 255 {
                    scratch[dst_row + lx] = halo_buf[h_row + lx] | 0xFF00_0000;
                } else if c > 0 {
                    let orig_px = scratch[dst_row + lx];
                    let blur_px = halo_buf[h_row + lx];
                    let oa = (orig_px >> 24) & 0xFF;
                    if oa == 0 {
                        // Straight ARGB on transparent overlay; platform premultiplies once at present.
                        scratch[dst_row + lx] = (c << 24) | (blur_px & 0x00FF_FFFF);
                    } else if oa == 255 {
                        let inv = 255 - c;
                        let ob = orig_px & 0xFF;
                        let og = (orig_px >> 8) & 0xFF;
                        let or = (orig_px >> 16) & 0xFF;
                        let bb = blur_px & 0xFF;
                        let bg_c = (blur_px >> 8) & 0xFF;
                        let br = (blur_px >> 16) & 0xFF;
                        let rb = (ob * inv + bb * c + 127) / 255;
                        let rg = (og * inv + bg_c * c + 127) / 255;
                        let rr = (or * inv + br * c + 127) / 255;
                        scratch[dst_row + lx] = 0xFF00_0000 | (rr << 16) | (rg << 8) | rb;
                    } else {
                        scratch[dst_row + lx] =
                            blend_pixel(orig_px, (c << 24) | (blur_px & 0x00FF_FFFF));
                    }
                }
            }
        }
        blur_scratch.halo_buf = halo_buf;
        y_off += sh;
    }
}

/// Renders active annotations in `store` matching `predicate` into `scratch`, clipped to `band`.
pub fn render_annotations_band_if(
    scratch: &mut [u32],
    band: Rect,
    store: &AnnotationStore,
    mut predicate: impl FnMut(ToolKind) -> bool,
) {
    let mut blur_scratch = BlurScratch::default();
    for (ann_idx, ann) in store.active().iter().enumerate() {
        if predicate(ann.kind) {
            render_one_band(scratch, band, ann_idx, ann, store, None, &mut blur_scratch);
        }
    }
}

/// Renders all active annotations in `store` into `scratch`, clipped strictly to `band`.
///
/// When `bg` is provided (interactive dirty-rect compositing), freehand blur strokes sample a
/// `±2*radius` halo from `bg` outside `band` so partial repaints are 100% pixel-identical to
/// full-frame renders with zero cursor-hover seams.
pub fn render_annotations_band_with_bg(
    scratch: &mut [u32],
    band: Rect,
    store: &AnnotationStore,
    bg: Option<&RawImage>,
) {
    let mut blur_scratch = BlurScratch::default();
    for (ann_idx, ann) in store.active().iter().enumerate() {
        render_one_band(scratch, band, ann_idx, ann, store, bg, &mut blur_scratch);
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
pub(crate) fn put_blend(scratch: &mut [u32], band: Rect, x: i32, y: i32, color: u32) {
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

pub(crate) fn fill_disc(
    scratch: &mut [u32],
    band: Rect,
    cx: i32,
    cy: i32,
    radius: i32,
    color: u32,
) {
    if radius <= 0 {
        put_blend(scratch, band, cx, cy, color);
        return;
    }
    let r2 = radius * radius;
    let y0 = (cy - radius).max(band.y);
    let y1 = (cy + radius).min(band.y + band.h as i32 - 1);
    let x0 = (cx - radius).max(band.x);
    let x1 = (cx + radius).min(band.x + band.w as i32 - 1);
    if x0 > x1 || y0 > y1 {
        return;
    }
    let stride = band.w as usize;
    for y in y0..=y1 {
        let dy = y - cy;
        let dy2 = dy * dy;
        let row_off = ((y - band.y) as usize) * stride;
        for x in x0..=x1 {
            let dx = x - cx;
            if dx * dx + dy2 <= r2 {
                let idx = row_off + (x - band.x) as usize;
                scratch[idx] = blend_pixel(scratch[idx], color);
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

/// Draws a straight segment with `Solid`, `Dashed`, or `Dotted` stroke pattern, advancing
/// `phase` by the segment length so multi-segment polylines/polygons stay pattern-continuous.
#[allow(clippy::too_many_arguments)]
fn draw_styled_segment(
    scratch: &mut [u32],
    band: Rect,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: u8,
    style: StrokeStyle,
    color: u32,
    phase: &mut f32,
) {
    let radius = ((thickness as f32) * 0.5).max(0.55);
    if style == StrokeStyle::Solid {
        draw_capsule_aa(scratch, band, x0, y0, x1, y1, radius, color);
        return;
    }
    let dx = x1 - x0;
    let dy = y1 - y0;
    let seg_len = sqrt_f32(dx * dx + dy * dy);
    if seg_len < 1e-4 {
        return;
    }
    let ux = dx / seg_len;
    let uy = dy / seg_len;

    match style {
        StrokeStyle::Solid => unreachable!(),
        StrokeStyle::Dashed => {
            let dash = (radius * 5.0).max(8.0);
            let gap = (radius * 3.5).max(5.5);
            let period = dash + gap;
            let mut pos = 0.0f32;
            let mut ph = *phase % period;
            if ph < 0.0 {
                ph += period;
            }
            while pos < seg_len {
                let rem = seg_len - pos;
                if ph < dash {
                    let run = (dash - ph).min(rem);
                    let ax = x0 + ux * pos;
                    let ay = y0 + uy * pos;
                    let bx = x0 + ux * (pos + run);
                    let by = y0 + uy * (pos + run);
                    draw_capsule_aa(scratch, band, ax, ay, bx, by, radius, color);
                    pos += run;
                    ph += run;
                } else {
                    let skip = (period - ph).min(rem);
                    pos += skip;
                    ph += skip;
                }
                if ph >= period - 1e-4 {
                    ph = 0.0;
                }
            }
            *phase = (*phase + seg_len) % period;
        }
        StrokeStyle::Dotted => {
            let period = (radius * 3.8).max(5.5);
            let mut rem_to_dot = if *phase <= 1e-4 {
                0.0
            } else {
                period - (*phase % period)
            };
            let mut pos = rem_to_dot;
            while pos <= seg_len {
                let px = x0 + ux * pos;
                let py = y0 + uy * pos;
                draw_circle_fill_aa(scratch, band, px, py, radius.max(1.0), color);
                pos += period;
            }
            rem_to_dot = (*phase + seg_len) % period;
            *phase = rem_to_dot;
        }
        StrokeStyle::DashDot => {
            // Alternating dash-dot pattern: `[dash] [gap] [dot] [gap]`.
            let dash = (radius * 5.0).max(8.0);
            let gap = (radius * 3.0).max(4.5);
            let dot_w = (radius * 1.4).max(1.5);
            let dot_start = dash + gap;
            let dot_end = dot_start + dot_w;
            let period = dot_end + gap;
            let mut pos = 0.0f32;
            let mut ph = *phase % period;
            if ph < 0.0 {
                ph += period;
            }
            while pos < seg_len {
                let rem = seg_len - pos;
                if ph < dash {
                    let run = (dash - ph).min(rem);
                    let ax = x0 + ux * pos;
                    let ay = y0 + uy * pos;
                    let bx = x0 + ux * (pos + run);
                    let by = y0 + uy * (pos + run);
                    draw_capsule_aa(scratch, band, ax, ay, bx, by, radius, color);
                    pos += run;
                    ph += run;
                } else if ph < dot_start {
                    let skip = (dot_start - ph).min(rem);
                    pos += skip;
                    ph += skip;
                } else if ph < dot_end {
                    // Emit a crisp single dot at the midpoint of the dot slot.
                    let run = (dot_end - ph).min(rem);
                    let mid = pos + run * 0.5;
                    draw_circle_fill_aa(
                        scratch,
                        band,
                        x0 + ux * mid,
                        y0 + uy * mid,
                        radius.max(1.0),
                        color,
                    );
                    pos += run;
                    ph += run;
                } else {
                    let skip = (period - ph).min(rem);
                    pos += skip;
                    ph += skip;
                }
                if ph >= period - 1e-4 {
                    ph = 0.0;
                }
            }
            *phase = (*phase + seg_len) % period;
        }
    }
}

/// Draws a dashed or dotted ellipse perimeter matching `obb` (supports arbitrary rotation).
fn draw_styled_oriented_ellipse(
    scratch: &mut [u32],
    band: Rect,
    obb: &OrientedBox,
    thickness: u8,
    style: StrokeStyle,
    color: u32,
) {
    let rx = (obb.local_rect.w as f32) * 0.5;
    let ry = (obb.local_rect.h as f32) * 0.5;
    if rx < 0.5 || ry < 0.5 {
        return;
    }
    let (cos_a, sin_a) = cos_sin_deg(obb.rot_deg as i32);
    // Ramanujan perimeter approximation -> 1 step every ~3 px, clamped to 28..=360.
    let approx_perim = core::f32::consts::PI * (rx + ry);
    let steps = ((approx_perim / 3.0) as usize).clamp(28, 360);
    let step_deg = 360.0 / (steps as f32);
    let mut phase = 0.0f32;
    let mut prev_x = obb.cx + rx * cos_a;
    let mut prev_y = obb.cy + rx * sin_a;
    for i in 1..=steps {
        let (st, ct) = sin_cos_deg((i as f32) * step_deg);
        let lx = rx * ct;
        let ly = ry * st;
        let wx = obb.cx + lx * cos_a - ly * sin_a;
        let wy = obb.cy + lx * sin_a + ly * cos_a;
        draw_styled_segment(
            scratch, band, prev_x, prev_y, wx, wy, thickness, style, color, &mut phase,
        );
        prev_x = wx;
        prev_y = wy;
    }
}

/// Draws a linear shaft from `(x1, y1)` to `(x2, y2)`, optionally splitting cleanly around a
/// center caption gap `(g0, g1)` in pixel distance along the shaft (`--- text ---` / `<--- text --->`).
#[allow(clippy::too_many_arguments)]
fn draw_shaft_with_gap(
    scratch: &mut [u32],
    band: Rect,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    thickness: u8,
    style: StrokeStyle,
    color: u32,
    gap: Option<(f32, f32)>,
) {
    let mut draw_sub = |ax: f32, ay: f32, bx: f32, by: f32| {
        if style == StrokeStyle::Solid {
            draw_capsule_aa(
                scratch,
                band,
                ax,
                ay,
                bx,
                by,
                (thickness.max(1) as f32) * 0.5,
                color,
            );
        } else {
            let mut phase = 0.0f32;
            draw_styled_segment(scratch, band, ax, ay, bx, by, thickness, style, color, &mut phase);
        }
    };
    let fx1 = x1 as f32 + 0.5;
    let fy1 = y1 as f32 + 0.5;
    let fx2 = x2 as f32 + 0.5;
    let fy2 = y2 as f32 + 0.5;
    if let Some((g0, g1)) = gap {
        let dx = fx2 - fx1;
        let dy = fy2 - fy1;
        let len = sqrt_f32(dx * dx + dy * dy);
        if len >= 4.0 {
            let ux = dx / len;
            let uy = dy / len;
            if g0 > 2.0 {
                draw_sub(fx1, fy1, fx1 + ux * g0, fy1 + uy * g0);
            }
            if len - g1 > 2.0 {
                draw_sub(fx1 + ux * g1, fy1 + uy * g1, fx2, fy2);
            }
            return;
        }
    }
    draw_sub(fx1, fy1, fx2, fy2);
}

#[allow(clippy::too_many_arguments)]
fn draw_arrow(
    scratch: &mut [u32],
    band: Rect,
    p1: (i16, i16),
    p2: (i16, i16),
    thickness: u8,
    style: StrokeStyle,
    color: u32,
    double_head: bool,
    gap: Option<(f32, f32)>,
) {
    let x1 = p1.0 as i32;
    let y1 = p1.1 as i32;
    let x2 = p2.0 as i32;
    let y2 = p2.1 as i32;

    draw_shaft_with_gap(scratch, band, x1, y1, x2, y2, thickness, style, color, gap);

    let dx = (x2 - x1) as i64;
    let dy = (y2 - y1) as i64;
    let len = isqrt_i64(dx * dx + dy * dy);
    if len < 2 {
        return;
    }
    let head_len = ((thickness as i64) * 3 + 10).min(if double_head { len / 2 } else { len });
    let head_w = head_len / 2 + 2;

    // Perpendicular vector (-dy, dx).
    let px = (-dy * head_w) / len;
    let py = (dx * head_w) / len;

    // Arrowhead at p2 (`--->`)
    let bx = x2 as i64 - (dx * head_len) / len;
    let by = y2 as i64 - (dy * head_len) / len;
    draw_thick_line(scratch, band, x2, y2, (bx + px) as i32, (by + py) as i32, thickness, color);
    draw_thick_line(scratch, band, x2, y2, (bx - px) as i32, (by - py) as i32, thickness, color);

    // Optional arrowhead at p1 (`<---`)
    if double_head && len >= 4 {
        let b1x = x1 as i64 + (dx * head_len) / len;
        let b1y = y1 as i64 + (dy * head_len) / len;
        draw_thick_line(scratch, band, x1, y1, (b1x + px) as i32, (b1y + py) as i32, thickness, color);
        draw_thick_line(scratch, band, x1, y1, (b1x - px) as i32, (b1y - py) as i32, thickness, color);
    }
}

/// Draws a CAD/diagram dimension arrow (`|<--- ... --->|`) with arrowheads and perpendicular
/// extension ticks at both endpoints.
#[allow(clippy::too_many_arguments)]
fn draw_dimension(
    scratch: &mut [u32],
    band: Rect,
    p1: (i16, i16),
    p2: (i16, i16),
    thickness: u8,
    style: StrokeStyle,
    color: u32,
    gap: Option<(f32, f32)>,
) {
    let x1 = p1.0 as i32;
    let y1 = p1.1 as i32;
    let x2 = p2.0 as i32;
    let y2 = p2.1 as i32;

    draw_shaft_with_gap(scratch, band, x1, y1, x2, y2, thickness, style, color, gap);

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

fn render_one_band(
    scratch: &mut [u32],
    band: Rect,
    ann_idx: usize,
    ann: &Annotation,
    store: &AnnotationStore,
    bg: Option<&RawImage>,
    blur_scratch: &mut BlurScratch,
) {
    if store.bounds(ann).intersect(band).is_none() {
        return;
    }
    match ann.kind {
        ToolKind::Select | ToolKind::Eraser => {}
        ToolKind::Pencil => {
            let pts = store.pencil_points(ann.extra_id);
            let col = ann.color | 0xFF00_0000;
            if pts.len() == 1 {
                fill_disc(
                    scratch,
                    band,
                    pts[0].0 as i32,
                    pts[0].1 as i32,
                    (ann.thickness as i32 / 2).max(0),
                    col,
                );
            } else if ann.stroke_style == StrokeStyle::Solid {
                for w in pts.windows(2) {
                    draw_thick_line(
                        scratch,
                        band,
                        w[0].0 as i32,
                        w[0].1 as i32,
                        w[1].0 as i32,
                        w[1].1 as i32,
                        ann.thickness,
                        col,
                    );
                }
            } else {
                let mut phase = 0.0f32;
                for w in pts.windows(2) {
                    draw_styled_segment(
                        scratch,
                        band,
                        w[0].0 as f32 + 0.5,
                        w[0].1 as f32 + 0.5,
                        w[1].0 as f32 + 0.5,
                        w[1].1 as f32 + 0.5,
                        ann.thickness,
                        ann.stroke_style,
                        col,
                        &mut phase,
                    );
                }
            }
        }
        ToolKind::Line => {
            let gap = store.center_caption_gap_for_linear(ann_idx);
            draw_shaft_with_gap(
                scratch,
                band,
                ann.p1.0 as i32,
                ann.p1.1 as i32,
                ann.p2.0 as i32,
                ann.p2.1 as i32,
                ann.thickness,
                ann.stroke_style,
                ann.color | 0xFF00_0000,
                gap,
            );
        }
        ToolKind::Arrow => {
            let gap = store.center_caption_gap_for_linear(ann_idx);
            draw_arrow(
                scratch,
                band,
                ann.p1,
                ann.p2,
                ann.thickness,
                ann.stroke_style,
                ann.color | 0xFF00_0000,
                ann.extra_id != 0,
                gap,
            );
        }
        ToolKind::Dimension => {
            let gap = store.center_caption_gap_for_linear(ann_idx);
            draw_dimension(
                scratch,
                band,
                ann.p1,
                ann.p2,
                ann.thickness,
                ann.stroke_style,
                ann.color | 0xFF00_0000,
                gap,
            );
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
            let col = ann.color | 0xFF00_0000;
            if ann.stroke_style != StrokeStyle::Solid {
                let obb = store.oriented_box(ann);
                let c = obb.corners;
                let mut phase = 0.0f32;
                for i in 0..4 {
                    let a = c[i];
                    let b = c[(i + 1) & 3];
                    draw_styled_segment(
                        scratch,
                        band,
                        a.0,
                        a.1,
                        b.0,
                        b.1,
                        ann.thickness,
                        ann.stroke_style,
                        col,
                        &mut phase,
                    );
                }
            } else if ann.rot_deg % 360 != 0 {
                let obb = store.oriented_box(ann);
                draw_oriented_rect_aa(scratch, band, &obb, ann.thickness, false, col);
            } else {
                draw_rect_outline(
                    scratch,
                    band,
                    rect_from_points(ann.p1, ann.p2),
                    ann.thickness,
                    col,
                );
            }
        }
        ToolKind::RectFilled => {
            if ann.rot_deg % 360 != 0 {
                let obb = store.oriented_box(ann);
                draw_oriented_rect_aa(scratch, band, &obb, ann.thickness, true, ann.color | 0xFF00_0000);
            } else {
                draw_rect_filled(
                    scratch,
                    band,
                    rect_from_points(ann.p1, ann.p2),
                    ann.color | 0xFF00_0000,
                );
            }
        }
        ToolKind::Circle => {
            let obb = store.oriented_box(ann);
            let col = ann.color | 0xFF00_0000;
            if ann.stroke_style != StrokeStyle::Solid {
                draw_styled_oriented_ellipse(
                    scratch,
                    band,
                    &obb,
                    ann.thickness,
                    ann.stroke_style,
                    col,
                );
            } else {
                draw_oriented_ellipse_aa(scratch, band, &obb, ann.thickness, false, col);
            }
        }
        ToolKind::CircleFilled => {
            if ann.rot_deg % 360 != 0 {
                let obb = store.oriented_box(ann);
                draw_oriented_ellipse_aa(scratch, band, &obb, ann.thickness, true, ann.color | 0xFF00_0000);
            } else {
                draw_ellipse_filled(
                    scratch,
                    band,
                    rect_from_points(ann.p1, ann.p2),
                    ann.color | 0xFF00_0000,
                );
            }
        }
        ToolKind::Pixelate => {
            let blk = (ann.thickness as u32 * 2 + 6).clamp(6, 32);
            apply_pixelate_band_with_bg(scratch, band, rect_from_points(ann.p1, ann.p2), blk, bg);
        }
        ToolKind::Blur => {
            let half_w = ((ann.thickness.saturating_mul(3)).max(12) as f32) * 0.5;
            let rad = ((ann.thickness as u32) / 2 + 5).clamp(5, 14);
            let pts = store.pencil_points(ann.extra_id);
            if pts.is_empty() {
                let fallback = [ann.p1, ann.p2];
                draw_blur_brush_polyline(scratch, band, &fallback, half_w, rad, bg, blur_scratch);
            } else {
                draw_blur_brush_polyline(scratch, band, pts, half_w, rad, bg, blur_scratch);
            }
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
fn blend_cov_slot(slot: &mut u32, base_a: u32, rgb: u32, cov: f32) {
    let a = if cov >= 1.0 {
        base_a
    } else {
        ((base_a as f32 * cov + 0.5) as u32).min(255)
    };
    if a > 0 {
        *slot = blend_pixel(*slot, (a << 24) | rgb);
    }
}

/// Rasterizes max analytical SDF capsule coverage (`0..=255`) of `pts` into `cov_mask`
/// covering the rectangle `(vis_x0, vis_y0, vw, vh)`.
fn rasterize_polyline_cov_mask(
    pts: &[(i16, i16)],
    vis_x0: i32,
    vis_y0: i32,
    vw: usize,
    vh: usize,
    half_w: f32,
    cov_mask: &mut [u8],
) {
    let vis_x1 = vis_x0 + vw as i32 - 1;
    let vis_y1 = vis_y0 + vh as i32 - 1;
    let edge = half_w + 0.5;
    let seg_pad = half_w + 1.5;

    let mut raster_seg = |a: (i16, i16), b: (i16, i16)| {
        let x0 = a.0 as f32 + 0.5;
        let y0 = a.1 as f32 + 0.5;
        let x1 = b.0 as f32 + 0.5;
        let y1 = b.1 as f32 + 0.5;
        let sx0 = floor_i32(x0.min(x1) - seg_pad).max(vis_x0);
        let sx1 = ceil_i32(x0.max(x1) + seg_pad).min(vis_x1);
        let sy0 = floor_i32(y0.min(y1) - seg_pad).max(vis_y0);
        let sy1 = ceil_i32(y0.max(y1) + seg_pad).min(vis_y1);
        if sx0 > sx1 || sy0 > sy1 {
            return;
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
    };

    if pts.len() == 1 {
        raster_seg(pts[0], pts[0]);
    } else {
        for seg in pts.windows(2) {
            raster_seg(seg[0], seg[1]);
        }
    }
}

/// Applies a smooth 2-pass integer box blur strictly along a freehand polyline brush stroke
/// with anti-aliased SDF edges, keeping scratch memory bounded by `SCRATCH_BUF_PIXELS`.
///
/// When `bg` is `Some`, samples a `±2 * blur_radius` halo from `bg` outside `band` so partial
/// dirty-rect repaints (e.g. moving the cursor over an existing blur stroke without clicking)
/// produce bit-identical pixels with zero boundary shifting or flicker.
fn draw_blur_brush_polyline(
    scratch: &mut [u32],
    band: Rect,
    pts: &[(i16, i16)],
    half_w: f32,
    blur_radius: u32,
    bg: Option<&RawImage>,
    blur_scratch: &mut BlurScratch,
) {
    if pts.is_empty() {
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
    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }

    if let Some(bg_img) = bg {
        draw_blur_brush_from_bg_slice(
            scratch,
            band,
            pts,
            half_w,
            blur_radius,
            &bg_img.pixels,
            bg_img.width,
            bg_img.height,
            blur_scratch,
        );
        return;
    }

    let max_strip_h = (crate::SCRATCH_BUF_PIXELS / vw.max(1)).max(1).min(vh);
    let mut y_off = 0usize;
    while y_off < vh {
        let sh = max_strip_h.min(vh - y_off);
        let strip_y0 = vis_y0 + y_off as i32;
        let count = vw * sh;

        // 1. Save original pixels of this strip before in-place blur.
        if blur_scratch.orig.len() < count {
            blur_scratch.orig.resize(count, 0);
        }
        for ly in 0..sh {
            let src_row = ((strip_y0 - band.y) as usize + ly) * stride + (vis_x0 - band.x) as usize;
            let dst_row = ly * vw;
            blur_scratch.orig[dst_row..dst_row + vw]
                .copy_from_slice(&scratch[src_row..src_row + vw]);
        }

        // 2. Rasterize polyline SDF coverage mask for this strip.
        if blur_scratch.cov_mask.len() < count {
            blur_scratch.cov_mask.resize(count, 0);
        }
        blur_scratch.cov_mask[..count].fill(0);
        rasterize_polyline_cov_mask(
            pts,
            vis_x0,
            strip_y0,
            vw,
            sh,
            half_w,
            &mut blur_scratch.cov_mask[..count],
        );

        // 3. Apply 2-pass separable integer box blur in-place on `scratch` for this strip.
        let strip_rect = Rect::new(vis_x0, strip_y0, vw as u32, sh as u32);
        apply_box_blur_band_with_scratch(scratch, band, strip_rect, blur_radius, blur_scratch);
        apply_box_blur_band_with_scratch(scratch, band, strip_rect, blur_radius, blur_scratch);

        // 4. Composite original and blurred pixels strictly through the AA SDF mask.
        for ly in 0..sh {
            let m_row = ly * vw;
            let dst_row = ((strip_y0 - band.y) as usize + ly) * stride + (vis_x0 - band.x) as usize;
            for lx in 0..vw {
                let c = blur_scratch.cov_mask[m_row + lx] as u32;
                if c == 0 {
                    scratch[dst_row + lx] = blur_scratch.orig[m_row + lx];
                } else if c < 255 {
                    let inv = 255 - c;
                    let orig_px = blur_scratch.orig[m_row + lx];
                    let blur_px = scratch[dst_row + lx];
                    let ob = orig_px & 0xFF;
                    let og = (orig_px >> 8) & 0xFF;
                    let or = (orig_px >> 16) & 0xFF;
                    let oa = (orig_px >> 24) & 0xFF;
                    let bb = blur_px & 0xFF;
                    let bg = (blur_px >> 8) & 0xFF;
                    let br = (blur_px >> 16) & 0xFF;
                    let ba = (blur_px >> 24) & 0xFF;
                    let rb = (ob * inv + bb * c + 127) / 255;
                    let rg = (og * inv + bg * c + 127) / 255;
                    let rr = (or * inv + br * c + 127) / 255;
                    let ra = (oa * inv + ba * c + 127) / 255;
                    scratch[dst_row + lx] = (ra << 24) | (rr << 16) | (rg << 8) | rb;
                }
            }
        }

        y_off += sh;
    }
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
    rasterize_polyline_cov_mask(pts, vis_x0, vis_y0, vw, vh, half_w, &mut cov_mask);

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

    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }
    let base_a = (color >> 24) & 0xFF;
    if base_a == 0 {
        return;
    }
    let rgb = color & 0x00FF_FFFF;

    let abx = x1 - x0;
    let aby = y1 - y0;
    let len2 = abx * abx + aby * aby;
    let inv_len2 = if len2 > 1e-6 { 1.0 / len2 } else { 0.0 };
    let edge = half_w + 0.5;

    for y in min_y..=max_y {
        let py = y as f32 + 0.5 - y0;
        let row_off = ((y - band.y) as usize) * stride;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5 - x0;
            let t = ((px * abx + py * aby) * inv_len2).clamp(0.0, 1.0);
            let dx = px - abx * t;
            let dy = py - aby * t;
            let dist = sqrt_f32(dx * dx + dy * dy);
            let cov = (edge - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_cov_slot(&mut scratch[row_off + (x - band.x) as usize], base_a, rgb, cov);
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
    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }
    let base_a = (color >> 24) & 0xFF;
    if base_a == 0 {
        return;
    }
    let rgb = color & 0x00FF_FFFF;

    let edge = half_w + 0.5;
    for y in min_y..=max_y {
        let dy = y as f32 + 0.5 - cy;
        let dy2 = dy * dy;
        let row_off = ((y - band.y) as usize) * stride;
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let dist = (sqrt_f32(dx * dx + dy2) - r).abs();
            let cov = (edge - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_cov_slot(&mut scratch[row_off + (x - band.x) as usize], base_a, rgb, cov);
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
    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }
    let base_a = (color >> 24) & 0xFF;
    if base_a == 0 {
        return;
    }
    let rgb = color & 0x00FF_FFFF;

    for y in min_y..=max_y {
        let dy = y as f32 + 0.5 - cy;
        let dy2 = dy * dy;
        let row_off = ((y - band.y) as usize) * stride;
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let cov = (r + 0.5 - sqrt_f32(dx * dx + dy2)).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_cov_slot(&mut scratch[row_off + (x - band.x) as usize], base_a, rgb, cov);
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
    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }
    let base_a = (color >> 24) & 0xFF;
    if base_a == 0 {
        return;
    }
    let rgb = color & 0x00FF_FFFF;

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
        let py2 = py * py;
        let row_off = ((y - band.y) as usize) * stride;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5 - cx;
            let len = sqrt_f32(px * px + py2);
            let dist = if px * mc + py * ms >= len * cos_half {
                (len - r).abs()
            } else {
                let ds2 = (px - sx) * (px - sx) + (py - sy) * (py - sy);
                let de2 = (px - ex) * (px - ex) + (py - ey) * (py - ey);
                sqrt_f32(ds2.min(de2))
            };
            let cov = (edge - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_cov_slot(&mut scratch[row_off + (x - band.x) as usize], base_a, rgb, cov);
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
    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }
    let base_a = (color >> 24) & 0xFF;
    if base_a == 0 {
        return;
    }
    let rgb = color & 0x00FF_FFFF;

    let cx = x + 0.5 * w;
    let cy = y + 0.5 * h;
    let bx = 0.5 * w - r;
    let by = 0.5 * h - r;
    let edge = half_w + 0.5;

    for py_i in min_y..=max_y {
        let qy = (py_i as f32 + 0.5 - cy).abs() - by;
        let qy_pos = qy.max(0.0);
        let qy_pos2 = qy_pos * qy_pos;
        let row_off = ((py_i - band.y) as usize) * stride;
        for px_i in min_x..=max_x {
            let qx = (px_i as f32 + 0.5 - cx).abs() - bx;
            let qx_pos = qx.max(0.0);
            let sdf = sqrt_f32(qx_pos * qx_pos + qy_pos2) + qx.max(qy).min(0.0) - r;
            let cov = if is_stroke {
                (edge - sdf.abs()).clamp(0.0, 1.0)
            } else {
                (0.5 - sdf).clamp(0.0, 1.0)
            };
            if cov > 0.0 {
                blend_cov_slot(&mut scratch[row_off + (px_i - band.x) as usize], base_a, rgb, cov);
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

/// Draws an anti-aliased rotated rectangle (filled or outlined) using analytical box SDF.
fn draw_oriented_rect_aa(
    scratch: &mut [u32],
    band: Rect,
    obb: &OrientedBox,
    thickness: u8,
    filled: bool,
    color: u32,
) {
    let w = obb.local_rect.w as f32;
    let h = obb.local_rect.h as f32;
    if w < 1.0 || h < 1.0 {
        return;
    }
    let t = (thickness as f32).max(1.0);
    let is_filled = filled || w <= t || h <= t;
    let pad = if is_filled { 2 } else { (thickness as i32) + 2 };
    let Some(vis) = obb.aabb(pad).intersect(band) else {
        return;
    };
    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }
    let base_a = (color >> 24) & 0xFF;
    if base_a == 0 {
        return;
    }
    let rgb = color & 0x00FF_FFFF;
    let (c, s) = cos_sin_deg(obb.rot_deg as i32);
    let bx = if is_filled { w * 0.5 } else { (w - t) * 0.5 };
    let by = if is_filled { h * 0.5 } else { (h - t) * 0.5 };
    let edge = t * 0.5 + 0.5;

    for py in vis.y..vis.y + vis.h as i32 {
        let dy = py as f32 + 0.5 - obb.cy;
        let row_off = ((py - band.y) as usize) * stride;
        for px in vis.x..vis.x + vis.w as i32 {
            let dx = px as f32 + 0.5 - obb.cx;
            let lx = (dx * c + dy * s).abs();
            let ly = (-dx * s + dy * c).abs();
            let qx = lx - bx;
            let qy = ly - by;
            let qx_pos = qx.max(0.0);
            let qy_pos = qy.max(0.0);
            let sdf = sqrt_f32(qx_pos * qx_pos + qy_pos * qy_pos) + qx.max(qy).min(0.0);
            let cov = if is_filled {
                (0.5 - sdf).clamp(0.0, 1.0)
            } else {
                (edge - sdf.abs()).clamp(0.0, 1.0)
            };
            if cov > 0.0 {
                blend_cov_slot(&mut scratch[row_off + (px - band.x) as usize], base_a, rgb, cov);
            }
        }
    }
}

/// Draws an anti-aliased ellipse (axis-aligned or rotated; filled or outlined) using
/// gradient-normalized SDF for uniform stroke thickness even on eccentric ellipses.
fn draw_oriented_ellipse_aa(
    scratch: &mut [u32],
    band: Rect,
    obb: &OrientedBox,
    thickness: u8,
    filled: bool,
    color: u32,
) {
    let rx = (obb.local_rect.w as f32) * 0.5;
    let ry = (obb.local_rect.h as f32) * 0.5;
    if rx < 0.5 || ry < 0.5 {
        return;
    }
    let half_w = ((thickness as f32) * 0.5).max(0.55);
    let pad = if filled { 2 } else { (thickness as i32) + 3 };
    let Some(vis) = obb.aabb(pad).intersect(band) else {
        return;
    };
    let stride = band.w as usize;
    if scratch.len() < stride.saturating_mul(band.h as usize) {
        return;
    }
    let base_a = (color >> 24) & 0xFF;
    if base_a == 0 {
        return;
    }
    let rgb = color & 0x00FF_FFFF;
    let aligned = obb.is_axis_aligned();
    let (c, s) = if aligned {
        (1.0, 0.0)
    } else {
        cos_sin_deg(obb.rot_deg as i32)
    };
    let inv_rx = 1.0 / rx;
    let inv_ry = 1.0 / ry;
    let inv_rx2 = inv_rx * inv_rx;
    let inv_ry2 = inv_ry * inv_ry;
    let edge = half_w + 0.5;

    for py in vis.y..vis.y + vis.h as i32 {
        let dy = py as f32 + 0.5 - obb.cy;
        let row_off = ((py - band.y) as usize) * stride;
        for px in vis.x..vis.x + vis.w as i32 {
            let dx = px as f32 + 0.5 - obb.cx;
            let (lx, ly) = if aligned {
                (dx, dy)
            } else {
                (dx * c + dy * s, -dx * s + dy * c)
            };
            let nx = lx * inv_rx;
            let ny = ly * inv_ry;
            let d = sqrt_f32(nx * nx + ny * ny);
            let sdf = if d < 1e-4 {
                -rx.min(ry)
            } else {
                let gx = lx * inv_rx2;
                let gy = ly * inv_ry2;
                let grad = sqrt_f32(gx * gx + gy * gy).max(1e-5);
                (d - 1.0) * d / grad
            };
            let cov = if filled {
                (0.5 - sdf).clamp(0.0, 1.0)
            } else {
                (edge - sdf.abs()).clamp(0.0, 1.0)
            };
            if cov > 0.0 {
                blend_cov_slot(&mut scratch[row_off + (px - band.x) as usize], base_a, rgb, cov);
            }
        }
    }
}

/// Draws the cyan selection frame rotated along `obb`, optional 8 resize handles,
/// and an optional top-center mouse rotation handle (stem + circular arrow knob).
pub fn draw_oriented_selection_box(
    scratch: &mut [u32],
    band: Rect,
    obb: &OrientedBox,
    draw_handles: bool,
    draw_rotate_handle: bool,
) {
    if obb.is_axis_aligned() {
        let r = obb.local_rect;
        draw_rounded_rect_stroke_aa(
            scratch,
            band,
            r.x as f32 - 2.0,
            r.y as f32 - 2.0,
            r.w as f32 + 4.0,
            r.h as f32 + 4.0,
            3.0,
            0.8,
            0xCC38_BDF8,
        );
    } else {
        let [tl, tr, br, bl] = obb.corners;
        let (c, s) = cos_sin_deg(obb.rot_deg as i32);
        let ux_raw = tr.0 - tl.0;
        let uy_raw = tr.1 - tl.1;
        let ulen = sqrt_f32(ux_raw * ux_raw + uy_raw * uy_raw);
        let (ux, uy) = if ulen > 1e-3 {
            (ux_raw / ulen, uy_raw / ulen)
        } else {
            (c, s)
        };
        let vx_raw = bl.0 - tl.0;
        let vy_raw = bl.1 - tl.1;
        let vlen = sqrt_f32(vx_raw * vx_raw + vy_raw * vy_raw);
        let (vx, vy) = if vlen > 1e-3 {
            (vx_raw / vlen, vy_raw / vlen)
        } else {
            (-uy, ux)
        };
        let pad = 2.0;
        let c0 = (tl.0 - ux * pad - vx * pad, tl.1 - uy * pad - vy * pad);
        let c1 = (tr.0 + ux * pad - vx * pad, tr.1 + uy * pad - vy * pad);
        let c2 = (br.0 + ux * pad + vx * pad, br.1 + uy * pad + vy * pad);
        let c3 = (bl.0 - ux * pad + vx * pad, bl.1 - uy * pad + vy * pad);
        let edges = [(c0, c1), (c1, c2), (c2, c3), (c3, c0)];
        for (a, b) in edges {
            draw_capsule_aa(scratch, band, a.0, a.1, b.0, b.1, 0.8, 0xCC38_BDF8);
        }
    }

    if draw_rotate_handle {
        let ((bx, by), (kx, ky)) = obb.rotate_handle_geometry();
        draw_capsule_aa(scratch, band, bx, by, kx, ky, 0.85, 0xCC38_BDF8);
        draw_circle_fill_aa(scratch, band, kx, ky, 8.2, 0x5500_0000);
        draw_circle_fill_aa(scratch, band, kx, ky, 7.0, crate::theme::WHITE);
        draw_circle_ring_aa(scratch, band, kx, ky, 7.0, 1.15, crate::theme::ACCENT_ORANGE);
        // Circular rotation arrow icon inside the knob.
        draw_arc_aa(
            scratch,
            band,
            kx,
            ky,
            3.3,
            -45.0,
            235.0,
            0.75,
            crate::theme::ACCENT_ORANGE,
        );
        // Tiny arrowhead tip at `-45°` (upper-right of the arc).
        draw_capsule_aa(
            scratch,
            band,
            kx + 2.3,
            ky - 2.3,
            kx + 2.6,
            ky - 4.4,
            0.6,
            crate::theme::ACCENT_ORANGE,
        );
        draw_capsule_aa(
            scratch,
            band,
            kx + 2.3,
            ky - 2.3,
            kx + 0.3,
            ky - 2.6,
            0.6,
            crate::theme::ACCENT_ORANGE,
        );
    }

    if draw_handles {
        for (hx, hy) in obb.handles() {
            draw_circle_fill_aa(scratch, band, hx as f32, hy as f32, 4.5, crate::theme::WHITE);
            draw_circle_ring_aa(
                scratch,
                band,
                hx as f32,
                hy as f32,
                4.5,
                1.1,
                crate::theme::ACCENT_ORANGE,
            );
        }
    }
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
            stroke_style: StrokeStyle::Solid,
            p1: (10, 10),
            p2: (40, 10),
            extra_id: 0,
            rot_deg: 0,
        });
        // Circle counter #12.
        store.push(Annotation {
            kind: ToolKind::Counter,
            color: 0xFFFF_0000,
            thickness: 4,
            stroke_style: StrokeStyle::Solid,
            p1: (60, 60),
            p2: (60, 60),
            extra_id: 12,
            rot_deg: 0,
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
            stroke_style: StrokeStyle::Solid,
            p1: (5, 80),
            p2: (5, 80),
            extra_id: tid,
            rot_deg: 0,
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
            stroke_style: StrokeStyle::Solid,
            p1: (10, 20),
            p2: (70, 60),
            extra_id: pid,
            rot_deg: 0,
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

    #[test]
    fn rotated_rect_and_oriented_selection_box_render_at_rotated_angle() {
        let mut store = AnnotationStore::new();
        let idx = store.push(Annotation {
            kind: ToolKind::RectFilled,
            color: 0xFFFF_0000,
            thickness: 3,
            stroke_style: StrokeStyle::Solid,
            p1: (20, 42),
            p2: (80, 58),
            extra_id: 0,
            rot_deg: 90, // 90° clockwise: 61×17 horizontal bar becomes 17×61 vertical bar!
        });

        let band = Rect::new(0, 0, 100, 100);
        let mut buf = vec![0xFF00_0000u32; 100 * 100];
        render_annotations_band(&mut buf, band, &store);

        // Top of rotated bar (50, 25) must be red; old unrotated left end (25, 50) must remain black.
        assert_eq!(buf[25 * 100 + 50], 0xFFFF_0000);
        assert_eq!(buf[50 * 100 + 25], 0xFF00_0000);

        // Drawing the OBB selection frame + rotation handle at 45° paints rotated pixels cleanly.
        if let Some(a) = store.get_mut(idx) {
            a.rot_deg = 45;
        }
        let obb = store.oriented_box(store.get(idx).unwrap());
        let mut sel_buf = vec![0xFF00_0000u32; 100 * 100];
        draw_oriented_selection_box(&mut sel_buf, band, &obb, true, true);
        let (rkx, rky) = obb.rotate_handle();
        assert_ne!(sel_buf[(rky as usize) * 100 + (rkx as usize)], 0xFF00_0000);
    }

    #[test]
    fn dashed_and_dotted_strokes_render_distinct_gaps() {
        let band = Rect::new(0, 0, 120, 60);
        let render_line = |style: StrokeStyle| -> usize {
            let mut store = AnnotationStore::new();
            store.push(Annotation {
                kind: ToolKind::Line,
                color: 0xFFFF_0000,
                thickness: 3,
                stroke_style: style,
                p1: (10, 30),
                p2: (110, 30),
                extra_id: 0,
                rot_deg: 0,
            });
            let mut buf = vec![0xFF00_0000u32; 120 * 60];
            render_annotations_band(&mut buf, band, &store);
            (10..=110).filter(|&x| buf[30 * 120 + x] != 0xFF00_0000).count()
        };
        let solid_px = render_line(StrokeStyle::Solid);
        let dashed_px = render_line(StrokeStyle::Dashed);
        let dotted_px = render_line(StrokeStyle::Dotted);
        let dash_dot_px = render_line(StrokeStyle::DashDot);
        assert_eq!(solid_px, 101);
        assert!(dashed_px > 20 && dashed_px < solid_px, "dashed must have gaps ({dashed_px})");
        assert!(dotted_px > 10 && dotted_px < dashed_px, "dotted must have fewer lit pixels ({dotted_px})");
        assert!(dash_dot_px > 20 && dash_dot_px < solid_px, "dash-dot must have gaps ({dash_dot_px})");
    }

    #[test]
    fn freehand_blur_brush_blurs_along_stroke_only() {
        let mut store = AnnotationStore::new();
        let pid = store.begin_pencil_stroke((16, 40));
        store.append_pencil_point(pid, (50, 40));
        store.append_pencil_point(pid, (84, 40));
        store.push(Annotation {
            kind: ToolKind::Blur,
            color: 0,
            thickness: 6,
            stroke_style: StrokeStyle::Solid,
            p1: (16, 40),
            p2: (84, 40),
            extra_id: pid,
            rot_deg: 0,
        });

        let band = Rect::new(0, 0, 100, 80);
        // Alternating black/white vertical stripes so blur produces mid-gray strictly inside stroke.
        let mut buf = vec![0xFF00_0000u32; 100 * 80];
        for y in 0..80 {
            for x in 0..100 {
                if (x & 1) == 0 {
                    buf[y * 100 + x] = 0xFFFF_FFFF;
                }
            }
        }
        render_annotations_band(&mut buf, band, &store);

        // Center of blur brush stroke (50, 40) must be blurred (not pure black or pure white).
        let center_r = (buf[40 * 100 + 50] >> 16) & 0xFF;
        assert!(
            center_r > 80 && center_r < 180,
            "center pixel should be blurred to mid-gray, got r={center_r}"
        );
        // Far outside stroke (50, 4) and (51, 4) must remain exact original black/white stripes.
        assert_eq!(buf[4 * 100 + 50], 0xFFFF_FFFF);
        assert_eq!(buf[4 * 100 + 51], 0xFF00_0000);

        // Partial dirty-rect repaint with `Some(&bg)` must be 100% bit-for-bit identical to
        // full-frame render (zero cursor-hover seams when moving mouse without clicking).
        let mut bg_px = vec![0xFF00_0000u32; 100 * 80];
        for y in 0..80 {
            for x in 0..100 {
                let r = ((x * 255) / 99) as u32;
                let g = ((y * 255) / 79) as u32;
                let b = if (x & 3) < 2 { 220 } else { 30 };
                bg_px[y * 100 + x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            }
        }
        let bg = RawImage::new(100, 80, bg_px.clone().into_boxed_slice());
        let mut full_out = bg_px.clone();
        render_annotations_band_with_bg(&mut full_out, band, &store, Some(&bg));

        let partial = Rect::new(34, 28, 32, 24);
        let mut part_out = vec![0u32; (partial.w * partial.h) as usize];
        for ly in 0..partial.h {
            for lx in 0..partial.w {
                part_out[(ly * partial.w + lx) as usize] =
                    bg_px[((partial.y as u32 + ly) * 100 + (partial.x as u32 + lx)) as usize];
            }
        }
        render_annotations_band_with_bg(&mut part_out, partial, &store, Some(&bg));
        for ly in 0..partial.h {
            for lx in 0..partial.w {
                let got = part_out[(ly * partial.w + lx) as usize];
                let exp = full_out[((partial.y as u32 + ly) * 100 + (partial.x as u32 + lx)) as usize];
                assert_eq!(got, exp, "dirty-rect mismatch at ({lx}, {ly})");
            }
        }

        // Add a second overlapping Blur Brush stroke + a Pixelate box and verify that partial
        // dirty-rect repaints remain 100% bit-for-bit identical across all overlapping regions.
        let pid2 = store.begin_pencil_stroke((48, 16));
        store.append_pencil_point(pid2, (48, 64));
        store.push(Annotation {
            kind: ToolKind::Blur,
            color: 0,
            thickness: 6,
            stroke_style: StrokeStyle::Solid,
            p1: (48, 16),
            p2: (48, 64),
            extra_id: pid2,
            rot_deg: 0,
        });
        store.push(Annotation {
            kind: ToolKind::Pixelate,
            color: 0,
            thickness: 4,
            stroke_style: StrokeStyle::Solid,
            p1: (20, 20),
            p2: (60, 60),
            extra_id: 0,
            rot_deg: 0,
        });

        let mut full_out2 = bg_px.clone();
        render_annotations_band_with_bg(&mut full_out2, band, &store, Some(&bg));

        let partial2 = Rect::new(33, 27, 29, 25);
        let mut part_out2 = vec![0u32; (partial2.w * partial2.h) as usize];
        for ly in 0..partial2.h {
            for lx in 0..partial2.w {
                part_out2[(ly * partial2.w + lx) as usize] =
                    bg_px[((partial2.y as u32 + ly) * 100 + (partial2.x as u32 + lx)) as usize];
            }
        }
        render_annotations_band_with_bg(&mut part_out2, partial2, &store, Some(&bg));
        for ly in 0..partial2.h {
            for lx in 0..partial2.w {
                let got = part_out2[(ly * partial2.w + lx) as usize];
                let exp = full_out2[((partial2.y as u32 + ly) * 100 + (partial2.x as u32 + lx)) as usize];
                assert_eq!(got, exp, "overlapping blur/pixelate dirty-rect mismatch at ({lx}, {ly})");
            }
        }
    }

    #[test]
    fn double_arrow_with_center_caption_splits_shaft_around_text() {
        let mut store = AnnotationStore::new();
        // Double-headed arrow (`extra_id == 1`) from (20, 50) to (180, 50).
        let arrow_idx = store.push(Annotation {
            kind: ToolKind::Arrow,
            color: 0xFFFF_0000,
            thickness: 3,
            stroke_style: StrokeStyle::Solid,
            p1: (20, 50),
            p2: (180, 50),
            extra_id: 1, // double-headed `<--- --->`
            rot_deg: 0,
        });
        // Attach a centered caption at (100, 50) with width=40, height=16.
        let tid = store.alloc_text(16, crate::FontFamily::Sans, false, false);
        if let Some(e) = store.text_entry_mut(tid) {
            e.text.push_str("100px");
            e.parent_idx = Some(arrow_idx);
            e.caption_pos = crate::TextPosition::Center;
            e.centered = true;
            e.width = 40;
            e.height = 16;
            // Leave alpha empty so we can verify the shaft itself left a pure background gap!
        }
        store.push(Annotation {
            kind: ToolKind::Text,
            color: 0xFFFF_0000,
            thickness: 2,
            stroke_style: StrokeStyle::Solid,
            p1: (100, 50),
            p2: (100, 50),
            extra_id: tid,
            rot_deg: 0,
        });

        let band = Rect::new(0, 0, 200, 100);
        let mut buf = vec![0xFF00_0000u32; 200 * 100];
        render_annotations_band(&mut buf, band, &store);

        // Left shaft (x=45, y=50) and right shaft (x=155, y=50) MUST be painted red.
        assert_eq!(buf[50 * 200 + 45], 0xFFFF_0000);
        assert_eq!(buf[50 * 200 + 155], 0xFFFF_0000);
        // Center caption gap (x=100, y=50) MUST remain untouched black background (`<--- text --->`).
        assert_eq!(buf[50 * 200 + 100], 0xFF00_0000);
        // Both left (`<`) and right (`>`) arrowheads must paint off-axis wing pixels!
        let left_wing_lit = (21..38).any(|x| (42..48).any(|y| buf[y * 200 + x] != 0xFF00_0000));
        let right_wing_lit = (162..179).any(|x| (42..48).any(|y| buf[y * 200 + x] != 0xFF00_0000));
        assert!(left_wing_lit, "double-headed arrow must render left `<` arrowhead");
        assert!(right_wing_lit, "double-headed arrow must render right `>` arrowhead");
    }
}

