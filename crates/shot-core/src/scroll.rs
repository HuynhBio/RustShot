//! Scrolling Screenshot Stitcher & Floating Control Bar (`#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`).
//!
//! Automatically detects sticky headers/footers (common on web pages, docs, and chat apps),
//! aligns consecutive frames via fast integer MAD overlap matching (ignoring scrollbars),
//! and stitches them into a single tall `RawImage`.

use alloc::vec::Vec;

use crate::fmt_ascii::format_u64;
use crate::raster::{
    draw_capsule_aa, draw_circle_fill_aa, draw_rounded_rect_fill_aa, draw_rounded_rect_stroke_aa,
};
use crate::toolbar::draw_ascii_5x7;
use crate::{theme, RawImage, Rect};

/// Maximum stitched output height in pixels (bounds RAM cleanly).
pub const MAX_SCROLL_HEIGHT: u32 = 16_384;

/// Floating Scroll Control Bar logical dimensions at `dpi_scale = 1.0`.
pub const SCROLL_BAR_W: u32 = 296;
pub const SCROLL_BAR_H: u32 = 34;

const COL_PILL_BG: u32 = 0xFF23_262F;
const COL_PILL_HOVER: u32 = 0xFF2E_323D;
const COL_GREEN: u32 = 0xFF22_C55E;

/// Result of pushing one captured frame into `ScrollStitcher`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StitchOutcome {
    /// First frame initialized the stitched buffer.
    Initial,
    /// Seamlessly appended `dy` newly revealed pixel rows.
    Appended(u32),
    /// Scrolled more than one viewport; appended full scrollable body.
    AppendedFallback(u32),
    /// Frame is identical to previous (bottom of scrollable area reached).
    EndOfScroll,
    /// Reached `MAX_SCROLL_HEIGHT` safety cap.
    MaxHeightReached,
}

/// Vertical overlap stitcher with automatic sticky-header and sticky-footer handling.
pub struct ScrollStitcher {
    width: u32,
    frame_h: u32,
    /// Accumulated stitched rows (header + stitched scrollable body; excludes latest sticky footer).
    body: Vec<u32>,
    body_h: u32,
    /// Latest frame's sticky footer rows (appended once at `finish()`).
    footer: Vec<u32>,
    footer_h: u32,
    /// Previous full frame (`width × frame_h`) for overlap & sticky-region detection.
    prev_frame: Vec<u32>,
    /// Reusable full-height row-mean RGB signatures (`prev_sig` cached across frames).
    prev_sig: Vec<[u8; 3]>,
    curr_sig: Vec<[u8; 3]>,
    frames_stitched: u32,
    /// Sticky header/footer heights learned across consecutive scroll steps.
    sticky_top: u32,
    sticky_bot: u32,
}

impl ScrollStitcher {
    #[must_use]
    pub fn new(width: u32, frame_h: u32) -> Self {
        Self {
            width,
            frame_h,
            body: Vec::new(),
            body_h: 0,
            footer: Vec::new(),
            footer_h: 0,
            prev_frame: Vec::new(),
            prev_sig: Vec::new(),
            curr_sig: Vec::new(),
            frames_stitched: 0,
            sticky_top: 0,
            sticky_bot: 0,
        }
    }

    /// Current total stitched height in pixels (body + latest sticky footer).
    #[inline]
    #[must_use]
    pub const fn total_height(&self) -> u32 {
        self.body_h + self.footer_h
    }

    /// Number of distinct frames incorporated so far.
    #[inline]
    #[must_use]
    pub const fn frame_count(&self) -> u32 {
        self.frames_stitched
    }

