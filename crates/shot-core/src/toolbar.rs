//! Unified Single-Row Floating Vector Toolbar, Hover Tooltips, and Color Wheel (`theme.md` Spec).
//!
//! Pure `#![no_std]` integer math, zero bitmaps or font crates.

use crate::ini::Language;
use crate::theme::{
    self, fill_circle_clipped, fill_rounded_rect_clipped, put_blend, stroke_rounded_rect_clipped,
};
use crate::{OverlayAction, Rect, ToolKind};

/// Unified single-row toolbar buttons (3 logical groups separated by vertical dividers).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarButton {
    // Group 1: Drawing & annotation tools (30x30 px)
    Pencil = 0,
    Line = 1,
    Arrow = 2,
    Marker = 3,
    RectOutline = 4,
    Circle = 5,
    Counter = 6,
    Pixelate = 7,
    Text = 8,
    ColorSwatch = 9,
    // Group 2: History (28x28 px)
    Undo = 10,
    Redo = 11,
    // Group 3: Export & Close (28x28 px + 68x28 px Save CTA)
    Pin = 12,
    Copy = 13,
    SaveAs = 14,
    Save = 15,
    Cancel = 16,
}

impl ToolbarButton {
    pub const ALL: [Self; 17] = [
        Self::Pencil,
        Self::Line,
        Self::Arrow,
        Self::Marker,
        Self::RectOutline,
        Self::Circle,
        Self::Counter,
        Self::Pixelate,
        Self::Text,
        Self::ColorSwatch,
        Self::Undo,
        Self::Redo,
        Self::Pin,
        Self::Copy,
        Self::SaveAs,
        Self::Save,
        Self::Cancel,
    ];

    #[inline]
    pub const fn as_tool(self) -> Option<ToolKind> {
        match self {
            Self::Pencil => Some(ToolKind::Pencil),
            Self::Line => Some(ToolKind::Line),
            Self::Arrow => Some(ToolKind::Arrow),
            Self::Marker => Some(ToolKind::Marker),
            Self::RectOutline => Some(ToolKind::RectOutline),
            Self::Circle => Some(ToolKind::Circle),
            Self::Counter => Some(ToolKind::Counter),
            Self::Pixelate => Some(ToolKind::Pixelate),
            Self::Text => Some(ToolKind::Text),
            _ => None,
        }
    }

    #[inline]
    pub const fn to_action(self, selection: Rect) -> Option<OverlayAction> {
        match self {
            Self::Save => Some(OverlayAction::Save(selection)),
            Self::SaveAs => Some(OverlayAction::SaveAs(selection)),
            Self::Copy => Some(OverlayAction::Copy(selection)),
            Self::Pin => Some(OverlayAction::Pin(selection)),
            Self::Cancel => Some(OverlayAction::Cancel),
            _ => None,
        }
    }

    /// Short quick-help tooltip displayed when hovering this toolbar button (EN / VI).
    #[inline]
    pub const fn tooltip(self, lang: Language) -> &'static str {
        match (lang, self) {
            (Language::En, Self::Pencil) => "Pencil (Freehand)",
            (Language::En, Self::Line) => "Line (Ctrl: 45 deg)",
            (Language::En, Self::Arrow) => "Arrow (Ctrl: 45 deg)",
            (Language::En, Self::Marker) => "Highlighter Marker",
            (Language::En, Self::RectOutline) => "Rectangle Outline",
            (Language::En, Self::Circle) => "Circle / Ellipse",
            (Language::En, Self::Counter) => "Counter (Scroll: +/-)",
            (Language::En, Self::Pixelate) => "Pixelate (Mosaic)",
            (Language::En, Self::Text) => "Text (Scroll: Size / Tab: Font)",
            (Language::En, Self::ColorSwatch) => "Color Wheel (Right-click)",
            (Language::En, Self::Undo) => "Undo (Ctrl+Z)",
            (Language::En, Self::Redo) => "Redo (Ctrl+Shift+Z)",
            (Language::En, Self::Pin) => "Pin Window (Ctrl+P)",
            (Language::En, Self::Copy) => "Copy (Ctrl+C)",
            (Language::En, Self::SaveAs) => "Save As (Ctrl+Shift+S)",
            (Language::En, Self::Save) => "Quick Save (Ctrl+S)",
            (Language::En, Self::Cancel) => "Close (Esc)",

            (Language::Vi, Self::Pencil) => "Bút chì (Vẽ tự do)",
            (Language::Vi, Self::Line) => "Đường thẳng (Ctrl: 45 độ)",
            (Language::Vi, Self::Arrow) => "Mũi tên (Ctrl: 45 độ)",
            (Language::Vi, Self::Marker) => "Bút dạ quang",
            (Language::Vi, Self::RectOutline) => "Hình chữ nhật viền",
            (Language::Vi, Self::Circle) => "Hình tròn / Elip",
            (Language::Vi, Self::Counter) => "Đánh số (Cuộn: +/-)",
            (Language::Vi, Self::Pixelate) => "Làm mờ ô vuông",
            (Language::Vi, Self::Text) => "Chữ (Cuộn: Cỡ / Tab: Phông)",
            (Language::Vi, Self::ColorSwatch) => "Chọn màu (Chuột phải)",
            (Language::Vi, Self::Undo) => "Hoàn tác (Ctrl+Z)",
            (Language::Vi, Self::Redo) => "Làm lại (Ctrl+Shift+Z)",
            (Language::Vi, Self::Pin) => "Ghim ảnh (Ctrl+P)",
            (Language::Vi, Self::Copy) => "Sao chép (Ctrl+C)",
            (Language::Vi, Self::SaveAs) => "Lưu thành (Ctrl+Shift+S)",
            (Language::Vi, Self::Save) => "Lưu nhanh (Ctrl+S)",
            (Language::Vi, Self::Cancel) => "Đóng (Esc)",
        }
    }

    #[inline]
    const fn width(self) -> u32 {
        match self {
            Self::Pencil
            | Self::Line
            | Self::Arrow
            | Self::Marker
            | Self::RectOutline
            | Self::Circle
            | Self::Counter
            | Self::Pixelate
            | Self::Text
            | Self::ColorSwatch => 30,
            Self::Save => 68,
            _ => 28,
        }
    }

    #[inline]
    const fn height(self) -> u32 {
        match self {
            Self::Pencil
            | Self::Line
            | Self::Arrow
            | Self::Marker
            | Self::RectOutline
            | Self::Circle
            | Self::Counter
            | Self::Pixelate
            | Self::Text
            | Self::ColorSwatch => 30,
            _ => 28,
        }
    }

    #[inline]
    const fn has_divider_after(self) -> bool {
        matches!(self, Self::ColorSwatch | Self::Redo)
    }
}

