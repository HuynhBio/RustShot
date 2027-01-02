//! Keyboard Shortcuts Configuration Window & Keybinding Matcher (`#![no_std]` + `alloc`).
//!
//! Pure `#![no_std]` layout, state machine, SDF vector renderer, and key-combo parser
//! powering `RustShot shortcut` on both Windows and Linux.

use alloc::string::String;
use alloc::vec::Vec;

use crate::ini::{AppConfig, Language};
use crate::raster::{
    draw_capsule_aa, draw_rounded_rect_fill_aa, draw_rounded_rect_stroke_aa,
};
use crate::settings_bar::SettingsLabel;
use crate::state::{KeyCode, Modifiers};
use crate::{theme, Rect};

/// Logical dimensions of the Shortcuts Configuration window at `dpi_scale = 1.0`.
pub const SHORTCUT_WIN_W: u32 = 680;
pub const SHORTCUT_WIN_H: u32 = 762;

const COL_WIN_BG: u32 = 0xF718_1A1F;
const COL_WIN_BORDER: u32 = 0xFF32_363F;
const COL_DIVIDER: u32 = 0xFF2D_313A;
const COL_ROW_BG: u32 = 0xFF14_161B;
const COL_PILL_BG: u32 = 0xFF1E_2128;
const COL_PILL_HOVER: u32 = 0xFF2A_2E37;
const COL_LISTEN_BG: u32 = 0x26EA_580C;
const COL_BTN_BG: u32 = 0xFF23_262F;
const COL_BTN_HOVER: u32 = 0xFF2E_323D;
const COL_TEXT_MUTED: u32 = 0xFF9C_A3AF;

/// Every configurable shortcut action across capture, export, recording, tools, and editor.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    // Column 1: Capture, Export, Recording & History (15 items)
    CaptureRegion = 0,
    CaptureFullscreen = 1,
    CaptureWindow = 2,
    Save = 3,
    SaveAs = 4,
    Copy = 5,
    Pin = 6,
    UploadImgur = 7,
    OpenExternal = 8,
    Record = 9,
    ScrollCapture = 10,
    SelectAll = 11,
    Undo = 12,
    Redo = 13,
    ColorPicker = 14,
    RemoveBg = 15,
    // Column 2: All 13 Drawing Tools + Edit Controls + OCR (17 items)
    ToolPencil = 16,
    ToolLine = 17,
    ToolArrow = 18,
    ToolDimension = 19,
    ToolMarker = 20,
    ToolRectOutline = 21,
    ToolRectFilled = 22,
    ToolCircle = 23,
    ToolCircleFilled = 24,
    ToolCounter = 25,
    ToolPixelate = 26,
    ToolText = 27,
    ToolEraser = 28,
    RotateShape = 29,
    DeleteShape = 30,
    Eyedropper = 31,
    Ocr = 32,
    CycleStrokeStyle = 33,
    CycleCaptionPos = 34,
    ToolSelect = 35,
    ToolBlurBrush = 36,
}

impl ShortcutAction {
    pub const COUNT: usize = 37;
    pub const ALL: [Self; Self::COUNT] = [
        Self::CaptureRegion,
        Self::CaptureFullscreen,
        Self::CaptureWindow,
        Self::Save,
        Self::SaveAs,
        Self::Copy,
        Self::Pin,
        Self::UploadImgur,
        Self::OpenExternal,
        Self::Record,
        Self::ScrollCapture,
        Self::SelectAll,
        Self::Undo,
        Self::Redo,
        Self::ColorPicker,
        Self::RemoveBg,
        Self::ToolPencil,
        Self::ToolLine,
        Self::ToolArrow,
        Self::ToolDimension,
        Self::ToolMarker,
        Self::ToolRectOutline,
        Self::ToolRectFilled,
        Self::ToolCircle,
        Self::ToolCircleFilled,
        Self::ToolCounter,
        Self::ToolPixelate,
        Self::ToolText,
        Self::ToolEraser,
        Self::RotateShape,
        Self::DeleteShape,
        Self::Eyedropper,
        Self::Ocr,
        Self::CycleStrokeStyle,
        Self::CycleCaptionPos,
        Self::ToolSelect,
        Self::ToolBlurBrush,
    ];