    /// Feeds the next captured BGRA8888 frame (`width × frame_h`) into the stitcher.
    pub fn push_frame(&mut self, frame: &[u32]) -> StitchOutcome {
        let w = self.width as usize;
        let h = self.frame_h as usize;
        let need = w * h;
        if w < 16 || h < 24 || frame.len() < need {
            return StitchOutcome::EndOfScroll;
        }

        if self.frames_stitched == 0 {
            let x0 = 6usize.min(w / 4);
            let x1 = w.saturating_sub(18).max(x0 + 8).min(w);
            let x_step = ((x1 - x0) / 48).max(1);
            self.body.extend_from_slice(&frame[..need]);
            self.body_h = self.frame_h;
            self.prev_frame.extend_from_slice(&frame[..need]);
            self.prev_sig.resize(h, [0u8; 3]);
            self.curr_sig.resize(h, [0u8; 3]);
            for (y, slot) in self.prev_sig.iter_mut().enumerate().take(h) {
                *slot = row_mean_rgb(frame, y, w, x0, x1, x_step);
            }
            self.frames_stitched = 1;
            return StitchOutcome::Initial;
        }

        if self.total_height() >= MAX_SCROLL_HEIGHT {
            return StitchOutcome::MaxHeightReached;
        }

        // Ignore scrollbar on right edge (18px) and thin border on left (6px).
        let x0 = 6usize.min(w / 4);
        let x1 = w.saturating_sub(18).max(x0 + 8).min(w);
        let x_step = ((x1 - x0) / 48).max(1);

        // 1. Check if entire frame is virtually identical to previous (bottom reached).
        let whole_mad = mean_row_range_mad(&self.prev_frame, frame, w, 0, h, 0, x0, x1, x_step);
        if whole_mad <= 2 {
            return StitchOutcome::EndOfScroll;
        }

        // 2. Detect static sticky header (`top_same`) and sticky footer (`bot_same`).
        let max_sticky = (h / 3).max(1);
        let mut top_same = 0usize;
        while top_same < max_sticky {
            if row_mad(&self.prev_frame, top_same, frame, top_same, w, x0, x1, x_step) <= 3 {
                top_same += 1;
            } else {
                break;
            }
        }
        let mut bot_same = 0usize;
        while bot_same < max_sticky && (top_same + bot_same + 24) < h {
            let ry = h - 1 - bot_same;
            if row_mad(&self.prev_frame, ry, frame, ry, w, x0, x1, x_step) <= 3 {
                bot_same += 1;
            } else {
                break;
            }
        }

        // Lock in sticky header/footer height on the first real scroll transition.
        if self.frames_stitched == 1 && bot_same > 0 {
            // Trim the first frame's sticky footer out of `body` and move it to `footer`.
            let keep_h = h - bot_same;
            self.footer.clear();
            self.footer.extend_from_slice(&self.body[keep_h * w..h * w]);
            self.body.truncate(keep_h * w);
            self.body_h = keep_h as u32;
            self.footer_h = bot_same as u32;
            self.sticky_bot = bot_same as u32;
        }
        if self.frames_stitched == 1 && top_same > 0 {
            self.sticky_top = top_same as u32;
        }

        let st_top = (self.sticky_top as usize).min(top_same).min(h / 3);
        let st_bot = (self.sticky_bot as usize).min(bot_same).min(h / 3);
        let scroll_top = st_top;
        let scroll_bot = h.saturating_sub(st_bot);
        if scroll_bot <= scroll_top + 20 {
            return StitchOutcome::EndOfScroll;
        }
        let scroll_h = scroll_bot - scroll_top;

        // 3. Find exact vertical scroll offset `dy` in `1..=max_dy` minimizing MAD between
        //    `prev[y]` and `curr[y - dy]` over the overlapping scrollable region.
        //    Precomputes 1 packed RGB signature per row (`O(H * samples)` once) so every single
        //    1px `dy` is screened in ~16 integer ops (zero skipped 1px text/stripe lines!), and
        //    only candidates with low signature MAD run full pixel verification (~10× faster).
        let min_overlap = (scroll_h / 6).clamp(14, 48);
        let max_dy = scroll_h.saturating_sub(min_overlap);
        let mut best_dy = 0usize;
        let mut best_mad = u32::MAX;

        // Compute only `curr_sig` into our reusable buffer; `prev_sig` is already cached!
        for (y, slot) in self.curr_sig.iter_mut().enumerate().take(h) {
            *slot = row_mean_rgb(frame, y, w, x0, x1, x_step);
        }
        let prev_sig = &self.prev_sig[scroll_top..scroll_bot];
        let curr_sig = &self.curr_sig[scroll_top..scroll_bot];

        for dy in 1..=max_dy {
            let ov = scroll_h - dy;
            if sig_range_mad(&prev_sig[dy..dy + ov], &curr_sig[..ov]) > 18 {
                continue;
            }
            let mad = mean_row_range_mad(
                &self.prev_frame,
                frame,
                w,
                scroll_top + dy,
                scroll_top + dy + ov,
                -(dy as isize),
                x0,
                x1,
                x_step,
            );
            if mad < best_mad {
                best_mad = mad;
                best_dy = dy;
                if mad == 0 {
                    break;
                }
            }
        }

        let max_add = MAX_SCROLL_HEIGHT.saturating_sub(self.total_height()) as usize;
        if best_dy > 0 && best_mad <= 12 {
            self.prev_frame[..need].copy_from_slice(&frame[..need]);
            core::mem::swap(&mut self.prev_sig, &mut self.curr_sig);
            if self.footer_h > 0 {
                let fh = self.footer_h as usize;
                self.footer.clear();
                self.footer.extend_from_slice(&frame[(h - fh) * w..h * w]);
            }
            let add_rows = best_dy.min(max_add);
            let src_start = scroll_bot - best_dy;
            let src_end = src_start + add_rows;
            self.body.extend_from_slice(&frame[src_start * w..src_end * w]);
            self.body_h += add_rows as u32;
            self.frames_stitched += 1;
            StitchOutcome::Appended(add_rows as u32)
        } else {
            // Guard against accidental upward scroll in manual mode (1px exact via row signatures).
            for up_dy in 1..=max_dy {
                let ov = scroll_h - up_dy;
                if sig_range_mad(&prev_sig[..ov], &curr_sig[up_dy..up_dy + ov]) > 18 {
                    continue;
                }
                let up_mad = mean_row_range_mad(
                    &self.prev_frame,
                    frame,
                    w,
                    scroll_top,
                    scroll_top + ov,
                    up_dy as isize,
                    x0,
                    x1,
                    x_step,
                );
                if up_mad <= 12 {
                    return StitchOutcome::EndOfScroll;
                }
            }

            // Large downward jump (> 1 page): append full scrollable zone.
            self.prev_frame[..need].copy_from_slice(&frame[..need]);
            core::mem::swap(&mut self.prev_sig, &mut self.curr_sig);
            if self.footer_h > 0 {
                let fh = self.footer_h as usize;
                self.footer.clear();
                self.footer.extend_from_slice(&frame[(h - fh) * w..h * w]);
            }
            let add_rows = scroll_h.min(max_add);
            let src_end = scroll_top + add_rows;
            self.body.extend_from_slice(&frame[scroll_top * w..src_end * w]);
            self.body_h += add_rows as u32;
            self.frames_stitched += 1;
            StitchOutcome::AppendedFallback(add_rows as u32)
        }
    }