/// 12-color palette displayed in the Color Wheel popup (ARGB8888).
pub const WHEEL_COLORS: [u32; 12] = [
    0xFFEA_580C, // Rust Orange (default)
    0xFFFF_3B30, // Red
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

const BAR_HEIGHT: u32 = 40;
const BAR_RADIUS: i32 = 10;
const BAR_PAD_X: u32 = 6;
const BTN_GAP: u32 = 4;
const DIVIDER_SLOT_W: u32 = 9; // 4px gap + 1px divider + 4px gap
const BAR_MARGIN: i32 = 12;

const TIP_CHAR_W: u32 = 6;
const TIP_PAD_X: u32 = 8;
const TIP_PAD_TOP: u32 = 7;
const TIP_PAD_BOT: u32 = 6;
const TIP_H: u32 = 7 + TIP_PAD_TOP + TIP_PAD_BOT;
const TIP_GAP: i32 = 6;

const D_ACUTE: u8 = 1 << 0;
const D_GRAVE: u8 = 1 << 1;
const D_HOOK: u8 = 1 << 2;
const D_TILDE: u8 = 1 << 3;
const D_DOT: u8 = 1 << 4;
const D_CIRC: u8 = 1 << 5;
const D_BREVE: u8 = 1 << 6;
const D_HORN: u8 = 1 << 7;

/// Computes total width of the unified single-row toolbar.
const fn total_toolbar_width() -> u32 {
    let mut w = BAR_PAD_X * 2;
    let mut i = 0;
    while i < ToolbarButton::ALL.len() {
        let btn = ToolbarButton::ALL[i];
        w += btn.width();
        if i + 1 < ToolbarButton::ALL.len() {
            if btn.has_divider_after() {
                w += DIVIDER_SLOT_W;
            } else {
                w += BTN_GAP;
            }
        }
        i += 1;
    }
    w
}

const TOOLBAR_W: u32 = total_toolbar_width();

/// Computes the unified single-row toolbar bounding rectangle positioned near `selection`.
#[must_use]
pub fn toolbar_rect(selection: Rect, screen_w: u32, screen_h: u32) -> Rect {
    let w = TOOLBAR_W;
    let h = BAR_HEIGHT;

    let sel_center_x = selection.x + (selection.w as i32) / 2;
    let max_x = (screen_w as i32 - w as i32 - 8).max(0);
    let min_x = 8.min(max_x);
    let x = (sel_center_x - (w as i32) / 2).clamp(min_x, max_x);

    let below_y = selection.y + selection.h as i32 + BAR_MARGIN;
    let above_y = selection.y - h as i32 - BAR_MARGIN;
    let y = if below_y + h as i32 <= screen_h as i32 - 8 {
        below_y
    } else if above_y >= 8 {
        above_y
    } else {
        (screen_h as i32 - h as i32 - 16).max(8)
    };

    Rect::new(x, y, w, h)
}

/// Returns the toolbar rectangle expanded by 2px at the bottom to include the drop shadow.
#[must_use]
pub fn toolbar_visual_rect(selection: Rect, screen_w: u32, screen_h: u32) -> Rect {
    let r = toolbar_rect(selection, screen_w, screen_h);
    Rect::new(r.x, r.y, r.w, r.h + 3)
}

/// Computes the screen-space rectangle of a specific toolbar button.
#[must_use]
pub fn button_rect(bar: Rect, target: ToolbarButton) -> Rect {
    let mut x = bar.x + BAR_PAD_X as i32;
    for btn in ToolbarButton::ALL {
        let bw = btn.width();
        let bh = btn.height();
        let by = bar.y + ((bar.h.saturating_sub(bh)) / 2) as i32;
        if btn == target {
            return Rect::new(x, by, bw, bh);
        }
        x += bw as i32;
        x += if btn.has_divider_after() {
            DIVIDER_SLOT_W as i32
        } else {
            BTN_GAP as i32
        };
    }
    Rect::default()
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

/// Renders the Color Wheel popup clipped strictly to `band`.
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
    fill_circle_clipped(scratch, band, cx, cy, WHEEL_RADIUS, theme::SURFACE_BG);
    fill_circle_clipped(scratch, band, cx, cy, 14, active_color | 0xFF00_0000);
    for (i, &(ox, oy)) in WHEEL_OFFSETS.iter().enumerate() {
        let sx = cx + ox;
        let sy = cy + oy;
        let col = WHEEL_COLORS[i];
        if (col & 0x00FF_FFFF) == (active_color & 0x00FF_FFFF) {
            fill_circle_clipped(scratch, band, sx, sy, SWATCH_RADIUS + 2, theme::WHITE);
        }
        fill_circle_clipped(scratch, band, sx, sy, SWATCH_RADIUS, col);
    }
}

/// Renders the unified single-row toolbar clipped strictly to `band` inside `scratch`.
#[allow(clippy::too_many_arguments)]
pub fn render_toolbar_band_full(
    scratch: &mut [u32],
    band: Rect,
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    active_tool: ToolKind,
    active_color: u32,
    hovered: Option<ToolbarButton>,
    can_undo: bool,
    can_redo: bool,
    hidden_mask: u32,
) {
    let bar = toolbar_rect(selection, screen_w, screen_h);
    let vis_bar = toolbar_visual_rect(selection, screen_w, screen_h);
    if vis_bar.intersect(band).is_none() {
        return;
    }

    // Soft 2px bottom drop shadow to lift the floating pill off dark backgrounds.
    let shadow = Rect::new(bar.x + 2, bar.y + 2, bar.w.saturating_sub(4), bar.h);
    fill_rounded_rect_clipped(scratch, band, shadow, BAR_RADIUS, theme::SHADOW_COLOR);

    // Main translucent dark pill + 1px border.
    fill_rounded_rect_clipped(scratch, band, bar, BAR_RADIUS, theme::SURFACE_BG);
    stroke_rounded_rect_clipped(scratch, band, bar, BAR_RADIUS, theme::SURFACE_BORDER);

    for btn in ToolbarButton::ALL {
        let r = button_rect(bar, btn);
        let is_hidden = (hidden_mask & (1u32 << (btn as u32))) != 0;

        if !is_hidden && r.intersect(band).is_some() {
            let is_active = btn.as_tool() == Some(active_tool);
            let is_hovered = hovered == Some(btn);

            match btn {
                ToolbarButton::Save => {
                    let bg = if is_hovered {
                        theme::ACCENT_HOVER
                    } else {
                        theme::ACCENT_ORANGE
                    };
                    fill_rounded_rect_clipped(scratch, band, r, 6, bg);
                    draw_save_cta_clipped(scratch, band, r);
                }
                ToolbarButton::Cancel => {
                    if is_hovered {
                        fill_rounded_rect_clipped(scratch, band, r, 6, theme::CLOSE_HOVER_BG);
                    }
                    let col = if is_hovered {
                        theme::CLOSE_HOVER_ICON
                    } else {
                        theme::ICON_DEFAULT
                    };
                    draw_icon_clipped(scratch, band, r, btn, col, active_color);
                }
                ToolbarButton::Undo => {
                    if can_undo && is_hovered {
                        fill_rounded_rect_clipped(scratch, band, r, 6, theme::BTN_HOVER_BG);
                    }
                    let col = if !can_undo {
                        theme::ICON_DISABLED
                    } else if is_hovered {
                        theme::ICON_HOVER
                    } else {
                        theme::ICON_DEFAULT
                    };
                    draw_icon_clipped(scratch, band, r, btn, col, active_color);
                }
                ToolbarButton::Redo => {
                    if can_redo && is_hovered {
                        fill_rounded_rect_clipped(scratch, band, r, 6, theme::BTN_HOVER_BG);
                    }
                    let col = if !can_redo {
                        theme::ICON_DISABLED
                    } else if is_hovered {
                        theme::ICON_HOVER
                    } else {
                        theme::ICON_DEFAULT
                    };
                    draw_icon_clipped(scratch, band, r, btn, col, active_color);
                }
                _ => {
                    if is_active {
                        fill_rounded_rect_clipped(scratch, band, r, 6, theme::ACTIVE_TINT);
                    } else if is_hovered {
                        fill_rounded_rect_clipped(scratch, band, r, 6, theme::BTN_HOVER_BG);
                    }
                    let col = if is_active {
                        theme::ACCENT_ORANGE
                    } else if is_hovered {
                        theme::ICON_HOVER
                    } else {
                        theme::ICON_DEFAULT
                    };
                    draw_icon_clipped(scratch, band, r, btn, col, active_color);
                }
            }
        }

        // Draw 1x20 px vertical divider between groups.
        if btn.has_divider_after() {
            let dx = r.x + r.w as i32 + (DIVIDER_SLOT_W as i32) / 2;
            let dy0 = bar.y + ((bar.h.saturating_sub(20)) / 2) as i32;
            for y in dy0..dy0 + 20 {
                put_blend(scratch, band, dx, y, theme::DIVIDER);
            }
        }
    }
}

/// Convenience wrapper for tests.
pub fn render_toolbar_band(
    scratch: &mut [u32],
    band: Rect,
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    active_tool: ToolKind,
    hovered: Option<ToolbarButton>,
) {
    render_toolbar_band_full(
        scratch,
        band,
        selection,
        screen_w,
        screen_h,
        active_tool,
        theme::ACCENT_ORANGE,
        hovered,
        true,
        true,
        0,
    );
}

/// Minimal 5×7 ASCII bitmap font (shared by Save CTA, Dimension Badge, and Hover Tooltips).
pub(crate) fn glyph_5x7(ch: u8) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        b'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        b'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        b'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        b'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        b'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        b'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        b'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        b'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        b'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        b'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        b'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        b'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        b'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        b'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        b'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        b'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        b'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        b'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        b'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        b'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        b'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        b'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        b'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        b'0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        b'1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        b'3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        b'4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        b'5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        b'6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        b'7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        b'8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        b'9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        b'+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        b'-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        b'/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        b':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        b'(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        b')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        b'*' => [0b00000, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b00000], // × multiplication sign
        _ => [0; 7],
    }
}