    /// Key name used in `rustshot.ini` under `[Shortcuts]` / `[Hotkeys]`.
    #[inline]
    #[must_use]
    pub const fn ini_key(self) -> &'static str {
        match self {
            Self::CaptureRegion => "hotkey_region",
            Self::CaptureFullscreen => "hotkey_fullscreen",
            Self::CaptureWindow => "hotkey_window",
            Self::Save => "key_save",
            Self::SaveAs => "key_save_as",
            Self::Copy => "key_copy",
            Self::Pin => "key_pin",
            Self::UploadImgur => "key_upload",
            Self::OpenExternal => "key_open",
            Self::Record => "key_record",
            Self::ScrollCapture => "key_scroll",
            Self::SelectAll => "key_select_all",
            Self::Undo => "key_undo",
            Self::Redo => "key_redo",
            Self::ColorPicker => "key_color_picker",
            Self::RemoveBg => "key_remove_bg",
            Self::ToolPencil => "key_tool_pencil",
            Self::ToolLine => "key_tool_line",
            Self::ToolArrow => "key_tool_arrow",
            Self::ToolDimension => "key_tool_dimension",
            Self::ToolMarker => "key_tool_marker",
            Self::ToolRectOutline => "key_tool_rect",
            Self::ToolRectFilled => "key_tool_rect_filled",
            Self::ToolCircle => "key_tool_circle",
            Self::ToolCircleFilled => "key_tool_circle_filled",
            Self::ToolCounter => "key_tool_counter",
            Self::ToolPixelate => "key_tool_blur",
            Self::ToolText => "key_tool_text",
            Self::ToolEraser => "key_tool_eraser",
            Self::RotateShape => "key_rotate",
            Self::DeleteShape => "key_delete",
            Self::Eyedropper => "key_eyedropper",
            Self::Ocr => "key_ocr",
            Self::CycleStrokeStyle => "key_stroke_style",
            Self::CycleCaptionPos => "key_caption_pos",
            Self::ToolSelect => "key_tool_select",
            Self::ToolBlurBrush => "key_tool_blur_brush",
        }
    }

    /// Default shortcut string for this action.
    #[inline]
    #[must_use]
    pub const fn default_binding(self) -> &'static str {
        match self {
            Self::CaptureRegion => "PrintScreen",
            Self::CaptureFullscreen => "Ctrl+PrintScreen",
            Self::CaptureWindow => "Alt+PrintScreen",
            Self::Save => "Ctrl+S",
            Self::SaveAs => "Ctrl+Shift+S",
            Self::Copy => "Ctrl+C",
            Self::Pin => "Ctrl+P",
            Self::UploadImgur => "Ctrl+U",
            Self::OpenExternal => "Ctrl+O",
            Self::Record => "Ctrl+Shift+R",
            Self::ScrollCapture => "Ctrl+L",
            Self::SelectAll => "Ctrl+A",
            Self::Undo => "Ctrl+Z",
            Self::Redo => "Ctrl+Shift+Z",
            Self::ColorPicker => "K",
            Self::RemoveBg => "Ctrl+B",
            Self::ToolPencil => "1",
            Self::ToolLine => "2",
            Self::ToolArrow => "3",
            Self::ToolDimension => "4",
            Self::ToolMarker => "5",
            Self::ToolRectOutline => "6",
            Self::ToolRectFilled => "7",
            Self::ToolCircle => "8",
            Self::ToolCircleFilled => "9",
            Self::ToolCounter => "0",
            Self::ToolPixelate => "B",
            Self::ToolText => "T",
            Self::ToolEraser => "E",
            Self::RotateShape => "R",
            Self::DeleteShape => "Delete",
            Self::Eyedropper => "G",
            Self::Ocr => "Ctrl+E",
            Self::CycleStrokeStyle => "D",
            Self::CycleCaptionPos => "P",
            Self::ToolSelect => "V",
            Self::ToolBlurBrush => "Shift+B",
        }
    }

    /// Localized display label (EN / VI).
    #[inline]
    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        match (lang, self) {
            (Language::En, Self::CaptureRegion) => "Region Capture",
            (Language::En, Self::CaptureFullscreen) => "Fullscreen Capture",
            (Language::En, Self::CaptureWindow) => "Active Window",
            (Language::En, Self::Save) => "Quick Save",
            (Language::En, Self::SaveAs) => "Save As",
            (Language::En, Self::Copy) => "Copy to Clipboard",
            (Language::En, Self::Pin) => "Pin to Screen",
            (Language::En, Self::UploadImgur) => "Upload to Imgur",
            (Language::En, Self::OpenExternal) => "Open External",
            (Language::En, Self::Record) => "Record Region",
            (Language::En, Self::ScrollCapture) => "Scrolling Capture",
            (Language::En, Self::SelectAll) => "Select Fullscreen",
            (Language::En, Self::Undo) => "Undo",
            (Language::En, Self::Redo) => "Redo",
            (Language::En, Self::ColorPicker) => "Color Picker",
            (Language::En, Self::RemoveBg) => "Remove Background",
            (Language::En, Self::ToolPencil) => "Tool: Pencil",
            (Language::En, Self::ToolLine) => "Tool: Line",
            (Language::En, Self::ToolArrow) => "Tool: Arrow",
            (Language::En, Self::ToolDimension) => "Tool: Dimension",
            (Language::En, Self::ToolMarker) => "Tool: Highlighter",
            (Language::En, Self::ToolRectOutline) => "Tool: Rectangle",
            (Language::En, Self::ToolRectFilled) => "Tool: Filled Rect",
            (Language::En, Self::ToolCircle) => "Tool: Circle",
            (Language::En, Self::ToolCircleFilled) => "Tool: Filled Circle",
            (Language::En, Self::ToolCounter) => "Tool: Counter",
            (Language::En, Self::ToolPixelate) => "Tool: Blur / Redact",
            (Language::En, Self::ToolText) => "Tool: Text",
            (Language::En, Self::ToolEraser) => "Tool: Eraser",
            (Language::En, Self::RotateShape) => "Rotate Shape 15°",
            (Language::En, Self::DeleteShape) => "Delete Shape",
            (Language::En, Self::Eyedropper) => "Color Eyedropper",
            (Language::En, Self::Ocr) => "OCR Scan Text",
            (Language::En, Self::CycleStrokeStyle) => "Cycle Stroke Style",
            (Language::En, Self::CycleCaptionPos) => "Caption Position",
            (Language::En, Self::ToolSelect) => "Tool: Select / Move",
            (Language::En, Self::ToolBlurBrush) => "Tool: Blur Brush",

            (Language::Vi, Self::CaptureRegion) => "Chụp vùng chọn",
            (Language::Vi, Self::CaptureFullscreen) => "Chụp toàn màn hình",
            (Language::Vi, Self::CaptureWindow) => "Chụp cửa sổ",
            (Language::Vi, Self::Save) => "Lưu nhanh",
            (Language::Vi, Self::SaveAs) => "Lưu thành...",
            (Language::Vi, Self::Copy) => "Sao chép Clipboard",
            (Language::Vi, Self::Pin) => "Ghim lên màn hình",
            (Language::Vi, Self::UploadImgur) => "Tải lên Imgur",
            (Language::Vi, Self::OpenExternal) => "Mở ứng dụng ngoài",
            (Language::Vi, Self::Record) => "Quay màn hình",
            (Language::Vi, Self::ScrollCapture) => "Chụp cuộn trang dài",
            (Language::Vi, Self::SelectAll) => "Chọn toàn màn hình",
            (Language::Vi, Self::Undo) => "Hoàn tác",
            (Language::Vi, Self::Redo) => "Làm lại",
            (Language::Vi, Self::ColorPicker) => "Bảng chọn màu",
            (Language::Vi, Self::RemoveBg) => "Tách nền",
            (Language::Vi, Self::ToolPencil) => "Công cụ: Bút chì",
            (Language::Vi, Self::ToolLine) => "Công cụ: Đường thẳng",
            (Language::Vi, Self::ToolArrow) => "Công cụ: Mũi tên",
            (Language::Vi, Self::ToolDimension) => "Công cụ: Đo kích thước",
            (Language::Vi, Self::ToolMarker) => "Công cụ: Dạ quang",
            (Language::Vi, Self::ToolRectOutline) => "Công cụ: Chữ nhật viền",
            (Language::Vi, Self::ToolRectFilled) => "Công cụ: Chữ nhật đặc",
            (Language::Vi, Self::ToolCircle) => "Công cụ: Tròn viền",
            (Language::Vi, Self::ToolCircleFilled) => "Công cụ: Tròn đặc",
            (Language::Vi, Self::ToolCounter) => "Công cụ: Đánh số",
            (Language::Vi, Self::ToolPixelate) => "Công cụ: Làm mờ / Che",
            (Language::Vi, Self::ToolText) => "Công cụ: Nhập chữ",
            (Language::Vi, Self::ToolEraser) => "Công cụ: Cục tẩy",
            (Language::Vi, Self::RotateShape) => "Xoay hình 15°",
            (Language::Vi, Self::DeleteShape) => "Xóa hình đã chọn",
            (Language::Vi, Self::Eyedropper) => "Chấm màu (Pipette)",
            (Language::Vi, Self::Ocr) => "Quét chữ OCR",
            (Language::Vi, Self::CycleStrokeStyle) => "Đổi kiểu nét vẽ",
            (Language::Vi, Self::CycleCaptionPos) => "Vị trí chữ chú thích",
            (Language::Vi, Self::ToolSelect) => "Công cụ: Chọn / Di chuyển",
            (Language::Vi, Self::ToolBlurBrush) => "Công cụ: Bút làm mờ",
        }
    }
}

