//! Integer-only Pixelate & Box Blur filters operating strictly on `DirtyRect` bands.
//!
//! Zero floating-point math, zero full-framebuffer cloning (`#![no_std]` + `alloc`).

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use crate::{RawImage, Rect, SCRATCH_BUF_PIXELS};

/// Applies an integer-only mosaic pixelate filter to `region` clipped to `band`.
pub fn apply_pixelate_band(scratch: &mut [u32], band: Rect, region: Rect, block_size: u32) {
    apply_pixelate_band_with_bg(scratch, band, region, block_size, None);
}

/// Applies an integer-only mosaic pixelate filter to `region` clipped to `band`.
///
/// When `bg` is `Some`, averages each `block_size × block_size` cell over its full `region`-clamped
/// footprint in `bg` so partial dirty-rect repaints (e.g. moving the cursor over a mosaic box)
/// produce 100% bit-identical blocks with zero rectangular hover seams.
pub fn apply_pixelate_band_with_bg(
    scratch: &mut [u32],
    band: Rect,
    region: Rect,
    block_size: u32,
    bg: Option<&RawImage>,
) {
    let bg_slice = bg.map(|img| (&img.pixels[..], img.width, img.height));
    apply_pixelate_band_from_slice(scratch, band, region, block_size, bg_slice);
}

