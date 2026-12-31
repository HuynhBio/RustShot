//! Minimal floating vector toolbar & right-click Color Wheel (pure math, zero bitmaps/fonts).

use crate::ini::Language;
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
    SaveAs = 15,
    Copy = 16,
    Pin = 17,
    Cancel = 18,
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

    pub const ROW2: [Self; 7] = [
        Self::Undo,
        Self::Redo,
        Self::Save,
        Self::SaveAs,
        Self::Copy,
        Self::Pin,
        Self::Cancel,
    ];

    pub const ALL: [Self; 19] = [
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
        Self::SaveAs,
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
            (Language::En, Self::Select) => "Select / Move / Resize",
            (Language::En, Self::Pencil) => "Pencil (Freehand)",
            (Language::En, Self::Line) => "Line (Ctrl: 45 deg)",
            (Language::En, Self::Arrow) => "Arrow (Ctrl: 45 deg)",
            (Language::En, Self::Marker) => "Highlighter Marker",
            (Language::En, Self::RectOutline) => "Rectangle Outline",
            (Language::En, Self::RectFilled) => "Filled Rectangle",
            (Language::En, Self::Circle) => "Circle / Ellipse",
            (Language::En, Self::Pixelate) => "Pixelate (Mosaic)",
            (Language::En, Self::Blur) => "Box Blur",
            (Language::En, Self::Counter) => "Counter (Scroll: +/-)",
            (Language::En, Self::Text) => "Text Tool (IME)",
            (Language::En, Self::Undo) => "Undo (Ctrl+Z)",
            (Language::En, Self::Redo) => "Redo (Ctrl+Shift+Z)",
            (Language::En, Self::Save) => "Quick Save (Ctrl+S)",
            (Language::En, Self::SaveAs) => "Save As (Ctrl+Shift+S)",
            (Language::En, Self::Copy) => "Copy (Ctrl+C)",
            (Language::En, Self::Pin) => "Pin Window (Ctrl+P)",
            (Language::En, Self::Cancel) => "Cancel (Esc)",

            (Language::Vi, Self::Select) => "Chọn / Di chuyển / Cỡ",
            (Language::Vi, Self::Pencil) => "Bút chì (Vẽ tự do)",
            (Language::Vi, Self::Line) => "Đường thẳng (Ctrl: 45 độ)",
            (Language::Vi, Self::Arrow) => "Mũi tên (Ctrl: 45 độ)",
            (Language::Vi, Self::Marker) => "Bút dạ quang",
            (Language::Vi, Self::RectOutline) => "Hình chữ nhật viền",
            (Language::Vi, Self::RectFilled) => "Hình chữ nhật đặc",
            (Language::Vi, Self::Circle) => "Hình tròn / Elip",
            (Language::Vi, Self::Pixelate) => "Làm mờ ô vuông",
            (Language::Vi, Self::Blur) => "Làm mờ (Blur)",
            (Language::Vi, Self::Counter) => "Đánh số (Cuộn: +/-)",
            (Language::Vi, Self::Text) => "Chữ (Tiếng Việt IME)",
            (Language::Vi, Self::Undo) => "Hoàn tác (Ctrl+Z)",
            (Language::Vi, Self::Redo) => "Làm lại (Ctrl+Shift+Z)",
            (Language::Vi, Self::Save) => "Lưu nhanh (Ctrl+S)",
            (Language::Vi, Self::SaveAs) => "Lưu thành (Ctrl+Shift+S)",
            (Language::Vi, Self::Copy) => "Sao chép (Ctrl+C)",
            (Language::Vi, Self::Pin) => "Ghim ảnh (Ctrl+P)",
            (Language::Vi, Self::Cancel) => "Hủy (Esc)",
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
const TOOLTIP_BG: u32 = 0xFF14_161B;
const TOOLTIP_BORDER: u32 = 0xFF52_5866;
const TOOLTIP_TEXT: u32 = 0xFFF8_FAFC;

const TIP_CHAR_W: u32 = 6; // 5px glyph + 1px spacing
const TIP_PAD_X: u32 = 8;
const TIP_PAD_TOP: u32 = 7; // Extra headroom for Vietnamese diacritics
const TIP_PAD_BOT: u32 = 6; // Extra room for under-dot (nặng)
const TIP_H: u32 = 7 + TIP_PAD_TOP + TIP_PAD_BOT;
const TIP_GAP: i32 = 6;

/// Diacritic bitflags for compositional Vietnamese rendering on 5×7 glyphs.
const D_ACUTE: u8 = 1 << 0; // sắc ´
const D_GRAVE: u8 = 1 << 1; // huyền `
const D_HOOK: u8 = 1 << 2;  // hỏi ̉
const D_TILDE: u8 = 1 << 3; // ngã ~
const D_DOT: u8 = 1 << 4;   // nặng .
const D_CIRC: u8 = 1 << 5;  // mũ ^ (Â, Ê, Ô)
const D_BREVE: u8 = 1 << 6; // trăng ˘ (Ă)
const D_HORN: u8 = 1 << 7;  // móc (Ơ, Ư)

/// Decomposes a Unicode/Vietnamese character into `(base_ascii, diacritic_flags, is_d_bar)`.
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

/// Minimal 5×7 ASCII uppercase/digit/symbol bitmap font (zero external font crates).
fn glyph_5x7(ch: u8) -> [u8; 7] {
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
        _ => [0; 7],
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
    let max_x = (screen_w as i32 - w as i32 - 4).max(0);
    let x = (btn_cx - (w as i32) / 2).clamp(4.min(max_x), max_x);

    // Prefer above toolbar; flip below toolbar if near top edge.
    let above_y = bar.y - h as i32 - TIP_GAP;
    let below_y = bar.y + bar.h as i32 + TIP_GAP;
    let y = if above_y >= 4 {
        above_y
    } else {
        below_y.min((screen_h as i32 - h as i32 - 4).max(0))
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

    fill_rect_clipped(scratch, band, tip, TOOLTIP_BG);
    stroke_rect_clipped(scratch, band, tip, TOOLTIP_BORDER);

    let text = btn.tooltip(lang);
    let mut pen_x = tip.x + TIP_PAD_X as i32;
    let pen_y = tip.y + TIP_PAD_TOP as i32;
    for ch in text.chars() {
        let (base, flags, is_d_bar) = decompose_vi(ch);
        let g = glyph_5x7(base);
        for (row, &bits) in g.iter().enumerate() {
            for col in 0..5 {
                if (bits & (1 << (4 - col))) != 0 {
                    put_px(scratch, band, pen_x + col, pen_y + row as i32, TOOLTIP_TEXT);
                }
            }
        }
        if is_d_bar {
            for dx in -1..=2 {
                put_px(scratch, band, pen_x + dx, pen_y + 3, TOOLTIP_TEXT);
            }
        }
        if (flags & D_HORN) != 0 {
            put_px(scratch, band, pen_x + 4, pen_y - 1, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 5, pen_y - 1, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 5, pen_y, TOOLTIP_TEXT);
        }
        let mut tone_y = pen_y - 2;
        if (flags & D_CIRC) != 0 {
            put_px(scratch, band, pen_x + 2, pen_y - 3, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 1, pen_y - 2, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 3, pen_y - 2, TOOLTIP_TEXT);
            tone_y = pen_y - 4;
        } else if (flags & D_BREVE) != 0 {
            put_px(scratch, band, pen_x + 1, pen_y - 3, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 2, pen_y - 2, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 3, pen_y - 3, TOOLTIP_TEXT);
            tone_y = pen_y - 4;
        }
        if (flags & D_ACUTE) != 0 {
            put_px(scratch, band, pen_x + 3, tone_y - 1, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 2, tone_y, TOOLTIP_TEXT);
        } else if (flags & D_GRAVE) != 0 {
            put_px(scratch, band, pen_x + 1, tone_y - 1, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 2, tone_y, TOOLTIP_TEXT);
        } else if (flags & D_HOOK) != 0 {
            put_px(scratch, band, pen_x + 2, tone_y - 2, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 3, tone_y - 1, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 2, tone_y, TOOLTIP_TEXT);
        } else if (flags & D_TILDE) != 0 {
            put_px(scratch, band, pen_x + 1, tone_y, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 2, tone_y - 1, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 3, tone_y, TOOLTIP_TEXT);
        }
        if (flags & D_DOT) != 0 {
            put_px(scratch, band, pen_x + 2, pen_y + 8, TOOLTIP_TEXT);
            put_px(scratch, band, pen_x + 2, pen_y + 9, TOOLTIP_TEXT);
        }
        pen_x += TIP_CHAR_W as i32;
    }
}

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
        ToolbarButton::SaveAs => {
            // Floppy/folder outline + small '+' badge in sky blue.
            const SAVE_AS_COLOR: u32 = 0xFF38_BDF8;
            stroke_rect_clipped(scratch, band, Rect::new(cx - 6, cy - 5, 11, 11), SAVE_AS_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx - 4, cy - 5, 6, 4), SAVE_AS_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx + 2, cy + 1, 5, 1), ICON_COLOR);
            fill_rect_clipped(scratch, band, Rect::new(cx + 4, cy - 1, 1, 5), ICON_COLOR);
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

    #[test]
    fn tooltips_exist_for_all_buttons_and_render_in_bounds() {
        let sel = Rect::new(300, 200, 400, 180);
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
        assert!(scratch.iter().any(|&p| p == TOOLTIP_BG));
        assert!(scratch.iter().any(|&p| p == TOOLTIP_TEXT));
    }
}
