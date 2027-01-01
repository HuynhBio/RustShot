//! Integer-only Pixelate & Box Blur filters operating strictly on `DirtyRect` bands.
//!
//! Zero floating-point math, zero full-framebuffer cloning (`#![no_std]` + `alloc`).

use alloc::vec;
use alloc::vec::Vec;

use crate::{RawImage, Rect, SCRATCH_BUF_PIXELS};

/// Applies an integer-only mosaic pixelate filter to `region` clipped to `band`.
pub fn apply_pixelate_band(scratch: &mut [u32], band: Rect, region: Rect, block_size: u32) {
    let Some(vis) = region.intersect(band) else {
        return;
    };
    let blk = block_size.clamp(2, 64) as i32;
    let stride = band.w as usize;

    // Align block iteration to `region` origin so blocks stay stable across partial bands.
    let first_bx = region.x + ((vis.x - region.x) / blk) * blk;
    let first_by = region.y + ((vis.y - region.y) / blk) * blk;
    let vis_x2 = vis.x + vis.w as i32;
    let vis_y2 = vis.y + vis.h as i32;

    let mut by = first_by;
    while by < vis_y2 {
        let y_start = by.max(vis.y);
        let y_end = (by + blk).min(vis_y2);
        let mut bx = first_bx;
        while bx < vis_x2 {
            let x_start = bx.max(vis.x);
            let x_end = (bx + blk).min(vis_x2);

            let mut sum_r: u32 = 0;
            let mut sum_g: u32 = 0;
            let mut sum_b: u32 = 0;
            let mut count: u32 = 0;

            for y in y_start..y_end {
                let row_off = ((y - band.y) as usize) * stride;
                for x in x_start..x_end {
                    let px = scratch[row_off + (x - band.x) as usize];
                    sum_b += px & 0xFF;
                    sum_g += (px >> 8) & 0xFF;
                    sum_r += (px >> 16) & 0xFF;
                    count += 1;
                }
            }

            if count > 0 {
                let avg = 0xFF00_0000
                    | ((sum_r / count) << 16)
                    | ((sum_g / count) << 8)
                    | (sum_b / count);
                for y in y_start..y_end {
                    let row_off = ((y - band.y) as usize) * stride;
                    for x in x_start..x_end {
                        scratch[row_off + (x - band.x) as usize] = avg;
                    }
                }
            }
            bx += blk;
        }
        by += blk;
    }
}

/// Applies a separable 2-pass integer-only Box Blur to `region` clipped to `band`.
///
/// Automatically processes large regions (e.g. 4K export baking) in bounded horizontal strips
/// so temporary memory stays <= ~512 KB.
pub fn apply_box_blur_band(scratch: &mut [u32], band: Rect, region: Rect, radius: u32) {
    let Some(vis) = region.intersect(band) else {
        return;
    };
    let r = radius.clamp(1, 20) as usize;
    let vw = vis.w as usize;
    let vh = vis.h as usize;
    let stride = band.w as usize;
    let off_x = (vis.x - band.x) as usize;
    let off_y = (vis.y - band.y) as usize;

    // Limit temp strip height so `vw * (strip_h + 2*r)` stays within `SCRATCH_BUF_PIXELS`.
    let max_tmp_rows = (SCRATCH_BUF_PIXELS / vw.max(1)).max(2 * r + 1).min(vh);
    let out_step = max_tmp_rows.saturating_sub(2 * r).max(1);
    let mut tmp = vec![0u32; vw * max_tmp_rows];

    let mut y_out = 0usize;
    while y_out < vh {
        let out_end = (y_out + out_step).min(vh);
        let src_y0 = y_out.saturating_sub(r);
        let src_y1 = (out_end + r).min(vh);
        let tmp_h = src_y1 - src_y0;

        // Pass 1: Horizontal blur for rows `src_y0..src_y1` into `tmp`.
        for ty in 0..tmp_h {
            let sy = src_y0 + ty;
            let src_row = (off_y + sy) * stride + off_x;
            let dst_row = ty * vw;
            for x in 0..vw {
                let x0 = x.saturating_sub(r);
                let x1 = (x + r).min(vw - 1);
                let count = (x1 - x0 + 1) as u32;
                let mut sr = 0u32;
                let mut sg = 0u32;
                let mut sb = 0u32;
                for sx in x0..=x1 {
                    let px = scratch[src_row + sx];
                    sb += px & 0xFF;
                    sg += (px >> 8) & 0xFF;
                    sr += (px >> 16) & 0xFF;
                }
                tmp[dst_row + x] =
                    0xFF00_0000 | ((sr / count) << 16) | ((sg / count) << 8) | (sb / count);
            }
        }

        // Pass 2: Vertical blur for `y_out..out_end` reading from `tmp` back into `scratch`.
        for y in y_out..out_end {
            let y0 = y.saturating_sub(r) - src_y0;
            let y1 = (y + r).min(vh - 1) - src_y0;
            let count = (y1 - y0 + 1) as u32;
            let dst_row = (off_y + y) * stride + off_x;
            for x in 0..vw {
                let mut sr = 0u32;
                let mut sg = 0u32;
                let mut sb = 0u32;
                for ty in y0..=y1 {
                    let px = tmp[ty * vw + x];
                    sb += px & 0xFF;
                    sg += (px >> 8) & 0xFF;
                    sr += (px >> 16) & 0xFF;
                }
                scratch[dst_row + x] =
                    0xFF00_0000 | ((sr / count) << 16) | ((sg / count) << 8) | (sb / count);
            }
        }

        y_out = out_end;
    }
}