/// Applies deterministic integer pixelation (mosaic) clipped to `band`, optionally sampling
/// source pixels from a raw `(pixels, width, height)` background slice so both Screenshot
/// dirty-rect repaints and Record transparent overlays execute the exact same algorithm.
pub fn apply_pixelate_band_from_slice(
    scratch: &mut [u32],
    band: Rect,
    region: Rect,
    block_size: u32,
    bg: Option<(&[u32], u32, u32)>,
) {
    let Some(vis) = region.intersect(band) else {
        return;
    };
    let blk = block_size.clamp(2, 64) as i32;
    let stride = band.w as usize;

    // Align block iteration to `region` origin so blocks stay stable across partial bands.
    let first_bx = region.x + ((vis.x - region.x) / blk) * blk;
    let first_by = region.y + ((vis.y - region.y) / blk) * blk;
    let reg_x2 = region.x + region.w as i32;
    let reg_y2 = region.y + region.h as i32;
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

            if let Some((bg_pixels, bg_w, bg_h)) = bg {
                let fy0 = by.max(region.y).max(0);
                let fy1 = (by + blk).min(reg_y2).min(bg_h as i32);
                let fx0 = bx.max(region.x).max(0);
                let fx1 = (bx + blk).min(reg_x2).min(bg_w as i32);
                let bg_stride = bg_w as usize;
                for y in fy0..fy1 {
                    let row_off = (y as usize) * bg_stride;
                    for x in fx0..fx1 {
                        let px = bg_pixels[row_off + x as usize];
                        sum_b += px & 0xFF;
                        sum_g += (px >> 8) & 0xFF;
                        sum_r += (px >> 16) & 0xFF;
                        count += 1;
                    }
                }
            } else {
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
            }

            if let Some(avg_r) = sum_r.checked_div(count) {
                let avg = 0xFF00_0000
                    | (avg_r << 16)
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

/// Reusable scratch buffers for `apply_box_blur_band_with_scratch` and freehand blur brush,
/// avoiding per-annotation heap allocations when multiple blur annotations render in a band pass.
#[derive(Default)]
pub struct BlurScratch {
    tmp: Vec<u32>,
    col_r: Vec<u32>,
    col_g: Vec<u32>,
    col_b: Vec<u32>,
    pub(crate) orig: Vec<u32>,
    pub(crate) halo_buf: Vec<u32>,
    pub(crate) cov_mask: Vec<u8>,
}

/// Applies a separable 2-pass integer-only Box Blur to `region` clipped to `band`.
///
/// Automatically processes large regions (e.g. 4K export baking) in bounded horizontal strips
/// so temporary memory stays <= ~512 KB.
pub fn apply_box_blur_band(scratch: &mut [u32], band: Rect, region: Rect, radius: u32) {
    let mut buf = BlurScratch::default();
    apply_box_blur_band_with_scratch(scratch, band, region, radius, &mut buf);
}

/// Same as [`apply_box_blur_band`], reusing caller-owned [`BlurScratch`] buffers across calls.
pub fn apply_box_blur_band_with_scratch(
    scratch: &mut [u32],
    band: Rect,
    region: Rect,
    radius: u32,
    buf: &mut BlurScratch,
) {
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
    let cap_rows = (SCRATCH_BUF_PIXELS / vw.max(1)).max(2 * r + 1);
    let max_tmp_rows = cap_rows.min(vh);
    let out_step = if cap_rows >= vh {
        vh
    } else {
        max_tmp_rows.saturating_sub(2 * r).max(1)
    };
    let need_tmp = vw * max_tmp_rows;
    if buf.tmp.len() < need_tmp {
        buf.tmp.resize(need_tmp, 0);
    }
    if buf.col_r.len() < vw {
        buf.col_r.resize(vw, 0);
        buf.col_g.resize(vw, 0);
        buf.col_b.resize(vw, 0);
    }
    let tmp = &mut buf.tmp[..need_tmp];
    let col_r = &mut buf.col_r[..vw];
    let col_g = &mut buf.col_g[..vw];
    let col_b = &mut buf.col_b[..vw];

    // Fixed-point reciprocal for exact integer division by full window width `k = 2*r + 1`
    // (`(sum * inv_k) >> 20 == sum / k` for all `k in 3..=41` and `sum in 0..=255*k`).
    let full_k = (2 * r + 1) as u32;
    let inv_full_k = (1u32 << 20).div_ceil(full_k);

    let mut y_out = 0usize;
    while y_out < vh {
        let out_end = (y_out + out_step).min(vh);
        let src_y0 = y_out.saturating_sub(r);
        let src_y1 = (out_end + r).min(vh);
        let tmp_h = src_y1 - src_y0;

        // Pass 1: O(W * H) horizontal sliding-window blur for rows `src_y0..src_y1` into `tmp`.
        let init_x1 = r.min(vw - 1);
        for ty in 0..tmp_h {
            let sy = src_y0 + ty;
            let src_row = (off_y + sy) * stride + off_x;
            let dst_row = ty * vw;
            let mut sr = 0u32;
            let mut sg = 0u32;
            let mut sb = 0u32;
            for sx in 0..=init_x1 {
                let px = scratch[src_row + sx];
                sb += px & 0xFF;
                sg += (px >> 8) & 0xFF;
                sr += (px >> 16) & 0xFF;
            }
            let mut count = (init_x1 + 1) as u32;
            for x in 0..vw {
                let (ar, ag, ab) = if count == full_k {
                    (
                        (sr * inv_full_k) >> 20,
                        (sg * inv_full_k) >> 20,
                        (sb * inv_full_k) >> 20,
                    )
                } else {
                    (sr / count, sg / count, sb / count)
                };
                tmp[dst_row + x] = 0xFF00_0000 | (ar << 16) | (ag << 8) | ab;
                let add_x = x + 1 + r;
                if add_x < vw {
                    let px = scratch[src_row + add_x];
                    sb += px & 0xFF;
                    sg += (px >> 8) & 0xFF;
                    sr += (px >> 16) & 0xFF;
                    count += 1;
                }
                if x >= r {
                    let px = scratch[src_row + (x - r)];
                    sb -= px & 0xFF;
                    sg -= (px >> 8) & 0xFF;
                    sr -= (px >> 16) & 0xFF;
                    count -= 1;
                }
            }
        }

        // Pass 2: O(W * H) row-major vertical sliding-window blur from `tmp` back into `scratch`.
        col_r.fill(0);
        col_g.fill(0);
        col_b.fill(0);
        let init_y0 = y_out.saturating_sub(r) - src_y0;
        let init_y1 = (y_out + r).min(vh - 1) - src_y0;
        for ty in init_y0..=init_y1 {
            let t_row = ty * vw;
            for x in 0..vw {
                let px = tmp[t_row + x];
                col_b[x] += px & 0xFF;
                col_g[x] += (px >> 8) & 0xFF;
                col_r[x] += (px >> 16) & 0xFF;
            }
        }
        let mut count = (init_y1 - init_y0 + 1) as u32;
        for y in y_out..out_end {
            let dst_row = (off_y + y) * stride + off_x;
            let inv_y = if count == full_k {
                inv_full_k
            } else {
                (1u32 << 20).div_ceil(count)
            };
            for x in 0..vw {
                scratch[dst_row + x] = 0xFF00_0000
                    | (((col_r[x] * inv_y) >> 20) << 16)
                    | (((col_g[x] * inv_y) >> 20) << 8)
                    | ((col_b[x] * inv_y) >> 20);
            }
            if y + 1 < out_end {
                let add_y = y + 1 + r;
                if add_y < vh {
                    let t_row = (add_y - src_y0) * vw;
                    for x in 0..vw {
                        let px = tmp[t_row + x];
                        col_b[x] += px & 0xFF;
                        col_g[x] += (px >> 8) & 0xFF;
                        col_r[x] += (px >> 16) & 0xFF;
                    }
                    count += 1;
                }
                if y >= r {
                    let t_row = (y - r - src_y0) * vw;
                    for x in 0..vw {
                        let px = tmp[t_row + x];
                        col_b[x] -= px & 0xFF;
                        col_g[x] -= (px >> 8) & 0xFF;
                        col_r[x] -= (px >> 16) & 0xFF;
                    }
                    count -= 1;
                }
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
    let mut h_segs: Vec<Seg> = Vec::with_capacity(128);
    let mut v_segs: Vec<Seg> = Vec::with_capacity(128);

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

    // 2. Scan vertical 1px-step edge segments (col x-1 vs col x) in strictly row-major order
    //    so `img.pixels` stays sequential in L1 cache instead of striding ~30 KB per step.
    #[derive(Clone, Copy)]
    struct VRun {
        start: i32,
        end: i32,
        gap: i32,
        grad_sum: u32,
        grad_cnt: u32,
    }
    let mut v_runs = vec![
        VRun {
            start: -1,
            end: 0,
            gap: 0,
            grad_sum: 0,
            grad_cnt: 0,
        };
        w
    ];
    let mut yy = 0usize;
    while yy < h {
        let row = yy * w;
        let y_i32 = yy as i32;
        for x in 1..w {
            let d = color_diff(img.pixels[row + x - 1], img.pixels[row + x]);
            let r = &mut v_runs[x];
            if d >= EDGE_THRESH {
                if r.start < 0 {
                    r.start = y_i32;
                    r.grad_sum = 0;
                    r.grad_cnt = 0;
                }
                r.end = y_i32;
                r.grad_sum = r.grad_sum.saturating_add(d);
                r.grad_cnt += 1;
                r.gap = 0;
            } else if r.start >= 0 {
                r.gap += stride as i32;
                if r.gap > MAX_GAP {
                    if r.end - r.start >= MIN_WIN_H - 24 && r.grad_cnt > 0 {
                        v_segs.push(Seg {
                            pos: x as i32,
                            start: r.start,
                            end: r.end,
                            avg_grad: r.grad_sum / r.grad_cnt,
                        });
                    }
                    r.start = -1;
                    r.gap = 0;
                }
            }
        }
        yy += stride;
    }
    for (x, r) in v_runs.iter().enumerate().skip(1) {
        if r.start >= 0 && r.end - r.start >= MIN_WIN_H - 24 && r.grad_cnt > 0 {
            v_segs.push(Seg {
                pos: x as i32,
                start: r.start,
                end: r.end,
                avg_grad: r.grad_sum / r.grad_cnt,
            });
        }
    }

    // Deduplicate parallel edges by sharpness * length so crisp 1px window borders always
    // beat softer outer drop-shadow rings.
    let dedup_segs = |segs: &mut Vec<Seg>| {
        segs.sort_unstable_by_key(|a| core::cmp::Reverse(a.score()));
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
    //    Sort `h_segs` by `pos` once so `bot.pos >= top.pos` without branching, and deduplicate
    //    near-identical pre-refined boxes before paying for `refine_rect`.
    h_segs.sort_unstable_by_key(|s| s.pos);
    let mut pre_rects: Vec<Rect> = Vec::with_capacity(64);
    let mut raw_rects: Vec<Rect> = Vec::with_capacity(64);
    for i in 0..h_segs.len() {
        let top = h_segs[i];
        for &bot in &h_segs[(i + 1)..] {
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
                    let pre = Rect::new(lx.max(0), top.pos.max(0), fw as u32, rh as u32);
                    let near_dup = pre_rects.iter().any(|r| {
                        (r.x - pre.x).abs() <= 4
                            && (r.y - pre.y).abs() <= 4
                            && (r.w as i32 - pre.w as i32).abs() <= 4
                            && (r.h as i32 - pre.h as i32).abs() <= 4
                    });
                    if near_dup {
                        continue;
                    }
                    pre_rects.push(pre);
                    let cand = refine_rect(pre);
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

/// Pure `#![no_std]` algorithmic background removal mode for screenshot captures.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BgRemoveMode {
    #[default]
    Off = 0,
    /// Removes border-connected background with soft edge feathering -> Transparent PNG (RGBA).
    Transparent = 1,
    /// Replaces border-connected background with pure `#FFFFFF` white (clean document/product look).
    White = 2,
}

impl BgRemoveMode {
    #[inline]
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::Off => Self::Transparent,
            Self::Transparent => Self::White,
            Self::White => Self::Off,
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Default color-distance tolerance (`8..=120`) for algorithmic background removal.
pub const BG_REMOVE_DEFAULT_TOLERANCE: u8 = 32;

/// Selectable non-AI CPU background removal algorithm (`#![no_std]`, integer-only).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NonAiBgAlgo {
    /// Fast Euclidean RGB distance with smoothstep dual-threshold feathering.
    #[default]
    RgbSoftThreshold = 0,
    /// BT.601 YCbCr chromaticity keying (robust to shadows & uneven lighting on colored backdrops).
    CbCrChromaKey = 1,
    /// Edge-stopped geodesic BFS + checkerboard + 3-ring vector matting (Multi-Cue V3).
    MultiCueV3 = 2,
}

/// Cached per-pixel alpha mask (`0 = bg`, `255 = fg`) + detected border background RGB.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BgRemoveMask {
    pub bg_rgb: (u8, u8, u8),
    pub alpha: alloc::vec::Vec<u8>,
}

#[inline]
const fn isqrt_u32(n: u32) -> u32 {
    if n < 2 {
        return n;
    }
    let mut x = n;
    let mut y = (x + 1) >> 1;
    while y < x {
        x = y;
        y = (x + n / x) >> 1;
    }
    x
}

#[inline]
const fn unpack_rgb(px: u32) -> (i32, i32, i32) {
    (
        ((px >> 16) & 0xFF) as i32,
        ((px >> 8) & 0xFF) as i32,
        (px & 0xFF) as i32,
    )
}

#[inline]
const fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

#[inline]
const fn luma_i32(r: i32, g: i32, b: i32) -> i32 {
    (r * 77 + g * 150 + b * 29) >> 8
}

#[inline]
const fn pixel_chroma_i32(r: i32, g: i32, b: i32) -> u32 {
    let hi = if r > g {
        if r > b { r } else { b }
    } else if g > b {
        g
    } else {
        b
    };
    let lo = if r < g {
        if r < b { r } else { b }
    } else if g < b {
        g
    } else {
        b
    };
    (hi - lo) as u32
}

/// Fast pure-integer squared Redmean term (`~9 * d^2`, range `0..=584_970`, zero `isqrt`).
#[inline]
const fn bg_color_dist_sq9(px: u32, br: i32, bg: i32, bb: i32) -> u32 {
    let (r, g, b) = unpack_rgb(px);
    let rmean = ((r + br) >> 1) as u32;
    let dr = (r - br).unsigned_abs();
    let dg = (g - bg).unsigned_abs();
    let db = (b - bb).unsigned_abs();
    let wr = ((512 + rmean) * dr * dr) >> 8;
    let wg = 4 * dg * dg;
    let wb = ((767 - rmean) * db * db) >> 8;
    wr + wg + wb
}

/// Fast pure-integer Redmean perceptual RGB distance (`0..=255`), closely approximating CIELAB ΔE.
#[inline]
const fn bg_color_dist_rgb(px: u32, br: i32, bg: i32, bb: i32) -> u32 {
    let d = isqrt_u32(bg_color_dist_sq9(px, br, bg, bb) / 9);
    if d > 255 { 255 } else { d }
}

/// Opponent chromaticity (`Co, Cg`) divergence (`0..=255`) invariant to pure luma shading.
#[inline]
const fn chroma_diff_rgb(px: u32, br: i32, bg: i32, bb: i32) -> u32 {
    let (r, g, b) = unpack_rgb(px);
    let d_co = ((r - b) - (br - bb)).unsigned_abs();
    let d_cg = ((g - ((r + b) >> 1)) - (bg - ((br + bb) >> 1))).unsigned_abs();
    let d = ((d_co * 2 + d_cg * 3) * 3) / 8;
    if d > 255 { 255 } else { d }
}

/// Combined perceptual distance (`0..=255`) boosting opponent-color shifts so pastel objects
/// on neutral backgrounds separate cleanly even at low luminance contrast.
#[inline]
const fn perceptual_bg_dist(px: u32, br: i32, bg: i32, bb: i32) -> u32 {
    let drm = bg_color_dist_rgb(px, br, bg, bb);
    let dch = chroma_diff_rgb(px, br, bg, bb);
    if drm > dch { drm } else { dch }
}

/// Exact zero-`isqrt` test equivalent to `perceptual_bg_dist(px, br, bg, bb) <= tol`.
#[inline]
const fn perceptual_bg_within(px: u32, br: i32, bg: i32, bb: i32, tol: u32) -> bool {
    if chroma_diff_rgb(px, br, bg, bb) > tol {
        return false;
    }
    let t1 = tol + 1;
    bg_color_dist_sq9(px, br, bg, bb) < 9 * t1 * t1
}

#[inline]
const fn bg_pixel_dist(a: u32, b: u32) -> u32 {
    let (br, bg, bb) = unpack_rgb(b);
    perceptual_bg_dist(a, br, bg, bb)
}

/// Bilinearly-sampled 16×16 Harmonic (Laplace-interpolated) 2D background color field.
struct HarmonicBgGrid {
    r: [i32; 256],
    g: [i32; 256],
    b: [i32; 256],
    gx_map: Vec<(u8, u8)>,
    gy_map: Vec<(u8, u8)>,
}

impl HarmonicBgGrid {
    fn build(
        w: usize,
        h: usize,
        fallback: (u8, u8, u8),
        sum_r: &[u64; 256],
        sum_g: &[u64; 256],
        sum_b: &[u64; 256],
        cnt: &[u32; 256],
    ) -> Self {
        let mut r = [fallback.0 as i32; 256];
        let mut g = [fallback.1 as i32; 256];
        let mut b = [fallback.2 as i32; 256];
        let mut pinned = [false; 256];

        for i in 0..256 {
            let c = cnt[i] as u64;
            if let Some(rv) = (sum_r[i] + c / 2).checked_div(c) {
                r[i] = rv as i32;
                g[i] = ((sum_g[i] + c / 2) / c) as i32;
                b[i] = ((sum_b[i] + c / 2) / c) as i32;
                pinned[i] = true;
            }
        }

        // 24 Gauss-Seidel Laplace iterations smoothly interpolate 2D gradients across interior cells.
        for _ in 0..24 {
            for gy in 0..16usize {
                for gx in 0..16usize {
                    let idx = (gy << 4) | gx;
                    if pinned[idx] {
                        continue;
                    }
                    let mut sr = 0i32;
                    let mut sg = 0i32;
                    let mut sb = 0i32;
                    let mut n = 0i32;
                    if gx > 0 {
                        sr += r[idx - 1];
                        sg += g[idx - 1];
                        sb += b[idx - 1];
                        n += 1;
                    }
                    if gx < 15 {
                        sr += r[idx + 1];
                        sg += g[idx + 1];
                        sb += b[idx + 1];
                        n += 1;
                    }
                    if gy > 0 {
                        sr += r[idx - 16];
                        sg += g[idx - 16];
                        sb += b[idx - 16];
                        n += 1;
                    }
                    if gy < 15 {
                        sr += r[idx + 16];
                        sg += g[idx + 16];
                        sb += b[idx + 16];
                        n += 1;
                    }
                    r[idx] = (sr + n / 2) / n;
                    g[idx] = (sg + n / 2) / n;
                    b[idx] = (sb + n / 2) / n;
                }
            }
        }

        let build_axis = |len: usize| -> Vec<(u8, u8)> {
            let mut out = Vec::with_capacity(len);
            if len <= 1 {
                out.push((0, 0));
                return out;
            }
            let denom = (len - 1) as u64;
            for i in 0..len {
                let pos_fp = ((i as u64) * 15 * 64) / denom;
                let cell = ((pos_fp >> 6) as u8).min(14);
                let frac = (pos_fp - ((cell as u64) << 6)).min(64) as u8;
                out.push((cell, frac));
            }
            out
        };

        Self {
            r,
            g,
            b,
            gx_map: build_axis(w),
            gy_map: build_axis(h),
        }
    }

    #[inline]
    fn sample(&self, lx: usize, ly: usize) -> (i32, i32, i32) {
        let (cx, fx) = self.gx_map[lx];
        let (cy, fy) = self.gy_map[ly];
        let fx = fx as i32;
        let fy = fy as i32;
        let ifx = 64 - fx;
        let ify = 64 - fy;
        let w00 = ifx * ify;
        let w10 = fx * ify;
        let w01 = ifx * fy;
        let w11 = fx * fy;
        let i00 = ((cy as usize) << 4) | (cx as usize);
        let i10 = i00 + 1;
        let i01 = i00 + 16;
        let i11 = i01 + 1;
        let rr = (self.r[i00] * w00 + self.r[i10] * w10 + self.r[i01] * w01 + self.r[i11] * w11 + 2048) >> 12;
        let gg = (self.g[i00] * w00 + self.g[i10] * w10 + self.g[i01] * w01 + self.g[i11] * w11 + 2048) >> 12;
        let bb = (self.b[i00] * w00 + self.b[i10] * w10 + self.b[i01] * w01 + self.b[i11] * w11 + 2048) >> 12;
        (rr, gg, bb)
    }
}

/// Checks if `px` lies near `c1`, `c2`, or the browser-filtered linear tile seam `[c1, c2]`.
#[inline]
fn matches_checker_bg(px: u32, c1: (u8, u8, u8), c2: (u8, u8, u8), tol: u32) -> bool {
    let (r1, g1, b1) = (c1.0 as i32, c1.1 as i32, c1.2 as i32);
    let (r2, g2, b2) = (c2.0 as i32, c2.1 as i32, c2.2 as i32);
    if perceptual_bg_within(px, r1, g1, b1, tol) || perceptual_bg_within(px, r2, g2, b2, tol) {
        return true;
    }
    let vr = r2 - r1;
    let vg = g2 - g1;
    let vb = b2 - b1;
    let v_sq = vr * vr + vg * vg + vb * vb;
    if v_sq <= 0 {
        return false;
    }
    let (r, g, b) = unpack_rgb(px);
    let dot = ((r - r1) * vr + (g - g1) * vg + (b - b1) * vb).clamp(0, v_sq);
    let pr = r1 + (vr * dot + v_sq / 2) / v_sq;
    let pg = g1 + (vg * dot + v_sq / 2) / v_sq;
    let pb = b1 + (vb * dot + v_sq / 2) / v_sq;
    let seam_tol = (tol * 2 / 3).clamp(4, 18);
    perceptual_bg_within(px, pr, pg, pb, seam_tol)
}

/// Verifies whether two neutral border modes `(c1, c2)` form a true 2D periodic checkerboard
/// (e.g. screenshotted fake-transparent PNGs) via multi-edge alternation + 2D inward phase flip.
fn verify_2d_checkerboard(
    img: &RawImage,
    vis: Rect,
    c1: (u8, u8, u8),
    c2: (u8, u8, u8),
) -> bool {
    let w = vis.w as usize;
    let h = vis.h as usize;
    if w < 20 || h < 20 {
        return false;
    }
    let (r1, g1, b1) = (c1.0 as i32, c1.1 as i32, c1.2 as i32);
    let (r2, g2, b2) = (c2.0 as i32, c2.1 as i32, c2.2 as i32);
    if pixel_chroma_i32(r1, g1, b1) > 24 || pixel_chroma_i32(r2, g2, b2) > 24 {
        return false;
    }
    let dist_12 = perceptual_bg_dist(pack_rgb(c1.0, c1.1, c1.2), r2, g2, b2);
    if !(10..=105).contains(&dist_12)
        || chroma_diff_rgb(pack_rgb(c1.0, c1.1, c1.2), r2, g2, b2) > 16
    {
        return false;
    }

    let tile_tol = (dist_12 / 3).clamp(5, 20);
    let stride = img.width as usize;
    let x0 = vis.x as usize;
    let y0 = vis.y as usize;
    let px_at = |lx: usize, ly: usize| -> u32 { img.pixels[(y0 + ly) * stride + x0 + lx] };

    let classify = |px: u32| -> u8 {
        let m1 = perceptual_bg_within(px, r1, g1, b1, tile_tol);
        let m2 = perceptual_bg_within(px, r2, g2, b2, tile_tol);
        if m1 && !m2 {
            1
        } else if m2 && !m1 {
            2
        } else if m1 && m2 {
            if bg_color_dist_sq9(px, r1, g1, b1) <= bg_color_dist_sq9(px, r2, g2, b2) {
                1
            } else {
                2
            }
        } else {
            0
        }
    };

    let mut run_lengths = Vec::with_capacity(64);
    let mut active_edges = 0u32;
    let mut total_transitions = 0u32;

    let mut scan_edge = |len: usize, is_horiz: bool, fixed: usize| {
        let mut cur_lbl = 0u8;
        let mut cur_len = 0usize;
        let mut gap = 0usize;
        let mut edge_runs: Vec<(u8, usize)> = Vec::new();

        for i in 0..len {
            let px = if is_horiz { px_at(i, fixed) } else { px_at(fixed, i) };
            let lbl = classify(px);
            if lbl == 0 {
                if cur_lbl != 0 {
                    gap += 1;
                    if gap > 2 {
                        if cur_len >= 3 {
                            edge_runs.push((cur_lbl, cur_len));
                        }
                        cur_lbl = 0;
                        cur_len = 0;
                        gap = 0;
                    }
                }
            } else if lbl == cur_lbl {
                cur_len += 1 + gap;
                gap = 0;
            } else {
                if cur_lbl != 0 && cur_len >= 3 {
                    edge_runs.push((cur_lbl, cur_len));
                }
                cur_lbl = lbl;
                cur_len = 1;
                gap = 0;
            }
        }
        if cur_lbl != 0 && cur_len >= 3 {
            edge_runs.push((cur_lbl, cur_len));
        }

        let mut trans = 0u32;
        for pair in edge_runs.windows(2) {
            if pair[0].0 != pair[1].0 {
                trans += 1;
            }
        }
        if trans >= 2 {
            active_edges += 1;
            total_transitions += trans;
            // Interior runs give un-clipped tile widths.
            if edge_runs.len() >= 3 {
                for &(_, rlen) in &edge_runs[1..edge_runs.len() - 1] {
                    if (3..=56).contains(&rlen) {
                        run_lengths.push(rlen as u16);
                    }
                }
            }
        }
    };

    scan_edge(w, true, 0);
    scan_edge(w, true, h - 1);
    scan_edge(h, false, 0);
    scan_edge(h, false, w - 1);

    if total_transitions < 6 || active_edges < 2 || (active_edges == 2 && total_transitions < 8) {
        return false;
    }
    if run_lengths.is_empty() {
        return false;
    }
    run_lengths.sort_unstable();
    let tile = (run_lengths[run_lengths.len() / 2] as usize).clamp(3, 48);

    // 2D phase-flip verification: stepping `tile` pixels perpendicular into the image must
    // invert `C1 <-> C2` across the checkerboard grid (starting at offset 1 so tightly-cropped
    // subjects with narrow corner checkerboard margins still sample cleanly).
    let mut flipped = 0u32;
    let mut same = 0u32;
    let step_x = (w / 40).max(2);
    let step_y = (h / 40).max(2);

    if tile < h {
        let mut x = 1usize;
        while x < w {
            let b_top = classify(px_at(x, 0));
            let i_top = classify(px_at(x, tile));
            if b_top != 0 && i_top != 0 {
                if b_top != i_top { flipped += 1; } else { same += 1; }
            }
            let b_bot = classify(px_at(x, h - 1));
            let i_bot = classify(px_at(x, h - 1 - tile));
            if b_bot != 0 && i_bot != 0 {
                if b_bot != i_bot { flipped += 1; } else { same += 1; }
            }
            x += step_x;
        }
    }
    if tile < w {
        let mut y = 1usize;
        while y < h {
            let b_left = classify(px_at(0, y));
            let i_left = classify(px_at(tile, y));
            if b_left != 0 && i_left != 0 {
                if b_left != i_left { flipped += 1; } else { same += 1; }
            }
            let b_right = classify(px_at(w - 1, y));
            let i_right = classify(px_at(w - 1 - tile, y));
            if b_right != 0 && i_right != 0 {
                if b_right != i_right { flipped += 1; } else { same += 1; }
            }
            y += step_y;
        }
    }

    let valid = flipped + same;
    let min_valid = if active_edges >= 3 && total_transitions >= 8 { 4 } else { 6 };
    valid >= min_valid && flipped * 100 >= valid * 55
}

struct BorderBgModel {
    primary_rgb: (u8, u8, u8),
    checker_secondary: Option<(u8, u8, u8)>,
    perim_coords: Vec<(u16, u16)>,
    perim_confirmed: Vec<bool>,
    grid: HarmonicBgGrid,
}

struct BorderHist {
    perim_coords: Vec<(u16, u16)>,
    counts: Vec<u16>,
    occupied: Vec<u16>,
    corner_x: usize,
    corner_y: usize,
    total_weight: u32,
}

fn build_border_hist(img: &RawImage, vis: Rect) -> BorderHist {
    let stride = img.width as usize;
    let x0 = vis.x as usize;
    let y0 = vis.y as usize;
    let w = vis.w as usize;
    let h = vis.h as usize;
    let px_at = |lx: usize, ly: usize| -> u32 { img.pixels[(y0 + ly) * stride + x0 + lx] };

    // Build ordered 1D perimeter ring (clockwise) so gradient borders can propagate smoothly.
    let perim_cap = if w <= 1 || h <= 1 { w * h } else { 2 * (w + h) - 4 };
    let mut perim_coords: Vec<(u16, u16)> = Vec::with_capacity(perim_cap);
    for lx in 0..w {
        perim_coords.push((lx as u16, 0));
    }
    if h > 1 {
        for ly in 1..h - 1 {
            perim_coords.push(((w - 1) as u16, ly as u16));
        }
        for lx in (0..w).rev() {
            perim_coords.push((lx as u16, (h - 1) as u16));
        }
        if w > 1 {
            for ly in (1..h - 1).rev() {
                perim_coords.push((0, ly as u16));
            }
        }
    }

    let mut counts = vec![0u16; 32 * 32 * 32];
    let mut occupied: Vec<u16> = Vec::with_capacity(256);
    let corner_x = (w / 6).max(2);
    let corner_y = (h / 6).max(2);
    let mut total_weight = 0u32;

    for &(lx16, ly16) in &perim_coords {
        let lx = lx16 as usize;
        let ly = ly16 as usize;
        let in_cx = lx < corner_x || lx + corner_x >= w;
        let in_cy = ly < corner_y || ly + corner_y >= h;
        let weight: u16 = if in_cx && in_cy { 2 } else { 1 };
        total_weight += weight as u32;

        let px = px_at(lx, ly);
        let qr = ((px >> 19) & 31) as usize;
        let qg = ((px >> 11) & 31) as usize;
        let qb = ((px >> 3) & 31) as usize;
        let bin = (qr << 10) | (qg << 5) | qb;
        if counts[bin] == 0 {
            occupied.push(bin as u16);
        }
        counts[bin] = counts[bin].saturating_add(weight);
    }

    BorderHist {
        perim_coords,
        counts,
        occupied,
        corner_x,
        corner_y,
        total_weight,
    }
}

/// Single-pass 2×2×2 anchor-cube scatter (`8` adds per occupied bin instead of `64` lookups).
fn find_best_cube_scatter(
    hist: &BorderHist,
    cube_sums: &mut [u32],
    touched: &mut Vec<u16>,
    mask_primary: Option<(usize, usize, usize)>,
) -> ((usize, usize, usize), u32) {
    for &idx in touched.iter() {
        cube_sums[idx as usize] = 0;
    }
    touched.clear();

    let mut best_anchor = (31usize, 31usize, 31usize);
    let mut best_score = 0u32;

    for &bin16 in &hist.occupied {
        let bin = bin16 as usize;
        let qr = (bin >> 10) & 31;
        let qg = (bin >> 5) & 31;
        let qb = bin & 31;
        if let Some((pr, pg, pb)) = mask_primary {
            if qr.abs_diff(pr) <= 1 && qg.abs_diff(pg) <= 1 && qb.abs_diff(pb) <= 1 {
                continue;
            }
        }
        let w = hist.counts[bin] as u32;
        for sr in qr.saturating_sub(1)..=qr {
            for sg in qg.saturating_sub(1)..=qg {
                for sb in qb.saturating_sub(1)..=qb {
                    let aidx = (sr << 10) | (sg << 5) | sb;
                    let prev = cube_sums[aidx];
                    if prev == 0 {
                        touched.push(aidx as u16);
                    }
                    let nv = prev + w;
                    cube_sums[aidx] = nv;
                    if nv > best_score {
                        best_score = nv;
                        best_anchor = (sr, sg, sb);
                    }
                }
            }
        }
    }

    (best_anchor, best_score)
}

fn avg_border_in_cube(
    img: &RawImage,
    vis: Rect,
    hist: &BorderHist,
    anc: (usize, usize, usize),
    mask_primary: Option<(usize, usize, usize)>,
) -> (u8, u8, u8) {
    let stride = img.width as usize;
    let x0 = vis.x as usize;
    let y0 = vis.y as usize;
    let w = vis.w as usize;
    let h = vis.h as usize;
    let mut sr = 0u64;
    let mut sg = 0u64;
    let mut sb = 0u64;
    let mut sw = 0u64;
    for &(lx16, ly16) in &hist.perim_coords {
        let lx = lx16 as usize;
        let ly = ly16 as usize;
        let px = img.pixels[(y0 + ly) * stride + x0 + lx];
        let qr = ((px >> 19) & 31) as usize;
        let qg = ((px >> 11) & 31) as usize;
        let qb = ((px >> 3) & 31) as usize;
        if let Some((pr, pg, pb)) = mask_primary {
            if qr.abs_diff(pr) <= 1 && qg.abs_diff(pg) <= 1 && qb.abs_diff(pb) <= 1 {
                continue;
            }
        }
        if (anc.0..=anc.0 + 1).contains(&qr)
            && (anc.1..=anc.1 + 1).contains(&qg)
            && (anc.2..=anc.2 + 1).contains(&qb)
        {
            let in_cx = lx < hist.corner_x || lx + hist.corner_x >= w;
            let in_cy = ly < hist.corner_y || ly + hist.corner_y >= h;
            let wt = if in_cx && in_cy { 2u64 } else { 1u64 };
            sr += (((px >> 16) & 0xFF) as u64) * wt;
            sg += (((px >> 8) & 0xFF) as u64) * wt;
            sb += ((px & 0xFF) as u64) * wt;
            sw += wt;
        }
    }
    if let Some(rv) = (sr + sw / 2).checked_div(sw) {
        (
            rv as u8,
            ((sg + sw / 2) / sw) as u8,
            ((sb + sw / 2) / sw) as u8,
        )
    } else {
        (255, 255, 255)
    }
}

/// Fast dominant border color estimator (no checkerboard verification, perimeter continuation,
/// or 16×16 Harmonic grid) for `RgbSoftThreshold` and `CbCrChromaKey`.
fn estimate_primary_border_rgb(img: &RawImage, vis: Rect) -> (u8, u8, u8) {
    let hist = build_border_hist(img, vis);
    let mut cube_sums = vec![0u32; 32 * 32 * 32];
    let mut touched = Vec::with_capacity(hist.occupied.len().saturating_mul(4));
    let (p_anc, _) = find_best_cube_scatter(&hist, &mut cube_sums, &mut touched, None);
    avg_border_in_cube(img, vis, &hist, p_anc, None)
}

/// Analyzes the 4 border edges of `vis` using a sparse 32×32×32 histogram with 2×2×2 neighborhood
/// peak finding (immune to quantization bucket splits), corner priority weighting, 2D baked
/// checkerboard verification, smooth 1D perimeter continuity, and a 16×16 Harmonic background field.
fn analyze_border_bg(img: &RawImage, vis: Rect, tol: u32) -> BorderBgModel {
    let stride = img.width as usize;
    let x0 = vis.x as usize;
    let y0 = vis.y as usize;
    let w = vis.w as usize;
    let h = vis.h as usize;
    let px_at = |lx: usize, ly: usize| -> u32 { img.pixels[(y0 + ly) * stride + x0 + lx] };

    let hist = build_border_hist(img, vis);
    let mut cube_sums = vec![0u32; 32 * 32 * 32];
    let mut touched = Vec::with_capacity(hist.occupied.len().saturating_mul(4));
    let (p_anc, p_score) = find_best_cube_scatter(&hist, &mut cube_sums, &mut touched, None);
    let primary_rgb = avg_border_in_cube(img, vis, &hist, p_anc, None);

    // Check for a secondary border peak forming a verified 2D baked-in checkerboard.
    let (s_anc, s_score) = find_best_cube_scatter(&hist, &mut cube_sums, &mut touched, Some(p_anc));
    let mut checker_secondary = None;
    if hist.total_weight > 0
        && s_score * 7 >= hist.total_weight
        && (p_score + s_score) * 100 >= hist.total_weight * 55
    {
        let c2 = avg_border_in_cube(img, vis, &hist, s_anc, Some(p_anc));
        if verify_2d_checkerboard(img, vis, primary_rgb, c2) {
            checker_secondary = Some(c2);
        }
    }

    drop(cube_sums);
    drop(touched);
    let perim_coords = hist.perim_coords;
    drop(hist.counts);
    drop(hist.occupied);

    // Confirm border background seeds + smooth 1D perimeter gradient continuation.
    let plen = perim_coords.len();
    let mut perim_confirmed = vec![false; plen];
    let (pr, pg, pb) = (primary_rgb.0 as i32, primary_rgb.1 as i32, primary_rgb.2 as i32);
    let mut any_confirmed = false;

    for (i, &(lx16, ly16)) in perim_coords.iter().enumerate() {
        let px = px_at(lx16 as usize, ly16 as usize);
        let ok = if let Some(c2) = checker_secondary {
            matches_checker_bg(px, primary_rgb, c2, tol)
        } else {
            perceptual_bg_within(px, pr, pg, pb, tol)
        };
        if ok {
            perim_confirmed[i] = true;
            any_confirmed = true;
        }
    }

    // Fallback when ultra-low `tol` (e.g. 4) is smaller than sub-cube spread around `primary_rgb`.
    if !any_confirmed && plen > 0 {
        let widen = tol.max(10);
        for (i, &(lx16, ly16)) in perim_coords.iter().enumerate() {
            if perceptual_bg_within(px_at(lx16 as usize, ly16 as usize), pr, pg, pb, widen) {
                perim_confirmed[i] = true;
            }
        }
    }

    if checker_secondary.is_none() && plen >= 4 {
        let perim_step = (tol / 4).clamp(3, 10);
        let perim_global = (tol * 3).min(175);
        for _ in 0..2 {
            for i in 0..plen {
                if !perim_confirmed[i] {
                    continue;
                }
                let next = if i + 1 < plen { i + 1 } else { 0 };
                if !perim_confirmed[next] {
                    let p_cur = px_at(perim_coords[i].0 as usize, perim_coords[i].1 as usize);
                    let p_nxt = px_at(perim_coords[next].0 as usize, perim_coords[next].1 as usize);
                    let (cr, cg, cb) = unpack_rgb(p_cur);
                    if perceptual_bg_within(p_nxt, cr, cg, cb, perim_step)
                        && perceptual_bg_within(p_nxt, pr, pg, pb, perim_global)
                    {
                        perim_confirmed[next] = true;
                    }
                }
            }
            for i in (0..plen).rev() {
                if !perim_confirmed[i] {
                    continue;
                }
                let prev = if i > 0 { i - 1 } else { plen - 1 };
                if !perim_confirmed[prev] {
                    let p_cur = px_at(perim_coords[i].0 as usize, perim_coords[i].1 as usize);
                    let p_prv = px_at(perim_coords[prev].0 as usize, perim_coords[prev].1 as usize);
                    let (cr, cg, cb) = unpack_rgb(p_cur);
                    if perceptual_bg_within(p_prv, cr, cg, cb, perim_step)
                        && perceptual_bg_within(p_prv, pr, pg, pb, perim_global)
                    {
                        perim_confirmed[prev] = true;
                    }
                }
            }
        }
    }

    let mut cell_r = [0u64; 256];
    let mut cell_g = [0u64; 256];
    let mut cell_b = [0u64; 256];
    let mut cell_n = [0u32; 256];

    if checker_secondary.is_none() {
        let w_denom = w.max(1);
        let h_denom = h.max(1);
        for (i, &(lx16, ly16)) in perim_coords.iter().enumerate() {
            if !perim_confirmed[i] {
                continue;
            }
            let lx = lx16 as usize;
            let ly = ly16 as usize;
            let gx = ((lx * 16) / w_denom).min(15);
            let gy = ((ly * 16) / h_denom).min(15);
            let cidx = (gy << 4) | gx;
            let px = px_at(lx, ly);
            cell_r[cidx] += ((px >> 16) & 0xFF) as u64;
            cell_g[cidx] += ((px >> 8) & 0xFF) as u64;
            cell_b[cidx] += (px & 0xFF) as u64;
            cell_n[cidx] += 1;
        }
    }

    let grid = HarmonicBgGrid::build(w, h, primary_rgb, &cell_r, &cell_g, &cell_b, &cell_n);

    BorderBgModel {
        primary_rgb,
        checker_secondary,
        perim_coords,
        perim_confirmed,
        grid,
    }
}

#[inline]
const fn same_sign_mag(d0: i32, dt: i32) -> u32 {
    if (d0 > 0 && dt > 0) || (d0 < 0 && dt < 0) {
        dt.unsigned_abs()
    } else {
        0
    }
}

#[inline]
const fn same_sign_coh(d0: i32, dm: i32, dp: i32) -> u32 {
    let m = same_sign_mag(d0, dm);
    let p = same_sign_mag(d0, dp);
    let best = if m > p { m } else { p };
    let a0 = d0.unsigned_abs();
    if a0 < best { a0 } else { best }
}

#[inline]
const fn combine_channel_coh(cr: u32, cg: u32, cb: u32) -> u32 {
    let weighted = (cr * 3 + cg * 4 + cb * 2) / 9;
    let hi = if cr > cg {
        if cr > cb { cr } else { cb }
    } else if cg > cb {
        cg
    } else {
        cb
    };
    let peak = (hi * 2) / 3;
    if weighted > peak { weighted } else { peak }
}

/// Evaluates whether stepping from `(lx, ly)` into `(nx, ny)` crosses a sharp or 2px anti-aliased
/// foreground contour. Uses face-centered tangent-supported gradients so random noise cancels out
/// and background flooding never stops 1px early outside high-contrast objects.
#[inline]
#[allow(clippy::too_many_arguments)]
fn crosses_contour_barrier(
    img: &RawImage,
    x0: usize,
    y0: usize,
    stride: usize,
    w: usize,
    h: usize,
    lx: usize,
    ly: usize,
    nx: usize,
    ny: usize,
    cur_px: u32,
    npx: u32,
    coh1_limit: u32,
    coh2_limit: u32,
    hard_step_limit: u32,
) -> (bool, u32, u32) {
    let (cr, cg, cb) = unpack_rgb(cur_px);
    if !perceptual_bg_within(npx, cr, cg, cb, hard_step_limit) {
        return (true, hard_step_limit + 1, hard_step_limit + 1);
    }

    let (nr, ng, nb) = unpack_rgb(npx);
    let d0r = nr - cr;
    let d0g = ng - cg;
    let d0b = nb - cb;

    let dx = nx as isize - lx as isize;
    let dy = ny as isize - ly as isize;
    let tx = -dy;
    let ty = dx;

    let px_at = |px: usize, py: usize| -> u32 { img.pixels[(y0 + py) * stride + x0 + px] };
    let diff_pair = |ax: isize, ay: isize, bx: isize, by: isize| -> (i32, i32, i32) {
        if ax >= 0
            && ay >= 0
            && bx >= 0
            && by >= 0
            && (ax as usize) < w
            && (ay as usize) < h
            && (bx as usize) < w
            && (by as usize) < h
        {
            let (r0, g0, b0) = unpack_rgb(px_at(ax as usize, ay as usize));
            let (r1, g1, b1) = unpack_rgb(px_at(bx as usize, by as usize));
            (r1 - r0, g1 - g0, b1 - b0)
        } else {
            (0, 0, 0)
        }
    };

    let lxi = lx as isize;
    let lyi = ly as isize;
    let nxi = nx as isize;
    let nyi = ny as isize;
    let (dmr, dmg, dmb) = diff_pair(lxi - tx, lyi - ty, nxi - tx, nyi - ty);
    let (dpr, dpg, dpb) = diff_pair(lxi + tx, lyi + ty, nxi + tx, nyi + ty);

    let coh1 = combine_channel_coh(
        same_sign_coh(d0r, dmr, dpr),
        same_sign_coh(d0g, dmg, dpg),
        same_sign_coh(d0b, dmb, dpb),
    );
    if coh1 >= coh1_limit {
        return (true, coh1, coh1);
    }

    // 2-pixel lookahead across `(cur -> next -> ahead)` catches 1-2px anti-aliased ramps before
    // BFS leaks into low-contrast foreground objects or erodes sub-tolerance AA curve toes.
    let mut coh2 = 0u32;
    let ax = nxi + dx;
    let ay = nyi + dy;
    if ax >= 0 && ay >= 0 && (ax as usize) < w && (ay as usize) < h {
        let (ar, ag, ab) = unpack_rgb(px_at(ax as usize, ay as usize));
        let d1r = ar - nr;
        let d1g = ag - ng;
        let d1b = ab - nb;
        let mono_r = (d0r >= 3 && d1r >= 3) || (d0r <= -3 && d1r <= -3);
        let mono_g = (d0g >= 3 && d1g >= 3) || (d0g <= -3 && d1g <= -3);
        let mono_b = (d0b >= 3 && d1b >= 3) || (d0b <= -3 && d1b <= -3);
        if mono_r || mono_g || mono_b {
            let s0r = ar - cr;
            let s0g = ag - cg;
            let s0b = ab - cb;
            let max_span = s0r.unsigned_abs().max(s0g.unsigned_abs()).max(s0b.unsigned_abs());
            if max_span >= hard_step_limit {
                return (true, coh1, max_span);
            }

            let (smr, smg, smb) = diff_pair(lxi - tx, lyi - ty, ax - tx, ay - ty);
            let (spr, spg, spb) = diff_pair(lxi + tx, lyi + ty, ax + tx, ay + ty);

            coh2 = combine_channel_coh(
                if mono_r { same_sign_coh(s0r, smr, spr) } else { 0 },
                if mono_g { same_sign_coh(s0g, smg, spg) } else { 0 },
                if mono_b { same_sign_coh(s0b, smb, spb) } else { 0 },
            );
            if coh2 >= coh2_limit {
                return (true, coh1, coh2);
            }
        }
    }

    (false, coh1, coh2)
}

/// Scale-invariant sub-pixel coverage estimator projecting boundary pixel `P` onto the local
/// `B_loc -> F_loc` color vector (with ClearType LCD subpixel luminance handling).
#[allow(clippy::too_many_arguments)]
fn estimate_vector_edge_alpha(
    img: &RawImage,
    x0: usize,
    y0: usize,
    stride: usize,
    w: usize,
    h: usize,
    alpha_mask: &[u8],
    lx: usize,
    ly: usize,
    b_loc: (i32, i32, i32),
    radius: usize,
) -> u8 {
    let px = img.pixels[(y0 + ly) * stride + x0 + lx];
    let (pr, pg, pb) = unpack_rgb(px);
    let (br, bg, bb) = b_loc;
    let ur = pr - br;
    let ug = pg - bg;
    let ub = pb - bb;
    let u_sq = ur * ur + ug * ug + ub * ub;
    if u_sq <= 12 {
        return 0;
    }

    let mut best_f = (pr, pg, pb);
    let mut best_v_sq = u_sq;
    let y_start = ly.saturating_sub(radius);
    let y_end = (ly + radius).min(h - 1);
    let x_start = lx.saturating_sub(radius);
    let x_end = (lx + radius).min(w - 1);

    for ny in y_start..=y_end {
        let m_row = ny * w;
        let s_row = (y0 + ny) * stride + x0;
        for nx in x_start..=x_end {
            if alpha_mask[m_row + nx] != 255 {
                continue;
            }
            let (qr, qg, qb) = unpack_rgb(img.pixels[s_row + nx]);
            let vr = qr - br;
            let vg = qg - bg;
            let vb = qb - bb;
            let v_sq = vr * vr + vg * vg + vb * vb;
            if v_sq > best_v_sq {
                let dot = (ur * vr + ug * vg + ub * vb) as i64;
                if dot > 0 && (dot * dot) * 4 >= (u_sq as i64) * (v_sq as i64) {
                    best_v_sq = v_sq;
                    best_f = (qr, qg, qb);
                }
            }
        }
    }

    // ClearType subpixel LCD text ramp: neutral bg + neutral fg, chromatic R-B subpixel split.
    if pixel_chroma_i32(br, bg, bb) <= 18
        && pixel_chroma_i32(best_f.0, best_f.1, best_f.2) <= 22
        && pixel_chroma_i32(pr, pg, pb) >= 14
    {
        let yb = luma_i32(br, bg, bb);
        let yf = luma_i32(best_f.0, best_f.1, best_f.2);
        let dy_bf = (yf - yb).abs();
        if dy_bf >= 16 {
            let yp = luma_i32(pr, pg, pb);
            let dir = if yf >= yb { 1 } else { -1 };
            let dy_bp = ((yp - yb) * dir).max(0);
            let a = ((dy_bp * 255 + dy_bf / 2) / dy_bf).clamp(0, 255) as u8;
            return if a <= 6 { 0 } else if a >= 250 { 255 } else { a };
        }
    }

    if best_v_sq < 36 {
        return 255;
    }

    let vr = best_f.0 - br;
    let vg = best_f.1 - bg;
    let vb = best_f.2 - bb;
    let dot = (ur * vr + ug * vg + ub * vb).max(0) as i64;
    let v_sq64 = best_v_sq as i64;
    let r_perp_sq = (u_sq as i64).saturating_sub((dot * dot) / v_sq64);
    if r_perp_sq * 4 > v_sq64 {
        return 255;
    }

    let a = ((dot * 255 + v_sq64 / 2) / v_sq64).clamp(0, 255) as u8;
    if a <= 6 {
        0
    } else if a >= 250 {
        255
    } else {
        a
    }
}

/// Computes a high-accuracy background alpha mask (`0 = bg`, `1..=254 = sub-pixel matted edge`,
/// `255 = fg`) for `crop` inside `img` using Multi-Cue Algo V3:
/// 1. 32×32×32 sparse 2×2×2 mode clustering + corner priority + verified 2D baked-checkerboard
///    detection + 1D smooth perimeter continuity + 16×16 Harmonic 2D background color field.
/// 2. Edge-stopped 4-connected geodesic BFS (face-centered tangent-coherent contour barrier +
///    2px monotonic AA-ramp barrier + chromaticity-preserving cast-shadow penumbra removal)
///    with a recycled wavefront buffer (`< 256 KB` temporary queue RAM at 1080p).
/// 3. Topology-aware counter-hole removal (8-ray stroke wall verification) + contrast-safe despeckle.
/// 4. Scale-invariant 3-ring vector-projection alpha matting + ClearType subpixel edge recovery.
#[must_use]
pub fn compute_bg_remove_mask(img: &RawImage, crop: Rect, tolerance: u8) -> BgRemoveMask {
    let Some(vis) = img.clamp_crop(crop) else {
        return BgRemoveMask::default();
    };
    let w = vis.w as usize;
    let h = vis.h as usize;
    let total = match w.checked_mul(h) {
        Some(t) if t > 0 => t,
        _ => return BgRemoveMask::default(),
    };

    let tol = tolerance.clamp(4, 150) as u32;
    let model = analyze_border_bg(img, vis, tol);
    let bg_rgb = model.primary_rgb;

    let grad_tol_global = (tol * 2).min(195);
    let grad_tol_local = (tol / 4).clamp(4, 12);
    let shadow_max = (tol * 3).min(210) as i32;
    let shadow_chroma_tol = (tol / 3).clamp(5, 16);
    let coh1_limit = (tol * 3 / 8).clamp(5, 48);
    let coh2_limit = (tol * 7 / 16).clamp(7, 56);
    let hard_step_limit = (tol * 3 / 4).clamp(8, 84);

    let stride = img.width as usize;
    let x0 = vis.x as usize;
    let y0 = vis.y as usize;
    if w > u16::MAX as usize || h > u16::MAX as usize {
        return BgRemoveMask::default();
    }
    let mut alpha = vec![255u8; total];
    let mut queue: VecDeque<(u16, u16)> = VecDeque::with_capacity((w + h) * 4);

    let px_at = |lx: usize, ly: usize| -> u32 { img.pixels[(y0 + ly) * stride + x0 + lx] };

    // 1. Seed BFS from confirmed border background pixels.
    for (i, &(lx16, ly16)) in model.perim_coords.iter().enumerate() {
        if !model.perim_confirmed[i] {
            continue;
        }
        let idx = (ly16 as usize) * w + (lx16 as usize);
        if alpha[idx] == 255 {
            alpha[idx] = 0;
            queue.push_back((lx16, ly16));
        }
    }

    // 2. Edge-stopped 4-connected geodesic BFS.
    let checker_tile_tol = model.checker_secondary.map(|c2| {
        let d12 = perceptual_bg_dist(
            pack_rgb(bg_rgb.0, bg_rgb.1, bg_rgb.2),
            c2.0 as i32,
            c2.1 as i32,
            c2.2 as i32,
        );
        (d12 / 3).clamp(6, 22).max(tol)
    });

    while let Some((lx16, ly16)) = queue.pop_front() {
        let lx = lx16 as usize;
        let ly = ly16 as usize;
        let idx = ly * w + lx;
        let cur_px = px_at(lx, ly);

        let neighbors: [Option<(usize, usize, usize)>; 4] = [
            if lx > 0 { Some((idx - 1, lx - 1, ly)) } else { None },
            if lx + 1 < w { Some((idx + 1, lx + 1, ly)) } else { None },
            if ly > 0 { Some((idx - w, lx, ly - 1)) } else { None },
            if ly + 1 < h { Some((idx + w, lx, ly + 1)) } else { None },
        ];

        for (n, nx, ny) in neighbors.into_iter().flatten() {
            if alpha[n] != 255 {
                continue;
            }
            let npx = px_at(nx, ny);

            if let (Some(c2), Some(ctol)) = (model.checker_secondary, checker_tile_tol) {
                if !matches_checker_bg(npx, bg_rgb, c2, ctol) {
                    continue;
                }
                // Within the same checkerboard tile color, still honor coherent contour barriers
                // so a light foreground card touching a light tile is not flooded across its edge.
                let (r1, g1, b1) = (bg_rgb.0 as i32, bg_rgb.1 as i32, bg_rgb.2 as i32);
                let (r2, g2, b2) = (c2.0 as i32, c2.1 as i32, c2.2 as i32);
                let same_tile = (perceptual_bg_within(cur_px, r1, g1, b1, tol)
                    && perceptual_bg_within(npx, r1, g1, b1, tol))
                    || (perceptual_bg_within(cur_px, r2, g2, b2, tol)
                        && perceptual_bg_within(npx, r2, g2, b2, tol));
                if same_tile {
                    let (blocked, _, _) = crosses_contour_barrier(
                        img,
                        x0,
                        y0,
                        stride,
                        w,
                        h,
                        lx,
                        ly,
                        nx,
                        ny,
                        cur_px,
                        npx,
                        coh1_limit,
                        coh2_limit,
                        hard_step_limit,
                    );
                    if blocked {
                        continue;
                    }
                }
                alpha[n] = 0;
                queue.push_back((nx as u16, ny as u16));
                continue;
            }

            let (blocked, coh1, coh2) = crosses_contour_barrier(
                img,
                x0,
                y0,
                stride,
                w,
                h,
                lx,
                ly,
                nx,
                ny,
                cur_px,
                npx,
                coh1_limit,
                coh2_limit,
                hard_step_limit,
            );
            if blocked {
                continue;
            }

            let (br_l, bg_l, bb_l) = model.grid.sample(nx, ny);
            let (cr, cg, cb) = unpack_rgb(cur_px);

            // Criterion 1: direct perceptual match to local Harmonic background B(nx, ny).
            let mut accept = perceptual_bg_within(npx, br_l, bg_l, bb_l, tol);

            // Criterion 2: smooth local illumination / backdrop gradient continuation.
            if !accept
                && perceptual_bg_within(npx, cr, cg, cb, grad_tol_local)
                && perceptual_bg_within(npx, br_l, bg_l, bb_l, grad_tol_global)
            {
                accept = true;
            }

            // Criterion 3: physics-based neutral cast-shadow penumbra darkening of B(nx, ny).
            if !accept && coh1 <= 6 && coh2 <= 10 && perceptual_bg_within(npx, cr, cg, cb, 6) {
                let y_bg = luma_i32(br_l, bg_l, bb_l);
                let (nr, ng, nb) = unpack_rgb(npx);
                let y_px = luma_i32(nr, ng, nb);
                if y_bg >= 32 && y_px < y_bg && (y_bg - y_px) <= shadow_max {
                    let sh_r = (br_l * y_px) / y_bg;
                    let sh_g = (bg_l * y_px) / y_bg;
                    let sh_b = (bb_l * y_px) / y_bg;
                    if perceptual_bg_within(npx, sh_r, sh_g, sh_b, shadow_chroma_tol) {
                        accept = true;
                    }
                }
            }

            if accept {
                alpha[n] = 0;
                queue.push_back((nx as u16, ny as u16));
            }
        }
    }

    // 3. Topology-aware enclosed counter-hole removal (letters `O`/`A`/`8`/`e`, hollow logos)
    //    using local Harmonic background B(x, y) + hole-proportional 8-ray stroke wall verification.
    let hole_tol = (tol + 6).clamp(12, 44);
    let hole_core_tol = tol.clamp(8, 40);
    let max_hole_area = (total * 12) / 100;
    let min_contrast = tol + 16;
    let canvas_wall_cap = ((w.min(h) * 22) / 100).max(8);

    // Zero-`isqrt` fast predicate used to skip 95%+ of interior foreground pixels.
    let is_hole_bg_within = |lx: usize, ly: usize, px: u32, tol_h: u32| -> bool {
        if let Some(c2) = model.checker_secondary {
            matches_checker_bg(px, bg_rgb, c2, tol_h)
        } else {
            let (br_l, bg_l, bb_l) = model.grid.sample(lx, ly);
            perceptual_bg_within(px, br_l, bg_l, bb_l, tol_h)
        }
    };

    let matches_hole_bg = |lx: usize, ly: usize, px: u32, tol_h: u32| -> (bool, u32) {
        if let Some(c2) = model.checker_secondary {
            let d1 = perceptual_bg_dist(px, bg_rgb.0 as i32, bg_rgb.1 as i32, bg_rgb.2 as i32);
            let d2 = perceptual_bg_dist(px, c2.0 as i32, c2.1 as i32, c2.2 as i32);
            let d = d1.min(d2);
            (matches_checker_bg(px, bg_rgb, c2, tol_h), d)
        } else {
            let (br_l, bg_l, bb_l) = model.grid.sample(lx, ly);
            let d = perceptual_bg_dist(px, br_l, bg_l, bb_l);
            (d <= tol_h, d)
        }
    };

    if max_hole_area >= 2 {
        let mut comp: Vec<u32> = Vec::new();
        for sy in 0..h {
            let srow = sy * w;
            for sx in 0..w {
                let start = srow + sx;
                if alpha[start] != 255 {
                    continue;
                }
                let spx = px_at(sx, sy);
                if !is_hole_bg_within(sx, sy, spx, hole_tol) {
                    continue;
                }
                let (_, d_start) = matches_hole_bg(sx, sy, spx, hole_tol);

                comp.clear();
                queue.clear();
                alpha[start] = 254;
                comp.push(start as u32);
                queue.push_back((sx as u16, sy as u16));

                let mut bnd_dist_sum = 0u64;
                let mut bnd_count = 0u64;
                let mut min_bg_dist = d_start;
                let mut min_x = sx;
                let mut max_x = sx;
                let mut min_y = sy;
                let mut max_y = sy;
                let mut too_large = false;
                let mut touches_outer_bg = false;

                while let Some((cx16, cy16)) = queue.pop_front() {
                    let cx = cx16 as usize;
                    let cy = cy16 as usize;
                    let ci = cy * w + cx;
                    if cx == 0 || cx + 1 == w || cy == 0 || cy + 1 == h {
                        touches_outer_bg = true;
                    }
                    if !too_large {
                        min_x = min_x.min(cx);
                        max_x = max_x.max(cx);
                        min_y = min_y.min(cy);
                        max_y = max_y.max(cy);
                    }
                    let nbs: [Option<(usize, usize, usize)>; 4] = [
                        if cx > 0 { Some((ci - 1, cx - 1, cy)) } else { None },
                        if cx + 1 < w { Some((ci + 1, cx + 1, cy)) } else { None },
                        if cy > 0 { Some((ci - w, cx, cy - 1)) } else { None },
                        if cy + 1 < h { Some((ci + w, cx, cy + 1)) } else { None },
                    ];
                    for (ni, nx, ny) in nbs.into_iter().flatten() {
                        let na = alpha[ni];
                        if na == 254 || (too_large && na == 253) {
                            continue;
                        }
                        if na == 0 {
                            // Touches already-removed outer background -> outer AA fringe, NOT an enclosed hole!
                            touches_outer_bg = true;
                            continue;
                        }
                        let (ok_nb, d) = matches_hole_bg(nx, ny, px_at(nx, ny), hole_tol);
                        if na == 255 && ok_nb {
                            if too_large {
                                alpha[ni] = 253;
                                queue.push_back((nx as u16, ny as u16));
                            } else {
                                alpha[ni] = 254;
                                min_bg_dist = min_bg_dist.min(d);
                                comp.push(ni as u32);
                                queue.push_back((nx as u16, ny as u16));
                                if comp.len() > max_hole_area {
                                    too_large = true;
                                    for &prev in &comp {
                                        alpha[prev as usize] = 253;
                                    }
                                    comp.clear();
                                }
                            }
                        } else if !too_large && (na == 255 || na == 253) {
                            bnd_dist_sum += d as u64;
                            bnd_count += 1;
                        }
                    }
                }

                if !too_large {
                    let mut rays_to_outer = 0u32;
                    if !touches_outer_bg
                        && comp.len() >= 2
                        && min_bg_dist <= hole_core_tol
                        && bnd_count > 0
                        && (bnd_dist_sum / bnd_count) >= min_contrast as u64
                    {
                        let hole_span = (max_x - min_x + 1).max(max_y - min_y + 1);
                        let max_wall = (hole_span * 3 / 2 + 4).min(canvas_wall_cap);
                        let mid_x = (min_x + max_x) / 2;
                        let mid_y = (min_y + max_y) / 2;
                        let ray_starts: [(isize, isize, isize, isize); 8] = [
                            (min_x as isize, mid_y as isize, -1, 0),
                            (max_x as isize, mid_y as isize, 1, 0),
                            (mid_x as isize, min_y as isize, 0, -1),
                            (mid_x as isize, max_y as isize, 0, 1),
                            (min_x as isize, min_y as isize, -1, -1),
                            (max_x as isize, min_y as isize, 1, -1),
                            (min_x as isize, max_y as isize, -1, 1),
                            (max_x as isize, max_y as isize, 1, 1),
                        ];
                        for (sx_r, sy_r, rdx, rdy) in ray_starts {
                            let mut rx = sx_r;
                            let mut ry = sy_r;
                            for _ in 0..max_wall {
                                rx += rdx;
                                ry += rdy;
                                if rx < 0 || ry < 0 || (rx as usize) >= w || (ry as usize) >= h {
                                    break;
                                }
                                if alpha[(ry as usize) * w + (rx as usize)] == 0 {
                                    rays_to_outer += 1;
                                    break;
                                }
                            }
                        }
                    }
                    let fill_val = if rays_to_outer >= 4 { 0u8 } else { 253u8 };
                    for &ci in &comp {
                        alpha[ci as usize] = fill_val;
                    }
                }
            }
        }
        for a in &mut alpha {
            if *a == 253 {
                *a = 255;
            }
        }
    }

    // 4. Contrast-safe despeckle: cleans isolated 1-2px low-contrast background noise crumbs
    //    while preserving high-contrast punctuation (`.`, `:`) and Vietnamese diacritic dots.
    //    Check cheap cardinal `alpha` neighbors FIRST so 99.9%+ of interior foreground pixels
    //    never pay for `HarmonicBgGrid::sample` or `perceptual_bg_within`.
    let speck2_tol = (tol * 3 / 2).min(160);
    for ly in 1..h.saturating_sub(1) {
        let row = ly * w;
        for lx in 1..w.saturating_sub(1) {
            let idx = row + lx;
            if alpha[idx] != 255 {
                continue;
            }
            if alpha[idx - 1] == 0
                && alpha[idx + 1] == 0
                && alpha[idx - w] == 0
                && alpha[idx + w] == 0
            {
                if is_hole_bg_within(lx, ly, px_at(lx, ly), grad_tol_global) {
                    alpha[idx] = 0;
                }
            } else if lx + 2 < w
                && alpha[idx + 1] == 255
                && alpha[idx - 1] == 0
                && alpha[idx + 2] == 0
                && alpha[idx - w] == 0
                && alpha[idx - w + 1] == 0
                && alpha[idx + w] == 0
                && alpha[idx + w + 1] == 0
            {
                if is_hole_bg_within(lx, ly, px_at(lx, ly), speck2_tol)
                    && is_hole_bg_within(lx + 1, ly, px_at(lx + 1, ly), speck2_tol)
                {
                    alpha[idx] = 0;
                    alpha[idx + 1] = 0;
                }
            } else if ly + 2 < h
                && alpha[idx + w] == 255
                && alpha[idx - w] == 0
                && alpha[idx + 2 * w] == 0
                && alpha[idx - 1] == 0
                && alpha[idx + 1] == 0
                && alpha[idx + w - 1] == 0
                && alpha[idx + w + 1] == 0
                && is_hole_bg_within(lx, ly, px_at(lx, ly), speck2_tol)
                && is_hole_bg_within(lx, ly + 1, px_at(lx, ly + 1), speck2_tol)
            {
                alpha[idx] = 0;
                alpha[idx + w] = 0;
            }
        }
    }

    // 5. Ring-1 scale-invariant vector-projection sub-pixel alpha matting.
    let mut ring1: Vec<(u32, u8, (u8, u8, u8))> = Vec::with_capacity((w + h) * 2);
    for ly in 0..h {
        let row = ly * w;
        for lx in 0..w {
            let idx = row + lx;
            if alpha[idx] != 255 {
                continue;
            }
            let has_cardinal_bg = (lx > 0 && alpha[idx - 1] == 0)
                || (lx + 1 < w && alpha[idx + 1] == 0)
                || (ly > 0 && alpha[idx - w] == 0)
                || (ly + 1 < h && alpha[idx + w] == 0);
            if !has_cardinal_bg {
                continue;
            }

            let mut lsum_r = 0i32;
            let mut lsum_g = 0i32;
            let mut lsum_b = 0i32;
            let mut lw = 0i32;
            let y_lo = ly.saturating_sub(1);
            let y_hi = (ly + 1).min(h - 1);
            let x_lo = lx.saturating_sub(1);
            let x_hi = (lx + 1).min(w - 1);
            for ny in y_lo..=y_hi {
                for nx in x_lo..=x_hi {
                    if alpha[ny * w + nx] == 0 {
                        let wt = if nx == lx || ny == ly { 2 } else { 1 };
                        let (r, g, b) = unpack_rgb(px_at(nx, ny));
                        lsum_r += r * wt;
                        lsum_g += g * wt;
                        lsum_b += b * wt;
                        lw += wt;
                    }
                }
            }
            if lw <= 0 {
                continue;
            }
            let b_loc = (
                (lsum_r + lw / 2) / lw,
                (lsum_g + lw / 2) / lw,
                (lsum_b + lw / 2) / lw,
            );

            // Adaptive 3×3 first (prevents pulling interior object shading); expand to 5×5 only
            // when pixel sits on the outer toe (`a < 96`) of a multi-pixel AA curve.
            let mut a = estimate_vector_edge_alpha(
                img, x0, y0, stride, w, h, &alpha, lx, ly, b_loc, 1,
            );
            if a < 96 {
                a = estimate_vector_edge_alpha(
                    img, x0, y0, stride, w, h, &alpha, lx, ly, b_loc, 2,
                );
            }
            if a < 255 {
                ring1.push((idx as u32, a, (b_loc.0 as u8, b_loc.1 as u8, b_loc.2 as u8)));
            }
        }
    }
    for &(idx, a, _) in &ring1 {
        alpha[idx as usize] = a;
    }

    // 6. Ring-2 & Ring-3 cliff-aware secondary matting for 2-3px HiDPI anti-aliased edges
    //    (advances inward ONLY while still climbing a steep AA cliff, never into smooth shading).
    let mut prev_ring = ring1;
    let mut next_ring: Vec<(u32, u8, (u8, u8, u8))> = Vec::with_capacity(prev_ring.len());
    for pass in 0..2 {
        let max_trigger_a = if pass == 0 { 160u8 } else { 110u8 };
        next_ring.clear();
        for &(p_idx, p_a, b_u8) in &prev_ring {
            if p_a > max_trigger_a {
                continue;
            }
            let idx = p_idx as usize;
            let lx = idx % w;
            let ly = idx / w;
            let b_loc = (b_u8.0 as i32, b_u8.1 as i32, b_u8.2 as i32);
            let nbs: [Option<(usize, usize, usize)>; 4] = [
                if lx > 0 { Some((idx - 1, lx - 1, ly)) } else { None },
                if lx + 1 < w { Some((idx + 1, lx + 1, ly)) } else { None },
                if ly > 0 { Some((idx - w, lx, ly - 1)) } else { None },
                if ly + 1 < h { Some((idx + w, lx, ly + 1)) } else { None },
            ];
            for (ni, nx, ny) in nbs.into_iter().flatten() {
                if alpha[ni] != 255 {
                    continue;
                }
                let npx = px_at(nx, ny);
                let dist_to_bg = perceptual_bg_dist(npx, b_loc.0, b_loc.1, b_loc.2);
                let mut max_inward_step = 0u32;
                let y_lo = ny.saturating_sub(1);
                let y_hi = (ny + 1).min(h - 1);
                let x_lo = nx.saturating_sub(1);
                let x_hi = (nx + 1).min(w - 1);
                for iy in y_lo..=y_hi {
                    for ix in x_lo..=x_hi {
                        if alpha[iy * w + ix] == 255 {
                            let ipx = px_at(ix, iy);
                            if perceptual_bg_dist(ipx, b_loc.0, b_loc.1, b_loc.2) > dist_to_bg {
                                max_inward_step = max_inward_step.max(bg_pixel_dist(ipx, npx));
                            }
                        }
                    }
                }
                // Cliff test: pixel must still have steep contrast ahead toward true FG interior.
                if max_inward_step * 5 < dist_to_bg * 2 {
                    continue;
                }
                let a = estimate_vector_edge_alpha(
                    img, x0, y0, stride, w, h, &alpha, nx, ny, b_loc, 2,
                );
                if a > p_a && a < 255 {
                    next_ring.push((ni as u32, a, b_u8));
                }
            }
        }
        for &(ni, a, _) in &next_ring {
            if alpha[ni as usize] == 255 || a < alpha[ni as usize] {
                alpha[ni as usize] = a;
            }
        }
        if next_ring.is_empty() {
            break;
        }
        core::mem::swap(&mut prev_ring, &mut next_ring);
    }

    BgRemoveMask { bg_rgb, alpha }
}

#[inline]
const fn finish_decontaminated_rgb(
    cr: u32,
    cg: u32,
    cb: u32,
    alpha: u8,
    mode: BgRemoveMode,
) -> u32 {
    match mode {
        BgRemoveMode::Off => 0xFF00_0000 | (cr << 16) | (cg << 8) | cb,
        BgRemoveMode::Transparent => ((alpha as u32) << 24) | (cr << 16) | (cg << 8) | cb,
        BgRemoveMode::White => {
            let au = alpha as u32;
            let iu = 255 - au;
            let out_r = (cr * au + 255 * iu + 127) / 255;
            let out_g = (cg * au + 255 * iu + 127) / 255;
            let out_b = (cb * au + 255 * iu + 127) / 255;
            0xFF00_0000 | (out_r << 16) | (out_g << 8) | out_b
        }
    }
}

/// Applies `mode` (`Transparent` or `White`) to a single source pixel with mask `alpha` and
/// color-decontaminates semi-transparent edges against `bg_rgb` to eliminate fringe halos.
#[inline]
#[must_use]
pub const fn apply_bg_remove_pixel(
    px: u32,
    alpha: u8,
    bg_rgb: (u8, u8, u8),
    mode: BgRemoveMode,
) -> u32 {
    if matches!(mode, BgRemoveMode::Off) || alpha == 255 {
        return px | 0xFF00_0000;
    }
    if alpha == 0 {
        return match mode {
            BgRemoveMode::Transparent => 0x0000_0000,
            BgRemoveMode::White => 0xFFFF_FFFF,
            BgRemoveMode::Off => px | 0xFF00_0000,
        };
    }
    let a = alpha as i32;
    let inv = 255 - a;
    let (r, g, b) = unpack_rgb(px);
    let half = a >> 1;
    let fg_r = (r * 255 - (bg_rgb.0 as i32) * inv + half) / a;
    let fg_g = (g * 255 - (bg_rgb.1 as i32) * inv + half) / a;
    let fg_b = (b * 255 - (bg_rgb.2 as i32) * inv + half) / a;
    let cr = if fg_r < 0 { 0 } else if fg_r > 255 { 255 } else { fg_r } as u32;
    let cg = if fg_g < 0 { 0 } else if fg_g > 255 { 255 } else { fg_g } as u32;
    let cb = if fg_b < 0 { 0 } else if fg_b > 255 { 255 } else { fg_b } as u32;
    finish_decontaminated_rgb(cr, cg, cb, alpha, mode)
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn decontaminate_boundary_pixel_local(
    img: &RawImage,
    vis: Rect,
    mask: &BgRemoveMask,
    lx: usize,
    ly: usize,
    px: u32,
    alpha: u8,
    mode: BgRemoveMode,
) -> u32 {
    let w = vis.w as usize;
    let h = vis.h as usize;
    let stride = img.width as usize;
    let img_w = img.width as i32;
    let img_h = img.height as i32;

    let y_lo = ly.saturating_sub(3);
    let y_hi = (ly + 3).min(h.saturating_sub(1));
    let x_lo = lx.saturating_sub(3);
    let x_hi = (lx + 3).min(w.saturating_sub(1));

    let mut br_s = 0i32;
    let mut bg_s = 0i32;
    let mut bb_s = 0i32;
    let mut bw_s = 0i32;

    let mut fr_s = 0i32;
    let mut fg_s = 0i32;
    let mut fb_s = 0i32;
    let mut fw_s = 0i32;

    for ny in y_lo..=y_hi {
        let sy = vis.y + ny as i32;
        if sy < 0 || sy >= img_h {
            continue;
        }
        let m_row = ny * w;
        let s_row = (sy as usize) * stride;
        let dy = ny.abs_diff(ly);
        for nx in x_lo..=x_hi {
            let sx = vis.x + nx as i32;
            if sx < 0 || sx >= img_w {
                continue;
            }
            let Some(&na) = mask.alpha.get(m_row + nx) else {
                continue;
            };
            let Some(&npx) = img.pixels.get(s_row + sx as usize) else {
                continue;
            };
            let dist_cheb = dy.max(nx.abs_diff(lx));
            let wt = (4usize.saturating_sub(dist_cheb)).max(1) as i32;
            if na <= 8 {
                let (r, g, b) = unpack_rgb(npx);
                br_s += r * wt;
                bg_s += g * wt;
                bb_s += b * wt;
                bw_s += wt;
            } else if na >= 245 {
                let (r, g, b) = unpack_rgb(npx);
                fr_s += r * wt;
                fg_s += g * wt;
                fb_s += b * wt;
                fw_s += wt;
            }
        }
    }

    let (br, bg, bb) = if bw_s > 0 {
        (
            (br_s + bw_s / 2) / bw_s,
            (bg_s + bw_s / 2) / bw_s,
            (bb_s + bw_s / 2) / bw_s,
        )
    } else {
        (
            mask.bg_rgb.0 as i32,
            mask.bg_rgb.1 as i32,
            mask.bg_rgb.2 as i32,
        )
    };

    let (r, g, b) = unpack_rgb(px);
    let a = alpha as i32;
    let inv = 255 - a;
    let half = a >> 1;
    let mut ur = ((r * 255 - br * inv + half) / a).clamp(0, 255);
    let mut ug = ((g * 255 - bg * inv + half) / a).clamp(0, 255);
    let mut ub = ((b * 255 - bb * inv + half) / a).clamp(0, 255);

    if fw_s > 0 {
        let fr = (fr_s + fw_s / 2) / fw_s;
        let fg = (fg_s + fw_s / 2) / fw_s;
        let fb = (fb_s + fw_s / 2) / fw_s;

        // Neutralize LCD ClearType subpixel R/B edge fringes on neutral text over neutral bg.
        let monotone_rgb = (r >= g && g >= b) || (b >= g && g >= r);
        if pixel_chroma_i32(br, bg, bb) <= 18
            && pixel_chroma_i32(fr, fg, fb) <= 22
            && monotone_rgb
            && (r - b).abs() >= 12
        {
            ur = fr;
            ug = fg;
            ub = fb;
        } else {
            // Regularize low-alpha division amplification and prevent overshoot halos.
            if a < 72 {
                let w_fg = (72 - a) / 2;
                let w_u = 72 - w_fg;
                ur = (ur * w_u + fr * w_fg + 36) / 72;
                ug = (ug * w_u + fg * w_fg + 36) / 72;
                ub = (ub * w_u + fb * w_fg + 36) / 72;
            }
            let clamp_ch = |u: i32, obs: i32, f: i32| -> i32 {
                let lo = (obs.min(f) - 16).max(0);
                let hi = (obs.max(f) + 16).min(255);
                u.clamp(lo, hi)
            };
            ur = clamp_ch(ur, r, fr);
            ug = clamp_ch(ug, g, fg);
            ub = clamp_ch(ub, b, fb);
        }
    }

    finish_decontaminated_rgb(ur as u32, ug as u32, ub as u32, alpha, mode)
}

/// Integer Hermite smoothstep (`3t^2 - 2t^3`) mapping `dist` in `[d_low, d_high]` to `0..=255`.
#[inline]
fn smoothstep_alpha(dist: u32, d_low: u32, d_high: u32) -> u8 {
    if dist <= d_low {
        return 0;
    }
    if dist >= d_high {
        return 255;
    }
    let span = (d_high - d_low).max(1) as u64;
    let t = (((dist - d_low) as u64) * 256 + span / 2) / span;
    let s = (t * t * (768 - 2 * t)) >> 16; // 0..=256
    let a = ((s * 255 + 128) >> 8).min(255) as u8;
    if a <= 4 {
        0
    } else if a >= 251 {
        255
    } else {
        a
    }
}

/// BT.601 integer fixed-point RGB (`0..=255`) -> `(Y, Cb, Cr)` (`0..=255`).
#[inline]
const fn rgb_to_ycbcr(r: i32, g: i32, b: i32) -> (i32, i32, i32) {
    let y = (77 * r + 150 * g + 29 * b + 128) >> 8;
    let cb = ((-43 * r - 85 * g + 128 * b) >> 8) + 128;
    let cr = ((128 * r - 107 * g - 21 * b) >> 8) + 128;
    (y, cb, cr)
}

/// Removes isolated 1-pixel alpha speckles (0 surrounded by >= 6 opaque pixels, or 255 surrounded
/// by >= 6 transparent pixels) without blurring smooth anti-aliased edges.
fn despeckle_alpha_3x3(alpha: &mut [u8], w: usize, h: usize) {
    if w < 3 || h < 3 || alpha.len() < w * h {
        return;
    }
    let mut flips: Vec<(usize, u8)> = Vec::with_capacity(64);
    for y in 1..(h - 1) {
        let row = y * w;
        for x in 1..(w - 1) {
            let idx = row + x;
            let a = alpha[idx];
            if a != 0 && a != 255 {
                continue;
            }
            let nbs = [
                alpha[idx - w - 1],
                alpha[idx - w],
                alpha[idx - w + 1],
                alpha[idx - 1],
                alpha[idx + 1],
                alpha[idx + w - 1],
                alpha[idx + w],
                alpha[idx + w + 1],
            ];
            let mut zero_cnt = 0u8;
            let mut full_cnt = 0u8;
            for &nv in &nbs {
                if nv == 0 {
                    zero_cnt += 1;
                } else if nv == 255 {
                    full_cnt += 1;
                }
            }
            if a == 255 && zero_cnt >= 6 {
                flips.push((idx, 0));
            } else if a == 0 && full_cnt >= 6 {
                flips.push((idx, 255));
            }
        }
    }
    for (idx, val) in flips {
        alpha[idx] = val;
    }
}

/// Computes a non-AI background removal mask using **BT.601 CbCr Chroma Keying**.
///
/// Automatically estimates the dominant border key color, separates chrominance `(Cb, Cr)` from
/// luminance `Y` (handling shadows and uneven lighting on green/blue/colored backdrops), and
/// applies smoothstep dual-threshold feathering around `[t_low, t_high]`.
#[must_use]
pub fn compute_bg_remove_cbcr_chroma_key(
    img: &RawImage,
    crop: Rect,
    tolerance: u8,
) -> BgRemoveMask {
    let Some(vis) = img.clamp_crop(crop) else {
        return BgRemoveMask::default();
    };
    let w = vis.w as usize;
    let h = vis.h as usize;
    let total = match w.checked_mul(h) {
        Some(t) if t > 0 => t,
        _ => return BgRemoveMask::default(),
    };

    let tol = tolerance.clamp(4, 150) as u32;
    let bg_rgb = estimate_primary_border_rgb(img, vis);
    let (ky, kcb, kcr) = rgb_to_ycbcr(bg_rgb.0 as i32, bg_rgb.1 as i32, bg_rgb.2 as i32);
    let kvc = kcb - 128;
    let kvr = kcr - 128;
    let key_mag = isqrt_u32((kvc * kvc + kvr * kvr) as u32) as i32;
    let chromatic_bg = key_mag >= 14;

    let t_low = (tol * 3 / 5).max(4);
    let t_high = (t_low + (tol * 3 / 4).max(10)).min(220);

    let stride = img.width as usize;
    let x0 = vis.x as usize;
    let y0 = vis.y as usize;
    let mut alpha = Vec::with_capacity(total);

    for ly in 0..h {
        let src_row = (y0 + ly) * stride + x0;
        for lx in 0..w {
            let px = img.pixels[src_row + lx];
            let r = ((px >> 16) & 0xFF) as i32;
            let g = ((px >> 8) & 0xFF) as i32;
            let b = (px & 0xFF) as i32;
            let (y, cb, cr) = rgb_to_ycbcr(r, g, b);
            let dy = (y - ky).unsigned_abs();
            // Chromatic backdrop (green/blue/colored): decompose pixel chroma along vs perpendicular
            // to the key chroma vector so shadows/uneven lighting on the backdrop key out cleanly
            // while neutral (white/gray/black) and different-hue subjects stay opaque.
            let dist = if chromatic_bg {
                let pvc = cb - 128;
                let pvr = cr - 128;
                let dot = pvc * kvc + pvr * kvr;
                let proj = dot / key_mag;
                if proj >= key_mag / 3 && proj <= key_mag + (tol as i32) {
                    let cross = (pvc * kvr - pvr * kvc).unsigned_abs();
                    let d_perp = cross / (key_mag as u32);
                    let d_radial = (proj - key_mag).unsigned_abs();
                    d_perp + d_radial / 4 + dy / 10
                } else {
                    let dcb = cb - kcb;
                    let dcr = cr - kcr;
                    isqrt_u32((dcb * dcb + dcr * dcr) as u32) + dy / 8
                }
            } else {
                let dcb = cb - kcb;
                let dcr = cr - kcr;
                let dy_term = (dy * 3) / 4;
                if dy_term >= t_high {
                    t_high
                } else {
                    isqrt_u32((dcb * dcb + dcr * dcr) as u32) + dy_term
                }
            };
            alpha.push(smoothstep_alpha(dist, t_low, t_high));
        }
    }

    despeckle_alpha_3x3(&mut alpha, w, h);
    BgRemoveMask { bg_rgb, alpha }
}

/// Computes a non-AI background removal mask using **RGB Soft Thresholding**.
///
/// Automatically estimates the dominant border background color, computes per-pixel Euclidean RGB
/// distance `sqrt(dR^2 + dG^2 + dB^2)`, and maps `[d_low, d_high]` through a Hermite smoothstep
/// ramp for crisp, anti-aliased edges and clean inner-hole removal.
#[must_use]
pub fn compute_bg_remove_rgb_soft_threshold(
    img: &RawImage,
    crop: Rect,
    tolerance: u8,
) -> BgRemoveMask {
    let Some(vis) = img.clamp_crop(crop) else {
        return BgRemoveMask::default();
    };
    let w = vis.w as usize;
    let h = vis.h as usize;
    let total = match w.checked_mul(h) {
        Some(t) if t > 0 => t,
        _ => return BgRemoveMask::default(),
    };

    let tol = tolerance.clamp(4, 150) as u32;
    let bg_rgb = estimate_primary_border_rgb(img, vis);
    let (kr, kg, kb) = (bg_rgb.0 as i32, bg_rgb.1 as i32, bg_rgb.2 as i32);

    let d_low = (tol * 9 / 10).max(4);
    let d_high = (d_low + (tol * 7 / 10).max(12)).min(360);
    // Exact squared bounds: `isqrt_u32(sq) <= d_low` iff `sq < (d_low + 1)^2`,
    // and `isqrt_u32(sq) >= d_high` iff `sq >= d_high^2`.
    let d_low_excl_sq = (d_low + 1) * (d_low + 1);
    let d_high_sq = d_high * d_high;

    let stride = img.width as usize;
    let x0 = vis.x as usize;
    let y0 = vis.y as usize;
    let mut alpha = Vec::with_capacity(total);

    for ly in 0..h {
        let src_row = (y0 + ly) * stride + x0;
        for lx in 0..w {
            let px = img.pixels[src_row + lx];
            let dr = ((px >> 16) & 0xFF) as i32 - kr;
            let dg = ((px >> 8) & 0xFF) as i32 - kg;
            let db = (px & 0xFF) as i32 - kb;
            let dist_sq = (dr * dr + dg * dg + db * db) as u32;
            let a = if dist_sq < d_low_excl_sq {
                0
            } else if dist_sq >= d_high_sq {
                255
            } else {
                smoothstep_alpha(isqrt_u32(dist_sq), d_low, d_high)
            };
            alpha.push(a);
        }
    }

    despeckle_alpha_3x3(&mut alpha, w, h);
    BgRemoveMask { bg_rgb, alpha }
}

/// Dispatches non-AI background removal to the user-selected algorithm.
#[must_use]
pub fn compute_bg_remove_mask_with_algo(
    img: &RawImage,
    crop: Rect,
    tolerance: u8,
    algo: NonAiBgAlgo,
) -> BgRemoveMask {
    match algo {
        NonAiBgAlgo::CbCrChromaKey => compute_bg_remove_cbcr_chroma_key(img, crop, tolerance),
        NonAiBgAlgo::RgbSoftThreshold => compute_bg_remove_rgb_soft_threshold(img, crop, tolerance),
        NonAiBgAlgo::MultiCueV3 => compute_bg_remove_mask(img, crop, tolerance),
    }
}

/// Spatially-aware background removal pixel resolver: fast-paths `alpha == 0` and `alpha == 255`
/// in 1 branch, and unmixes `1..=254` boundary pixels against their local 7×7 background &
/// foreground neighborhood (eliminating gradient, checkerboard, and ClearType fringe halos).
#[inline]
#[must_use]
pub fn apply_bg_remove_at(
    img: &RawImage,
    vis: Rect,
    mask: &BgRemoveMask,
    lx: usize,
    ly: usize,
    mode: BgRemoveMode,
) -> u32 {
    let sx = vis.x + lx as i32;
    let sy = vis.y + ly as i32;
    if sx < 0 || sy < 0 || (sx as u32) >= img.width || (sy as u32) >= img.height {
        return 0;
    }
    let Some(&px) = img
        .pixels
        .get((sy as usize) * (img.width as usize) + (sx as usize))
    else {
        return 0;
    };
    if !mode.is_active() {
        return px | 0xFF00_0000;
    }
    let alpha = mask
        .alpha
        .get(ly * (vis.w as usize) + lx)
        .copied()
        .unwrap_or(255);
    if alpha == 255 {
        return px | 0xFF00_0000;
    }
    if alpha == 0 {
        return match mode {
            BgRemoveMode::Transparent => 0x0000_0000,
            BgRemoveMode::White => 0xFFFF_FFFF,
            BgRemoveMode::Off => px | 0xFF00_0000,
        };
    }
    decontaminate_boundary_pixel_local(img, vis, mask, lx, ly, px, alpha, mode)
}

/// Composites a straight-alpha BGRA pixel over an 8×8 transparency checkerboard for live preview.
#[inline]
#[must_use]
pub const fn composite_over_checkerboard(px: u32, x: i32, y: i32) -> u32 {
    let a = (px >> 24) & 0xFF;
    if a == 255 {
        return px;
    }
    let checker_dark = (((x >> 3) ^ (y >> 3)) & 1) != 0;
    let bg_c: u32 = if checker_dark { 0xB8 } else { 0xE6 };
    if a == 0 {
        return 0xFF00_0000 | (bg_c << 16) | (bg_c << 8) | bg_c;
    }
    let inv = 255 - a;
    let r = (((px >> 16) & 0xFF) * a + bg_c * inv) / 255;
    let g = (((px >> 8) & 0xFF) * a + bg_c * inv) / 255;
    let b = ((px & 0xFF) * a + bg_c * inv) / 255;
    0xFF00_0000 | (r << 16) | (g << 8) | b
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

    #[test]
    fn remove_bg_separates_border_background_and_preserves_interior() {
        // 32×32 image: light-gray border background (0xFFE0E0E0), dark blue hollow square
        // enclosing an interior region of the SAME light-gray color (must NOT be removed!).
        let w = 32u32;
        let h = 32u32;
        let mut px = vec![0xFFE0_E0E0u32; (w * h) as usize];
        for y in 8..24 {
            for x in 8..24 {
                let on_ring = x == 8 || x == 23 || y == 8 || y == 23;
                if on_ring {
                    px[(y * w + x) as usize] = 0xFF10_30A0;
                }
            }
        }
        let img = RawImage::new(w, h, px.into_boxed_slice());
        let mask = compute_bg_remove_mask(&img, img.full_rect(), BG_REMOVE_DEFAULT_TOLERANCE);
        assert_eq!(mask.bg_rgb, (0xE0, 0xE0, 0xE0));
        // Outer corner is removed (alpha == 0).
        assert_eq!(mask.alpha[0], 0);
        // Dark blue ring is preserved (alpha == 255).
        assert_eq!(mask.alpha[8 * 32 + 8], 255);
        // Interior hole of the same color as border is NOT touched by border flood-fill!
        assert_eq!(mask.alpha[16 * 32 + 16], 255);

        // Transparent mode turns alpha=0 into 0x0000_0000; White mode turns it into 0xFFFF_FFFF.
        assert_eq!(
            apply_bg_remove_pixel(0xFFE0_E0E0, 0, mask.bg_rgb, BgRemoveMode::Transparent),
            0x0000_0000
        );
        assert_eq!(
            apply_bg_remove_pixel(0xFFE0_E0E0, 0, mask.bg_rgb, BgRemoveMode::White),
            0xFFFF_FFFF
        );
    }

    #[test]
    fn remove_bg_v2_handles_gradient_enclosed_letter_hole_and_despeckle() {
        // 64×64 image with a gentle vertical gradient background (245 -> 200),
        // a small high-contrast letter "O" ring enclosing a small 6×6 background hole (< 12% area),
        // and an isolated 1px compression noise speck in the background.
        let (w, h) = (64u32, 64u32);
        let mut px = vec![0u32; (w * h) as usize];
        for y in 0..h {
            let v = 245 - (y * 45) / h;
            let bg = 0xFF00_0000 | (v << 16) | (v << 8) | v;
            for x in 0..w {
                px[(y * w + x) as usize] = bg;
            }
        }
        // Letter "O" at (20..36, 20..36) with 4px stroke -> 8×8 enclosed hole = 64 px (1.5% of 4096)
        // naturally containing the underlying gradient background.
        for y in 20..36 {
            for x in 20..36 {
                let on_stroke = !(24..32).contains(&x) || !(24..32).contains(&y);
                if on_stroke {
                    px[(y * w + x) as usize] = 0xFF12_1820;
                }
            }
        }
        // Isolated 1px noise speck at (5, 5) slightly darker than bg.
        px[(5 * w + 5) as usize] = 0xFFC0_C0C0;

        let img = RawImage::new(w, h, px.into_boxed_slice());
        let mask = compute_bg_remove_mask(&img, img.full_rect(), 28);
        // Bottom gradient background (v=200, diff=45 > tol=28) is STILL cleanly removed via adaptive gradient BFS!
        assert_eq!(mask.alpha[(63 * w + 63) as usize], 0);
        // Letter "O" stroke is preserved.
        assert_eq!(mask.alpha[(21 * w + 21) as usize], 255);
        // Small enclosed hole inside "O" is cleanly cut out!
        assert_eq!(mask.alpha[(28 * w + 28) as usize], 0);
        // Isolated 1px noise speck is despeckled!
        assert_eq!(mask.alpha[(5 * w + 5) as usize], 0);
    }

    #[test]
    fn remove_bg_v3_preserves_low_contrast_white_and_dark_ui_cards_with_soft_shadow() {
        // 1. Light mode: `#F0F2F5` page background, 14px soft cast shadow fading down to `#C2C6CE`,
        //    and a crisp `#FFFFFF` UI card (`dist(#FFFFFF, #F0F2F5) = 13 << tol(32)`!).
        let (w, h) = (96u32, 80u32);
        let mut px = vec![0xFFF0_F2F5u32; (w * h) as usize];
        let (cx, cy, cw, ch) = (24i32, 18i32, 48i32, 40i32);

        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let dx = if x < cx {
                    cx - x
                } else if x >= cx + cw {
                    x - (cx + cw - 1)
                } else {
                    0
                };
                let dy = if y < cy {
                    cy - y
                } else if y >= cy + ch {
                    y - (cy + ch - 1)
                } else {
                    0
                };
                let dist = dx.max(dy);
                if dist > 0 && dist <= 14 {
                    let drop = ((14 - dist) * 44) / 14;
                    let r = (0xF0 - drop) as u32;
                    let g = (0xF2 - drop) as u32;
                    let b = (0xF5 - drop) as u32;
                    px[(y as u32 * w + x as u32) as usize] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
                }
            }
        }
        for y in cy..(cy + ch) {
            for x in cx..(cx + cw) {
                px[(y as u32 * w + x as u32) as usize] = 0xFFFF_FFFF;
            }
        }

        let img = RawImage::new(w, h, px.into_boxed_slice());
        let mask = compute_bg_remove_mask(&img, img.full_rect(), BG_REMOVE_DEFAULT_TOLERANCE);
        // Page background and soft cast shadow are both removed.
        assert_eq!(mask.alpha[0], 0);
        assert_eq!(mask.alpha[(25 * w + 20) as usize], 0);
        // Entire `#FFFFFF` card (including corners and interior) stays 100% opaque!
        assert_eq!(mask.alpha[(cy as u32 * w + cx as u32) as usize], 255);
        assert_eq!(mask.alpha[(36 * w + 48) as usize], 255);

        // 2. Dark mode: `#0D1117` GitHub-Dark background with `#1D232C` modal (`dist = 17 < 32`).
        let mut dark_px = vec![0xFF0D_1117u32; (64 * 64) as usize];
        for y in 14..50 {
            for x in 14..50 {
                dark_px[y * 64 + x] = 0xFF1D_232C;
            }
        }
        let dark_img = RawImage::new(64, 64, dark_px.into_boxed_slice());
        let dark_mask =
            compute_bg_remove_mask(&dark_img, dark_img.full_rect(), BG_REMOVE_DEFAULT_TOLERANCE);
        assert_eq!(dark_mask.alpha[0], 0);
        assert_eq!(dark_mask.alpha[14 * 64 + 14], 255);
        assert_eq!(dark_mask.alpha[32 * 64 + 32], 255);
    }

    #[test]
    fn remove_bg_v3_removes_2d_baked_checkerboard_and_inner_hole() {
        // 80×80 fake-transparent PNG screenshot: 8×8 checkerboard of `#FFFFFF` and `#CCCCCC`
        // (`dist = 51 > tol = 32`) surrounding a crimson `#E11D48` ring with a 6×6 inner hole.
        let (w, h) = (80u32, 80u32);
        let mut px = vec![0u32; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let dark_tile = (((x / 8) + (y / 8)) & 1) != 0;
                px[(y * w + x) as usize] = if dark_tile { 0xFFCC_CCCC } else { 0xFFFF_FFFF };
            }
        }
        for y in 28..50 {
            for x in 28..50 {
                let in_hole = (36..42).contains(&x) && (36..42).contains(&y);
                if !in_hole {
                    px[(y * w + x) as usize] = 0xFFE1_1D48;
                }
            }
        }

        let img = RawImage::new(w, h, px.into_boxed_slice());
        let mask = compute_bg_remove_mask(&img, img.full_rect(), BG_REMOVE_DEFAULT_TOLERANCE);
        // Both `#FFFFFF` (0,0) and `#CCCCCC` (8,0) checkerboard tiles are removed!
        assert_eq!(mask.alpha[0], 0);
        assert_eq!(mask.alpha[8], 0);
        assert_eq!(mask.alpha[(12 * w + 12) as usize], 0);
        // Crimson foreground ring is preserved.
        assert_eq!(mask.alpha[(30 * w + 30) as usize], 255);
        // Inner 6×6 checkerboard hole inside the ring is also removed!
        assert_eq!(mask.alpha[(38 * w + 38) as usize], 0);
    }

    #[test]
    fn remove_bg_v3_recovers_exact_aa_alpha_and_decontaminates_cleartype() {
        // 32×32 white `#FFFFFF` image with a solid black `#000000` bar at x=12..20, y=8..24,
        // preceded by a 2px anti-aliased ramp at x=10 (`alpha=25`, gray 230) and x=11 (`alpha=165`, gray 90),
        // and trailed at x=20 by a ClearType subpixel orange edge `(225, 155, 85)`.
        let (w, h) = (32u32, 32u32);
        let mut px = vec![0xFFFF_FFFFu32; (w * h) as usize];
        for y in 8..24 {
            px[(y * w + 10) as usize] = 0xFFE6_E6E6; // true cov = 25/255 (dist=25 < tol=32!)
            px[(y * w + 11) as usize] = 0xFF5A_5A5A; // true cov = 165/255 (dist=165 >> old feather!)
            for x in 12..20 {
                px[(y * w + x) as usize] = 0xFF00_0000;
            }
            px[(y * w + 20) as usize] = 0xFFE1_9B55; // ClearType LCD subpixel fringe
        }

        let img = RawImage::new(w, h, px.into_boxed_slice());
        let mask = compute_bg_remove_mask(&img, img.full_rect(), BG_REMOVE_DEFAULT_TOLERANCE);

        let a_outer = mask.alpha[(16 * w + 10) as usize];
        let a_mid = mask.alpha[(16 * w + 11) as usize];
        let a_core = mask.alpha[(16 * w + 15) as usize];
        assert!(
            (18..=34).contains(&a_outer),
            "expected sub-tolerance AA toe ~25, got {a_outer}"
        );
        assert!(
            (155..=175).contains(&a_mid),
            "expected mid AA ramp ~165, got {a_mid}"
        );
        assert_eq!(a_core, 255);

        // Decontaminated mid-AA pixel has dark ink RGB (no white/gray halo!).
        let out_mid = apply_bg_remove_at(&img, img.full_rect(), &mask, 11, 16, BgRemoveMode::Transparent);
        assert!(((out_mid >> 16) & 0xFF) <= 8 && (out_mid & 0xFF) <= 8);

        // ClearType fringed edge pixel is neutralized to achromatic dark glyph ink!
        let out_ct = apply_bg_remove_at(&img, img.full_rect(), &mask, 20, 16, BgRemoveMode::Transparent);
        let ct_a = (out_ct >> 24) & 0xFF;
        let ct_r = ((out_ct >> 16) & 0xFF) as i32;
        let ct_b = (out_ct & 0xFF) as i32;
        assert!((80..=130).contains(&ct_a), "expected ClearType luma alpha ~100, got {ct_a}");
        assert!(
            (ct_r - ct_b).abs() <= 4,
            "expected ClearType R/B fringe eliminated, got R={ct_r} B={ct_b}"
        );
    }

    #[test]
    fn remove_bg_v3_preserves_pastel_chroma_subject_on_border_and_deep_eye_highlights() {
        // 80×80 multi-corner gradient (`(215,228,245)` top -> `(245,248,252)` bottom) with:
        // 1. A pale yellow sticky note `#FFF8D6` at top-left interior (`Redmean dist ~15 < tol=32`,
        //    protected by opponent chroma!).
        // 2. A dark portrait bust (`0xFF22262E`) touching the bottom border (`x = 20..60, y = 30..80`)
        //    containing a small 3×3 background-colored eye catchlight at `(38..41, 48..51)` deep inside.
        let (w, h) = (80u32, 80u32);
        let mut px = vec![0u32; (w * h) as usize];
        for y in 0..h {
            let r = 215 + (y * 30) / h;
            let g = 228 + (y * 20) / h;
            let b = 245 + (y * 7) / h;
            let col = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            for x in 0..w {
                px[(y * w + x) as usize] = col;
            }
        }
        // Pale yellow sticky note (10..24, 10..22).
        for y in 10..22 {
            for x in 10..24 {
                px[(y * w + x) as usize] = 0xFFFF_F8D6;
            }
        }
        // Portrait silhouette touching bottom edge (x=20..60, y=30..80).
        for y in 30..80 {
            for x in 20..60 {
                px[(y * w + x) as usize] = 0xFF22_262E;
            }
        }
        // Deep interior 3×3 eye catchlight matching local background color at (39..42, 52..55).
        for y in 52..55 {
            for x in 39..42 {
                px[(y * w + x) as usize] = 0xFFEB_F1F9;
            }
        }

        let img = RawImage::new(w, h, px.into_boxed_slice());
        let mask = compute_bg_remove_mask(&img, img.full_rect(), BG_REMOVE_DEFAULT_TOLERANCE);

        // Both top and bottom-corner gradient backgrounds are removed.
        assert_eq!(mask.alpha[0], 0);
        assert_eq!(mask.alpha[(79 * w + 5) as usize], 0);
        assert_eq!(mask.alpha[(79 * w + 75) as usize], 0);
        // Pale yellow sticky note is preserved via opponent chromaticity.
        assert_eq!(mask.alpha[(16 * w + 16) as usize], 255);
        // Portrait touching bottom border is preserved.
        assert_eq!(mask.alpha[(79 * w + 40) as usize], 255);
        // Deep interior eye catchlight is NOT punched out as a counter-hole!
        assert_eq!(mask.alpha[(53 * w + 40) as usize], 255);
    }

    #[test]
    fn remove_bg_v3_handles_degenerate_bounds_extreme_tolerances_and_ai_refinement() {
        let img = RawImage::new(8, 8, vec![0xFFF0_F0F0u32; 64].into_boxed_slice());
        // Empty & disjoint crops return empty default mask without panicking.
        assert!(compute_bg_remove_mask(&img, Rect::new(0, 0, 0, 0), 32).alpha.is_empty());
        assert!(compute_bg_remove_mask(&img, Rect::new(50, 50, 10, 10), 32).alpha.is_empty());

        // 1×1, 1×8, 8×1 strips and extreme tolerances `0` and `255`.
        let m_1x1 = compute_bg_remove_mask(&img, Rect::new(2, 2, 1, 1), 0);
        assert_eq!(m_1x1.alpha, vec![0u8]);
        let m_strip = compute_bg_remove_mask(&img, Rect::new(0, 0, 8, 1), 255);
        assert_eq!(m_strip.alpha.len(), 8);

        // Negative OOB rect passed to `apply_bg_remove_at` never panics.
        assert_eq!(
            apply_bg_remove_at(&img, Rect::new(-4, -4, 8, 8), &m_strip, 0, 0, BgRemoveMode::Transparent),
            0
        );
    }

    #[test]
    fn cbcr_chroma_key_removes_unevenly_lit_green_screen_and_preserves_subject() {
        let w = 24usize;
        let h = 24usize;
        let mut px = vec![0xFF20_C820u32; w * h]; // bright green screen
        // Right half of backdrop is shaded darker green (different Y, similar CbCr).
        for y in 0..h {
            for x in 12..w {
                px[y * w + x] = 0xFF14_8214;
            }
        }
        // Red subject in center [7..17, 7..17].
        for y in 7..17 {
            for x in 7..17 {
                px[y * w + x] = 0xFFDC_3228;
            }
        }
        let img = RawImage::new(w as u32, h as u32, px.into_boxed_slice());
        let mask = compute_bg_remove_mask_with_algo(
            &img,
            img.full_rect(),
            40,
            NonAiBgAlgo::CbCrChromaKey,
        );
        assert_eq!(mask.alpha[2 * w + 2], 0, "bright green corner must be transparent");
        assert_eq!(mask.alpha[2 * w + 21], 0, "shaded green corner must also key out");
        assert_eq!(mask.alpha[12 * w + 12], 255, "red subject center must remain opaque");
    }

    #[test]
    fn rgb_soft_threshold_feathers_edges_and_removes_inner_holes() {
        let w = 24usize;
        let h = 24usize;
        let mut px = vec![0xFFFF_FFFFu32; w * h]; // pure white background
        // Dark blue ring [5..19, 5..19] with white inner hole [9..15, 9..15].
        for y in 5..19 {
            for x in 5..19 {
                let in_hole = (9..15).contains(&x) && (9..15).contains(&y);
                if !in_hole {
                    px[y * w + x] = 0xFF18_3080;
                }
            }
        }
        // Anti-aliased soft transition pixel along outer border (Euclidean dist ~43 from white).
        px[12 * w + 4] = 0xFFE6_E6E6;
        let img = RawImage::new(w as u32, h as u32, px.into_boxed_slice());
        let mask = compute_bg_remove_mask_with_algo(
            &img,
            img.full_rect(),
            32,
            NonAiBgAlgo::RgbSoftThreshold,
        );
        assert_eq!(mask.alpha[w + 1], 0, "outer white bg must be transparent");
        assert_eq!(mask.alpha[12 * w + 12], 0, "inner white hole must be transparent");
        assert_eq!(mask.alpha[7 * w + 7], 255, "solid ring pixel must be opaque");
        let aa = mask.alpha[12 * w + 4];
        assert!(aa > 0 && aa < 255, "AA boundary pixel should have soft alpha, got {aa}");
    }

    #[test]
    fn box_blur_fixed_point_reciprocal_is_exact() {
        for r in 1..=20u32 {
            let k = 2 * r + 1;
            let inv = (1u32 << 20).div_ceil(k);
            for s in 0..=(255 * k) {
                assert_eq!((s * inv) >> 20, s / k, "mismatch for k={k}, s={s}");
            }
        }
    }
}