/// Draws crisp 5×7 ASCII text clipped strictly to `band`.
pub(crate) fn draw_ascii_5x7(
    scratch: &mut [u32],
    band: Rect,
    start_x: i32,
    start_y: i32,
    bytes: &[u8],
    color: u32,
) {
    let mut pen_x = start_x;
    for &b in bytes {
        let g = glyph_5x7(b);
        for (row, &bits) in g.iter().enumerate() {
            for col in 0..5 {
                if (bits & (1 << (4 - col))) != 0 {
                    put_blend(scratch, band, pen_x + col, start_y + row as i32, color);
                }
            }
        }
        pen_x += TIP_CHAR_W as i32;
    }
}

fn decompose_vi(ch: char) -> (u8, u8, bool) {
    match ch {
        'Đ' | 'đ' => (b'D', 0, true),
        'Á' | 'á' => (b'A', D_ACUTE, false),
        'À' | 'à' => (b'A', D_GRAVE, false),
        'Ả' | 'ả' => (b'A', D_HOOK, false),
        'Ã' | 'ã' => (b'A', D_TILDE, false),
        'Ạ' | 'ạ' => (b'A', D_DOT, false),
        'Ă' | 'ă' => (b'A', D_BREVE, false),
        'Ắ' | 'ắ' => (b'A', D_BREVE | D_ACUTE, false),
        'Ằ' | 'ằ' => (b'A', D_BREVE | D_GRAVE, false),
        'Ẳ' | 'ẳ' => (b'A', D_BREVE | D_HOOK, false),
        'Ẵ' | 'ẵ' => (b'A', D_BREVE | D_TILDE, false),
        'Ặ' | 'ặ' => (b'A', D_BREVE | D_DOT, false),
        'Â' | 'â' => (b'A', D_CIRC, false),
        'Ấ' | 'ấ' => (b'A', D_CIRC | D_ACUTE, false),
        'Ầ' | 'ầ' => (b'A', D_CIRC | D_GRAVE, false),
        'Ẩ' | 'ẩ' => (b'A', D_CIRC | D_HOOK, false),
        'Ẫ' | 'ẫ' => (b'A', D_CIRC | D_TILDE, false),
        'Ậ' | 'ậ' => (b'A', D_CIRC | D_DOT, false),
        'É' | 'é' => (b'E', D_ACUTE, false),
        'È' | 'è' => (b'E', D_GRAVE, false),
        'Ẻ' | 'ẻ' => (b'E', D_HOOK, false),
        'Ẽ' | 'ẽ' => (b'E', D_TILDE, false),
        'Ẹ' | 'ẹ' => (b'E', D_DOT, false),
        'Ê' | 'ê' => (b'E', D_CIRC, false),
        'Ế' | 'ế' => (b'E', D_CIRC | D_ACUTE, false),
        'Ề' | 'ề' => (b'E', D_CIRC | D_GRAVE, false),
        'Ể' | 'ể' => (b'E', D_CIRC | D_HOOK, false),
        'Ễ' | 'ễ' => (b'E', D_CIRC | D_TILDE, false),
        'Ệ' | 'ệ' => (b'E', D_CIRC | D_DOT, false),
        'Í' | 'í' => (b'I', D_ACUTE, false),
        'Ì' | 'ì' => (b'I', D_GRAVE, false),
        'Ỉ' | 'ỉ' => (b'I', D_HOOK, false),
        'Ĩ' | 'ĩ' => (b'I', D_TILDE, false),
        'Ị' | 'ị' => (b'I', D_DOT, false),
        'Ó' | 'ó' => (b'O', D_ACUTE, false),
        'Ò' | 'ò' => (b'O', D_GRAVE, false),
        'Ỏ' | 'ỏ' => (b'O', D_HOOK, false),
        'Õ' | 'õ' => (b'O', D_TILDE, false),
        'Ọ' | 'ọ' => (b'O', D_DOT, false),
        'Ô' | 'ô' => (b'O', D_CIRC, false),
        'Ố' | 'ố' => (b'O', D_CIRC | D_ACUTE, false),
        'Ồ' | 'ồ' => (b'O', D_CIRC | D_GRAVE, false),
        'Ổ' | 'ổ' => (b'O', D_CIRC | D_HOOK, false),
        'Ỗ' | 'ỗ' => (b'O', D_CIRC | D_TILDE, false),
        'Ộ' | 'ộ' => (b'O', D_CIRC | D_DOT, false),
        'Ơ' | 'ơ' => (b'O', D_HORN, false),
        'Ớ' | 'ớ' => (b'O', D_HORN | D_ACUTE, false),
        'Ờ' | 'ờ' => (b'O', D_HORN | D_GRAVE, false),
        'Ở' | 'ở' => (b'O', D_HORN | D_HOOK, false),
        'Ỡ' | 'ỡ' => (b'O', D_HORN | D_TILDE, false),
        'Ợ' | 'ợ' => (b'O', D_HORN | D_DOT, false),
        'Ú' | 'ú' => (b'U', D_ACUTE, false),
        'Ù' | 'ù' => (b'U', D_GRAVE, false),
        'Ủ' | 'ủ' => (b'U', D_HOOK, false),
        'Ũ' | 'ũ' => (b'U', D_TILDE, false),
        'Ụ' | 'ụ' => (b'U', D_DOT, false),
        'Ư' | 'ư' => (b'U', D_HORN, false),
        'Ứ' | 'ứ' => (b'U', D_HORN | D_ACUTE, false),
        'Ừ' | 'ừ' => (b'U', D_HORN | D_GRAVE, false),
        'Ử' | 'ử' => (b'U', D_HORN | D_HOOK, false),
        'Ữ' | 'ữ' => (b'U', D_HORN | D_TILDE, false),
        'Ự' | 'ự' => (b'U', D_HORN | D_DOT, false),
        'Ý' | 'ý' => (b'Y', D_ACUTE, false),
        'Ỳ' | 'ỳ' => (b'Y', D_GRAVE, false),
        'Ỷ' | 'ỷ' => (b'Y', D_HOOK, false),
        'Ỹ' | 'ỹ' => (b'Y', D_TILDE, false),
        'Ỵ' | 'ỵ' => (b'Y', D_DOT, false),
        c if c.is_ascii() => (c as u8, 0, false),
        _ => (b' ', 0, false),
    }
}

