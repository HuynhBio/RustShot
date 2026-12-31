//! Integer-only Pixelate & Box Blur filters operating strictly on `DirtyRect` bands.
//!
//! Zero floating-point math, zero full-framebuffer cloning (`#![no_std]` + `alloc`).

use alloc::vec;

use crate::{Rect, SCRATCH_BUF_PIXELS};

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
}