#[inline]
fn color_diff(a: u32, b: u32) -> u32 {
    let db = (a & 0xFF).abs_diff(b & 0xFF);
    let dg = ((a >> 8) & 0xFF).abs_diff((b >> 8) & 0xFF);
    let dr = ((a >> 16) & 0xFF).abs_diff((b >> 16) & 0xFF);
    dr + dg + db
}

#[derive(Clone, Copy)]
struct Seg {
    pos: i32,
    start: i32,
    end: i32,
}

impl Seg {
    #[inline]
    fn len(self) -> i32 {
        self.end - self.start
    }
}

/// Pure `#![no_std]` integer-only window-rectangle detector from a screenshot image.
///
/// Used as a zero-dialog fallback on Wayland compositors that block window geometry queries
/// (e.g. GNOME Mutter). Finds long axis-aligned horizontal and vertical contrast borders and
/// pairs them into closed window rectangles, sorted smallest-area first (foreground priority).
#[must_use]
pub fn detect_window_rects(img: &RawImage) -> Vec<Rect> {
    let w = img.width as usize;
    let h = img.height as usize;
    if w < 160 || h < 120 || img.pixels.len() < w * h {
        return Vec::new();
    }

    const EDGE_THRESH: u32 = 28;
    const MIN_WIN_W: i32 = 140;
    const MIN_WIN_H: i32 = 100;
    const MAX_GAP: i32 = 6;
    const ALIGN_TOL: i32 = 14;

    let step = if w >= 1200 { 2usize } else { 1usize };
    let mut h_segs: Vec<Seg> = Vec::new();
    let mut v_segs: Vec<Seg> = Vec::new();

    // 1. Scan horizontal edge segments (row y comparing y-1 vs y+1).
    let mut y = 1usize;
    while y + 1 < h {
        let row_up = (y - 1) * w;
        let row_dn = (y + 1) * w;
        let mut run_start: Option<i32> = None;
        let mut run_end: i32 = 0;
        let mut gap: i32 = 0;

        let mut x = 0usize;
        while x < w {
            let is_edge = color_diff(img.pixels[row_up + x], img.pixels[row_dn + x]) >= EDGE_THRESH;
            if is_edge {
                if run_start.is_none() {
                    run_start = Some(x as i32);
                }
                run_end = x as i32;
                gap = 0;
            } else if let Some(s) = run_start {
                gap += step as i32;
                if gap > MAX_GAP {
                    if run_end - s >= MIN_WIN_W {
                        h_segs.push(Seg {
                            pos: y as i32,
                            start: s,
                            end: run_end,
                        });
                    }
                    run_start = None;
                    gap = 0;
                }
            }
            x += step;
        }
        if let Some(s) = run_start {
            if run_end - s >= MIN_WIN_W {
                h_segs.push(Seg {
                    pos: y as i32,
                    start: s,
                    end: run_end,
                });
            }
        }
        y += step;
    }

    // 2. Scan vertical edge segments (col x comparing x-1 vs x+1).
    let mut x = 1usize;
    while x + 1 < w {
        let mut run_start: Option<i32> = None;
        let mut run_end: i32 = 0;
        let mut gap: i32 = 0;

        let mut yy = 0usize;
        while yy < h {
            let row = yy * w;
            let is_edge = color_diff(img.pixels[row + x - 1], img.pixels[row + x + 1]) >= EDGE_THRESH;
            if is_edge {
                if run_start.is_none() {
                    run_start = Some(yy as i32);
                }
                run_end = yy as i32;
                gap = 0;
            } else if let Some(s) = run_start {
                gap += step as i32;
                if gap > MAX_GAP {
                    if run_end - s >= MIN_WIN_H {
                        v_segs.push(Seg {
                            pos: x as i32,
                            start: s,
                            end: run_end,
                        });
                    }
                    run_start = None;
                    gap = 0;
                }
            }
            yy += step;
        }
        if let Some(s) = run_start {
            if run_end - s >= MIN_WIN_H {
                v_segs.push(Seg {
                    pos: x as i32,
                    start: s,
                    end: run_end,
                });
            }
        }
        x += step;
    }

    // Keep strongest segments and deduplicate parallel double-edges (e.g. 1px border + shadow).
    let dedup_segs = |segs: &mut Vec<Seg>| {
        segs.sort_unstable_by(|a, b| b.len().cmp(&a.len()));
        let mut kept: Vec<Seg> = Vec::with_capacity(64);
        for s in segs.iter().copied() {
            let dup = kept.iter().any(|k| {
                (k.pos - s.pos).abs() <= 4
                    && (k.start - s.start).abs() <= 24
                    && (k.end - s.end).abs() <= 24
            });
            if !dup {
                kept.push(s);
                if kept.len() >= 60 {
                    break;
                }
            }
        }
        *segs = kept;
    };
    dedup_segs(&mut h_segs);
    dedup_segs(&mut v_segs);

    // Add synthetic screen boundary segments so tiled / snapped windows touching screen edges close.
    let wi = w as i32;
    let hi = h as i32;
    h_segs.push(Seg { pos: 0, start: 0, end: wi - 1 });
    h_segs.push(Seg { pos: hi - 1, start: 0, end: wi - 1 });
    v_segs.push(Seg { pos: 0, start: 0, end: hi - 1 });
    v_segs.push(Seg { pos: wi - 1, start: 0, end: hi - 1 });

    // 3. Pair horizontal top/bottom with vertical left/right edges into closed rectangles.
    let mut rects: Vec<Rect> = Vec::new();
    let has_v_edge = |target_x: i32, y1: i32, y2: i32| -> Option<i32> {
        let min_span = ((y2 - y1) * 6) / 10;
        let mut best: Option<(i32, i32)> = None;
        for &vs in &v_segs {
            let dx = (vs.pos - target_x).abs();
            if dx <= ALIGN_TOL {
                let ov = vs.end.min(y2) - vs.start.max(y1);
                if ov >= min_span {
                    if best.is_none_or(|(bdx, _)| dx < bdx) {
                        best = Some((dx, vs.pos));
                    }
                }
            }
        }
        best.map(|(_, p)| p)
    };

    for i in 0..h_segs.len() {
        for j in (i + 1)..h_segs.len() {
            let (top, bot) = if h_segs[i].pos < h_segs[j].pos {
                (h_segs[i], h_segs[j])
            } else {
                (h_segs[j], h_segs[i])
            };
            let rh = bot.pos - top.pos;
            if rh < MIN_WIN_H {
                continue;
            }
            let x1 = top.start.max(bot.start);
            let x2 = top.end.min(bot.end);
            let rw = x2 - x1;
            if rw < MIN_WIN_W {
                continue;
            }
            // Skip near-fullscreen desktop frame so we don't hijack clicks as fullscreen.
            if rw >= wi - 16 && rh >= hi - 48 {
                continue;
            }
            if let (Some(lx), Some(rx)) = (
                has_v_edge(x1, top.pos, bot.pos),
                has_v_edge(x2, top.pos, bot.pos),
            ) {
                let fw = rx - lx;
                if fw >= MIN_WIN_W && !(fw >= wi - 16 && rh >= hi - 48) {
                    let cand = Rect::new(lx.max(0), top.pos.max(0), fw as u32, rh as u32);
                    let dup = rects.iter().any(|r| {
                        (r.x - cand.x).abs() <= 16
                            && (r.y - cand.y).abs() <= 16
                            && (r.w as i32 - cand.w as i32).abs() <= 16
                            && (r.h as i32 - cand.h as i32).abs() <= 16
                    });
                    if !dup {
                        rects.push(cand);
                    }
                }
            }
        }
    }

    // Sort smallest-area first so hovering inside a foreground window over a larger window snaps
    // to the smaller foreground window first.
    rects.sort_unstable_by(|a, b| {
        let aa = (a.w as u64) * (a.h as u64);
        let ba = (b.w as u64) * (b.h as u64);
        aa.cmp(&ba)
    });
    if rects.len() > 24 {
        rects.truncate(24);
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixelate_averages_blocks_uniformly() {
        let band = Rect::new(0, 0, 4, 4);
        let mut buf = vec![0xFF00_0000u32; 16];
        // Top-left 2x2 block: two white pixels, two black pixels -> average ~0x7F.
        buf[0] = 0xFFFF_FFFF;
        buf[1] = 0xFF00_0000;
        buf[4] = 0xFF00_0000;
        buf[5] = 0xFFFF_FFFF;

        apply_pixelate_band(&mut buf, band, Rect::new(0, 0, 2, 2), 2);
        let expected = 0xFF7F_7F7F;
        assert_eq!(buf[0], expected);
        assert_eq!(buf[1], expected);
        assert_eq!(buf[4], expected);
        assert_eq!(buf[5], expected);
        // Outside region remains untouched.
        assert_eq!(buf[2], 0xFF00_0000);
    }

    #[test]
    fn box_blur_smooths_impulse_without_panicking() {
        let band = Rect::new(0, 0, 5, 5);
        let mut buf = vec![0xFF00_0000u32; 25];
        buf[2 * 5 + 2] = 0xFFFF_FFFF;

        apply_box_blur_band(&mut buf, band, band, 1);
        // Center brightness drops and spreads to neighbors.
        let center_r = (buf[2 * 5 + 2] >> 16) & 0xFF;
        let neighbor_r = (buf[2 * 5 + 1] >> 16) & 0xFF;
        assert!(center_r > 0 && center_r < 255);
        assert!(neighbor_r > 0);
    }

    #[test]
    fn detect_window_rects_finds_foreground_and_background_windows() {
        let w = 640u32;
        let h = 480u32;
        let mut pixels = vec![0xFF20_2228u32; (w * h) as usize];
        let draw_box = |pxs: &mut [u32], rx: u32, ry: u32, rw: u32, rh: u32, col: u32| {
            for y in ry..(ry + rh) {
                for x in rx..(rx + rw) {
                    pxs[(y * w + x) as usize] = col;
                }
            }
        };
        draw_box(&mut pixels, 40, 50, 300, 220, 0xFF3A_3F4B);
        draw_box(&mut pixels, 360, 120, 220, 180, 0xFFDC_DFE4);

        let img = RawImage::new(w, h, pixels.into_boxed_slice());
        let found = detect_window_rects(&img);
        assert!(
            found.iter().any(|r| {
                (r.x - 40).abs() <= 6
                    && (r.y - 50).abs() <= 6
                    && (r.w as i32 - 300).abs() <= 8
                    && (r.h as i32 - 220).abs() <= 8
            }),
            "expected window 1 (40,50,300x220) in {:?}",
            found
        );
        assert!(
            found.iter().any(|r| {
                (r.x - 360).abs() <= 6
                    && (r.y - 120).abs() <= 6
                    && (r.w as i32 - 220).abs() <= 8
                    && (r.h as i32 - 180).abs() <= 8
            }),
            "expected window 2 (360,120,220x180) in {:?}",
            found
        );
    }
}

