//! Minimal floating vector toolbar & right-click Color Wheel (pure math, zero bitmaps/fonts).

use crate::{OverlayAction, Rect, ToolKind};

/// All toolbar buttons (Row 1: drawing tools, Row 2: history + output actions).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarButton {
    Select = 0,
    Pencil = 1,
    Line = 2,
    Arrow = 3,
    Marker = 4,
    RectOutline = 5,
    RectFilled = 6,
    Circle = 7,
    Pixelate = 8,
    Blur = 9,
    Counter = 10,
    Text = 11,
    Undo = 12,
    Redo = 13,
    Save = 14,
    Copy = 15,
    Pin = 16,
    Cancel = 17,
}

impl ToolbarButton {
    pub const ROW1: [Self; 12] = [
        Self::Select,
        Self::Pencil,
        Self::Line,
        Self::Arrow,
        Self::Marker,
        Self::RectOutline,
        Self::RectFilled,
        Self::Circle,
        Self::Pixelate,
        Self::Blur,
        Self::Counter,
        Self::Text,
    ];

    pub const ROW2: [Self; 6] = [
        Self::Undo,
        Self::Redo,
        Self::Save,
        Self::Copy,
        Self::Pin,
        Self::Cancel,
    ];

    pub const ALL: [Self; 18] = [
        Self::Select,
        Self::Pencil,
        Self::Line,
        Self::Arrow,
        Self::Marker,
        Self::RectOutline,
        Self::RectFilled,
        Self::Circle,
        Self::Pixelate,
        Self::Blur,
        Self::Counter,
        Self::Text,
        Self::Undo,
        Self::Redo,
        Self::Save,
        Self::Copy,
        Self::Pin,
        Self::Cancel,
    ];

    #[inline]
    pub const fn as_tool(self) -> Option<ToolKind> {
        match self {
            Self::Select => Some(ToolKind::Select),
            Self::Pencil => Some(ToolKind::Pencil),
            Self::Line => Some(ToolKind::Line),
            Self::Arrow => Some(ToolKind::Arrow),
            Self::Marker => Some(ToolKind::Marker),
            Self::RectOutline => Some(ToolKind::RectOutline),
            Self::RectFilled => Some(ToolKind::RectFilled),
            Self::Circle => Some(ToolKind::Circle),
            Self::Pixelate => Some(ToolKind::Pixelate),
            Self::Blur => Some(ToolKind::Blur),
            Self::Counter => Some(ToolKind::Counter),
            Self::Text => Some(ToolKind::Text),
            _ => None,
        }
    }

    #[inline]
    pub const fn to_action(self, selection: Rect) -> Option<OverlayAction> {
        match self {
            Self::Save => Some(OverlayAction::Save(selection)),
            Self::Copy => Some(OverlayAction::Copy(selection)),
            Self::Pin => Some(OverlayAction::Pin(selection)),
            Self::Cancel => Some(OverlayAction::Cancel),
            _ => None,
        }
    }
}

/// 12-color palette displayed in the right-click Color Wheel popup (ARGB8888).
pub const WHEEL_COLORS: [u32; 12] = [
    0xFFFF_3B30, // Red
    0xFFFF_9500, // Orange
    0xFFFF_CC00, // Yellow
    0xFF34_C759, // Green
    0xFF00_C7BE, // Teal
    0xFF38_BDF8, // Sky
    0xFF00_7AFF, // Blue
    0xFF58_56D6, // Indigo
    0xFFAF_52DE, // Purple
    0xFFFF_2D55, // Pink
    0xFFFF_FFFF, // White
    0xFF11_1111, // Black
];

/// Precomputed integer unit-circle offsets (radius ~42 px) for 12 swatches around wheel center.
const WHEEL_OFFSETS: [(i32, i32); 12] = [
    (0, -42),
    (21, -36),
    (36, -21),
    (42, 0),
    (36, 21),
    (21, 36),
    (0, 42),
    (-21, 36),
    (-36, 21),
    (-42, 0),
    (-36, -21),
    (-21, -36),
];