/// Inline fixed-capacity UTF-8/ASCII shortcut string (0 heap allocations per shortcut).
#[derive(Clone, Copy, PartialEq, Eq)]
struct InlineShortcut {
    buf: [u8; 24],
    len: u8,
}

impl InlineShortcut {
    #[inline]
    fn from_str(s: &str) -> Self {
        let mut out = Self {
            buf: [0u8; 24],
            len: 0,
        };
        out.set(s);
        out
    }

    #[inline]
    fn set(&mut self, s: &str) {
        let bytes = s.as_bytes();
        let mut n = bytes.len().min(self.buf.len());
        while n > 0 && !s.is_char_boundary(n) {
            n -= 1;
        }
        self.buf[..n].copy_from_slice(&bytes[..n]);
        self.len = n as u8;
    }

    #[inline]
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len as usize]).unwrap_or("")
    }
}

impl core::fmt::Debug for InlineShortcut {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Complete customizable shortcut map persisted in `rustshot.ini` (zero heap allocations,
/// O(1) pre-parsed key lookup on every keydown).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutMap {
    bindings: [InlineShortcut; ShortcutAction::COUNT],
    parsed: [Option<(KeyCode, Modifiers)>; ShortcutAction::COUNT],
}

impl Default for ShortcutMap {
    fn default() -> Self {
        Self::new()
    }
}

impl ShortcutMap {
    #[must_use]
    pub fn new() -> Self {
        let bindings =
            core::array::from_fn(|i| InlineShortcut::from_str(ShortcutAction::ALL[i].default_binding()));
        let parsed = core::array::from_fn(|i| parse_key_combo(bindings[i].as_str()));
        Self { bindings, parsed }
    }

