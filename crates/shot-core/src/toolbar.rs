//! Minimal floating vector toolbar (pure math, zero bitmaps or font dependencies).

use crate::{OverlayAction, Rect};

/// Toolbar action buttons available in Phase 2.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarButton {
    Save = 0,
    Copy = 1,
    Pin = 2,
    Cancel = 3,
}

impl ToolbarButton {
    pub const ALL: [Self; 4] = [Self::Save, Self::Copy, Self::Pin, Self::Cancel];

    #[inline]
    pub const fn to_action(self, selection: Rect) -> OverlayAction {
        match self {
            Self::Save => OverlayAction::Save(selection),
            Self::Copy => OverlayAction::Copy(selection),
            Self::Pin => OverlayAction::Pin(selection),
            Self::Cancel => OverlayAction::Cancel,
        }
    }
}

const BTN_SIZE: u32 = 28;
const BTN_GAP: u32 = 6;
const PAD_X: u32 = 8;
const PAD_Y: u32 = 6;
const MARGIN: i32 = 10;

const BG_COLOR: u32 = 0xFF20_2228;
const BORDER_COLOR: u32 = 0xFF45_4A56;
const HOVER_COLOR: u32 = 0xFF3A_404E;
const ICON_COLOR: u32 = 0xFFF2_F4F8;
const CANCEL_COLOR: u32 = 0xFFFF_6B6B;
const SAVE_COLOR: u32 = 0xFF52_E08A;

/// Computes the toolbar bounding rectangle positioned near `selection`, clamped inside screen bounds.
#[must_use]
pub fn toolbar_rect(selection: Rect, screen_w: u32, screen_h: u32) -> Rect {
    let count = ToolbarButton::ALL.len() as u32;
    let w = PAD_X * 2 + count * BTN_SIZE + (count - 1) * BTN_GAP;
    let h = PAD_Y * 2 + BTN_SIZE;

    let sel_center_x = selection.x + (selection.w as i32) / 2;
    let mut x = sel_center_x - (w as i32) / 2;
    let max_x = (screen_w as i32 - w as i32 - 4).max(0);
    if x < 4 {
        x = 4.min(max_x);
    } else if x > max_x {
        x = max_x;
    }

    // Prefer below selection; flip above if insufficient room; fallback inside bottom of selection.
    let below_y = selection.y + selection.h as i32 + MARGIN;
    let above_y = selection.y - h as i32 - MARGIN;
    let y = if below_y + h as i32 <= screen_h as i32 - 4 {
        below_y
    } else if above_y >= 4 {
        above_y
    } else {
        (selection.y + selection.h as i32 - h as i32 - MARGIN)
            .max(4)
            .min((screen_h as i32 - h as i32 - 4).max(0))
    };

    Rect::new(x, y, w, h)
}

/// Computes the screen-space rectangle of a specific toolbar button.
#[must_use]
pub fn button_rect(bar: Rect, btn: ToolbarButton) -> Rect {
    let idx = btn as u32;
    let bx = bar.x + (PAD_X + idx * (BTN_SIZE + BTN_GAP)) as i32;
    let by = bar.y + PAD_Y as i32;
    Rect::new(bx, by, BTN_SIZE, BTN_SIZE)
}

/// Hit-tests `(x, y)` against the floating toolbar buttons.
#[must_use]
pub fn hit_test(
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    x: i32,
    y: i32,
) -> Option<ToolbarButton> {
    let bar = toolbar_rect(selection, screen_w, screen_h);
    if x < bar.x || y < bar.y || x >= bar.x + bar.w as i32 || y >= bar.y + bar.h as i32 {
        return None;
    }
    for btn in ToolbarButton::ALL {
        let r = button_rect(bar, btn);
        if x >= r.x && y >= r.y && x < r.x + r.w as i32 && y < r.y + r.h as i32 {
            return Some(btn);
        }
    }
    None
}