    /// Consumes the stitcher and produces the final tall `RawImage` (body + sticky footer).
    #[must_use]
    pub fn finish(mut self) -> RawImage {
        if self.footer_h > 0 {
            self.body.extend_from_slice(&self.footer);
            self.body_h += self.footer_h;
        }
        RawImage::new(self.width, self.body_h, self.body.into_boxed_slice())
    }
}

#[inline]
fn row_mean_rgb(img: &[u32], y: usize, w: usize, x0: usize, x1: usize, x_step: usize) -> [u8; 3] {
    let row = y * w;
    let mut sr = 0u32;
    let mut sg = 0u32;
    let mut sb = 0u32;
    let mut cnt = 0u32;
    let mut x = x0;
    while x < x1 {
        let p = img[row + x];
        sr += (p >> 16) & 0xFF;
        sg += (p >> 8) & 0xFF;
        sb += p & 0xFF;
        cnt += 1;
        x += x_step;
    }
    if let Some(r) = sr.checked_div(cnt) {
        [r as u8, (sg / cnt) as u8, (sb / cnt) as u8]
    } else {
        [0, 0, 0]
    }
}

#[inline]
fn sig_range_mad(a: &[[u8; 3]], b: &[[u8; 3]]) -> u32 {
    let span = a.len().min(b.len());
    if span == 0 {
        return 255;
    }
    let y_step = (span / 16).max(1);
    let mut sum = 0u32;
    let mut cnt = 0u32;
    let mut i = 0usize;
    while i < span {
        let sa = a[i];
        let sb = b[i];
        sum += u32::from(sa[0].abs_diff(sb[0]))
            + u32::from(sa[1].abs_diff(sb[1]))
            + u32::from(sa[2].abs_diff(sb[2]));
        cnt += 1;
        i += y_step;
    }
    sum.checked_div(cnt * 3).unwrap_or(255)
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn row_mad(
    a: &[u32],
    ay: usize,
    b: &[u32],
    by: usize,
    w: usize,
    x0: usize,
    x1: usize,
    x_step: usize,
) -> u32 {
    let ra = ay * w;
    let rb = by * w;
    let mut sum = 0u32;
    let mut cnt = 0u32;
    let mut x = x0;
    while x < x1 {
        let pa = a[ra + x];
        let pb = b[rb + x];
        let dr = ((pa >> 16) & 0xFF).abs_diff((pb >> 16) & 0xFF);
        let dg = ((pa >> 8) & 0xFF).abs_diff((pb >> 8) & 0xFF);
        let db = (pa & 0xFF).abs_diff(pb & 0xFF);
        sum = sum.saturating_add(dr + dg + db);
        cnt += 1;
        x += x_step;
    }
    if cnt == 0 { 0 } else { sum / (cnt * 3) }
}

#[allow(clippy::too_many_arguments)]
fn mean_row_range_mad(
    a: &[u32],
    b: &[u32],
    w: usize,
    a_y0: usize,
    a_y1: usize,
    b_delta: isize,
    x0: usize,
    x1: usize,
    x_step: usize,
) -> u32 {
    let span = a_y1.saturating_sub(a_y0);
    if span == 0 {
        return 255;
    }
    let y_step = (span / 16).max(1);
    let mut sum = 0u32;
    let mut cnt = 0u32;
    let mut ay = a_y0;
    while ay < a_y1 {
        let by = (ay as isize + b_delta) as usize;
        sum = sum.saturating_add(row_mad(a, ay, b, by, w, x0, x1, x_step));
        cnt += 1;
        ay += y_step;
    }
    sum.checked_div(cnt).unwrap_or(255)
}

/// Hit targets on the compact Floating Scroll Control Bar (`296×34`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollBarHit {
    Drag,
    SetAuto,
    SetManual,
    Save,
    Cancel,
}