    #[inline]
    #[must_use]
    pub fn get(&self, action: ShortcutAction) -> &str {
        self.bindings[action as usize].as_str()
    }

    pub fn set(&mut self, action: ShortcutAction, binding: &str) {
        let idx = action as usize;
        self.bindings[idx].set(binding);
        self.parsed[idx] = parse_key_combo(self.bindings[idx].as_str());
    }

    pub fn reset_defaults(&mut self) {
        for action in ShortcutAction::ALL {
            self.set(action, action.default_binding());
        }
    }

    /// Applies an INI key/value pair if `key` matches any `ShortcutAction`.
    pub fn apply_ini_kv(&mut self, key: &str, val: &str) -> bool {
        for action in ShortcutAction::ALL {
            if key == action.ini_key() || (action == ShortcutAction::CaptureFullscreen && key == "hotkey_full") {
                self.set(action, val);
                return true;
            }
        }
        false
    }

    /// Returns `true` if `(key, mods)` matches the configured binding for `action` (O(1) cached).
    #[inline]
    #[must_use]
    pub fn matches(&self, action: ShortcutAction, key: KeyCode, mods: Modifiers) -> bool {
        let Some((want_key, want_mods)) = self.parsed[action as usize] else {
            return false;
        };
        want_key == key && want_mods.ctrl == mods.ctrl && want_mods.shift == mods.shift
    }
}

/// Parses a human-readable shortcut string (e.g. `"Ctrl+Shift+S"`, `"R"`, `"Delete"`) into
/// `(KeyCode, Modifiers)` for runtime matching inside the overlay editor.
#[must_use]
pub fn parse_key_combo(spec: &str) -> Option<(KeyCode, Modifiers)> {
    let mut mods = Modifiers::default();
    let mut key: Option<KeyCode> = None;
    for part in spec.split('+') {
        let p = part.trim();
        if p.eq_ignore_ascii_case("ctrl") || p.eq_ignore_ascii_case("control") {
            mods.ctrl = true;
        } else if p.eq_ignore_ascii_case("shift") {
            mods.shift = true;
        } else if p.eq_ignore_ascii_case("alt") {
            // Alt is currently only used for global OS hotkeys; ignore for overlay key matching.
        } else {
            key = parse_single_key(p);
        }
    }
    key.map(|k| (k, mods))
}

fn parse_single_key(tok: &str) -> Option<KeyCode> {
    if tok.eq_ignore_ascii_case("escape") || tok.eq_ignore_ascii_case("esc") {
        Some(KeyCode::Escape)
    } else if tok.eq_ignore_ascii_case("enter") || tok.eq_ignore_ascii_case("return") {
        Some(KeyCode::Enter)
    } else if tok.eq_ignore_ascii_case("backspace") {
        Some(KeyCode::Backspace)
    } else if tok.eq_ignore_ascii_case("delete") || tok.eq_ignore_ascii_case("del") {
        Some(KeyCode::Delete)
    } else if tok.eq_ignore_ascii_case("tab") {
        Some(KeyCode::Tab)
    } else if tok.eq_ignore_ascii_case("left") {
        Some(KeyCode::Left)
    } else if tok.eq_ignore_ascii_case("right") {
        Some(KeyCode::Right)
    } else if tok.eq_ignore_ascii_case("up") {
        Some(KeyCode::Up)
    } else if tok.eq_ignore_ascii_case("down") {
        Some(KeyCode::Down)
    } else if tok.len() == 1 {
        KeyCode::from_ascii(tok.as_bytes()[0])
    } else {
        None
    }
}

/// Interactive hit target inside the Shortcuts Configuration window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutHit {
    Drag,
    Slot(ShortcutAction),
    Reset,
    Cancel,
    Save,
}

