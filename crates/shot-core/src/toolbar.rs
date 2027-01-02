//! Unified Single-Row Floating Vector Toolbar, Hover Tooltips, and Color Wheel (`theme.md` Spec).
//!
//! Pure `#![no_std]` integer math, zero bitmaps or font crates.

use crate::annotation::{FontFamily, StrokeStyle, TextPosition, ToolStyle, ToolStyleMap};
use crate::filter::BgRemoveMode;
use crate::ini::Language;
use crate::raster::{
    draw_arc_aa, draw_capsule_aa, draw_circle_fill_aa, draw_circle_ring_aa,
    draw_rounded_rect_fill_aa, draw_rounded_rect_stroke_aa,
};
use crate::theme::{
    self, fill_rounded_rect_clipped, put_blend, stroke_rounded_rect_clipped,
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
    Dimension = 3,
    Marker = 4,
    RectOutline = 5,
    RectFilled = 6,
    Circle = 7,
    CircleFilled = 8,
    Counter = 9,
    Pixelate = 10,
    Blur = 11,
    Text = 12,
    Eraser = 13,
    ColorSwatch = 14,
    // Group 2: History (28x28 px)
    Undo = 15,
    Redo = 16,
    // Group 3: Remove BG, OCR, Record, Scroll, Export & Close (28x28 px + 68x28 px Save CTA)
    RemoveBg = 17,
    Ocr = 18,
    Record = 19,
    Scroll = 20,
    Pin = 21,
    Copy = 22,
    SaveAs = 23,
    Save = 24,
    Cancel = 25,
}

impl ToolbarButton {
    pub const ALL: [Self; 26] = [
        Self::Pencil,
        Self::Line,
        Self::Arrow,
        Self::Dimension,
        Self::Marker,
        Self::RectOutline,
        Self::RectFilled,
        Self::Circle,
        Self::CircleFilled,
        Self::Counter,
        Self::Pixelate,
        Self::Blur,
        Self::Text,
        Self::Eraser,
        Self::ColorSwatch,
        Self::Undo,
        Self::Redo,
        Self::RemoveBg,
        Self::Ocr,
        Self::Record,
        Self::Scroll,
        Self::Pin,
        Self::Copy,
        Self::SaveAs,
        Self::Save,
        Self::Cancel,
    ];

    /// Buttons laid out inside the bottom floating toolbar (`Pin` floats at the top of the selection frame).
    pub const BAR_BUTTONS: [Self; 25] = [
        Self::Pencil,
        Self::Line,
        Self::Arrow,
        Self::Dimension,
        Self::Marker,
        Self::RectOutline,
        Self::RectFilled,
        Self::Circle,
        Self::CircleFilled,
        Self::Counter,
        Self::Pixelate,
        Self::Blur,
        Self::Text,
        Self::Eraser,
        Self::ColorSwatch,
        Self::Undo,
        Self::Redo,
        Self::RemoveBg,
        Self::Ocr,
        Self::Record,
        Self::Scroll,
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
            Self::Dimension => Some(ToolKind::Dimension),
            Self::Marker => Some(ToolKind::Marker),
            Self::RectOutline => Some(ToolKind::RectOutline),
            Self::RectFilled => Some(ToolKind::RectFilled),
            Self::Circle => Some(ToolKind::Circle),
            Self::CircleFilled => Some(ToolKind::CircleFilled),
            Self::Counter => Some(ToolKind::Counter),
            Self::Pixelate => Some(ToolKind::Pixelate),
            Self::Blur => Some(ToolKind::Blur),
            Self::Text => Some(ToolKind::Text),
            Self::Eraser => Some(ToolKind::Eraser),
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
            Self::Ocr => Some(OverlayAction::Ocr { rect: selection, preview: false }),
            Self::Record => Some(OverlayAction::Record(selection)),
            Self::Scroll => Some(OverlayAction::Scroll(selection)),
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
            (Language::En, Self::Arrow) => "Arrow (Ctrl: 45 deg, type note)",
            (Language::En, Self::Dimension) => "Dimension Arrow (Ctrl: 45 deg, type size)",
            (Language::En, Self::Marker) => "Highlighter Marker (Freehand)",
            (Language::En, Self::RectOutline) => "Rectangle Outline",
            (Language::En, Self::RectFilled) => "Filled Rectangle (type note)",
            (Language::En, Self::Circle) => "Circle / Ellipse",
            (Language::En, Self::CircleFilled) => "Filled Circle / Ellipse (type note)",
            (Language::En, Self::Counter) => "Counter (Scroll: +/-)",
            (Language::En, Self::Pixelate) => "Mosaic / Redact Box (Phone, Email, Address)",
            (Language::En, Self::Blur) => "Blur Brush (Freehand / Scroll: Size)",
            (Language::En, Self::Text) => "Text (Scroll: Size / Tab: Font)",
            (Language::En, Self::Eraser) => "Eraser (Split Pen/Line, Delete shapes / Scroll: Size)",
            (Language::En, Self::ColorSwatch) => "Color Picker (Click / Right-click)",
            (Language::En, Self::Undo) => "Undo (Ctrl+Z)",
            (Language::En, Self::Redo) => "Redo (Ctrl+Shift+Z)",
            (Language::En, Self::RemoveBg) => "Remove BG: Transparent / White (Ctrl+B / Scroll: Threshold)",
            (Language::En, Self::Ocr) => "OCR Scan Text (Ctrl+E / Shift: Edit)",
            (Language::En, Self::Record) => "Record Region (MP4 / GIF)",
            (Language::En, Self::Scroll) => "Scrolling Capture (Long Page)",
            (Language::En, Self::Pin) => "Pin Window (Ctrl+P)",
            (Language::En, Self::Copy) => "Copy (Ctrl+C)",
            (Language::En, Self::SaveAs) => "Save As (Ctrl+Shift+S)",
            (Language::En, Self::Save) => "Quick Save (Ctrl+S)",
            (Language::En, Self::Cancel) => "Close (Esc)",

            (Language::Vi, Self::Pencil) => "Bút chì (Vẽ tự do)",
            (Language::Vi, Self::Line) => "Đường thẳng (Ctrl: 45 độ)",
            (Language::Vi, Self::Arrow) => "Mũi tên (Ctrl: 45 độ, gõ ghi chú)",
            (Language::Vi, Self::Dimension) => "Mũi tên đo kích thước (Ctrl: 45 độ, gõ số đo)",
            (Language::Vi, Self::Marker) => "Bút dạ quang (Vẽ tự do)",
            (Language::Vi, Self::RectOutline) => "Hình chữ nhật viền",
            (Language::Vi, Self::RectFilled) => "Hình chữ nhật đặc (gõ ghi chú)",
            (Language::Vi, Self::Circle) => "Hình tròn / Elip",
            (Language::Vi, Self::CircleFilled) => "Hình tròn / Elip đặc (gõ ghi chú)",
            (Language::Vi, Self::Counter) => "Đánh số (Cuộn: +/-)",
            (Language::Vi, Self::Pixelate) => "Khung che mờ (SĐT, Email, Địa chỉ)",
            (Language::Vi, Self::Blur) => "Bút làm mờ (Vẽ tự do / Cuộn: Cỡ nét)",
            (Language::Vi, Self::Text) => "Chữ (Cuộn: Cỡ / Tab: Phông)",
            (Language::Vi, Self::Eraser) => "Cục tẩy (Cắt nét bút/đường, Xóa hình / Cuộn: Cỡ)",
            (Language::Vi, Self::ColorSwatch) => "Chọn màu (Bấm / Chuột phải)",
            (Language::Vi, Self::Undo) => "Hoàn tác (Ctrl+Z)",
            (Language::Vi, Self::Redo) => "Làm lại (Ctrl+Shift+Z)",
            (Language::Vi, Self::RemoveBg) => "Tách nền: Trong suốt / Trắng (Ctrl+B / Cuộn: Ngưỡng)",
            (Language::Vi, Self::Ocr) => "Quét chữ OCR (Ctrl+E / Shift: Xem & Sửa)",
            (Language::Vi, Self::Record) => "Quay màn hình (MP4 / GIF)",
            (Language::Vi, Self::Scroll) => "Chụp cuộn (Trang dài)",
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
            | Self::Dimension
            | Self::Marker
            | Self::RectOutline
            | Self::RectFilled
            | Self::Circle
            | Self::CircleFilled
            | Self::Counter
            | Self::Pixelate
            | Self::Blur
            | Self::Text
            | Self::Eraser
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
            | Self::Dimension
            | Self::Marker
            | Self::RectOutline
            | Self::RectFilled
            | Self::Circle
            | Self::CircleFilled
            | Self::Counter
            | Self::Pixelate
            | Self::Blur
            | Self::Text
            | Self::Eraser
            | Self::ColorSwatch => 30,
            _ => 28,
        }
    }

    #[inline]
    const fn has_divider_after(self) -> bool {
        matches!(self, Self::ColorSwatch | Self::Redo)
    }
}

/// 8 quick-access preset swatches shown at the bottom of the interactive HSV Color Picker.
pub const QUICK_COLORS: [u32; 8] = [
    0xFFEA_580C, // Rust Orange
    0xFFFF_3B30, // Red
    0xFFFF_CC00, // Yellow
    0xFF34_C759, // Green
    0xFF38_BDF8, // Sky Blue
    0xFFAF_52DE, // Purple
    0xFFFF_FFFF, // White
    0xFF11_1111, // Black
];

/// Full 12-color palette (kept for compatibility and defaults).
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

pub const COLOR_POPUP_W: i32 = 212;
pub const COLOR_POPUP_H: i32 = 186;
const SV_OFF_X: i32 = 10;
const SV_OFF_Y: i32 = 10;
const SV_W: i32 = 166;
const SV_H: i32 = 114;
const HUE_OFF_X: i32 = 186;
const HUE_W: i32 = 16;
const EYE_OFF_X: i32 = 148;
const EYE_OFF_Y: i32 = 130;
const EYE_SIZE: i32 = 24;
const CLOSE_OFF_X: i32 = 178;
const CLOSE_OFF_Y: i32 = 130;
const CLOSE_SIZE: i32 = 24;
const PRESET_Y: i32 = 168;
const PRESET_START_X: i32 = 22;
const PRESET_STEP_X: i32 = 24;
const PRESET_RADIUS: i32 = 8;

