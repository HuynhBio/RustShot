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
    avg_grad: u32,
}

impl Seg {
    #[inline]
    fn len(self) -> i32 {
        self.end - self.start
    }

    #[inline]
    fn score(self) -> u64 {
        (self.len().max(0) as u64) * (self.avg_grad as u64)
    }
}

/// Pure `#![no_std]` integer-only window-rectangle detector from a screenshot image.
///
/// Used as a zero-dialog fallback on Wayland compositors that block window geometry queries
/// (e.g. GNOME Mutter). Uses 1px sharp-step gradients (ignoring wide GNOME GTK4/Libadwaita
/// soft drop shadows), directional rounded-corner matching, and 1px inward border refinement
/// so the detected frame hugs the exact window bounds rather than the outer shadow halo.
#[must_use]
pub fn detect_window_rects(img: &RawImage) -> Vec<Rect> {
    let w = img.width as usize;
    let h = img.height as usize;
    if w < 160 || h < 120 || img.pixels.len() < w * h {
        return Vec::new();
    }

    // 1px step threshold: sharp window borders jump >= 24 in 1px, whereas GNOME's 20-30px
    // soft translucent drop shadows only change ~3-6 per pixel and are naturally rejected.
    const EDGE_THRESH: u32 = 24;
    const MIN_WIN_W: i32 = 140;
    const MIN_WIN_H: i32 = 100;
    const MAX_GAP: i32 = 8;
    const CORNER_INSET_MAX: i32 = 16;

    // Scan EVERY row/column (step 1 perpendicular to the edge) so a crisp 1px border is never
    // skipped; stride along the segment axis to keep total work < 1.5 ms at 1080p.
    let stride = if w >= 1200 { 4usize } else { 2usize };
    let mut h_segs: Vec<Seg> = Vec::new();
    let mut v_segs: Vec<Seg> = Vec::new();

    // 1. Scan horizontal 1px-step edge segments (row y-1 vs row y).
    for y in 1..h {
        let row_up = (y - 1) * w;
        let row_cur = y * w;
        let mut run_start: Option<i32> = None;
        let mut run_end: i32 = 0;
        let mut gap: i32 = 0;
        let mut grad_sum: u32 = 0;
        let mut grad_cnt: u32 = 0;

        let mut x = 0usize;
        while x < w {
            let d = color_diff(img.pixels[row_up + x], img.pixels[row_cur + x]);
            if d >= EDGE_THRESH {
                if run_start.is_none() {
                    run_start = Some(x as i32);
                    grad_sum = 0;
                    grad_cnt = 0;
                }
                run_end = x as i32;
                grad_sum = grad_sum.saturating_add(d);
                grad_cnt += 1;
                gap = 0;
            } else if let Some(s) = run_start {
                gap += stride as i32;
                if gap > MAX_GAP {
                    if run_end - s >= MIN_WIN_W - 24 && grad_cnt > 0 {
                        h_segs.push(Seg {
                            pos: y as i32,
                            start: s,
                            end: run_end,
                            avg_grad: grad_sum / grad_cnt,
                        });
                    }
                    run_start = None;
                    gap = 0;
                }
            }
            x += stride;
        }
        if let Some(s) = run_start {
            if run_end - s >= MIN_WIN_W - 24 && grad_cnt > 0 {
                h_segs.push(Seg {
                    pos: y as i32,
                    start: s,
                    end: run_end,
                    avg_grad: grad_sum / grad_cnt,
                });
            }
        }
    }

    // 2. Scan vertical 1px-step edge segments (col x-1 vs col x).
    for x in 1..w {
        let mut run_start: Option<i32> = None;
        let mut run_end: i32 = 0;
        let mut gap: i32 = 0;
        let mut grad_sum: u32 = 0;
        let mut grad_cnt: u32 = 0;

        let mut yy = 0usize;
        while yy < h {
            let row = yy * w;
            let d = color_diff(img.pixels[row + x - 1], img.pixels[row + x]);
            if d >= EDGE_THRESH {
                if run_start.is_none() {
                    run_start = Some(yy as i32);
                    grad_sum = 0;
                    grad_cnt = 0;
                }
                run_end = yy as i32;
                grad_sum = grad_sum.saturating_add(d);
                grad_cnt += 1;
                gap = 0;
            } else if let Some(s) = run_start {
                gap += stride as i32;
                if gap > MAX_GAP {
                    if run_end - s >= MIN_WIN_H - 24 && grad_cnt > 0 {
                        v_segs.push(Seg {
                            pos: x as i32,
                            start: s,
                            end: run_end,
                            avg_grad: grad_sum / grad_cnt,
                        });
                    }
                    run_start = None;
                    gap = 0;
                }
            }
            yy += stride;
        }
        if let Some(s) = run_start {
            if run_end - s >= MIN_WIN_H - 24 && grad_cnt > 0 {
                v_segs.push(Seg {
                    pos: x as i32,
                    start: s,
                    end: run_end,
                    avg_grad: grad_sum / grad_cnt,
                });
            }
        }
    }

    // Deduplicate parallel edges by sharpness * length so crisp 1px window borders always
    // beat softer outer drop-shadow rings.
    let dedup_segs = |segs: &mut Vec<Seg>| {
        segs.sort_unstable_by(|a, b| b.score().cmp(&a.score()));
        let mut kept: Vec<Seg> = Vec::with_capacity(64);
        for s in segs.iter().copied() {
            let dup = kept.iter().any(|k| {
                (k.pos - s.pos).abs() <= 6
                    && (k.start - s.start).abs() <= 28
                    && (k.end - s.end).abs() <= 28
            });
            if !dup {
                kept.push(s);
                if kept.len() >= 64 {
                    break;
                }
            }
        }
        *segs = kept;
    };
    dedup_segs(&mut h_segs);
    dedup_segs(&mut v_segs);

    // Add synthetic screen boundary segments (low score) so tiled/snapped windows close cleanly.
    let wi = w as i32;
    let hi = h as i32;
    h_segs.push(Seg { pos: 0, start: 0, end: wi - 1, avg_grad: 1 });
    h_segs.push(Seg { pos: hi - 1, start: 0, end: wi - 1, avg_grad: 1 });
    v_segs.push(Seg { pos: 0, start: 0, end: hi - 1, avg_grad: 1 });
    v_segs.push(Seg { pos: wi - 1, start: 0, end: hi - 1, avg_grad: 1 });

    // Directional vertical-edge matcher accounting for 12-16px rounded corners (where horizontal
    // straight edges end slightly inside the true vertical left/right borders).
    // Prioritizes tightest alignment (`delta.abs()`) first so a nearby brighter window never
    // steals the edge of a dimmer neighbor.
    let find_v_edge = |target_x: i32, y1: i32, y2: i32, is_left: bool| -> Option<i32> {
        let min_span = ((y2 - y1) * 6) / 10;
        let mut best: Option<(i32, u32, i32)> = None;
        for &vs in &v_segs {
            let delta = if is_left {
                target_x - vs.pos // positive when vs.pos is slightly left of rounded top/bot start
            } else {
                vs.pos - target_x // positive when vs.pos is slightly right of rounded top/bot end
            };
            if !(-6..=CORNER_INSET_MAX).contains(&delta) {
                continue;
            }
            let ov = vs.end.min(y2) - vs.start.max(y1);
            if ov >= min_span {
                let dist = delta.abs();
                let better = match best {
                    None => true,
                    Some((bdist, bgrad, _)) => {
                        dist < bdist || (dist == bdist && vs.avg_grad > bgrad)
                    }
                };
                if better {
                    best = Some((dist, vs.avg_grad, vs.pos));
                }
            }
        }
        best.map(|(_, _, p)| p)
    };

    // Refines each side of a candidate rect inward (up to 18px) to snap onto the sharpest
    // 1px border impulse and trim any residual drop-shadow halo.
    let refine_rect = |mut r: Rect| -> Rect {
        let px_at = |x: i32, y: i32| -> u32 {
            let cx = x.clamp(0, wi - 1) as usize;
            let cy = y.clamp(0, hi - 1) as usize;
            img.pixels[cy * w + cx]
        };

        let mid_y0 = r.y + ((r.h as i32) * 15) / 100;
        let mid_y1 = r.y + ((r.h as i32) * 85) / 100;
        let mid_x0 = r.x + ((r.w as i32) * 15) / 100;
        let mid_x1 = r.x + ((r.w as i32) * 85) / 100;
        const SAMPLES: i32 = 16;

        let score_v = |x: i32, inward_dir: i32| -> u32 {
            if x <= 2 || x >= wi - 3 || mid_y1 <= mid_y0 {
                return 0;
            }
            let mut sum = 0u32;
            for i in 0..SAMPLES {
                let sy = mid_y0 + ((mid_y1 - mid_y0) * i) / SAMPLES;
                let step1 = color_diff(px_at(x - 1, sy), px_at(x, sy));
                let outer = color_diff(px_at(x - inward_dir * 3, sy), px_at(x - inward_dir, sy));
                if step1 >= EDGE_THRESH && step1 > outer {
                    sum = sum.saturating_add(step1 - outer / 2);
                }
            }
            sum / (SAMPLES as u32)
        };

        let score_h = |y: i32, inward_dir: i32| -> u32 {
            if y <= 2 || y >= hi - 3 || mid_x1 <= mid_x0 {
                return 0;
            }
            let mut sum = 0u32;
            for i in 0..SAMPLES {
                let sx = mid_x0 + ((mid_x1 - mid_x0) * i) / SAMPLES;
                let step1 = color_diff(px_at(sx, y - 1), px_at(sx, y));
                let outer = color_diff(px_at(sx, y - inward_dir * 3), px_at(sx, y - inward_dir));
                if step1 >= EDGE_THRESH && step1 > outer {
                    sum = sum.saturating_add(step1 - outer / 2);
                }
            }
            sum / (SAMPLES as u32)
        };

        let mut lx = r.x;
        let mut rx = r.x + r.w as i32;
        let mut ty = r.y;
        let mut by = r.y + r.h as i32;

        // Refine left edge (`inward_dir = +1`).
        let mut best_lx = (score_v(lx, 1), lx);
        for d in -3..=18 {
            let cx = lx + d;
            if rx - cx >= MIN_WIN_W {
                let sc = score_v(cx, 1);
                if sc > best_lx.0 + 4 {
                    best_lx = (sc, cx);
                }
            }
        }
        lx = best_lx.1;

        // Refine right edge (`inward_dir = -1`).
        let mut best_rx = (score_v(rx, -1), rx);
        for d in -18..=3 {
            let cx = rx + d;
            if cx - lx >= MIN_WIN_W {
                let sc = score_v(cx, -1);
                if sc > best_rx.0 + 4 {
                    best_rx = (sc, cx);
                }
            }
        }
        rx = best_rx.1;

        // Refine top edge (`inward_dir = +1`).
        let mut best_ty = (score_h(ty, 1), ty);
        for d in -3..=18 {
            let cy = ty + d;
            if by - cy >= MIN_WIN_H {
                let sc = score_h(cy, 1);
                if sc > best_ty.0 + 4 {
                    best_ty = (sc, cy);
                }
            }
        }
        ty = best_ty.1;

        // Refine bottom edge (`inward_dir = -1`).
        let mut best_by = (score_h(by, -1), by);
        for d in -18..=3 {
            let cy = by + d;
            if cy - ty >= MIN_WIN_H {
                let sc = score_h(cy, -1);
                if sc > best_by.0 + 4 {
                    best_by = (sc, cy);
                }
            }
        }
        by = best_by.1;

        r.x = lx.max(0);
        r.y = ty.max(0);
        r.w = (rx - r.x).max(1) as u32;
        r.h = (by - r.y).max(1) as u32;
        r
    };

    // 3. Pair horizontal top/bottom with vertical left/right edges into closed rectangles.
    let mut raw_rects: Vec<Rect> = Vec::new();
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
            if rw < MIN_WIN_W - 24 {
                continue;
            }
            if rw >= wi - 16 && rh >= hi - 48 {
                continue;
            }
            if let (Some(lx), Some(rx)) = (
                find_v_edge(x1, top.pos, bot.pos, true),
                find_v_edge(x2, top.pos, bot.pos, false),
            ) {
                let fw = rx - lx;
                if fw >= MIN_WIN_W && !(fw >= wi - 16 && rh >= hi - 48) {
                    let cand = refine_rect(Rect::new(lx.max(0), top.pos.max(0), fw as u32, rh as u32));
                    if cand.w as i32 >= MIN_WIN_W
                        && cand.h as i32 >= MIN_WIN_H
                        && !(cand.w as i32 >= wi - 16 && cand.h as i32 >= hi - 48)
                    {
                        raw_rects.push(cand);
                    }
                }
            }
        }
    }

    // Sort smallest-area first so inner crisp window rects win over any larger outer shadow
    // wrappers, and foreground windows take priority on hover.
    raw_rects.sort_unstable_by(|a, b| {
        let aa = (a.w as u64) * (a.h as u64);
        let ba = (b.w as u64) * (b.h as u64);
        aa.cmp(&ba)
    });

    let mut rects: Vec<Rect> = Vec::with_capacity(24);
    for cand in raw_rects {
        let dup_or_shadow_wrap = rects.iter().any(|r| {
            let near_same = (r.x - cand.x).abs() <= 16
                && (r.y - cand.y).abs() <= 16
                && (r.w as i32 - cand.w as i32).abs() <= 16
                && (r.h as i32 - cand.h as i32).abs() <= 16;
            let wraps_tightly = cand.x <= r.x
                && cand.y <= r.y
                && cand.right() >= r.right()
                && cand.bottom() >= r.bottom()
                && (r.x - cand.x) <= 36
                && (r.y - cand.y) <= 36
                && (cand.right() - r.right()) <= 36
                && (cand.bottom() - r.bottom()) <= 36;
            near_same || wraps_tightly
        });
        if !dup_or_shadow_wrap {
            rects.push(cand);
            if rects.len() >= 24 {
                break;
            }
        }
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

    #[test]
    fn detect_window_rects_ignores_gnome_soft_shadow_and_rounded_corners() {
        let w = 800u32;
        let h = 600u32;
        // Light desktop wallpaper so a 24px dark drop shadow creates a wide gradient halo.
        let mut pixels = vec![0xFFCC_D4E0u32; (w * h) as usize];
        let (wx, wy, ww, wh) = (180i32, 120i32, 420i32, 300i32);

        // Draw a 24px soft drop shadow outside `(wx, wy, ww, wh)`.
        for y in (wy - 24)..(wy + wh + 24) {
            for x in (wx - 24)..(wx + ww + 24) {
                let dx = if x < wx {
                    wx - x
                } else if x >= wx + ww {
                    x - (wx + ww - 1)
                } else {
                    0
                };
                let dy = if y < wy {
                    wy - y
                } else if y >= wy + wh {
                    y - (wy + wh - 1)
                } else {
                    0
                };
                let dist = dx.max(dy);
                if dist > 0 && dist <= 24 {
                    let shade = ((24 - dist) * 65) / 24;
                    let bg = pixels[(y as usize) * (w as usize) + (x as usize)];
                    let r = ((bg >> 16) & 0xFF).saturating_sub(shade as u32);
                    let g = ((bg >> 8) & 0xFF).saturating_sub(shade as u32);
                    let b = (bg & 0xFF).saturating_sub(shade as u32);
                    pixels[(y as usize) * (w as usize) + (x as usize)] =
                        0xFF00_0000 | (r << 16) | (g << 8) | b;
                }
            }
        }

        // Draw a GNOME GTK4 dark window with 12px rounded corners inside `(wx, wy, ww, wh)`.
        let r_corner = 12i32;
        for y in wy..(wy + wh) {
            for x in wx..(wx + ww) {
                let lx = x - wx;
                let ly = y - wy;
                let cx = if lx < r_corner {
                    r_corner - lx
                } else if lx >= ww - r_corner {
                    lx - (ww - r_corner - 1)
                } else {
                    0
                };
                let cy = if ly < r_corner {
                    r_corner - ly
                } else if ly >= wh - r_corner {
                    ly - (wh - r_corner - 1)
                } else {
                    0
                };
                if cx * cx + cy * cy <= r_corner * r_corner {
                    pixels[(y as usize) * (w as usize) + (x as usize)] = 0xFF24_2428;
                }
            }
        }

        let img = RawImage::new(w, h, pixels.into_boxed_slice());
        let found = detect_window_rects(&img);
        assert!(
            !found.is_empty(),
            "expected GNOME rounded window to be detected"
        );
        let best = found[0];
        assert!(
            (best.x - wx).abs() <= 4
                && (best.y - wy).abs() <= 4
                && (best.w as i32 - ww).abs() <= 6
                && (best.h as i32 - wh).abs() <= 6,
            "expected tight fit to ({wx},{wy},{ww}x{wh}) without 24px shadow, got {:?}",
            found
        );
    }
}