/// Outcome returned when a button closes the Shortcuts window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutOutcome {
    Save,
    Cancel,
}

/// Pure `#![no_std]` state machine for the Shortcuts Configuration window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShortcutDialogState {
    pub hovered: Option<ShortcutHit>,
    pub listening: Option<ShortcutAction>,
}

const HEADER_H: f32 = 44.0;
const GRID_TOP: f32 = 54.0;
const ROW_H: f32 = 34.0;
const ROWS_PER_COL: usize = 19;
const COL_W: f32 = 316.0;
const COL_LEFT_X: f32 = 16.0;
const COL_RIGHT_X: f32 = 348.0;
const PILL_W: f32 = 128.0;
const PILL_H: f32 = 24.0;

const RESET_RECT: (f32, f32, f32, f32) = (16.0, 714.0, 128.0, 34.0);
const CANCEL_RECT: (f32, f32, f32, f32) = (496.0, 714.0, 78.0, 34.0);
const SAVE_RECT: (f32, f32, f32, f32) = (584.0, 714.0, 80.0, 34.0);

#[inline]
fn slot_row_rect(action: ShortcutAction) -> (f32, f32, f32, f32) {
    let idx = action as usize;
    let col = idx / ROWS_PER_COL;
    let row = idx % ROWS_PER_COL;
    let x = if col == 0 { COL_LEFT_X } else { COL_RIGHT_X };
    let y = GRID_TOP + (row as f32) * ROW_H;
    (x, y, COL_W, 28.0)
}

#[inline]
fn slot_pill_rect(action: ShortcutAction) -> (f32, f32, f32, f32) {
    let (rx, ry, rw, _rh) = slot_row_rect(action);
    (rx + rw - PILL_W - 4.0, ry + 2.0, PILL_W, PILL_H)
}

#[inline]
fn in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3
}