/// Computes the screen-space bounding rectangle of the hover tooltip for `btn`.
#[must_use]
pub fn tooltip_rect(
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    btn: ToolbarButton,
    lang: Language,
) -> Rect {
    let text = btn.tooltip(lang);
    let char_count = text.chars().count() as u32;
    let bar = toolbar_rect(selection, screen_w, screen_h);
    let br = button_rect(bar, btn);
    let w = TIP_PAD_X * 2 + char_count * TIP_CHAR_W;
    let h = TIP_H;

    let btn_cx = br.x + (br.w as i32) / 2;
    let max_x = (screen_w as i32 - w as i32 - 8).max(0);
    let x = (btn_cx - (w as i32) / 2).clamp(8.min(max_x), max_x);

    let above_y = bar.y - h as i32 - TIP_GAP;
    let below_y = bar.y + bar.h as i32 + TIP_GAP + 2;
    let y = if above_y >= 8 {
        above_y
    } else {
        below_y.min((screen_h as i32 - h as i32 - 8).max(0))
    };

    Rect::new(x, y, w, h)
}

/// Renders the hover tooltip pill clipped strictly to `band` inside `scratch`.
pub fn render_tooltip_band(
    scratch: &mut [u32],
    band: Rect,
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    btn: ToolbarButton,
    lang: Language,
) {
    let tip = tooltip_rect(selection, screen_w, screen_h, btn, lang);
    if tip.intersect(band).is_none() {
        return;
    }

    fill_rounded_rect_clipped(scratch, band, tip, 6, theme::SURFACE_BG);
    stroke_rounded_rect_clipped(scratch, band, tip, 6, theme::SURFACE_BORDER);

    let text = btn.tooltip(lang);
    let mut pen_x = tip.x + TIP_PAD_X as i32;
    let pen_y = tip.y + TIP_PAD_TOP as i32;
    for ch in text.chars() {
        let (base, flags, is_d_bar) = decompose_vi(ch);
        let g = glyph_5x7(base);
        for (row, &bits) in g.iter().enumerate() {
            for col in 0..5 {
                if (bits & (1 << (4 - col))) != 0 {
                    put_blend(scratch, band, pen_x + col, pen_y + row as i32, theme::WHITE);
                }
            }
        }
        if is_d_bar {
            for dx in -1..=2 {
                put_blend(scratch, band, pen_x + dx, pen_y + 3, theme::WHITE);
            }
        }
        if (flags & D_HORN) != 0 {
            put_blend(scratch, band, pen_x + 4, pen_y - 1, theme::WHITE);
            put_blend(scratch, band, pen_x + 5, pen_y - 1, theme::WHITE);
            put_blend(scratch, band, pen_x + 5, pen_y, theme::WHITE);
        }
        let mut tone_y = pen_y - 2;
        if (flags & D_CIRC) != 0 {
            put_blend(scratch, band, pen_x + 2, pen_y - 3, theme::WHITE);
            put_blend(scratch, band, pen_x + 1, pen_y - 2, theme::WHITE);
            put_blend(scratch, band, pen_x + 3, pen_y - 2, theme::WHITE);
            tone_y = pen_y - 4;
        } else if (flags & D_BREVE) != 0 {
            put_blend(scratch, band, pen_x + 1, pen_y - 3, theme::WHITE);
            put_blend(scratch, band, pen_x + 2, pen_y - 2, theme::WHITE);
            put_blend(scratch, band, pen_x + 3, pen_y - 3, theme::WHITE);
            tone_y = pen_y - 4;
        }
        if (flags & D_ACUTE) != 0 {
            put_blend(scratch, band, pen_x + 3, tone_y - 1, theme::WHITE);
            put_blend(scratch, band, pen_x + 2, tone_y, theme::WHITE);
        } else if (flags & D_GRAVE) != 0 {
            put_blend(scratch, band, pen_x + 1, tone_y - 1, theme::WHITE);
            put_blend(scratch, band, pen_x + 2, tone_y, theme::WHITE);
        } else if (flags & D_HOOK) != 0 {
            put_blend(scratch, band, pen_x + 2, tone_y - 2, theme::WHITE);
            put_blend(scratch, band, pen_x + 3, tone_y - 1, theme::WHITE);
            put_blend(scratch, band, pen_x + 2, tone_y, theme::WHITE);
        } else if (flags & D_TILDE) != 0 {
            put_blend(scratch, band, pen_x + 1, tone_y, theme::WHITE);
            put_blend(scratch, band, pen_x + 2, tone_y - 1, theme::WHITE);
            put_blend(scratch, band, pen_x + 3, tone_y, theme::WHITE);
        }
        if (flags & D_DOT) != 0 {
            put_blend(scratch, band, pen_x + 2, pen_y + 8, theme::WHITE);
            put_blend(scratch, band, pen_x + 2, pen_y + 9, theme::WHITE);
        }
        pen_x += TIP_CHAR_W as i32;
    }
}