/// Live UI state of the Floating Scroll Control Bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollBarState {
    pub auto_scroll: bool,
    pub total_height: u32,
    pub frames: u32,
    pub hovered: Option<ScrollBarHit>,
}

impl ScrollBarState {
    #[must_use]
    pub const fn new(auto_scroll: bool, initial_h: u32) -> Self {
        Self {
            auto_scroll,
            total_height: initial_h,
            frames: 1,
            hovered: None,
        }
    }

    #[must_use]
    pub const fn hit_test(x: i32, y: i32) -> ScrollBarHit {
        if y < 4 || y >= 30 {
            return ScrollBarHit::Drag;
        }
        if x >= 90 && x < 136 {
            ScrollBarHit::SetAuto
        } else if x >= 140 && x < 194 {
            ScrollBarHit::SetManual
        } else if x >= 200 && x < 256 {
            ScrollBarHit::Save
        } else if x >= 262 && x < 290 {
            ScrollBarHit::Cancel
        } else {
            ScrollBarHit::Drag
        }
    }

    pub fn handle_mouse_move(&mut self, x: i32, y: i32) -> bool {
        let hit = Self::hit_test(x, y);
        let next = if hit == ScrollBarHit::Drag {
            None
        } else {
            Some(hit)
        };
        if next != self.hovered {
            self.hovered = next;
            true
        } else {
            false
        }
    }
}

/// Computes ideal screen coordinates for the Scroll Control Bar strictly outside `region`.
#[must_use]
pub fn scroll_bar_position(region: Rect, desktop: Rect) -> (i32, i32) {
    let bw = SCROLL_BAR_W as i32;
    let bh = SCROLL_BAR_H as i32;
    let cx = region.x + (region.w as i32) / 2;
    let min_x = desktop.x + 8;
    let max_x = (desktop.x + desktop.w as i32 - bw - 8).max(min_x);
    let x = (cx - bw / 2).clamp(min_x, max_x);

    let below_y = region.y + region.h as i32 + 10;
    let above_y = region.y - bh - 10;
    let y = if below_y + bh <= desktop.y + desktop.h as i32 - 8 {
        below_y
    } else if above_y >= desktop.y + 8 {
        above_y
    } else {
        (desktop.y + desktop.h as i32 - bh - 8).max(desktop.y + 8)
    };
    (x, y)
}