impl ShortcutDialogState {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            hovered: None,
            listening: None,
        }
    }

    #[must_use]
    pub fn physical_size(dpi_scale: f32) -> (u32, u32) {
        let s = dpi_scale.clamp(1.0, 4.0);
        (
            (SHORTCUT_WIN_W as f32 * s + 0.5) as u32,
            (SHORTCUT_WIN_H as f32 * s + 0.5) as u32,
        )
    }

    #[must_use]
    pub fn hit_test(px: i32, py: i32, dpi_scale: f32) -> ShortcutHit {
        let s = dpi_scale.clamp(1.0, 4.0);
        let lx = (px as f32) / s;
        let ly = (py as f32) / s;

        if in_rect(lx, ly, SAVE_RECT) {
            return ShortcutHit::Save;
        }
        if in_rect(lx, ly, CANCEL_RECT) {
            return ShortcutHit::Cancel;
        }
        if in_rect(lx, ly, RESET_RECT) {
            return ShortcutHit::Reset;
        }
        for action in ShortcutAction::ALL {
            if in_rect(lx, ly, slot_pill_rect(action)) {
                return ShortcutHit::Slot(action);
            }
        }
        ShortcutHit::Drag
    }

    pub fn handle_mouse_move(&mut self, px: i32, py: i32, dpi_scale: f32) -> bool {
        let hit = Self::hit_test(px, py, dpi_scale);
        let next = if hit == ShortcutHit::Drag {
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

    pub fn handle_click(
        &mut self,
        px: i32,
        py: i32,
        dpi_scale: f32,
        cfg: &mut AppConfig,
    ) -> Option<ShortcutOutcome> {
        let hit = Self::hit_test(px, py, dpi_scale);
        match hit {
            ShortcutHit::Slot(action) => {
                self.listening = if self.listening == Some(action) {
                    None
                } else {
                    Some(action)
                };
                None
            }
            ShortcutHit::Reset => {
                self.listening = None;
                cfg.shortcuts.reset_defaults();
                cfg.sync_hotkeys_from_shortcuts();
                None
            }
            ShortcutHit::Cancel => {
                self.listening = None;
                Some(ShortcutOutcome::Cancel)
            }
            ShortcutHit::Save => {
                self.listening = None;
                cfg.sync_hotkeys_from_shortcuts();
                Some(ShortcutOutcome::Save)
            }
            ShortcutHit::Drag => {
                self.listening = None;
                None
            }
        }
    }

    /// Assigns a captured key combination to the currently listening slot.
    pub fn assign_key(
        &mut self,
        cfg: &mut AppConfig,
        ctrl: bool,
        alt: bool,
        shift: bool,
        key_name: &str,
    ) -> bool {
        let Some(action) = self.listening.take() else {
            return false;
        };
        let mut s = String::with_capacity(28);
        if ctrl {
            s.push_str("Ctrl+");
        }
        if alt {
            s.push_str("Alt+");
        }
        if shift {
            s.push_str("Shift+");
        }
        s.push_str(key_name);
        cfg.shortcuts.set(action, &s);
        cfg.sync_hotkeys_from_shortcuts();
        true
    }
}

/// Renders the Shortcuts Configuration window (vector background, rows, pills, buttons) into BGRA8888 `buf`.
pub fn render_shortcuts_window(
    buf: &mut [u32],
    w: u32,
    h: u32,
    state: &ShortcutDialogState,
    dpi_scale: f32,
) {
    let need = (w as usize) * (h as usize);
    if w == 0 || h == 0 || buf.len() < need {
        return;
    }
    let s = dpi_scale.clamp(1.0, 4.0);
    let band = Rect::new(0, 0, w, h);
    buf[..need].fill(COL_WIN_BG);

    // Outer frame + 1px border
    draw_rounded_rect_fill_aa(buf, band, 0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0, 12.0 * s, COL_WIN_BG);
    draw_rounded_rect_stroke_aa(
        buf,
        band,
        0.5,
        0.5,
        w as f32 - 1.0,
        h as f32 - 1.0,
        12.0 * s,
        0.75 * s,
        COL_WIN_BORDER,
    );

    // Header accent bar & bottom divider
    draw_rounded_rect_fill_aa(buf, band, 16.0 * s, 14.0 * s, 4.0 * s, 18.0 * s, 2.0 * s, theme::ACCENT_ORANGE);
    draw_capsule_aa(
        buf,
        band,
        16.0 * s,
        HEADER_H * s,
        (SHORTCUT_WIN_W as f32 - 16.0) * s,
        HEADER_H * s,
        0.5 * s,
        COL_DIVIDER,
    );

    // Center column vertical divider
    draw_capsule_aa(
        buf,
        band,
        340.0 * s,
        GRID_TOP * s,
        340.0 * s,
        (GRID_TOP + (ROWS_PER_COL as f32) * ROW_H - 6.0) * s,
        0.5 * s,
        COL_DIVIDER,
    );

    // 18 shortcut rows + clickable key pills
    for action in ShortcutAction::ALL {
        let (rx, ry, rw, rh) = slot_row_rect(action);
        draw_rounded_rect_fill_aa(buf, band, rx * s, ry * s, rw * s, rh * s, 6.0 * s, COL_ROW_BG);

        let (px, py, pw, ph) = slot_pill_rect(action);
        let is_listening = state.listening == Some(action);
        let is_hovered = state.hovered == Some(ShortcutHit::Slot(action));
        let pbg = if is_listening {
            COL_LISTEN_BG
        } else if is_hovered {
            COL_PILL_HOVER
        } else {
            COL_PILL_BG
        };
        let pborder = if is_listening {
            theme::ACCENT_ORANGE
        } else if is_hovered {
            0xFF4B_5563
        } else {
            COL_WIN_BORDER
        };
        draw_rounded_rect_fill_aa(buf, band, px * s, py * s, pw * s, ph * s, 5.0 * s, pbg);
        draw_rounded_rect_stroke_aa(buf, band, px * s, py * s, pw * s, ph * s, 5.0 * s, 0.7 * s, pborder);
    }

    // Footer divider
    draw_capsule_aa(
        buf,
        band,
        16.0 * s,
        670.0 * s,
        (SHORTCUT_WIN_W as f32 - 16.0) * s,
        670.0 * s,
        0.5 * s,
        COL_DIVIDER,
    );

    // Footer buttons: Reset, Cancel, Save
    let r_bg = if state.hovered == Some(ShortcutHit::Reset) { COL_BTN_HOVER } else { COL_BTN_BG };
    draw_rounded_rect_fill_aa(buf, band, RESET_RECT.0 * s, RESET_RECT.1 * s, RESET_RECT.2 * s, RESET_RECT.3 * s, 7.0 * s, r_bg);
    draw_rounded_rect_stroke_aa(buf, band, RESET_RECT.0 * s, RESET_RECT.1 * s, RESET_RECT.2 * s, RESET_RECT.3 * s, 7.0 * s, 0.65 * s, COL_WIN_BORDER);

    let c_bg = if state.hovered == Some(ShortcutHit::Cancel) { COL_BTN_HOVER } else { COL_BTN_BG };
    draw_rounded_rect_fill_aa(buf, band, CANCEL_RECT.0 * s, CANCEL_RECT.1 * s, CANCEL_RECT.2 * s, CANCEL_RECT.3 * s, 7.0 * s, c_bg);

    let s_bg = if state.hovered == Some(ShortcutHit::Save) { theme::ACCENT_HOVER } else { theme::ACCENT_ORANGE };
    draw_rounded_rect_fill_aa(buf, band, SAVE_RECT.0 * s, SAVE_RECT.1 * s, SAVE_RECT.2 * s, SAVE_RECT.3 * s, 7.0 * s, s_bg);
}

#[inline]
fn scaled_rect(r: (f32, f32, f32, f32), s: f32) -> Rect {
    Rect::new(
        (r.0 * s + 0.5) as i32,
        (r.1 * s + 0.5) as i32,
        (r.2 * s + 0.5) as u32,
        (r.3 * s + 0.5) as u32,
    )
}

/// Collects all localized text labels for native GDI / FreeType rendering in `shot-platform`.
#[must_use]
pub fn collect_shortcut_labels<'a>(
    cfg: &'a AppConfig,
    state: &ShortcutDialogState,
    dpi_scale: f32,
) -> Vec<SettingsLabel<'a>> {
    let s = dpi_scale.clamp(1.0, 4.0);
    let lang = cfg.language;
    let mut labels = Vec::with_capacity(ShortcutAction::COUNT * 2 + 5);

    let (title, hint, reset_txt, cancel_txt, save_txt, listen_txt) = match lang {
        Language::En => (
            "RustShot — Keyboard Shortcuts",
            "Click any pill, then press a key combo (Esc cancels)",
            "Reset Defaults",
            "Cancel",
            "Save",
            "Press key...",
        ),
        Language::Vi => (
            "RustShot — Cài đặt phím tắt",
            "Bấm vào ô phím rồi nhấn tổ hợp mới (Esc để hủy)",
            "Mặc định",
            "Hủy",
            "Lưu",
            "Nhấn phím...",
        ),
    };

    labels.push(SettingsLabel {
        rect: scaled_rect((28.0, 10.0, 290.0, 26.0), s),
        text: title,
        color: theme::WHITE,
        bold: true,
        centered: false,
    });
    labels.push(SettingsLabel {
        rect: scaled_rect((320.0, 12.0, 344.0, 24.0), s),
        text: hint,
        color: COL_TEXT_MUTED,
        bold: false,
        centered: false,
    });

    for action in ShortcutAction::ALL {
        let (rx, ry, rw, rh) = slot_row_rect(action);
        labels.push(SettingsLabel {
            rect: scaled_rect((rx + 8.0, ry, rw - PILL_W - 14.0, rh), s),
            text: action.label(lang),
            color: theme::ICON_DEFAULT,
            bold: false,
            centered: false,
        });
        let pill = slot_pill_rect(action);
        let is_listening = state.listening == Some(action);
        let key_txt = if is_listening {
            listen_txt
        } else {
            cfg.shortcuts.get(action)
        };
        labels.push(SettingsLabel {
            rect: scaled_rect(pill, s),
            text: key_txt,
            color: if is_listening { theme::ACCENT_ORANGE } else { theme::WHITE },
            bold: is_listening,
            centered: true,
        });
    }

    labels.push(SettingsLabel {
        rect: scaled_rect(RESET_RECT, s),
        text: reset_txt,
        color: theme::ICON_DEFAULT,
        bold: false,
        centered: true,
    });
    labels.push(SettingsLabel {
        rect: scaled_rect(CANCEL_RECT, s),
        text: cancel_txt,
        color: theme::ICON_DEFAULT,
        bold: false,
        centered: true,
    });
    labels.push(SettingsLabel {
        rect: scaled_rect(SAVE_RECT, s),
        text: save_txt,
        color: theme::WHITE,
        bold: true,
        centered: true,
    });

    labels
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn shortcut_map_defaults_parse_match_and_dialog_assign_reset() {
        let mut cfg = AppConfig::default();
        assert!(cfg.shortcuts.matches(
            ShortcutAction::Save,
            KeyCode::KeyS,
            Modifiers { ctrl: true, shift: false }
        ));
        assert!(cfg.shortcuts.matches(
            ShortcutAction::Redo,
            KeyCode::KeyZ,
            Modifiers { ctrl: true, shift: true }
        ));
        assert!(cfg.shortcuts.matches(
            ShortcutAction::RotateShape,
            KeyCode::KeyR,
            Modifiers::default()
        ));

        let mut st = ShortcutDialogState::new();
        let pill = slot_pill_rect(ShortcutAction::Copy);
        assert_eq!(
            st.handle_click((pill.0 + 10.0) as i32, (pill.1 + 10.0) as i32, 1.0, &mut cfg),
            None
        );
        assert_eq!(st.listening, Some(ShortcutAction::Copy));
        assert!(st.assign_key(&mut cfg, true, false, true, "C"));
        assert_eq!(cfg.shortcuts.get(ShortcutAction::Copy), "Ctrl+Shift+C");
        assert!(cfg.shortcuts.matches(
            ShortcutAction::Copy,
            KeyCode::KeyC,
            Modifiers { ctrl: true, shift: true }
        ));

        // Reset restores defaults.
        assert_eq!(
            st.handle_click((RESET_RECT.0 + 10.0) as i32, (RESET_RECT.1 + 10.0) as i32, 1.0, &mut cfg),
            None
        );
        assert_eq!(cfg.shortcuts.get(ShortcutAction::Copy), "Ctrl+C");

        // Render buffer sanity check at 1x DPI.
        let (w, h) = ShortcutDialogState::physical_size(1.0);
        let mut buf = vec![0u32; (w * h) as usize];
        render_shortcuts_window(&mut buf, w, h, &st, 1.0);
        assert!(buf.contains(&theme::ACCENT_ORANGE));
    }
}