fn fill_rect_simple(scratch: &mut [u32], band: Rect, rect: Rect, color: u32) {
    let Some(vis) = rect.intersect(band) else {
        return;
    };
    for y in vis.y..vis.y + vis.h as i32 {
        for x in vis.x..vis.x + vis.w as i32 {
            put_blend(scratch, band, x, y, color);
        }
    }
}

fn stroke_rect_simple(scratch: &mut [u32], band: Rect, rect: Rect, color: u32) {
    if rect.is_empty() {
        return;
    }
    let x1 = rect.x;
    let y1 = rect.y;
    let x2 = rect.x + rect.w as i32 - 1;
    let y2 = rect.y + rect.h as i32 - 1;
    for x in x1..=x2 {
        put_blend(scratch, band, x, y1, color);
        put_blend(scratch, band, x, y2, color);
    }
    for y in y1..=y2 {
        put_blend(scratch, band, x1, y, color);
        put_blend(scratch, band, x2, y, color);
    }
}

/// Renders the prominent orange `Save` CTA button (`68×28 px`): floppy icon + `"SAVE"`.
fn draw_save_cta_clipped(scratch: &mut [u32], band: Rect, r: Rect) {
    let iy = r.y + (r.h as i32 - 12) / 2;
    let ix = r.x + 10;
    // Minimal 12×12 floppy icon.
    stroke_rect_simple(scratch, band, Rect::new(ix, iy, 12, 12), theme::WHITE);
    fill_rect_simple(scratch, band, Rect::new(ix + 3, iy, 6, 4), theme::WHITE);
    stroke_rect_simple(scratch, band, Rect::new(ix + 3, iy + 7, 6, 5), theme::WHITE);

    // Crisp "SAVE" label next to icon.
    let tx = ix + 18;
    let ty = r.y + (r.h as i32 - 7) / 2;
    draw_ascii_5x7(scratch, band, tx, ty, b"SAVE", theme::WHITE);
}