const WHEEL_RADIUS: i32 = 58;
const SWATCH_RADIUS: i32 = 10;

const BTN_SIZE: u32 = 24;
const BTN_GAP: u32 = 4;
const PAD_X: u32 = 6;
const PAD_Y: u32 = 5;
const MARGIN: i32 = 10;

const BG_COLOR: u32 = 0xFF20_2228;
const BORDER_COLOR: u32 = 0xFF45_4A56;
const HOVER_COLOR: u32 = 0xFF3A_404E;
const ACTIVE_COLOR: u32 = 0xFF25_63EB;
const ICON_COLOR: u32 = 0xFFF2_F4F8;
const CANCEL_COLOR: u32 = 0xFFFF_6B6B;
const SAVE_COLOR: u32 = 0xFF52_E08A;

/// Computes the 2-row toolbar bounding rectangle positioned near `selection`.
#[must_use]
pub fn toolbar_rect(selection: Rect, screen_w: u32, screen_h: u32) -> Rect {
    let cols = ToolbarButton::ROW1.len() as u32;
    let w = PAD_X * 2 + cols * BTN_SIZE + (cols - 1) * BTN_GAP;
    let h = PAD_Y * 2 + BTN_SIZE * 2 + BTN_GAP;

    let sel_center_x = selection.x + (selection.w as i32) / 2;
    let mut x = sel_center_x - (w as i32) / 2;
    let max_x = (screen_w as i32 - w as i32 - 4).max(0);
    if x < 4 {
        x = 4.min(max_x);
    } else if x > max_x {
        x = max_x;
    }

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
    if idx < 12 {
        let bx = bar.x + (PAD_X + idx * (BTN_SIZE + BTN_GAP)) as i32;
        let by = bar.y + PAD_Y as i32;
        Rect::new(bx, by, BTN_SIZE, BTN_SIZE)
    } else {
        let r2_idx = idx - 12;
        let r2_count = ToolbarButton::ROW2.len() as u32;
        let r2_w = r2_count * BTN_SIZE + (r2_count - 1) * BTN_GAP;
        let r2_start_x = bar.x + ((bar.w.saturating_sub(r2_w)) / 2) as i32;
        let bx = r2_start_x + (r2_idx * (BTN_SIZE + BTN_GAP)) as i32;
        let by = bar.y + (PAD_Y + BTN_SIZE + BTN_GAP) as i32;
        Rect::new(bx, by, BTN_SIZE, BTN_SIZE)
    }
}

/// Hit-tests `(x, y)` against all visible floating toolbar buttons (unmasked).
#[must_use]
pub fn hit_test(
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    x: i32,
    y: i32,
) -> Option<ToolbarButton> {
    hit_test_masked(selection, screen_w, screen_h, x, y, 0)
}

/// Hit-tests `(x, y)` against visible floating toolbar buttons, skipping bits set in `hidden_mask`.
#[must_use]
pub fn hit_test_masked(
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    x: i32,
    y: i32,
    hidden_mask: u32,
) -> Option<ToolbarButton> {
    let bar = toolbar_rect(selection, screen_w, screen_h);
    if x < bar.x || y < bar.y || x >= bar.x + bar.w as i32 || y >= bar.y + bar.h as i32 {
        return None;
    }
    for btn in ToolbarButton::ALL {
        if (hidden_mask & (1u32 << (btn as u32))) != 0 {
            continue;
        }
        let r = button_rect(bar, btn);
        if x >= r.x && y >= r.y && x < r.x + r.w as i32 && y < r.y + r.h as i32 {
            return Some(btn);
        }
    }
    None
}