/// Renders the floating vector toolbar clipped strictly to `band` inside `scratch`.
pub fn render_toolbar_band(
    scratch: &mut [u32],
    band: Rect,
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    hovered: Option<ToolbarButton>,
) {
    let bar = toolbar_rect(selection, screen_w, screen_h);
    if bar.intersect(band).is_none() {
        return;
    }

    // Pill background + 1px border (clipped to band).
    fill_rect_clipped(scratch, band, bar, BG_COLOR);
    stroke_rect_clipped(scratch, band, bar, BORDER_COLOR);

    for btn in ToolbarButton::ALL {
        let r = button_rect(bar, btn);
        if r.intersect(band).is_none() {
            continue;
        }
        if hovered == Some(btn) {
            fill_rect_clipped(scratch, band, r, HOVER_COLOR);
        }
        draw_icon_clipped(scratch, band, r, btn);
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

fn fill_rect_clipped(scratch: &mut [u32], band: Rect, rect: Rect, color: u32) {
    let Some(vis) = rect.intersect(band) else {
        return;
    };
    let stride = band.w as usize;
    let start_x = (vis.x - band.x) as usize;
    let start_y = (vis.y - band.y) as usize;
    for row in 0..vis.h as usize {
        let off = (start_y + row) * stride + start_x;
        for col in 0..vis.w as usize {
            scratch[off + col] = color;
        }
    }
}

fn stroke_rect_clipped(scratch: &mut [u32], band: Rect, rect: Rect, color: u32) {
    if rect.is_empty() {
        return;
    }
    let x1 = rect.x;
    let y1 = rect.y;
    let x2 = rect.x + rect.w as i32 - 1;
    let y2 = rect.y + rect.h as i32 - 1;
    for x in x1..=x2 {
        put_px(scratch, band, x, y1, color);
        put_px(scratch, band, x, y2, color);
    }
    for y in y1..=y2 {
        put_px(scratch, band, x1, y, color);
        put_px(scratch, band, x2, y, color);
    }
}

/// Draws minimal mathematical vector icons inside a 28×28 button rect.
fn draw_icon_clipped(scratch: &mut [u32], band: Rect, r: Rect, btn: ToolbarButton) {
    let cx = r.x + (r.w as i32) / 2;
    let cy = r.y + (r.h as i32) / 2;

    match btn {
        ToolbarButton::Save => {
            // Downward arrow + tray icon (green accent).
            for dy in -6..=2 {
                put_px(scratch, band, cx, cy + dy, SAVE_COLOR);
                put_px(scratch, band, cx - 1, cy + dy, SAVE_COLOR);
            }
            for k in 0..=4 {
                put_px(scratch, band, cx - k, cy + 2 - k, SAVE_COLOR);
                put_px(scratch, band, cx + k - 1, cy + 2 - k, SAVE_COLOR);
            }
            fill_rect_clipped(scratch, band, Rect::new(cx - 6, cy + 5, 12, 2), SAVE_COLOR);
        }
        ToolbarButton::Copy => {
            // Two overlapping document outlines.
            stroke_rect_clipped(scratch, band, Rect::new(cx - 6, cy - 6, 9, 10), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx - 2, cy - 2, 9, 10), BG_COLOR);
            stroke_rect_clipped(scratch, band, Rect::new(cx - 2, cy - 2, 9, 10), ICON_COLOR);
        }
        ToolbarButton::Pin => {
            // Thumbtack head + needle.
            fill_rect_clipped(scratch, band, Rect::new(cx - 5, cy - 6, 10, 3), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx - 3, cy - 3, 6, 4), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx - 1, cy + 1, 2, 6), ICON_COLOR);
        }
        ToolbarButton::Cancel => {
            // Crisp diagonal X cross (red accent).
            for d in -5..=5 {
                put_px(scratch, band, cx + d, cy + d, CANCEL_COLOR);
                put_px(scratch, band, cx + d, cy + d + 1, CANCEL_COLOR);
                put_px(scratch, band, cx + d, cy - d, CANCEL_COLOR);
                put_px(scratch, band, cx + d, cy - d + 1, CANCEL_COLOR);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn toolbar_positions_below_selection_and_flips_at_bottom_edge() {
        let mid = Rect::new(400, 300, 200, 150);
        let bar_mid = toolbar_rect(mid, 1920, 1080);
        assert!(bar_mid.y >= mid.y + mid.h as i32);

        let bottom = Rect::new(400, 960, 200, 110);
        let bar_bottom = toolbar_rect(bottom, 1920, 1080);
        assert!(bar_bottom.y + bar_bottom.h as i32 <= bottom.y);
    }

    #[test]
    fn toolbar_hit_test_matches_each_button() {
        let sel = Rect::new(300, 200, 240, 180);
        let bar = toolbar_rect(sel, 1920, 1080);
        for btn in ToolbarButton::ALL {
            let r = button_rect(bar, btn);
            let hit = hit_test(sel, 1920, 1080, r.x + 5, r.y + 5);
            assert_eq!(hit, Some(btn));
        }
        assert_eq!(hit_test(sel, 1920, 1080, 0, 0), None);
    }

    #[test]
    fn toolbar_renders_clipped_band_without_panicking() {
        let sel = Rect::new(100, 100, 200, 120);
        let bar = toolbar_rect(sel, 1920, 1080);
        let band = Rect::new(bar.x, bar.y, bar.w, 12);
        let mut scratch = vec![0u32; (band.w as usize) * (band.h as usize)];
        render_toolbar_band(&mut scratch, band, sel, 1920, 1080, Some(ToolbarButton::Save));
        assert!(scratch.iter().any(|&p| p == BG_COLOR));
        assert!(scratch.iter().any(|&p| p == BORDER_COLOR));
    }
}