fn draw_icon_clipped(
    scratch: &mut [u32],
    band: Rect,
    r: Rect,
    btn: ToolbarButton,
    color: u32,
    active_color: u32,
) {
    let cx = r.x + (r.w as i32) / 2;
    let cy = r.y + (r.h as i32) / 2;

    match btn {
        ToolbarButton::Pencil => {
            for d in -5..=5 {
                put_blend(scratch, band, cx + d, cy - d, color);
                put_blend(scratch, band, cx + d, cy - d + 1, color);
            }
            put_blend(scratch, band, cx - 5, cy + 6, color);
            put_blend(scratch, band, cx - 4, cy + 6, color);
        }
        ToolbarButton::Line => {
            for d in -6..=6 {
                put_blend(scratch, band, cx + d, cy + d, color);
                put_blend(scratch, band, cx + d + 1, cy + d, color);
            }
        }
        ToolbarButton::Arrow => {
            for d in -5..=5 {
                put_blend(scratch, band, cx + d, cy - d, color);
                put_blend(scratch, band, cx + d, cy - d + 1, color);
            }
            for k in 0..=5 {
                put_blend(scratch, band, cx + 5 - k, cy - 5, color);
                put_blend(scratch, band, cx + 5 - k, cy - 4, color);
                put_blend(scratch, band, cx + 5, cy - 5 + k, color);
                put_blend(scratch, band, cx + 4, cy - 5 + k, color);
            }
        }
        ToolbarButton::Marker => {
            fill_rect_simple(scratch, band, Rect::new(cx - 6, cy - 2, 13, 5), color);
        }
        ToolbarButton::RectOutline => {
            stroke_rect_simple(scratch, band, Rect::new(cx - 6, cy - 5, 13, 10), color);
        }
        ToolbarButton::Circle => {
            for dy in -6..=6 {
                for dx in -6..=6 {
                    let d2 = dx * dx + dy * dy;
                    if (25..=38).contains(&d2) {
                        put_blend(scratch, band, cx + dx, cy + dy, color);
                    }
                }
            }
        }
        ToolbarButton::Counter => {
            fill_circle_clipped(scratch, band, cx, cy, 7, color);
            for dy in -3..=3 {
                put_blend(scratch, band, cx, cy + dy, theme::SURFACE_BG);
            }
            put_blend(scratch, band, cx - 1, cy - 2, theme::SURFACE_BG);
            put_blend(scratch, band, cx - 1, cy + 3, theme::SURFACE_BG);
            put_blend(scratch, band, cx + 1, cy + 3, theme::SURFACE_BG);
        }
        ToolbarButton::Pixelate => {
            fill_rect_simple(scratch, band, Rect::new(cx - 6, cy - 6, 4, 4), color);
            fill_rect_simple(scratch, band, Rect::new(cx + 2, cy - 6, 4, 4), color);
            fill_rect_simple(scratch, band, Rect::new(cx - 2, cy - 2, 4, 4), color);
            fill_rect_simple(scratch, band, Rect::new(cx - 6, cy + 2, 4, 4), color);
            fill_rect_simple(scratch, band, Rect::new(cx + 2, cy + 2, 4, 4), color);
        }
        ToolbarButton::Text => {
            fill_rect_simple(scratch, band, Rect::new(cx - 5, cy - 6, 11, 2), color);
            fill_rect_simple(scratch, band, Rect::new(cx - 1, cy - 6, 2, 12), color);
            fill_rect_simple(scratch, band, Rect::new(cx - 3, cy + 5, 6, 1), color);
        }
        ToolbarButton::ColorSwatch => {
            // 16px diameter circle with 1px white border showing current stroke color.
            fill_circle_clipped(scratch, band, cx, cy, 8, theme::WHITE);
            fill_circle_clipped(scratch, band, cx, cy, 7, active_color | 0xFF00_0000);
        }
        ToolbarButton::Undo => {
            fill_rect_simple(scratch, band, Rect::new(cx - 4, cy, 9, 2), color);
            for k in 0..=3 {
                put_blend(scratch, band, cx - 4 + k, cy - k, color);
                put_blend(scratch, band, cx - 4 + k, cy + k + 1, color);
            }
        }
        ToolbarButton::Redo => {
            fill_rect_simple(scratch, band, Rect::new(cx - 4, cy, 9, 2), color);
            for k in 0..=3 {
                put_blend(scratch, band, cx + 4 - k, cy - k, color);
                put_blend(scratch, band, cx + 4 - k, cy + k + 1, color);
            }
        }
        ToolbarButton::Pin => {
            fill_rect_simple(scratch, band, Rect::new(cx - 4, cy - 5, 9, 3), color);
            fill_rect_simple(scratch, band, Rect::new(cx - 2, cy - 2, 5, 3), color);
            fill_rect_simple(scratch, band, Rect::new(cx, cy + 1, 2, 5), color);
        }
        ToolbarButton::Copy => {
            stroke_rect_simple(scratch, band, Rect::new(cx - 5, cy - 5, 8, 9), color);
            fill_rect_simple(scratch, band, Rect::new(cx - 2, cy - 2, 8, 9), theme::SURFACE_BG);
            stroke_rect_simple(scratch, band, Rect::new(cx - 2, cy - 2, 8, 9), color);
        }
        ToolbarButton::SaveAs => {
            stroke_rect_simple(scratch, band, Rect::new(cx - 6, cy - 5, 11, 11), color);
            fill_rect_simple(scratch, band, Rect::new(cx - 4, cy - 5, 6, 4), color);
            fill_rect_simple(scratch, band, Rect::new(cx + 2, cy + 1, 5, 1), theme::ACCENT_ORANGE);
            fill_rect_simple(scratch, band, Rect::new(cx + 4, cy - 1, 1, 5), theme::ACCENT_ORANGE);
        }
        ToolbarButton::Save => draw_save_cta_clipped(scratch, band, r),
        ToolbarButton::Cancel => {
            for d in -4..=4 {
                put_blend(scratch, band, cx + d, cy + d, color);
                put_blend(scratch, band, cx + d + 1, cy + d, color);
                put_blend(scratch, band, cx + d, cy - d, color);
                put_blend(scratch, band, cx + d + 1, cy - d, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn toolbar_is_single_row_and_flips_at_bottom_edge() {
        let mid = Rect::new(400, 300, 500, 200);
        let bar_mid = toolbar_rect(mid, 1920, 1080);
        assert_eq!(bar_mid.h, BAR_HEIGHT);
        assert!(bar_mid.y >= mid.y + mid.h as i32);

        let bottom = Rect::new(400, 960, 500, 110);
        let bar_bottom = toolbar_rect(bottom, 1920, 1080);
        assert!(bar_bottom.y + bar_bottom.h as i32 <= bottom.y);

        let fullscreen = Rect::new(0, 0, 1920, 1080);
        let bar_full = toolbar_rect(fullscreen, 1920, 1080);
        assert!(bar_full.y >= 0 && bar_full.bottom() <= 1080);
    }

    #[test]
    fn toolbar_hit_test_matches_each_button() {
        let sel = Rect::new(300, 200, 600, 240);
        let bar = toolbar_rect(sel, 1920, 1080);
        for btn in ToolbarButton::ALL {
            let r = button_rect(bar, btn);
            let hit = hit_test(sel, 1920, 1080, r.x + 5, r.y + 5);
            assert_eq!(hit, Some(btn));
        }
        assert_eq!(hit_test(sel, 1920, 1080, 0, 0), None);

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
    fn toolbar_renders_save_cta_and_active_tint() {
        let sel = Rect::new(100, 100, 600, 200);
        let bar = toolbar_rect(sel, 1920, 1080);
        let mut scratch = vec![0xFF00_0000u32; (bar.w as usize) * (bar.h as usize)];
        render_toolbar_band(
            &mut scratch,
            bar,
            sel,
            1920,
            1080,
            ToolKind::Arrow,
            Some(ToolbarButton::Save),
        );
        assert!(scratch.iter().any(|&p| p == theme::ACCENT_HOVER));
        assert!(scratch.iter().any(|&p| p == theme::WHITE));
    }

    #[test]
    fn tooltips_exist_for_all_buttons_and_render_in_bounds() {
        let sel = Rect::new(300, 200, 600, 240);
        for lang in [Language::En, Language::Vi] {
            for btn in ToolbarButton::ALL {
                assert!(!btn.tooltip(lang).is_empty());
                let tip = tooltip_rect(sel, 1920, 1080, btn, lang);
                assert!(tip.x >= 0 && tip.y >= 0);
                assert!(tip.right() <= 1920 && tip.bottom() <= 1080);
            }
        }

        let tip_vi = tooltip_rect(sel, 1920, 1080, ToolbarButton::Line, Language::Vi);
        let mut scratch = vec![0u32; (tip_vi.w as usize) * (tip_vi.h as usize)];
        render_tooltip_band(
            &mut scratch,
            tip_vi,
            sel,
            1920,
            1080,
            ToolbarButton::Line,
            Language::Vi,
        );
        assert!(scratch.iter().any(|&p| p == theme::WHITE));
    }
}