/// Bounding rectangle of the Color Wheel popup centered at `(cx, cy)`.
#[must_use]
pub fn color_wheel_rect(cx: i32, cy: i32) -> Rect {
    Rect::new(
        cx - WHEEL_RADIUS - 2,
        cy - WHEEL_RADIUS - 2,
        ((WHEEL_RADIUS + 2) * 2 + 1) as u32,
        ((WHEEL_RADIUS + 2) * 2 + 1) as u32,
    )
}

/// Hit-tests `(x, y)` against the 12 color wheel swatches centered at `(cx, cy)`.
#[must_use]
pub fn color_wheel_hit_test(cx: i32, cy: i32, x: i32, y: i32) -> Option<u32> {
    let r2 = (SWATCH_RADIUS + 2) * (SWATCH_RADIUS + 2);
    for (i, &(ox, oy)) in WHEEL_OFFSETS.iter().enumerate() {
        let dx = x - (cx + ox);
        let dy = y - (cy + oy);
        if dx * dx + dy * dy <= r2 {
            return Some(WHEEL_COLORS[i]);
        }
    }
    None
}

/// Renders the right-click Color Wheel clipped strictly to `band`.
pub fn render_color_wheel_band(
    scratch: &mut [u32],
    band: Rect,
    cx: i32,
    cy: i32,
    active_color: u32,
) {
    if color_wheel_rect(cx, cy).intersect(band).is_none() {
        return;
    }
    fill_circle_clipped(scratch, band, cx, cy, WHEEL_RADIUS, BG_COLOR);
    fill_circle_clipped(scratch, band, cx, cy, 14, active_color | 0xFF00_0000);
    for (i, &(ox, oy)) in WHEEL_OFFSETS.iter().enumerate() {
        let sx = cx + ox;
        let sy = cy + oy;
        let col = WHEEL_COLORS[i];
        if (col & 0x00FF_FFFF) == (active_color & 0x00FF_FFFF) {
            fill_circle_clipped(scratch, band, sx, sy, SWATCH_RADIUS + 2, ICON_COLOR);
        }
        fill_circle_clipped(scratch, band, sx, sy, SWATCH_RADIUS, col);
    }
}

/// Renders the floating vector toolbar clipped strictly to `band` inside `scratch`.
pub fn render_toolbar_band(
    scratch: &mut [u32],
    band: Rect,
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    active_tool: ToolKind,
    hovered: Option<ToolbarButton>,
) {
    render_toolbar_band_masked(scratch, band, selection, screen_w, screen_h, active_tool, hovered, 0);
}

