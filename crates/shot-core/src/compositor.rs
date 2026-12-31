//! Single-Buffer + Banded Dirty-Rect Compositor.
//!
//! Computes dimmed background, crisp selection frame, 8 resize handles, and the
//! floating vector toolbar on-the-fly inside a bounded ~512 KB scratch strip.

use crate::state::ResizeHandle;
use crate::toolbar;
use crate::{AppState, RawImage, Rect};

const BORDER_ACCENT: u32 = 0xFF38_BDF8;
const HANDLE_FILL: u32 = 0xFFFF_FFFF;
const HANDLE_BORDER: u32 = 0xFF0E_7490;
const HANDLE_HALF: i32 = 3;

/// Dims an opaque BGRA8888 pixel by 50% using pure integer bit-shift (zero float/div).
#[inline]
pub const fn dim_pixel(px: u32) -> u32 {
    ((px >> 1) & 0x007F_7F7F) | 0xFF00_0000
}

/// Composites `band` (in local image coordinates) into `scratch`.
///
/// `scratch.len()` must be at least `(band.w as usize) * (band.h as usize)`.
pub fn composite_band(bg: &RawImage, state: &AppState, band: Rect, scratch: &mut [u32]) {
    if band.is_empty() {
        return;
    }
    let bw = band.w as usize;
    let bh = band.h as usize;
    if scratch.len() < bw * bh {
        return;
    }

    let bg_stride = bg.width as usize;
    let sel = state.selection;

    // 1. Base pass: copy from single `bg` buffer, dimming everything outside `sel`.
    for row in 0..bh {
        let sy = band.y + row as i32;
        if sy < 0 || sy as u32 >= bg.height {
            continue;
        }
        let src_row_off = (sy as usize) * bg_stride;
        let dst_row_off = row * bw;

        let in_sel_y = match sel {
            Some(s) => sy >= s.y && sy < s.y + s.h as i32,
            None => false,
        };

        if !in_sel_y {
            // Fast path: entire scanline is dimmed.
            for col in 0..bw {
                let sx = band.x + col as i32;
                if sx >= 0 && (sx as u32) < bg.width {
                    scratch[dst_row_off + col] = dim_pixel(bg.pixels[src_row_off + sx as usize]);
                }
            }
        } else if let Some(s) = sel {
            let sx1 = s.x;
            let sx2 = s.x + s.w as i32;
            for col in 0..bw {
                let sx = band.x + col as i32;
                if sx >= 0 && (sx as u32) < bg.width {
                    let px = bg.pixels[src_row_off + sx as usize];
                    scratch[dst_row_off + col] = if sx >= sx1 && sx < sx2 {
                        px | 0xFF00_0000
                    } else {
                        dim_pixel(px)
                    };
                }
            }
        }
    }

    // 2. Selection border + 8 resize handles + floating toolbar.
    if let Some(s) = sel {
        if !s.is_empty() {
            draw_selection_border(scratch, band, s);
            draw_handles(scratch, band, s);
            if !state.is_creating() {
                toolbar::render_toolbar_band(
                    scratch,
                    band,
                    s,
                    bg.width,
                    bg.height,
                    state.hovered_button,
                );
            }
        }
    }
}

#[inline]
fn put_px(scratch: &mut [u32], band: Rect, x: i32, y: i32, color: u32) {
    if x < band.x || y < band.y {
        return;
    }
    let lx = (x - band.x) as u32;
    let ly = (y - band.y) as u32;
    if lx < band.w && ly < band.h {
        scratch[(ly as usize) * (band.w as usize) + (lx as usize)] = color;
    }
}

fn draw_selection_border(scratch: &mut [u32], band: Rect, s: Rect) {
    let x1 = s.x;
    let y1 = s.y;
    let x2 = s.x + s.w as i32 - 1;
    let y2 = s.y + s.h as i32 - 1;

    let clip_x1 = x1.max(band.x);
    let clip_x2 = x2.min(band.x + band.w as i32 - 1);
    if clip_x1 <= clip_x2 {
        for x in clip_x1..=clip_x2 {
            put_px(scratch, band, x, y1, BORDER_ACCENT);
            put_px(scratch, band, x, y2, BORDER_ACCENT);
        }
    }

    let clip_y1 = y1.max(band.y);
    let clip_y2 = y2.min(band.y + band.h as i32 - 1);
    if clip_y1 <= clip_y2 {
        for y in clip_y1..=clip_y2 {
            put_px(scratch, band, x1, y, BORDER_ACCENT);
            put_px(scratch, band, x2, y, BORDER_ACCENT);
        }
    }
}

fn draw_handles(scratch: &mut [u32], band: Rect, s: Rect) {
    for handle in ResizeHandle::ALL {
        let (hx, hy) = handle.anchor_point(s);
        let hr = Rect::new(
            hx - HANDLE_HALF,
            hy - HANDLE_HALF,
            (HANDLE_HALF * 2 + 1) as u32,
            (HANDLE_HALF * 2 + 1) as u32,
        );
        if hr.intersect(band).is_none() {
            continue;
        }
        let x1 = hr.x;
        let y1 = hr.y;
        let x2 = hr.x + hr.w as i32 - 1;
        let y2 = hr.y + hr.h as i32 - 1;
        for y in y1..=y2 {
            for x in x1..=x2 {
                let is_edge = x == x1 || x == x2 || y == y1 || y == y2;
                let color = if is_edge { HANDLE_BORDER } else { HANDLE_FILL };
                put_px(scratch, band, x, y, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn dim_pixel_halves_each_rgb_channel() {
        assert_eq!(dim_pixel(0xFF80_4020), 0xFF40_2010);
        assert_eq!(dim_pixel(0x00FF_FE02), 0xFF7F_7F01);
    }

    #[test]
    fn compositor_preserves_selection_and_dims_outside() {
        let bg = RawImage::new(400, 300, vec![0xFF80_6040u32; 400 * 300].into_boxed_slice());
        let mut state = AppState::default();
        state.selection = Some(Rect::new(100, 80, 100, 80));

        let band = Rect::new(0, 0, 400, 300);
        let mut scratch = vec![0u32; 400 * 300];
        composite_band(&bg, &state, band, &mut scratch);

        // Outside selection -> dimmed.
        assert_eq!(scratch[0], 0xFF40_3020);
        // Interior of selection (away from border/handles/toolbar) -> undimmed.
        assert_eq!(scratch[120 * 400 + 150], 0xFF80_6040);
        // Top border pixel (away from Top midpoint handle at x=150) -> accent color.
        assert_eq!(scratch[80 * 400 + 120], BORDER_ACCENT);
    }
}