/// Renders the `248×34` Floating Scroll Control Bar into BGRA8888 `buf`.
pub fn render_scroll_bar(buf: &mut [u32], state: &ScrollBarState) {
    let w = SCROLL_BAR_W;
    let h = SCROLL_BAR_H;
    let band = Rect::new(0, 0, w, h);
    let need = (w as usize) * (h as usize);
    if buf.len() < need {
        return;
    }
    for px in buf[..need].iter_mut() {
        *px = 0xFF18_1A1F;
    }

    draw_rounded_rect_fill_aa(buf, band, 0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0, 8.0, theme::SURFACE_BG);
    draw_rounded_rect_stroke_aa(
        buf,
        band,
        0.5,
        0.5,
        w as f32 - 1.0,
        h as f32 - 1.0,
        8.0,
        0.6,
        theme::SURFACE_BORDER,
    );

    // 1. Status dot + live stitched height (`e.g. 2480PX`).
    let dot_col = if state.auto_scroll {
        theme::ACCENT_ORANGE
    } else {
        COL_GREEN
    };
    draw_circle_fill_aa(buf, band, 16.0, 17.0, 4.0, dot_col);

    let mut num_buf = [0u8; 20];
    let digits = format_u64(state.total_height as u64, &mut num_buf);
    let mut lbl = [b' '; 10];
    let dlen = digits.len().min(6);
    lbl[..dlen].copy_from_slice(&digits[..dlen]);
    lbl[dlen] = b'P';
    lbl[dlen + 1] = b'X';
    draw_ascii_5x7(buf, band, 28, 13, &lbl[..dlen + 2], theme::WHITE);

    // 2. Explicit AUTO pill (`x = 90..136`) and MANUAL pill (`x = 140..194`).
    let auto_bg = if state.auto_scroll {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(ScrollBarHit::SetAuto) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let auto_fg = if state.auto_scroll {
        theme::ACCENT_ORANGE
    } else {
        theme::ICON_DEFAULT
    };
    draw_rounded_rect_fill_aa(buf, band, 90.0, 5.0, 46.0, 24.0, 6.0, auto_bg);
    if state.auto_scroll {
        draw_rounded_rect_stroke_aa(buf, band, 90.0, 5.0, 46.0, 24.0, 6.0, 0.6, theme::ACCENT_ORANGE);
    }
    draw_ascii_5x7(buf, band, 101, 13, b"AUTO", auto_fg);

    let man_active = !state.auto_scroll;
    let man_bg = if man_active {
        0x2622_C55E
    } else if state.hovered == Some(ScrollBarHit::SetManual) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let man_fg = if man_active {
        COL_GREEN
    } else {
        theme::ICON_DEFAULT
    };
    draw_rounded_rect_fill_aa(buf, band, 140.0, 5.0, 54.0, 24.0, 6.0, man_bg);
    if man_active {
        draw_rounded_rect_stroke_aa(buf, band, 140.0, 5.0, 54.0, 24.0, 6.0, 0.6, COL_GREEN);
    }
    draw_ascii_5x7(buf, band, 149, 13, b"MANUAL", man_fg);

    // 3. Orange SAVE CTA (`x = 200..256`).
    let save_bg = if state.hovered == Some(ScrollBarHit::Save) {
        0xFFF9_7316
    } else {
        theme::ACCENT_ORANGE
    };
    draw_rounded_rect_fill_aa(buf, band, 200.0, 5.0, 56.0, 24.0, 6.0, save_bg);
    draw_ascii_5x7(buf, band, 216, 13, b"SAVE", theme::WHITE);

    // 4. Cancel `×` (`x = 262..290`).
    let x_bg = if state.hovered == Some(ScrollBarHit::Cancel) {
        theme::CLOSE_HOVER_BG
    } else {
        COL_PILL_BG
    };
    let x_fg = if state.hovered == Some(ScrollBarHit::Cancel) {
        theme::CLOSE_HOVER_ICON
    } else {
        theme::ICON_DEFAULT
    };
    draw_rounded_rect_fill_aa(buf, band, 262.0, 5.0, 28.0, 24.0, 6.0, x_bg);
    draw_capsule_aa(buf, band, 272.0, 13.0, 280.0, 21.0, 0.85, x_fg);
    draw_capsule_aa(buf, band, 280.0, 13.0, 272.0, 21.0, 0.85, x_fg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Builds a synthetic scrolling page (`w × total_h`) with unique colored bands per row.
    fn make_page(w: u32, total_h: u32) -> Vec<u32> {
        let mut p = vec![0u32; (w as usize) * (total_h as usize)];
        for y in 0..total_h {
            let r = (y * 17) % 230 + 15;
            let g = (y * 43 + 70) % 230 + 15;
            let b = (y * 91 + 130) % 230 + 15;
            let col = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            let row = (y as usize) * (w as usize);
            p[row..row + w as usize].fill(col);
        }
        p
    }

    #[test]
    fn scroll_stitcher_aligns_overlapping_frames_and_detects_end() {
        let (w, fh) = (200u32, 120u32);
        let page = make_page(w, 260);
        let slice = |y0: u32| -> &[u32] {
            &page[(y0 as usize * w as usize)..((y0 + fh) as usize * w as usize)]
        };

        let mut st = ScrollStitcher::new(w, fh);
        assert_eq!(st.push_frame(slice(0)), StitchOutcome::Initial);
        assert_eq!(st.push_frame(slice(50)), StitchOutcome::Appended(50));
        assert_eq!(st.push_frame(slice(110)), StitchOutcome::Appended(60));
        assert_eq!(st.push_frame(slice(110)), StitchOutcome::EndOfScroll);
        assert_eq!(st.total_height(), 230);

        let img = st.finish();
        assert_eq!(img.width, w);
        assert_eq!(img.height, 230);
        assert_eq!(&img.pixels[..], &page[..(230 * w as usize)]);
    }

    #[test]
    fn scroll_stitcher_preserves_sticky_header_and_footer_once() {
        let (w, fh) = (200u32, 140u32);
        let body_page = make_page(w, 300);
        let make_view = |scroll_y: u32| -> Vec<u32> {
            let mut v = vec![0u32; (w * fh) as usize];
            // 20px sticky top header
            for y in 0..20 {
                let r = (y as usize) * (w as usize);
                v[r..r + w as usize].fill(0xFF18_1A1F);
            }
            // 100px scrollable middle body
            for y in 0..100 {
                let dst = ((y + 20) as usize) * (w as usize);
                let src = ((scroll_y + y) as usize) * (w as usize);
                v[dst..dst + w as usize].copy_from_slice(&body_page[src..src + w as usize]);
            }
            // 20px sticky bottom footer
            for y in 120..140 {
                let r = (y as usize) * (w as usize);
                v[r..r + w as usize].fill(0xFF28_2C34);
            }
            v
        };

        let mut st = ScrollStitcher::new(w, fh);
        assert_eq!(st.push_frame(&make_view(0)), StitchOutcome::Initial);
        assert_eq!(st.push_frame(&make_view(50)), StitchOutcome::Appended(50));
        assert_eq!(st.push_frame(&make_view(100)), StitchOutcome::Appended(50));
        let img = st.finish();
        // 20 (header) + 100 + 50 + 50 (body) + 20 (footer) = 240px!
        assert_eq!(img.height, 240);
        assert_eq!(img.pixels[0], 0xFF18_1A1F); // Header at top
        assert_eq!(img.pixels[(239 * w) as usize], 0xFF28_2C34); // Footer at bottom
    }

    #[test]
    fn scroll_stitcher_ignores_upward_manual_wobble_and_hits_auto_manual() {
        let (w, fh) = (200u32, 120u32);
        let page = make_page(w, 260);
        let slice = |y0: u32| -> &[u32] {
            &page[(y0 as usize * w as usize)..((y0 + fh) as usize * w as usize)]
        };
        let mut st = ScrollStitcher::new(w, fh);
        assert_eq!(st.push_frame(slice(0)), StitchOutcome::Initial);
        assert_eq!(st.push_frame(slice(50)), StitchOutcome::Appended(50));
        // Accidental upward scroll (back to y=20) must be ignored cleanly without duplicating rows.
        assert_eq!(st.push_frame(slice(20)), StitchOutcome::EndOfScroll);
        assert_eq!(st.total_height(), 170);
        // Continuing downward resumes seamlessly.
        assert_eq!(st.push_frame(slice(100)), StitchOutcome::Appended(50));
        assert_eq!(st.total_height(), 220);

        assert_eq!(ScrollBarState::hit_test(110, 16), ScrollBarHit::SetAuto);
        assert_eq!(ScrollBarState::hit_test(165, 16), ScrollBarHit::SetManual);
        assert_eq!(ScrollBarState::hit_test(225, 16), ScrollBarHit::Save);
        assert_eq!(ScrollBarState::hit_test(275, 16), ScrollBarHit::Cancel);
    }
}