/// Renders the floating vector toolbar, skipping buttons whose bit is set in `hidden_mask`.
#[allow(clippy::too_many_arguments)]
pub fn render_toolbar_band_masked(
    scratch: &mut [u32],
    band: Rect,
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    active_tool: ToolKind,
    hovered: Option<ToolbarButton>,
    hidden_mask: u32,
) {
    let bar = toolbar_rect(selection, screen_w, screen_h);
    if bar.intersect(band).is_none() {
        return;
    }

    fill_rect_clipped(scratch, band, bar, BG_COLOR);
    stroke_rect_clipped(scratch, band, bar, BORDER_COLOR);

    for btn in ToolbarButton::ALL {
        if (hidden_mask & (1u32 << (btn as u32))) != 0 {
            continue;
        }
        let r = button_rect(bar, btn);
        if r.intersect(band).is_none() {
            continue;
        }
        let is_active = btn.as_tool() == Some(active_tool);
        if is_active {
            fill_rect_clipped(scratch, band, r, ACTIVE_COLOR);
        } else if hovered == Some(btn) {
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

fn fill_circle_clipped(scratch: &mut [u32], band: Rect, cx: i32, cy: i32, r: i32, color: u32) {
    let r2 = r * r;
    let y0 = (cy - r).max(band.y);
    let y1 = (cy + r).min(band.y + band.h as i32 - 1);
    let x0 = (cx - r).max(band.x);
    let x1 = (cx + r).min(band.x + band.w as i32 - 1);
    for y in y0..=y1 {
        let dy = y - cy;
        for x in x0..=x1 {
            let dx = x - cx;
            if dx * dx + dy * dy <= r2 {
                put_px(scratch, band, x, y, color);
            }
        }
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

fn draw_icon_clipped(scratch: &mut [u32], band: Rect, r: Rect, btn: ToolbarButton) {
    let cx = r.x + (r.w as i32) / 2;
    let cy = r.y + (r.h as i32) / 2;

    match btn {
        ToolbarButton::Select => {
            // Dashed-like corner box.
            stroke_rect_clipped(scratch, band, Rect::new(cx - 5, cy - 5, 10, 10), ICON_COLOR);
        }
        ToolbarButton::Pencil => {
            for d in -4..=4 {
                put_px(scratch, band, cx + d, cy - d, ICON_COLOR);
                put_px(scratch, band, cx + d, cy - d + 1, ICON_COLOR);
            }
        }
        ToolbarButton::Line => {
            for d in -5..=5 {
                put_px(scratch, band, cx + d, cy + d, ICON_COLOR);
            }
        }
        ToolbarButton::Arrow => {
            for d in -5..=4 {
                put_px(scratch, band, cx + d, cy - d, ICON_COLOR);
            }
            for k in 0..=4 {
                put_px(scratch, band, cx + 4 - k, cy - 4, ICON_COLOR);
                put_px(scratch, band, cx + 4, cy - 4 + k, ICON_COLOR);
            }
        }
        ToolbarButton::Marker => {
            fill_rect_clipped(scratch, band, Rect::new(cx - 6, cy - 2, 12, 5), 0xFFFF_D60A);
        }
        ToolbarButton::RectOutline => {
            stroke_rect_clipped(scratch, band, Rect::new(cx - 6, cy - 4, 12, 9), ICON_COLOR);
        }
        ToolbarButton::RectFilled => {
            fill_rect_clipped(scratch, band, Rect::new(cx - 6, cy - 4, 12, 9), ICON_COLOR);
        }
        ToolbarButton::Circle => {
            for dy in -5..=5 {
                for dx in -5..=5 {
                    let d2 = dx * dx + dy * dy;
                    if (18..=28).contains(&d2) {
                        put_px(scratch, band, cx + dx, cy + dy, ICON_COLOR);
                    }
                }
            }
        }
        ToolbarButton::Pixelate => {
            fill_rect_clipped(scratch, band, Rect::new(cx - 5, cy - 5, 5, 5), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx, cy, 5, 5), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx, cy - 5, 5, 5), 0xFF88_90A0);
            fill_rect_clipped(scratch, band, Rect::new(cx - 5, cy, 5, 5), 0xFF88_90A0);
        }
        ToolbarButton::Blur => {
            fill_circle_clipped(scratch, band, cx, cy, 5, 0xFF94_A3B8);
            fill_circle_clipped(scratch, band, cx, cy, 2, ICON_COLOR);
        }
        ToolbarButton::Counter => {
            fill_circle_clipped(scratch, band, cx, cy, 6, 0xFFFF_5F56);
            for dy in -3..=3 {
                put_px(scratch, band, cx, cy + dy, ICON_COLOR);
            }
        }
        ToolbarButton::Text => {
            fill_rect_clipped(scratch, band, Rect::new(cx - 5, cy - 5, 11, 2), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx - 1, cy - 5, 2, 11), ICON_COLOR);
        }
        ToolbarButton::Undo => {
            fill_rect_clipped(scratch, band, Rect::new(cx - 4, cy, 9, 2), ICON_COLOR);
            for k in 0..=3 {
                put_px(scratch, band, cx - 4 + k, cy - k, ICON_COLOR);
                put_px(scratch, band, cx - 4 + k, cy + k + 1, ICON_COLOR);
            }
        }
        ToolbarButton::Redo => {
            fill_rect_clipped(scratch, band, Rect::new(cx - 4, cy, 9, 2), ICON_COLOR);
            for k in 0..=3 {
                put_px(scratch, band, cx + 4 - k, cy - k, ICON_COLOR);
                put_px(scratch, band, cx + 4 - k, cy + k + 1, ICON_COLOR);
            }
        }
        ToolbarButton::Save => {
            for dy in -5..=2 {
                put_px(scratch, band, cx, cy + dy, SAVE_COLOR);
                put_px(scratch, band, cx - 1, cy + dy, SAVE_COLOR);
            }
            for k in 0..=3 {
                put_px(scratch, band, cx - k, cy + 2 - k, SAVE_COLOR);
                put_px(scratch, band, cx + k - 1, cy + 2 - k, SAVE_COLOR);
            }
            fill_rect_clipped(scratch, band, Rect::new(cx - 5, cy + 4, 10, 2), SAVE_COLOR);
        }
        ToolbarButton::Copy => {
            stroke_rect_clipped(scratch, band, Rect::new(cx - 5, cy - 5, 8, 9), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx - 2, cy - 2, 8, 9), BG_COLOR);
            stroke_rect_clipped(scratch, band, Rect::new(cx - 2, cy - 2, 8, 9), ICON_COLOR);
        }
        ToolbarButton::Pin => {
            fill_rect_clipped(scratch, band, Rect::new(cx - 4, cy - 5, 8, 3), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx - 2, cy - 2, 4, 3), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx - 1, cy + 1, 2, 5), ICON_COLOR);
        }
        ToolbarButton::Cancel => {
            for d in -4..=4 {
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
        let mid = Rect::new(400, 300, 400, 150);
        let bar_mid = toolbar_rect(mid, 1920, 1080);
        assert!(bar_mid.y >= mid.y + mid.h as i32);

        let bottom = Rect::new(400, 960, 400, 110);
        let bar_bottom = toolbar_rect(bottom, 1920, 1080);
        assert!(bar_bottom.y + bar_bottom.h as i32 <= bottom.y);
    }

    #[test]
    fn toolbar_hit_test_matches_each_button() {
        let sel = Rect::new(300, 200, 400, 180);
        let bar = toolbar_rect(sel, 1920, 1080);
        for btn in ToolbarButton::ALL {
            let r = button_rect(bar, btn);
            let hit = hit_test(sel, 1920, 1080, r.x + 5, r.y + 5);
            assert_eq!(hit, Some(btn));
        }
        assert_eq!(hit_test(sel, 1920, 1080, 0, 0), None);

        // Hidden button mask skips masked buttons in hit-testing.
        let pin_r = button_rect(bar, ToolbarButton::Pin);
        let mask = 1u32 << (ToolbarButton::Pin as u32);
        assert_eq!(
            hit_test_masked(sel, 1920, 1080, pin_r.x + 5, pin_r.y + 5, mask),
            None
        );
    }

    #[test]
    fn color_wheel_hit_test_selects_swatch() {
        assert_eq!(color_wheel_hit_test(200, 200, 200, 158), Some(WHEEL_COLORS[0]));
        assert_eq!(color_wheel_hit_test(200, 200, 200, 200), None);
    }

    #[test]
    fn toolbar_renders_clipped_band_without_panicking() {
        let sel = Rect::new(100, 100, 300, 120);
        let bar = toolbar_rect(sel, 1920, 1080);
        let band = Rect::new(bar.x, bar.y, bar.w, 16);
        let mut scratch = vec![0u32; (band.w as usize) * (band.h as usize)];
        render_toolbar_band(
            &mut scratch,
            band,
            sel,
            1920,
            1080,
            ToolKind::Arrow,
            Some(ToolbarButton::Save),
        );
        assert!(scratch.iter().any(|&p| p == BG_COLOR));
        assert!(scratch.iter().any(|&p| p == ACTIVE_COLOR));
    }
}