// Extended per-tool controls inside the popup (Size slider, Stroke Style, Text Typography).
const SIZE_MINUS_X: i32 = 10;
const SIZE_BTN_W: i32 = 20;
const SIZE_SLIDER_X: i32 = 36;
const SIZE_SLIDER_W: i32 = 110;
const SIZE_PLUS_X: i32 = 152;
const SIZE_VAL_X: i32 = 179;
const SIZE_ROW_H: i32 = 22;

const STYLE_START_X: i32 = 11;
const STYLE_PILL_W: i32 = 45;
const STYLE_PILL_GAP: i32 = 4;
const STYLE_ROW_H: i32 = 22;

const POS_START_X: i32 = 11;
const POS_PILL_W: i32 = 36;
const POS_PILL_GAP: i32 = 3;

/// Hit-test result for the interactive per-tool Color & Style Picker popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorPickerHit {
    SvSquare { s: u8, v: u8 },
    HueSlider { h: u16 },
    Preset(u32),
    Eyedropper,
    Close,
    SizeSlider { size: u8 },
    SizeStep(i8),
    StrokeStyle(StrokeStyle),
    TextPosition(TextPosition),
    DoubleArrow(bool),
    FontFamily(FontFamily),
    ToggleBold,
    ToggleItalic,
    Inside,
}

/// Returns the dynamic popup height in pixels for `tool`.
#[inline]
#[must_use]
pub const fn color_popup_height(tool: ToolKind) -> i32 {
    if !tool.has_color() {
        return if tool.has_size() { 72 } else { COLOR_POPUP_H };
    }
    let mut h = COLOR_POPUP_H; // 186 px: SV + Hue + Preview/Hex/Eye/Close + 8 Presets
    if tool.has_size() {
        h += 32; // Divider + Size slider row
    }
    if tool.supports_stroke_style() || matches!(tool, ToolKind::Text) {
        h += 30; // Stroke Style (4 patterns) OR Text (Sans/Serif/Mono + B/I)
    }
    if tool.supports_caption() {
        h += 28; // Caption Text Position row (TOP/MID/BOT/STA-LFT/END-RGT)
    }
    if matches!(tool, ToolKind::Arrow) {
        h += 28; // Arrow head style row (`--->` vs `<--->`)
    }
    h
}

#[inline]
const fn size_row_y_off(tool: ToolKind) -> i32 {
    if tool.has_color() { 192 } else { 40 }
}

#[inline]
const fn extra_row_y_off(tool: ToolKind) -> i32 {
    size_row_y_off(tool) + 28
}

#[inline]
const fn pos_row_y_off(tool: ToolKind) -> i32 {
    if tool.supports_stroke_style() {
        extra_row_y_off(tool) + 28
    } else {
        extra_row_y_off(tool)
    }
}

#[inline]
const fn arrow_row_y_off(tool: ToolKind) -> i32 {
    pos_row_y_off(tool) + 28
}

