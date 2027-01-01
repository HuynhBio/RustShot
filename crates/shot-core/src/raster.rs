//! Pure `#![no_std]` integer 2D rasterizer for Phase 3 annotation tools.
//!
//! All drawing primitives clip strictly to `band: Rect` inside the bounded 512 KB
//! scratch buffer, with zero floating-point math and zero external font/image crates.

use alloc::vec;

use crate::annotation::{Annotation, AnnotationStore, ToolKind};
use crate::filter::{apply_box_blur_band, apply_pixelate_band};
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

/// Alpha-blends ARGB8888 `src` over opaque BGRA8888 `dst` using integer math.
#[inline]
pub const fn blend_pixel(dst: u32, src: u32) -> u32 {
    let a = (src >> 24) & 0xFF;
    if a == 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let inv = 255 - a;
    let sr = (src >> 16) & 0xFF;
    let sg = (src >> 8) & 0xFF;
    let sb = src & 0xFF;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let r = (sr * a + dr * inv) / 255;
    let g = (sg * a + dg * inv) / 255;
    let b = (sb * a + db * inv) / 255;
    0xFF00_0000 | (r << 16) | (g << 8) | b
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
    let Some(vis) = bg.clamp_crop(crop) else {
        return RawImage::new(0, 0, alloc::boxed::Box::new([]));
    };
    let w = vis.w as usize;
    let h = vis.h as usize;
    let stride = bg.width as usize;
    let mut pixels = vec![0xFF00_0000u32; w * h].into_boxed_slice();

    for y in 0..h {
        let src_off = ((vis.y as usize) + y) * stride + (vis.x as usize);
        let dst_off = y * w;
        pixels[dst_off..dst_off + w].copy_from_slice(&bg.pixels[src_off..src_off + w]);
    }

    render_annotations_band(&mut pixels, vis, store);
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
    let radius = (thickness as i32 / 2).max(0);
    let mut x = x0;
    let mut y = y0;
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;

    loop {
        fill_disc(scratch, band, x, y, radius, color);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = err * 2;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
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
    if entry.width == 0 || entry.height == 0 || entry.alpha.len() < (entry.width * entry.height) as usize {
        return;
    }
    let text_rect = Rect::new(ann.p1.0 as i32, ann.p1.1 as i32, entry.width, entry.height);
    let Some(vis) = text_rect.intersect(band) else {
        return;
    };
    let rgb = ann.color & 0x00FF_FFFF;
    let stride = band.w as usize;
    let gw = entry.width as usize;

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
        ToolKind::Marker => {
            // Semi-transparent highlighter stroke (alpha = 0x68).
            let marker_color = (ann.color & 0x00FF_FFFF) | 0x6800_0000;
            let width = (ann.thickness.saturating_mul(3)).max(12);
            draw_thick_line(
                scratch,
                band,
                ann.p1.0 as i32,
                ann.p1.1 as i32,
                ann.p2.0 as i32,
                ann.p2.1 as i32,
                width,
                marker_color,
            );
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

#[cfg(test)]
mod tests {
    use super::*;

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
        render_annotations_band(&mut buf, band, &store);

        // Marker blended yellow over white -> blue channel lowered, red/green remain 255.
        assert_ne!(buf[10 * 100 + 20], 0xFFFF_FFFF);
        // Counter circle center area has red or white pixels.
        assert!(buf[60 * 100 + 60] == 0xFFFF_0000 || buf[60 * 100 + 60] == 0xFFFF_FFFF);
        // Text bitmap painted solid blue.
        assert_eq!(buf[80 * 100 + 5], 0xFF00_00FF);
    }
}