/// Pure integer HSV (`h: 0..360`, `s: 0..=255`, `v: 0..=255`) to opaque ARGB8888 conversion.
#[must_use]
pub const fn hsv_to_rgb(h: u16, s: u8, v: u8) -> u32 {
    let h = h % 360;
    let region = h / 60;
    let rem = (h % 60) as u32;
    let v32 = v as u32;
    let s32 = s as u32;
    let p = (v32 * (255 - s32)) / 255;
    let q = (v32 * (255 - (s32 * rem) / 60)) / 255;
    let t = (v32 * (255 - (s32 * (60 - rem)) / 60)) / 255;
    let (r, g, b) = match region {
        0 => (v32, t, p),
        1 => (q, v32, p),
        2 => (p, v32, t),
        3 => (p, q, v32),
        4 => (t, p, v32),
        _ => (v32, p, q),
    };
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

/// Pure integer RGB (`0xAARRGGBB`) to HSV (`h: 0..360`, `s: 0..=255`, `v: 0..=255`) conversion.
#[must_use]
pub const fn rgb_to_hsv(color: u32) -> (u16, u8, u8) {
    let r = ((color >> 16) & 0xFF) as i32;
    let g = ((color >> 8) & 0xFF) as i32;
    let b = (color & 0xFF) as i32;
    let max = if r >= g && r >= b {
        r
    } else if g >= b {
        g
    } else {
        b
    };
    let min = if r <= g && r <= b {
        r
    } else if g <= b {
        g
    } else {
        b
    };
    let delta = max - min;
    let v = max as u8;
    let s = if max == 0 {
        0
    } else {
        ((delta * 255) / max) as u8
    };
    let h = if delta == 0 {
        0
    } else if max == r {
        let mut d = (60 * (g - b)) / delta;
        if d < 0 {
            d += 360;
        }
        d as u16
    } else if max == g {
        ((60 * (b - r)) / delta + 120) as u16
    } else {
        ((60 * (r - g)) / delta + 240) as u16
    };
    (h % 360, s, v)
}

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

/// Computes total width of the unified single-row bottom toolbar.
const fn total_toolbar_width() -> u32 {
    let mut w = BAR_PAD_X * 2;
    let mut i = 0;
    while i < ToolbarButton::BAR_BUTTONS.len() {
        let btn = ToolbarButton::BAR_BUTTONS[i];
        w += btn.width();
        if i + 1 < ToolbarButton::BAR_BUTTONS.len() {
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
const PIN_BTN_W: u32 = 28;
const PIN_BTN_GAP: i32 = 6;

/// Computes the screen-space rectangle of the floating **Pin** button centered horizontally
/// at the top of the screenshot selection frame (nudged right of the Dimension Badge on narrow crops).
#[must_use]
pub fn pin_button_rect(selection: Rect, screen_w: u32, screen_h: u32) -> Rect {
    let badge = crate::compositor::dimension_badge_rect(selection, screen_w, screen_h);
    let w = PIN_BTN_W;
    let h = badge.h;
    let max_x = (screen_w as i32 - w as i32 - 4).max(0);
    let centered_x = selection.x + (selection.w as i32) / 2 - (w as i32) / 2;
    let min_after_badge = badge.x + badge.w as i32 + PIN_BTN_GAP;
    let x = centered_x.max(min_after_badge).clamp(4.min(max_x), max_x);
    Rect::new(x, badge.y, w, h)
}

/// Returns the top Pin button rectangle expanded by 2px at the bottom to include its drop shadow.
#[must_use]
pub fn pin_button_visual_rect(selection: Rect, screen_w: u32, screen_h: u32) -> Rect {
    let r = pin_button_rect(selection, screen_w, screen_h);
    Rect::new(r.x, r.y, r.w, r.h + 3)
}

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

/// Precomputed X offsets (relative to `bar.x`) for every button in `ToolbarButton::BAR_BUTTONS`,
/// enabling O(1) `button_rect` lookups and single-pass O(N) hit-testing & rendering.
const BAR_BUTTON_X_OFFSETS: [i32; ToolbarButton::BAR_BUTTONS.len()] = {
    let mut offsets = [0i32; ToolbarButton::BAR_BUTTONS.len()];
    let mut x = BAR_PAD_X as i32;
    let mut i = 0;
    while i < ToolbarButton::BAR_BUTTONS.len() {
        let btn = ToolbarButton::BAR_BUTTONS[i];
        offsets[i] = x;
        x += btn.width() as i32;
        x += if btn.has_divider_after() {
            DIVIDER_SLOT_W as i32
        } else {
            BTN_GAP as i32
        };
        i += 1;
    }
    offsets
};

#[inline]
const fn bar_button_index(btn: ToolbarButton) -> Option<usize> {
    let raw = btn as usize;
    if raw < ToolbarButton::Pin as usize {
        Some(raw)
    } else if raw > ToolbarButton::Pin as usize && raw <= ToolbarButton::Cancel as usize {
        Some(raw - 1)
    } else {
        None
    }
}

/// Computes the screen-space rectangle of a specific bottom-toolbar button in O(1).
#[must_use]
pub fn button_rect(bar: Rect, target: ToolbarButton) -> Rect {
    let Some(idx) = bar_button_index(target) else {
        return Rect::default();
    };
    let bw = target.width();
    let bh = target.height();
    let by = bar.y + ((bar.h.saturating_sub(bh)) / 2) as i32;
    Rect::new(bar.x + BAR_BUTTON_X_OFFSETS[idx], by, bw, bh)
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

/// Hit-tests `(x, y)` against the top Pin button and visible bottom toolbar buttons,
/// skipping bits set in `hidden_mask`.
#[must_use]
pub fn hit_test_masked(
    selection: Rect,
    screen_w: u32,
    screen_h: u32,
    x: i32,
    y: i32,
    hidden_mask: u32,
) -> Option<ToolbarButton> {
    if (hidden_mask & (1u32 << (ToolbarButton::Pin as u32))) == 0 {
        let pr = pin_button_rect(selection, screen_w, screen_h);
        if x >= pr.x && y >= pr.y && x < pr.x + pr.w as i32 && y < pr.y + pr.h as i32 {
            return Some(ToolbarButton::Pin);
        }
    }

    let bar = toolbar_rect(selection, screen_w, screen_h);
    if x < bar.x || y < bar.y || x >= bar.x + bar.w as i32 || y >= bar.y + bar.h as i32 {
        return None;
    }
    for btn in ToolbarButton::BAR_BUTTONS {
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

/// Bounding rectangle of the interactive HSV Color Picker popup centered at `(cx, cy)`
/// for a specific `tool` (height adapts to show Size / Stroke Style / Text Font controls).
#[must_use]
pub const fn color_popup_rect(cx: i32, cy: i32, tool: ToolKind) -> Rect {
    let h = color_popup_height(tool);
    Rect::new(
        cx - COLOR_POPUP_W / 2,
        cy - h / 2,
        COLOR_POPUP_W as u32,
        (h + 3) as u32, // includes 2px soft shadow
    )
}

/// Bounding rectangle of the base HSV Color Picker popup centered at `(cx, cy)`.
#[must_use]
pub fn color_wheel_rect(cx: i32, cy: i32) -> Rect {
    color_popup_rect(cx, cy, ToolKind::Select)
}

/// Computes `(s, v)` clamped inside the SV square for pointer `(x, y)` on `tool`'s popup.
#[must_use]
pub fn color_picker_sv_from_pos_for_tool(cx: i32, cy: i32, x: i32, y: i32, tool: ToolKind) -> (u8, u8) {
    let h = color_popup_height(tool);
    let bx = cx - COLOR_POPUP_W / 2 + SV_OFF_X;
    let by = cy - h / 2 + SV_OFF_Y;
    let lx = (x - bx).clamp(0, SV_W - 1);
    let ly = (y - by).clamp(0, SV_H - 1);
    let s = ((lx * 255) / (SV_W - 1)) as u8;
    let v = (255 - (ly * 255) / (SV_H - 1)) as u8;
    (s, v)
}

/// Computes `(s, v)` clamped inside the SV square for pointer `(x, y)` (base popup height).
#[must_use]
pub fn color_picker_sv_from_pos(cx: i32, cy: i32, x: i32, y: i32) -> (u8, u8) {
    color_picker_sv_from_pos_for_tool(cx, cy, x, y, ToolKind::Select)
}

/// Computes `hue (0..360)` clamped inside the vertical Hue slider for pointer `y` on `tool`'s popup.
#[must_use]
pub fn color_picker_hue_from_pos_for_tool(cy: i32, y: i32, tool: ToolKind) -> u16 {
    let h = color_popup_height(tool);
    let by = cy - h / 2 + SV_OFF_Y;
    let ly = (y - by).clamp(0, SV_H - 1);
    ((ly * 359) / (SV_H - 1)) as u16
}

/// Computes `hue (0..360)` clamped inside the vertical Hue slider for pointer `y` (base popup height).
#[must_use]
pub fn color_picker_hue_from_pos(cy: i32, y: i32) -> u16 {
    color_picker_hue_from_pos_for_tool(cy, y, ToolKind::Select)
}

/// Computes the clamped tool size from horizontal pointer `x` on the popup's Size Slider.
#[must_use]
pub fn color_picker_size_from_pos(cx: i32, x: i32, tool: ToolKind) -> u8 {
    let (min_s, max_s) = tool.size_range();
    let track_x = cx - COLOR_POPUP_W / 2 + SIZE_SLIDER_X;
    let lx = (x - track_x).clamp(0, SIZE_SLIDER_W);
    let span = (max_s - min_s) as i32;
    let val = min_s as i32 + (lx * span + SIZE_SLIDER_W / 2) / SIZE_SLIDER_W;
    val.clamp(min_s as i32, max_s as i32) as u8
}

/// Hit-tests `(x, y)` against the interactive per-tool Color & Style Picker popup centered at `(cx, cy)`.
#[must_use]
pub fn color_picker_hit_test_for_tool(
    cx: i32,
    cy: i32,
    x: i32,
    y: i32,
    tool: ToolKind,
) -> Option<ColorPickerHit> {
    let ph = color_popup_height(tool);
    let bx = cx - COLOR_POPUP_W / 2;
    let by = cy - ph / 2;
    if x < bx || y < by || x >= bx + COLOR_POPUP_W || y >= by + ph {
        return None;
    }

    if tool.has_color() || !tool.has_size() {
        // 1. SV Square
        let sv_x = bx + SV_OFF_X;
        let sv_y = by + SV_OFF_Y;
        if x >= sv_x && y >= sv_y && x < sv_x + SV_W && y < sv_y + SV_H {
            let (s, v) = color_picker_sv_from_pos_for_tool(cx, cy, x, y, tool);
            return Some(ColorPickerHit::SvSquare { s, v });
        }

        // 2. Hue Slider (allow 3px horizontal grab tolerance)
        let hx = bx + HUE_OFF_X;
        if x >= hx - 3 && y >= sv_y && x < hx + HUE_W + 3 && y < sv_y + SV_H {
            return Some(ColorPickerHit::HueSlider {
                h: color_picker_hue_from_pos_for_tool(cy, y, tool),
            });
        }

        // 3. Eyedropper button
        let ex = bx + EYE_OFF_X;
        let ey = by + EYE_OFF_Y;
        if x >= ex && y >= ey && x < ex + EYE_SIZE && y < ey + EYE_SIZE {
            return Some(ColorPickerHit::Eyedropper);
        }

        // 3b. Done / Close button
        let dx_btn = bx + CLOSE_OFF_X;
        let dy_btn = by + CLOSE_OFF_Y;
        if x >= dx_btn && y >= dy_btn && x < dx_btn + CLOSE_SIZE && y < dy_btn + CLOSE_SIZE {
            return Some(ColorPickerHit::Close);
        }

        // 4. Quick preset circles
        let r2 = (PRESET_RADIUS + 2) * (PRESET_RADIUS + 2);
        for (i, &col) in QUICK_COLORS.iter().enumerate() {
            let px = bx + PRESET_START_X + (i as i32) * PRESET_STEP_X;
            let py = by + PRESET_Y;
            let dx = x - px;
            let dy = y - py;
            if dx * dx + dy * dy <= r2 {
                return Some(ColorPickerHit::Preset(col));
            }
        }
    } else {
        // Compact header close button for non-colored tools (Pixelate / Blur / Eraser)
        let dx_btn = bx + CLOSE_OFF_X;
        let dy_btn = by + 8;
        if x >= dx_btn && y >= dy_btn && x < dx_btn + CLOSE_SIZE && y < dy_btn + CLOSE_SIZE {
            return Some(ColorPickerHit::Close);
        }
    }

    // 5. Size row ([-] + Slider + [+])
    if tool.has_size() {
        let sy = by + size_row_y_off(tool);
        if y >= sy && y < sy + SIZE_ROW_H {
            if x >= bx + SIZE_MINUS_X && x < bx + SIZE_MINUS_X + SIZE_BTN_W {
                return Some(ColorPickerHit::SizeStep(-1));
            }
            if x >= bx + SIZE_PLUS_X && x < bx + SIZE_PLUS_X + SIZE_BTN_W {
                return Some(ColorPickerHit::SizeStep(1));
            }
            if x >= bx + SIZE_SLIDER_X - 4 && x <= bx + SIZE_SLIDER_X + SIZE_SLIDER_W + 4 {
                return Some(ColorPickerHit::SizeSlider {
                    size: color_picker_size_from_pos(cx, x, tool),
                });
            }
        }
    }

    // 6. Extra tool row: Stroke Style OR Text Typography
    let ey = by + extra_row_y_off(tool);
    if tool.supports_stroke_style() && y >= ey && y < ey + STYLE_ROW_H {
        for (i, &st) in StrokeStyle::ALL.iter().enumerate() {
            let px = bx + STYLE_START_X + (i as i32) * (STYLE_PILL_W + STYLE_PILL_GAP);
            if x >= px && x < px + STYLE_PILL_W {
                return Some(ColorPickerHit::StrokeStyle(st));
            }
        }
    } else if tool == ToolKind::Text && y >= ey && y < ey + STYLE_ROW_H {
        if x >= bx + 10 && x < bx + 52 {
            return Some(ColorPickerHit::FontFamily(FontFamily::Sans));
        }
        if x >= bx + 56 && x < bx + 102 {
            return Some(ColorPickerHit::FontFamily(FontFamily::Serif));
        }
        if x >= bx + 106 && x < bx + 148 {
            return Some(ColorPickerHit::FontFamily(FontFamily::Mono));
        }
        if x >= bx + 154 && x < bx + 177 {
            return Some(ColorPickerHit::ToggleBold);
        }
        if x >= bx + 181 && x < bx + 204 {
            return Some(ColorPickerHit::ToggleItalic);
        }
    }

    // 7. Caption Text Position row (TOP / MID / BOT / STA-LFT / END-RGT)
    if tool.supports_caption() {
        let py = by + pos_row_y_off(tool);
        if y >= py && y < py + STYLE_ROW_H {
            for (i, &pos) in TextPosition::ALL.iter().enumerate() {
                let px = bx + POS_START_X + (i as i32) * (POS_PILL_W + POS_PILL_GAP);
                if x >= px && x < px + POS_PILL_W {
                    return Some(ColorPickerHit::TextPosition(pos));
                }
            }
        }
    }

    // 8. Arrow head style row (`--->` single-head vs `<--->` double-head)
    if tool == ToolKind::Arrow {
        let ay = by + arrow_row_y_off(tool);
        if y >= ay && y < ay + STYLE_ROW_H {
            if x >= bx + 10 && x < bx + 104 {
                return Some(ColorPickerHit::DoubleArrow(false));
            }
            if x >= bx + 110 && x < bx + 204 {
                return Some(ColorPickerHit::DoubleArrow(true));
            }
        }
    }

    Some(ColorPickerHit::Inside)
}

/// Hit-tests `(x, y)` against the base HSV Color Picker popup centered at `(cx, cy)`.
#[must_use]
pub fn color_picker_hit_test(cx: i32, cy: i32, x: i32, y: i32) -> Option<ColorPickerHit> {
    color_picker_hit_test_for_tool(cx, cy, x, y, ToolKind::Select)
}

/// Renders the interactive per-tool Color & Style Picker popup clipped strictly to `band`.
#[allow(clippy::too_many_arguments)]
pub fn render_color_popup_band(
    scratch: &mut [u32],
    band: Rect,
    cx: i32,
    cy: i32,
    tool: ToolKind,
    style: ToolStyle,
    hue: u16,
    sat: u8,
    val: u8,
) {
    let vis_outer = color_popup_rect(cx, cy, tool);
    if vis_outer.intersect(band).is_none() {
        return;
    }

    let ph = color_popup_height(tool);
    let bx = cx - COLOR_POPUP_W / 2;
    let by = cy - ph / 2;
    let popup = Rect::new(bx, by, COLOR_POPUP_W as u32, ph as u32);
    let active_color = style.color | 0xFF00_0000;

    // Drop shadow + dark translucent card + 1px border.
    let shadow = Rect::new(bx + 2, by + 2, (COLOR_POPUP_W - 4) as u32, ph as u32);
    fill_rounded_rect_clipped(scratch, band, shadow, 10, theme::SHADOW_COLOR);
    fill_rounded_rect_clipped(scratch, band, popup, 10, theme::SURFACE_BG);
    stroke_rounded_rect_clipped(scratch, band, popup, 10, theme::SURFACE_BORDER);

    let stride = band.w as usize;

    if tool.has_color() || !tool.has_size() {
        // 1. SV Square (166 × 114 px): hoist loop-invariant pure hue and step linearly per row.
        let sv_rect = Rect::new(bx + SV_OFF_X, by + SV_OFF_Y, SV_W as u32, SV_H as u32);
        if let Some(vis) = sv_rect.intersect(band) {
            let pure = hsv_to_rgb(hue, 255, 255);
            let pr = (pure >> 16) & 0xFF;
            let pg = (pure >> 8) & 0xFF;
            let pb = pure & 0xFF;
            let sv_w_m1 = (SV_W - 1) as u32;
            let start_lx = (vis.x - sv_rect.x) as u32;
            let vis_w = vis.w as usize;
            let dst_x0 = (vis.x - band.x) as usize;
            for y in vis.y..vis.y + vis.h as i32 {
                let ly = y - sv_rect.y;
                let v = (255 - (ly * 255) / (SV_H - 1)) as u32;
                let r_hi = (v * pr) / 255;
                let g_hi = (v * pg) / 255;
                let b_hi = (v * pb) / 255;
                let step_r = ((v - r_hi) << 16) / sv_w_m1;
                let step_g = ((v - g_hi) << 16) / sv_w_m1;
                let step_b = ((v - b_hi) << 16) / sv_w_m1;
                let mut acc_r = (v << 16) - step_r * start_lx;
                let mut acc_g = (v << 16) - step_g * start_lx;
                let mut acc_b = (v << 16) - step_b * start_lx;
                let row_off = ((y - band.y) as usize) * stride + dst_x0;
                for dx in 0..vis_w {
                    let r = (acc_r + 0x8000) >> 16;
                    let g = (acc_g + 0x8000) >> 16;
                    let b = (acc_b + 0x8000) >> 16;
                    scratch[row_off + dx] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
                    acc_r = acc_r.saturating_sub(step_r);
                    acc_g = acc_g.saturating_sub(step_g);
                    acc_b = acc_b.saturating_sub(step_b);
                }
            }
        }
        stroke_rounded_rect_clipped(scratch, band, sv_rect, 2, theme::SURFACE_BORDER);

        // SV selection crosshair ring
        let cur_sx = sv_rect.x as f32 + ((sat as f32) * (SV_W - 1) as f32 / 255.0) + 0.5;
        let cur_sy = sv_rect.y as f32 + (((255 - val) as f32) * (SV_H - 1) as f32 / 255.0) + 0.5;
        draw_circle_ring_aa(scratch, band, cur_sx, cur_sy, 5.2, 0.9, 0xCC00_0000);
        draw_circle_ring_aa(scratch, band, cur_sx, cur_sy, 4.2, 0.9, theme::WHITE);

        // 2. Vertical Hue Slider (16 × 114 px)
        let hue_rect = Rect::new(bx + HUE_OFF_X, by + SV_OFF_Y, HUE_W as u32, SV_H as u32);
        if let Some(vis) = hue_rect.intersect(band) {
            for y in vis.y..vis.y + vis.h as i32 {
                let ly = y - hue_rect.y;
                let h = ((ly * 359) / (SV_H - 1)) as u16;
                let col = hsv_to_rgb(h, 255, 255);
                let row_off = ((y - band.y) as usize) * stride;
                for x in vis.x..vis.x + vis.w as i32 {
                    scratch[row_off + (x - band.x) as usize] = col;
                }
            }
        }
        stroke_rounded_rect_clipped(scratch, band, hue_rect, 2, theme::SURFACE_BORDER);

        // Hue thumb bar
        let hy = hue_rect.y + ((hue as i32) * (SV_H - 1)) / 359;
        let thumb = Rect::new(hue_rect.x - 2, hy - 2, (HUE_W + 4) as u32, 5);
        fill_rounded_rect_clipped(scratch, band, thumb, 2, theme::WHITE);
        stroke_rounded_rect_clipped(scratch, band, thumb, 2, 0xCC00_0000);

        // 3. Preview swatch + live #RRGGBB hex + Eyedropper button
        let prev = Rect::new(bx + 10, by + 132, 26, 20);
        fill_rounded_rect_clipped(scratch, band, prev, 4, active_color);
        stroke_rounded_rect_clipped(scratch, band, prev, 4, theme::SURFACE_BORDER);

        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let hex_buf = [
            b'#',
            HEX[((active_color >> 20) & 0xF) as usize],
            HEX[((active_color >> 16) & 0xF) as usize],
            HEX[((active_color >> 12) & 0xF) as usize],
            HEX[((active_color >> 8) & 0xF) as usize],
            HEX[((active_color >> 4) & 0xF) as usize],
            HEX[(active_color & 0xF) as usize],
        ];
        draw_ascii_5x7(scratch, band, bx + 44, by + 139, &hex_buf, theme::WHITE);

        // Eyedropper button (24×24)
        let eye = Rect::new(bx + EYE_OFF_X, by + EYE_OFF_Y, EYE_SIZE as u32, EYE_SIZE as u32);
        fill_rounded_rect_clipped(scratch, band, eye, 5, theme::BTN_HOVER_BG);
        stroke_rounded_rect_clipped(scratch, band, eye, 5, theme::SURFACE_BORDER);
        {
            const EYE_SEGS: [[u8; 4]; 5] = [
                [115, 25, 135, 45], // bulb
                [95, 35, 125, 65],  // collar
                [108, 48, 52, 104], // barrel top
                [112, 52, 56, 108], // barrel bottom
                [54, 106, 28, 132], // tip
            ];
            let mut c = IconCanvas::centered(scratch, band, eye, 14.0, 0.72);
            c.segs(&EYE_SEGS, theme::ICON_DEFAULT);
        }

        // Done / Close button (24×24, Rust Orange accent with white checkmark)
        let done = Rect::new(
            bx + CLOSE_OFF_X,
            by + CLOSE_OFF_Y,
            CLOSE_SIZE as u32,
            CLOSE_SIZE as u32,
        );
        fill_rounded_rect_clipped(scratch, band, done, 5, theme::ACCENT_ORANGE);
        {
            const CHECK_SEGS: [[u8; 4]; 2] = [
                [35, 84, 68, 117],
                [68, 117, 126, 46],
            ];
            let mut c = IconCanvas::centered(scratch, band, done, 14.0, 0.85);
            c.segs(&CHECK_SEGS, theme::WHITE);
        }

        // 4. 8 Quick-access preset swatches
        for (i, &col) in QUICK_COLORS.iter().enumerate() {
            let sx = (bx + PRESET_START_X + (i as i32) * PRESET_STEP_X) as f32 + 0.5;
            let sy = (by + PRESET_Y) as f32 + 0.5;
            draw_circle_fill_aa(scratch, band, sx, sy, PRESET_RADIUS as f32, col);
            if (col & 0x00FF_FFFF) == (active_color & 0x00FF_FFFF) {
                draw_circle_ring_aa(
                    scratch,
                    band,
                    sx,
                    sy,
                    (PRESET_RADIUS + 2) as f32,
                    0.9,
                    theme::WHITE,
                );
            } else {
                draw_circle_ring_aa(
                    scratch,
                    band,
                    sx,
                    sy,
                    PRESET_RADIUS as f32,
                    0.6,
                    theme::SURFACE_BORDER,
                );
            }
        }
    } else {
        // Compact header for non-colored tools (Pixelate / Blur / Eraser)
        let title: &[u8] = match tool {
            ToolKind::Eraser => b"ERASER SIZE",
            ToolKind::Blur => b"BLUR RADIUS",
            _ => b"REDACT SIZE",
        };
        draw_ascii_5x7(scratch, band, bx + 12, by + 16, title, theme::WHITE);
        let done = Rect::new(bx + CLOSE_OFF_X, by + 8, CLOSE_SIZE as u32, CLOSE_SIZE as u32);
        fill_rounded_rect_clipped(scratch, band, done, 5, theme::ACCENT_ORANGE);
        const CHECK_SEGS: [[u8; 4]; 2] = [
            [35, 84, 68, 117],
            [68, 117, 126, 46],
        ];
        let mut c = IconCanvas::centered(scratch, band, done, 14.0, 0.85);
        c.segs(&CHECK_SEGS, theme::WHITE);
    }

    // 5. Size row (divider + [-] + horizontal slider + [+] + value readout)
    if tool.has_size() {
        let sy = by + size_row_y_off(tool);
        if tool.has_color() {
            for x in (bx + 10)..(bx + COLOR_POPUP_W - 10) {
                put_blend(scratch, band, x, sy - 6, theme::DIVIDER);
            }
        }
        // [-] button
        let minus_r = Rect::new(bx + SIZE_MINUS_X, sy, SIZE_BTN_W as u32, SIZE_ROW_H as u32);
        fill_rounded_rect_clipped(scratch, band, minus_r, 4, theme::BTN_HOVER_BG);
        stroke_rounded_rect_clipped(scratch, band, minus_r, 4, theme::SURFACE_BORDER);
        draw_capsule_aa(
            scratch,
            band,
            (minus_r.x + 6) as f32,
            (minus_r.y + SIZE_ROW_H / 2) as f32,
            (minus_r.x + SIZE_BTN_W - 6) as f32,
            (minus_r.y + SIZE_ROW_H / 2) as f32,
            0.8,
            theme::WHITE,
        );

        // Slider track + active fill + thumb
        let (min_s, max_s) = tool.size_range();
        let clamped = style.size.clamp(min_s, max_s);
        let span = (max_s - min_s).max(1) as i32;
        let fill_w = (((clamped - min_s) as i32 * SIZE_SLIDER_W) / span).clamp(0, SIZE_SLIDER_W);
        let track_y = sy + SIZE_ROW_H / 2 - 2;
        let track_r = Rect::new(bx + SIZE_SLIDER_X, track_y, SIZE_SLIDER_W as u32, 4);
        fill_rounded_rect_clipped(scratch, band, track_r, 2, 0xFF3A_3F4B);
        if fill_w > 0 {
            let active_r = Rect::new(bx + SIZE_SLIDER_X, track_y, fill_w as u32, 4);
            let bar_col = if tool.has_color() && color_luminance(active_color) >= 52 {
                active_color
            } else {
                theme::ACCENT_ORANGE
            };
            fill_rounded_rect_clipped(scratch, band, active_r, 2, bar_col);
        }
        let thumb_x = (bx + SIZE_SLIDER_X + fill_w) as f32;
        let thumb_y = (sy + SIZE_ROW_H / 2) as f32;
        draw_circle_fill_aa(scratch, band, thumb_x, thumb_y, 5.2, theme::WHITE);
        draw_circle_ring_aa(scratch, band, thumb_x, thumb_y, 5.2, 0.7, 0xCC00_0000);

        // [+] button
        let plus_r = Rect::new(bx + SIZE_PLUS_X, sy, SIZE_BTN_W as u32, SIZE_ROW_H as u32);
        fill_rounded_rect_clipped(scratch, band, plus_r, 4, theme::BTN_HOVER_BG);
        stroke_rounded_rect_clipped(scratch, band, plus_r, 4, theme::SURFACE_BORDER);
        let pcx = (plus_r.x + SIZE_BTN_W / 2) as f32;
        let pcy = (plus_r.y + SIZE_ROW_H / 2) as f32;
        draw_capsule_aa(scratch, band, pcx - 4.0, pcy, pcx + 4.0, pcy, 0.8, theme::WHITE);
        draw_capsule_aa(scratch, band, pcx, pcy - 4.0, pcx, pcy + 4.0, 0.8, theme::WHITE);

        // 2-digit numeric value readout (e.g. "03", "24")
        let num_buf = [b'0' + (clamped / 10) % 10, b'0' + (clamped % 10)];
        draw_ascii_5x7(scratch, band, bx + SIZE_VAL_X, sy + 7, &num_buf, theme::WHITE);
    }

    // 6. Extra row: Stroke Style (Solid / Dashed / Dotted) OR Text Typography (Sans/Serif/Mono + B/I)
    let ey = by + extra_row_y_off(tool);
    if tool.supports_stroke_style() {
        let preview_col = if color_luminance(active_color) >= 52 {
            active_color
        } else {
            theme::WHITE
        };
        for (i, &st) in StrokeStyle::ALL.iter().enumerate() {
            let px = bx + STYLE_START_X + (i as i32) * (STYLE_PILL_W + STYLE_PILL_GAP);
            let pr = Rect::new(px, ey, STYLE_PILL_W as u32, STYLE_ROW_H as u32);
            let active = style.stroke_style == st;
            fill_rounded_rect_clipped(
                scratch,
                band,
                pr,
                5,
                if active { theme::ACTIVE_TINT } else { theme::BTN_HOVER_BG },
            );
            stroke_rounded_rect_clipped(
                scratch,
                band,
                pr,
                5,
                if active { theme::ACCENT_ORANGE } else { theme::SURFACE_BORDER },
            );
            let cy_line = (ey + STYLE_ROW_H / 2) as f32;
            let x0 = (px + 7) as f32;
            let x1 = (px + STYLE_PILL_W - 7) as f32;
            match st {
                StrokeStyle::Solid => {
                    draw_capsule_aa(scratch, band, x0, cy_line, x1, cy_line, 1.3, preview_col);
                }
                StrokeStyle::Dashed => {
                    draw_capsule_aa(scratch, band, x0, cy_line, x0 + 7.5, cy_line, 1.3, preview_col);
                    draw_capsule_aa(scratch, band, x0 + 12.0, cy_line, x0 + 19.5, cy_line, 1.3, preview_col);
                    draw_capsule_aa(scratch, band, x0 + 24.0, cy_line, x1, cy_line, 1.3, preview_col);
                }
                StrokeStyle::Dotted => {
                    for d in 0..4 {
                        let dx = x0 + 2.0 + (d as f32) * 9.0;
                        draw_circle_fill_aa(scratch, band, dx, cy_line, 1.7, preview_col);
                    }
                }
                StrokeStyle::DashDot => {
                    // Alternating `- . - .` preview
                    draw_capsule_aa(scratch, band, x0, cy_line, x0 + 8.0, cy_line, 1.3, preview_col);
                    draw_circle_fill_aa(scratch, band, x0 + 13.5, cy_line, 1.7, preview_col);
                    draw_capsule_aa(scratch, band, x0 + 19.0, cy_line, x0 + 27.0, cy_line, 1.3, preview_col);
                    draw_circle_fill_aa(scratch, band, x1, cy_line, 1.7, preview_col);
                }
            }
        }
    } else if tool == ToolKind::Text {
        let font_pills: [(FontFamily, i32, u32, &[u8]); 3] = [
            (FontFamily::Sans, 10, 42, b"SANS"),
            (FontFamily::Serif, 56, 46, b"SERIF"),
            (FontFamily::Mono, 106, 42, b"MONO"),
        ];
        for (fam, ox, pw, lbl) in font_pills {
            let pr = Rect::new(bx + ox, ey, pw, STYLE_ROW_H as u32);
            let active = style.font_family == fam;
            fill_rounded_rect_clipped(
                scratch,
                band,
                pr,
                5,
                if active { theme::ACTIVE_TINT } else { theme::BTN_HOVER_BG },
            );
            stroke_rounded_rect_clipped(
                scratch,
                band,
                pr,
                5,
                if active { theme::ACCENT_ORANGE } else { theme::SURFACE_BORDER },
            );
            let text_w = (lbl.len() as i32) * 6 - 1;
            let tx = pr.x + (pr.w as i32 - text_w) / 2;
            draw_ascii_5x7(
                scratch,
                band,
                tx,
                ey + 7,
                lbl,
                if active { theme::ACCENT_ORANGE } else { theme::WHITE },
            );
        }

        // Bold [B] toggle
        let b_rect = Rect::new(bx + 154, ey, 23, STYLE_ROW_H as u32);
        fill_rounded_rect_clipped(
            scratch,
            band,
            b_rect,
            5,
            if style.bold { theme::ACCENT_ORANGE } else { theme::BTN_HOVER_BG },
        );
        stroke_rounded_rect_clipped(
            scratch,
            band,
            b_rect,
            5,
            if style.bold { theme::ACCENT_ORANGE } else { theme::SURFACE_BORDER },
        );
        draw_ascii_5x7(scratch, band, b_rect.x + 9, ey + 7, b"B", theme::WHITE);

        // Italic [I] toggle
        let i_rect = Rect::new(bx + 181, ey, 23, STYLE_ROW_H as u32);
        fill_rounded_rect_clipped(
            scratch,
            band,
            i_rect,
            5,
            if style.italic { theme::ACCENT_ORANGE } else { theme::BTN_HOVER_BG },
        );
        stroke_rounded_rect_clipped(
            scratch,
            band,
            i_rect,
            5,
            if style.italic { theme::ACCENT_ORANGE } else { theme::SURFACE_BORDER },
        );
        draw_ascii_5x7(scratch, band, i_rect.x + 9, ey + 7, b"I", theme::WHITE);
    }

    // 7. Caption Text Position row for caption-capable shapes
    if tool.supports_caption() {
        let py = by + pos_row_y_off(tool);
        let is_lin = tool.is_linear_caption();
        for (i, &pos) in TextPosition::ALL.iter().enumerate() {
            let px = bx + POS_START_X + (i as i32) * (POS_PILL_W + POS_PILL_GAP);
            let pr = Rect::new(px, py, POS_PILL_W as u32, STYLE_ROW_H as u32);
            let active = style.text_pos == pos;
            fill_rounded_rect_clipped(
                scratch,
                band,
                pr,
                5,
                if active { theme::ACTIVE_TINT } else { theme::BTN_HOVER_BG },
            );
            stroke_rounded_rect_clipped(
                scratch,
                band,
                pr,
                5,
                if active { theme::ACCENT_ORANGE } else { theme::SURFACE_BORDER },
            );
            let lbl = pos.short_label(is_lin);
            let tw = (lbl.len() as i32) * 6 - 1;
            draw_ascii_5x7(
                scratch,
                band,
                px + (POS_PILL_W - tw) / 2,
                py + 7,
                lbl,
                if active { theme::ACCENT_ORANGE } else { theme::WHITE },
            );
        }
    }

    // 8. Arrow head style row (`--->` vs `<--->`)
    if tool == ToolKind::Arrow {
        let ay = by + arrow_row_y_off(tool);
        let preview_col = if color_luminance(active_color) >= 52 {
            active_color
        } else {
            theme::WHITE
        };
        let pills = [(false, bx + 10), (true, bx + 110)];
        for (is_dbl, px) in pills {
            let pr = Rect::new(px, ay, 94, STYLE_ROW_H as u32);
            let active = style.double_arrow == is_dbl;
            fill_rounded_rect_clipped(
                scratch,
                band,
                pr,
                5,
                if active { theme::ACTIVE_TINT } else { theme::BTN_HOVER_BG },
            );
            stroke_rounded_rect_clipped(
                scratch,
                band,
                pr,
                5,
                if active { theme::ACCENT_ORANGE } else { theme::SURFACE_BORDER },
            );
            let cy_line = (ay + STYLE_ROW_H / 2) as f32;
            let x0 = (px + 18) as f32;
            let x1 = (px + 76) as f32;
            draw_capsule_aa(scratch, band, x0, cy_line, x1, cy_line, 1.2, preview_col);
            // Right arrowhead `>`
            draw_capsule_aa(scratch, band, x1 - 6.0, cy_line - 4.0, x1, cy_line, 1.1, preview_col);
            draw_capsule_aa(scratch, band, x1 - 6.0, cy_line + 4.0, x1, cy_line, 1.1, preview_col);
            if is_dbl {
                // Left arrowhead `<`
                draw_capsule_aa(scratch, band, x0 + 6.0, cy_line - 4.0, x0, cy_line, 1.1, preview_col);
                draw_capsule_aa(scratch, band, x0 + 6.0, cy_line + 4.0, x0, cy_line, 1.1, preview_col);
            }
        }
    }
}

/// Renders the base HSV Color Picker popup clipped strictly to `band` (legacy wrapper).
#[allow(clippy::too_many_arguments)]
pub fn render_color_wheel_band(
    scratch: &mut [u32],
    band: Rect,
    cx: i32,
    cy: i32,
    active_color: u32,
    hue: u16,
    sat: u8,
    val: u8,
) {
    let mut st = ToolStyle::default_for(ToolKind::Select, FontFamily::Sans);
    st.color = active_color | 0xFF00_0000;
    render_color_popup_band(scratch, band, cx, cy, ToolKind::Select, st, hue, sat, val);
}

/// Perceived luminance (`0..=255`) of an ARGB8888 color (used to keep dark tool icons visible).
#[inline]
pub const fn color_luminance(argb: u32) -> u32 {
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    (r * 299 + g * 587 + b * 114) / 1000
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
    tool_styles: &ToolStyleMap,
    hovered: Option<ToolbarButton>,
    can_undo: bool,
    can_redo: bool,
    hidden_mask: u32,
    bg_remove_mode: BgRemoveMode,
) {
    // 0. Top-of-selection floating Pin button (next to Dimension Pill Badge).
    if (hidden_mask & (1u32 << (ToolbarButton::Pin as u32))) == 0 {
        let pin_vis = pin_button_visual_rect(selection, screen_w, screen_h);
        if pin_vis.intersect(band).is_some() {
            let pr = pin_button_rect(selection, screen_w, screen_h);
            let is_hovered = hovered == Some(ToolbarButton::Pin);
            let shadow = Rect::new(pr.x + 1, pr.y + 2, pr.w.saturating_sub(2), pr.h);
            fill_rounded_rect_clipped(scratch, band, shadow, 6, theme::SHADOW_COLOR);
            fill_rounded_rect_clipped(
                scratch,
                band,
                pr,
                6,
                if is_hovered {
                    theme::BTN_HOVER_BG
                } else {
                    theme::SURFACE_BG
                },
            );
            stroke_rounded_rect_clipped(
                scratch,
                band,
                pr,
                6,
                if is_hovered {
                    theme::ACCENT_ORANGE
                } else {
                    theme::SURFACE_BORDER
                },
            );
            let icon_col = if is_hovered {
                theme::ACCENT_ORANGE
            } else {
                theme::ICON_DEFAULT
            };
            draw_icon_clipped(scratch, band, pr, ToolbarButton::Pin, icon_col, active_color);
        }
    }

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

    for btn in ToolbarButton::BAR_BUTTONS {
        let r = button_rect(bar, btn);
        let is_hidden = (hidden_mask & (1u32 << (btn as u32))) != 0;

        if !is_hidden && r.intersect(band).is_some() {
            let is_active = btn.as_tool() == Some(active_tool)
                || (btn == ToolbarButton::RemoveBg && bg_remove_mode.is_active());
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
                ToolbarButton::RemoveBg => {
                    if bg_remove_mode.is_active() {
                        fill_rounded_rect_clipped(scratch, band, r, 6, theme::ACTIVE_TINT);
                    } else if is_hovered {
                        fill_rounded_rect_clipped(scratch, band, r, 6, theme::BTN_HOVER_BG);
                    }
                    let col = match bg_remove_mode {
                        BgRemoveMode::Transparent => theme::ACCENT_ORANGE,
                        BgRemoveMode::White => theme::WHITE,
                        BgRemoveMode::Off => {
                            if is_hovered {
                                theme::ICON_HOVER
                            } else {
                                theme::ICON_DEFAULT
                            }
                        }
                    };
                    draw_icon_clipped(scratch, band, r, btn, col, active_color);
                }
                _ => {
                    let colored_tool = btn.as_tool().filter(|t| t.has_color());
                    if let Some(tool) = colored_tool {
                        let tcol = tool_styles.color(tool) | 0xFF00_0000;
                        let is_dark = color_luminance(tcol) < 52;
                        if is_active {
                            fill_rounded_rect_clipped(
                                scratch,
                                band,
                                r,
                                6,
                                if is_dark { 0x48FF_FFFF } else { theme::ACTIVE_TINT },
                            );
                            stroke_rounded_rect_clipped(
                                scratch,
                                band,
                                r,
                                6,
                                if is_dark { theme::ACCENT_ORANGE } else { tcol },
                            );
                        } else if is_hovered {
                            fill_rounded_rect_clipped(
                                scratch,
                                band,
                                r,
                                6,
                                if is_dark { 0x3CFF_FFFF } else { theme::BTN_HOVER_BG },
                            );
                        } else if is_dark {
                            // Subtle light pill backing so black/very-dark tool icons stay legible.
                            fill_rounded_rect_clipped(scratch, band, r, 6, 0x28FF_FFFF);
                        }
                        draw_icon_clipped(scratch, band, r, btn, tcol, active_color);
                    } else {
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
    let default_styles = ToolStyleMap::default();
    render_toolbar_band_full(
        scratch,
        band,
        selection,
        screen_w,
        screen_h,
        active_tool,
        theme::ACCENT_ORANGE,
        &default_styles,
        hovered,
        true,
        true,
        0,
        BgRemoveMode::Off,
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
        b'#' => [0b01010, 0b11111, 0b01010, 0b01010, 0b11111, 0b01010, 0b00000],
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
    let (anchor, br) = if btn == ToolbarButton::Pin {
        let pr = pin_button_rect(selection, screen_w, screen_h);
        (pr, pr)
    } else {
        let bar = toolbar_rect(selection, screen_w, screen_h);
        (bar, button_rect(bar, btn))
    };
    let w = TIP_PAD_X * 2 + char_count * TIP_CHAR_W;
    let h = TIP_H;

    let btn_cx = br.x + (br.w as i32) / 2;
    let max_x = (screen_w as i32 - w as i32 - 8).max(0);
    let x = (btn_cx - (w as i32) / 2).clamp(8.min(max_x), max_x);

    let above_y = anchor.y - h as i32 - TIP_GAP;
    let below_y = anchor.y + anchor.h as i32 + TIP_GAP + 2;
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

/// Normalized 16×16 SDF vector icon canvas (`theme-icon.md` Spec).
/// Uses compact fixed-point `u8` (tenths of a grid unit, `0..=160`) tables to keep binary size tiny.
struct IconCanvas<'a> {
    scratch: &'a mut [u32],
    band: Rect,
    ox: f32,
    oy: f32,
    scale: f32,
    half_w: f32,
}

impl<'a> IconCanvas<'a> {
    fn centered(scratch: &'a mut [u32], band: Rect, r: Rect, size: f32, half_w: f32) -> Self {
        let scale = size / 16.0;
        Self {
            scratch,
            band,
            ox: r.x as f32 + (r.w as f32 - size) * 0.5,
            oy: r.y as f32 + (r.h as f32 - size) * 0.5,
            scale,
            half_w: half_w * scale,
        }
    }

    fn at(scratch: &'a mut [u32], band: Rect, ox: f32, oy: f32, size: f32, half_w: f32) -> Self {
        let scale = size / 16.0;
        Self {
            scratch,
            band,
            ox,
            oy,
            scale,
            half_w: half_w * scale,
        }
    }

    fn segs(&mut self, segs: &[[u8; 4]], color: u32) {
        self.segs_w(segs, self.half_w, color);
    }

    fn segs_w(&mut self, segs: &[[u8; 4]], hw: f32, color: u32) {
        let s = self.scale * 0.1;
        for &[x0, y0, x1, y1] in segs {
            draw_capsule_aa(
                self.scratch,
                self.band,
                self.ox + (x0 as f32) * s,
                self.oy + (y0 as f32) * s,
                self.ox + (x1 as f32) * s,
                self.oy + (y1 as f32) * s,
                hw,
                color,
            );
        }
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        draw_circle_ring_aa(
            self.scratch,
            self.band,
            self.ox + cx * self.scale,
            self.oy + cy * self.scale,
            r * self.scale,
            self.half_w,
            color,
        );
    }

    fn disc(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        draw_circle_fill_aa(
            self.scratch,
            self.band,
            self.ox + cx * self.scale,
            self.oy + cy * self.scale,
            r * self.scale,
            color,
        );
    }

    fn arc(&mut self, cx: f32, cy: f32, r: f32, start_deg: f32, end_deg: f32, color: u32) {
        draw_arc_aa(
            self.scratch,
            self.band,
            self.ox + cx * self.scale,
            self.oy + cy * self.scale,
            r * self.scale,
            start_deg,
            end_deg,
            self.half_w,
            color,
        );
    }

    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, rad: f32, color: u32) {
        draw_rounded_rect_stroke_aa(
            self.scratch,
            self.band,
            self.ox + x * self.scale,
            self.oy + y * self.scale,
            w * self.scale,
            h * self.scale,
            rad * self.scale,
            self.half_w,
            color,
        );
    }

    fn fill_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, rad: f32, color: u32) {
        draw_rounded_rect_fill_aa(
            self.scratch,
            self.band,
            self.ox + x * self.scale,
            self.oy + y * self.scale,
            w * self.scale,
            h * self.scale,
            rad * self.scale,
            color,
        );
    }
}

/// Scales a color's alpha channel by `factor_255 / 255` (used for 35% dimmed mosaic cells).
#[inline]
const fn scale_alpha(color: u32, factor_255: u32) -> u32 {
    let a = (((color >> 24) & 0xFF) * factor_255) / 255;
    (a << 24) | (color & 0x00FF_FFFF)
}

/// Renders an anti-aliased Title Case `"Save"` label using SDF capsules & arcs (Zero-Bloat).
fn draw_save_label_aa(scratch: &mut [u32], band: Rect, x0: f32, y_top: f32, color: u32) {
    // Compact segment table (tenths of a pixel relative to x0, y_top) for S-bridge, a-stem, v, e-bar.
    const SEGS: [[u16; 4]; 5] = [
        [24, 46, 36, 49],   // S middle bridge
        [138, 43, 138, 95], // a right stem
        [165, 43, 192, 95], // v left leg
        [219, 43, 192, 95], // v right leg
        [245, 69, 298, 69], // e crossbar
    ];
    let hw = 0.68;
    // S arcs, a bowl, e arc.
    draw_arc_aa(scratch, band, x0 + 3.0, y_top + 2.4, 2.3, 105.0, 325.0, hw, color);
    draw_arc_aa(scratch, band, x0 + 3.0, y_top + 7.2, 2.4, -75.0, 150.0, hw, color);
    draw_circle_ring_aa(scratch, band, x0 + 11.2, y_top + 6.9, 2.6, hw, color);
    draw_arc_aa(scratch, band, x0 + 27.1, y_top + 6.9, 2.7, 38.0, 360.0, hw, color);
    for &[ax, ay, bx, by] in &SEGS {
        draw_capsule_aa(
            scratch,
            band,
            x0 + (ax as f32) * 0.1,
            y_top + (ay as f32) * 0.1,
            x0 + (bx as f32) * 0.1,
            y_top + (by as f32) * 0.1,
            hw,
            color,
        );
    }
}

/// Renders the prominent orange `Save` CTA button (`68×28 px`): 14×14 SDF floppy + anti-aliased `"Save"`.
fn draw_save_cta_clipped(scratch: &mut [u32], band: Rect, r: Rect) {
    const FLOPPY_SEGS: [[u8; 4]; 11] = [
        [25, 36, 25, 122],
        [38, 23, 104, 23],
        [104, 23, 135, 54],
        [135, 54, 135, 122],
        [122, 135, 38, 135],
        [52, 23, 52, 58],
        [52, 58, 96, 58],
        [96, 58, 96, 23],
        [48, 135, 48, 92],
        [48, 92, 112, 92],
        [112, 92, 112, 135],
    ];
    let icon_x = r.x as f32 + 8.0;
    let icon_y = r.y as f32 + (r.h as f32 - 14.0) * 0.5;
    {
        let mut c = IconCanvas::at(scratch, band, icon_x, icon_y, 14.0, 0.72);
        c.segs(&FLOPPY_SEGS, theme::WHITE);
        c.arc(3.8, 3.6, 1.3, 180.0, 270.0, theme::WHITE);
        c.arc(12.2, 12.2, 1.3, 0.0, 90.0, theme::WHITE);
        c.arc(3.8, 12.2, 1.3, 90.0, 180.0, theme::WHITE);
    }

    let tx = r.x as f32 + 27.0;
    let ty = r.y as f32 + (r.h as f32 - 9.6) * 0.5;
    draw_save_label_aa(scratch, band, tx, ty, theme::WHITE);
}

fn draw_icon_clipped(
    scratch: &mut [u32],
    band: Rect,
    r: Rect,
    btn: ToolbarButton,
    color: u32,
    active_color: u32,
) {
    if btn == ToolbarButton::Save {
        draw_save_cta_clipped(scratch, band, r);
        return;
    }

    const PENCIL: [[u8; 4]; 7] = [
        [98, 24, 128, 54],
        [98, 24, 38, 84],
        [128, 54, 68, 114],
        [84, 38, 114, 68],
        [38, 84, 68, 114],
        [38, 84, 25, 135],
        [68, 114, 25, 135],
    ];
    const ARROW: [[u8; 4]; 3] = [
        [35, 125, 125, 35],
        [70, 35, 125, 35],
        [125, 35, 125, 90],
    ];
    const MARKER: [[u8; 4]; 8] = [
        [90, 20, 132, 62],
        [90, 20, 44, 66],
        [132, 62, 86, 108],
        [44, 66, 86, 108],
        [44, 66, 28, 106],
        [28, 106, 56, 114],
        [56, 114, 86, 108],
        [25, 136, 112, 136],
    ];
    const COUNTER_ONE: [[u8; 4]; 3] = [
        [82, 51, 82, 109],
        [67, 63, 82, 51],
        [67, 109, 97, 109],
    ];
    const TEXT_T: [[u8; 4]; 5] = [
        [35, 30, 125, 30],
        [35, 30, 35, 45],
        [125, 30, 125, 45],
        [80, 30, 80, 130],
        [60, 130, 100, 130],
    ];
    const UNDO: [[u8; 4]; 4] = [
        [52, 129, 96, 129],
        [32, 65, 96, 65],
        [58, 39, 32, 65],
        [58, 91, 32, 65],
    ];
    const REDO: [[u8; 4]; 4] = [
        [64, 129, 108, 129],
        [64, 65, 128, 65],
        [102, 39, 128, 65],
        [102, 91, 128, 65],
    ];
    const PIN: [[u8; 4]; 5] = [
        [88, 24, 136, 72],
        [98, 34, 72, 60],
        [126, 62, 100, 88],
        [52, 52, 108, 108],
        [76, 84, 26, 134],
    ];
    const COPY_BACK: [[u8; 4]; 4] = [
        [55, 50, 55, 37],
        [70, 22, 120, 22],
        [135, 37, 135, 95],
        [120, 110, 107, 110],
    ];
    const SAVE_AS_BODY: [[u8; 4]; 8] = [
        [25, 36, 25, 120],
        [38, 23, 102, 23],
        [102, 23, 130, 51],
        [130, 51, 130, 80],
        [38, 133, 82, 133],
        [52, 23, 52, 58],
        [52, 58, 94, 58],
        [94, 58, 94, 23],
    ];
    const SAVE_AS_PLUS: [[u8; 4]; 2] = [[100, 120, 142, 120], [121, 99, 121, 141]];
    const CANCEL: [[u8; 4]; 2] = [[40, 40, 120, 120], [120, 40, 40, 120]];

    let mut c = IconCanvas::centered(scratch, band, r, 16.0, 0.75);

    match btn {
        ToolbarButton::Pencil => c.segs(&PENCIL, color),
        ToolbarButton::Line => {
            c.circle(3.6, 12.4, 1.8, color);
            c.circle(12.4, 3.6, 1.8, color);
            c.segs(&[[49, 111, 111, 49]], color);
        }
        ToolbarButton::Arrow => c.segs(&ARROW, color),
        ToolbarButton::Dimension => {
            // CAD dimension `<--->` with vertical end ticks.
            c.segs(
                &[
                    [20, 48, 20, 112],   // left end tick
                    [140, 48, 140, 112], // right end tick
                    [24, 80, 136, 80],   // horizontal shaft
                    [46, 62, 24, 80],    // left arrowhead upper
                    [46, 98, 24, 80],    // left arrowhead lower
                    [114, 62, 136, 80],  // right arrowhead upper
                    [114, 98, 136, 80],  // right arrowhead lower
                ],
                color,
            );
        }
        ToolbarButton::Marker => c.segs(&MARKER, color),
        ToolbarButton::RectOutline => c.rrect(2.0, 3.5, 12.0, 9.0, 1.8, color),
        ToolbarButton::RectFilled => c.fill_rrect(2.0, 3.5, 12.0, 9.0, 1.8, color),
        ToolbarButton::Circle => c.circle(8.0, 8.0, 5.5, color),
        ToolbarButton::CircleFilled => c.disc(8.0, 8.0, 5.8, color),
        ToolbarButton::Counter => {
            c.circle(8.0, 8.0, 5.8, color);
            c.segs_w(&COUNTER_ONE, 0.65, color);
        }
        ToolbarButton::Pixelate => {
            let dim = scale_alpha(color, 89);
            for row in 0..3 {
                for col_i in 0..3 {
                    let cx = 2.25 + (col_i as f32) * 4.0;
                    let cy = 2.25 + (row as f32) * 4.0;
                    let cell_col = if (row + col_i) % 2 == 0 { color } else { dim };
                    c.fill_rrect(cx, cy, 3.5, 3.5, 0.5, cell_col);
                }
            }
        }
        ToolbarButton::Blur => {
            // Soft concentric blur halo + tilted brush stroke (distinct from Mosaic grid).
            c.disc(6.2, 6.2, 4.2, scale_alpha(color, 64));
            c.disc(6.2, 6.2, 2.5, scale_alpha(color, 130));
            c.disc(6.2, 6.2, 1.1, color);
            const BLUR_BRUSH: [[u8; 4]; 3] = [
                [88, 88, 134, 42],  // upper brush barrel
                [108, 108, 146, 70], // lower brush barrel
                [76, 118, 138, 118], // soft smudge underline
            ];
            c.segs(&BLUR_BRUSH, color);
        }
        ToolbarButton::Text => c.segs(&TEXT_T, color),
        ToolbarButton::Eraser => {
            // Classic 45° tilted rubber eraser with middle sleeve divider & wipe baseline.
            const ERASER: [[u8; 4]; 6] = [
                [28, 86, 86, 28],   // top-left long edge
                [86, 28, 132, 74],  // top-right short edge
                [132, 74, 74, 132], // bottom-right long edge
                [28, 86, 74, 132],  // bottom-left short edge
                [57, 57, 103, 103], // sleeve divider across middle
                [66, 132, 136, 132], // surface wipe baseline
            ];
            c.segs(&ERASER, color);
        }
        ToolbarButton::ColorSwatch => {
            c.disc(8.0, 8.0, 5.4, active_color | 0xFF00_0000);
            c.circle(8.0, 8.0, 6.2, theme::WHITE);
        }
        ToolbarButton::Undo => {
            c.arc(9.6, 9.7, 3.2, -90.0, 90.0, color);
            c.segs(&UNDO, color);
        }
        ToolbarButton::Redo => {
            c.arc(6.4, 9.7, 3.2, 90.0, 270.0, color);
            c.segs(&REDO, color);
        }
        ToolbarButton::RemoveBg => {
            // Cutout frame: crisp outer square + 2x2 transparency checkerboard in lower-right
            // + solid foreground diamond in upper-left.
            c.rrect(2.2, 2.2, 11.6, 11.6, 1.8, color);
            c.fill_rrect(4.2, 4.2, 3.6, 3.6, 0.8, color);
            c.fill_rrect(8.6, 8.6, 2.4, 2.4, 0.4, color);
            c.fill_rrect(11.0, 6.2, 2.0, 2.0, 0.4, color);
            c.fill_rrect(6.2, 11.0, 2.0, 2.0, 0.4, color);
        }
        ToolbarButton::Ocr => {
            // Corner scan brackets + crisp orange `T` inside.
            c.segs(
                &[
                    [20, 48, 20, 20],
                    [20, 20, 48, 20],
                    [112, 20, 140, 20],
                    [140, 20, 140, 48],
                    [20, 112, 20, 140],
                    [20, 140, 48, 140],
                    [112, 140, 140, 140],
                    [140, 140, 140, 112],
                ],
                color,
            );
            c.segs(&[[48, 52, 112, 52], [80, 52, 80, 112]], theme::ACCENT_ORANGE);
        }
        ToolbarButton::Record => {
            // 1.5px Linear outer ring + crisp red recording dot (#EF4444).
            c.circle(8.0, 8.0, 5.8, color);
            c.disc(8.0, 8.0, 3.1, 0xFFEF_4444);
        }
        ToolbarButton::Scroll => {
            // Long page frame + downward scroll arrow in accent orange.
            c.rrect(3.0, 2.0, 10.0, 12.0, 1.5, color);
            c.segs(&[[80, 50, 80, 112], [56, 88, 80, 112], [104, 88, 80, 112]], theme::ACCENT_ORANGE);
        }
        ToolbarButton::Pin => c.segs(&PIN, color),
        ToolbarButton::Copy => {
            c.rrect(2.5, 5.2, 8.0, 8.8, 1.5, color);
            c.segs(&COPY_BACK, color);
            c.arc(7.0, 3.7, 1.5, 180.0, 270.0, color);
            c.arc(12.0, 3.7, 1.5, 270.0, 360.0, color);
            c.arc(12.0, 9.5, 1.5, 0.0, 90.0, color);
        }
        ToolbarButton::SaveAs => {
            c.segs(&SAVE_AS_BODY, color);
            c.arc(3.8, 3.6, 1.3, 180.0, 270.0, color);
            c.arc(3.8, 12.0, 1.3, 90.0, 180.0, color);
            c.segs(&SAVE_AS_PLUS, theme::ACCENT_ORANGE);
        }
        ToolbarButton::Save => {}
        ToolbarButton::Cancel => c.segs(&CANCEL, color),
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
        for btn in ToolbarButton::BAR_BUTTONS {
            let r = button_rect(bar, btn);
            let hit = hit_test(sel, 1920, 1080, r.x + 5, r.y + 5);
            assert_eq!(hit, Some(btn));
        }
        // Pin button floats centered at the top of the selection frame.
        let pin_r = pin_button_rect(sel, 1920, 1080);
        assert!(pin_r.y < sel.y, "Pin button should sit above selection top edge");
        assert_eq!(
            pin_r.x + (pin_r.w as i32) / 2,
            sel.x + (sel.w as i32) / 2,
            "Pin button should be horizontally centered above selection"
        );
        assert_eq!(
            hit_test(sel, 1920, 1080, pin_r.x + 5, pin_r.y + 5),
            Some(ToolbarButton::Pin)
        );
        assert_eq!(hit_test(sel, 1920, 1080, 0, 0), None);

        let mask = 1u32 << (ToolbarButton::Pin as u32);
        assert_eq!(
            hit_test_masked(sel, 1920, 1080, pin_r.x + 5, pin_r.y + 5, mask),
            None
        );
    }

    #[test]
    fn color_picker_hsv_roundtrip_and_hit_test() {
        // Pure red / green / blue roundtrip
        assert_eq!(hsv_to_rgb(0, 255, 255), 0xFFFF_0000);
        assert_eq!(hsv_to_rgb(120, 255, 255), 0xFF00_FF00);
        assert_eq!(hsv_to_rgb(240, 255, 255), 0xFF00_00FF);
        let (h, s, v) = rgb_to_hsv(0xFFEA_580C);
        assert!((18..=24).contains(&h));
        assert!(s > 230 && v > 220);

        let cx = 200;
        let cy = 200;
        let bx = cx - COLOR_POPUP_W / 2;
        let by = cy - COLOR_POPUP_H / 2;
        // Inside SV square
        assert!(matches!(
            color_picker_hit_test(cx, cy, bx + SV_OFF_X + 20, by + SV_OFF_Y + 20),
            Some(ColorPickerHit::SvSquare { .. })
        ));
        // Inside Hue slider
        assert!(matches!(
            color_picker_hit_test(cx, cy, bx + HUE_OFF_X + 4, by + SV_OFF_Y + 50),
            Some(ColorPickerHit::HueSlider { .. })
        ));
        // Eyedropper button
        assert_eq!(
            color_picker_hit_test(cx, cy, bx + EYE_OFF_X + 8, by + EYE_OFF_Y + 8),
            Some(ColorPickerHit::Eyedropper)
        );
        // Done / Close button
        assert_eq!(
            color_picker_hit_test(cx, cy, bx + CLOSE_OFF_X + 8, by + CLOSE_OFF_Y + 8),
            Some(ColorPickerHit::Close)
        );
        // First quick preset
        assert_eq!(
            color_picker_hit_test(cx, cy, bx + PRESET_START_X, by + PRESET_Y),
            Some(ColorPickerHit::Preset(QUICK_COLORS[0]))
        );
        // Outside popup
        assert_eq!(color_picker_hit_test(cx, cy, 0, 0), None);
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
        assert!(scratch.contains(&theme::ACCENT_HOVER));
        assert!(scratch.contains(&theme::WHITE));
    }

    #[test]
    fn all_17_sdf_icons_render_distinct_pixels() {
        let r = Rect::new(0, 0, 30, 30);
        for btn in ToolbarButton::ALL {
            let br = if btn == ToolbarButton::Save {
                Rect::new(0, 0, 68, 28)
            } else {
                r
            };
            let bg = 0xFF18_1A1Fu32;
            let mut buf = vec![bg; (br.w as usize) * (br.h as usize)];
            draw_icon_clipped(&mut buf, br, br, btn, theme::ICON_DEFAULT, theme::ACCENT_ORANGE);
            let painted = buf.iter().filter(|&&p| p != bg).count();
            assert!(painted >= 20, "icon {:?} rendered too few pixels ({painted})", btn);
        }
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
        assert!(scratch.contains(&theme::WHITE));
    }

    #[test]
    fn per_tool_popup_hit_tests_size_stroke_style_text_controls_and_colored_icons() {
        let cx = 300;
        let cy = 300;

        // 1. Line tool popup: has Size slider + Solid/Dashed/Dotted stroke style row.
        let ph_line = color_popup_height(ToolKind::Line);
        let bx = cx - COLOR_POPUP_W / 2;
        let by = cy - ph_line / 2;
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + SIZE_MINUS_X + 5, by + size_row_y_off(ToolKind::Line) + 5, ToolKind::Line),
            Some(ColorPickerHit::SizeStep(-1))
        );
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + SIZE_PLUS_X + 5, by + size_row_y_off(ToolKind::Line) + 5, ToolKind::Line),
            Some(ColorPickerHit::SizeStep(1))
        );
        assert!(matches!(
            color_picker_hit_test_for_tool(cx, cy, bx + SIZE_SLIDER_X + SIZE_SLIDER_W / 2, by + size_row_y_off(ToolKind::Line) + 5, ToolKind::Line),
            Some(ColorPickerHit::SizeSlider { .. })
        ));
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + STYLE_START_X + STYLE_PILL_W + STYLE_PILL_GAP + 10, by + extra_row_y_off(ToolKind::Line) + 10, ToolKind::Line),
            Some(ColorPickerHit::StrokeStyle(StrokeStyle::Dashed))
        );
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + STYLE_START_X + 2 * (STYLE_PILL_W + STYLE_PILL_GAP) + 10, by + extra_row_y_off(ToolKind::Line) + 10, ToolKind::Line),
            Some(ColorPickerHit::StrokeStyle(StrokeStyle::Dotted))
        );
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + STYLE_START_X + 3 * (STYLE_PILL_W + STYLE_PILL_GAP) + 10, by + extra_row_y_off(ToolKind::Line) + 10, ToolKind::Line),
            Some(ColorPickerHit::StrokeStyle(StrokeStyle::DashDot))
        );

        // 2. Text tool popup: has Font Family (SANS/SERIF/MONO) + Bold + Italic toggles.
        let ph_text = color_popup_height(ToolKind::Text);
        let by_t = cy - ph_text / 2;
        let ey_t = by_t + extra_row_y_off(ToolKind::Text) + 10;
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + 70, ey_t, ToolKind::Text),
            Some(ColorPickerHit::FontFamily(FontFamily::Serif))
        );
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + 120, ey_t, ToolKind::Text),
            Some(ColorPickerHit::FontFamily(FontFamily::Mono))
        );
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + 160, ey_t, ToolKind::Text),
            Some(ColorPickerHit::ToggleBold)
        );
        assert_eq!(
            color_picker_hit_test_for_tool(cx, cy, bx + 190, ey_t, ToolKind::Text),
            Some(ColorPickerHit::ToggleItalic)
        );

        // 3. Toolbar renders each tool's icon in its own distinct color from `ToolStyleMap`.
        let sel = Rect::new(100, 100, 600, 200);
        let bar = toolbar_rect(sel, 1920, 1080);
        let mut styles = ToolStyleMap::default();
        let unique_green = 0xFF00_FF11;
        let unique_cyan = 0xFF00_EEFF;
        styles.get_mut(ToolKind::Pencil).color = unique_green;
        styles.get_mut(ToolKind::Arrow).color = unique_cyan;
        let mut scratch = vec![0xFF00_0000u32; (bar.w as usize) * (bar.h as usize)];
        render_toolbar_band_full(
            &mut scratch,
            bar,
            sel,
            1920,
            1080,
            ToolKind::Pencil,
            unique_green,
            &styles,
            None,
            false,
            false,
            0,
            BgRemoveMode::Off,
        );
        assert!(scratch.contains(&unique_green), "Pencil icon must render in its own color");
        assert!(scratch.contains(&unique_cyan), "Arrow icon must render in its own color");
    }
}
