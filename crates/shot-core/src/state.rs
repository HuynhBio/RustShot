//! Platform-independent interactive overlay & annotation state machine (Phase 2 + Phase 3).

use alloc::vec::Vec;

use crate::annotation::{Annotation, AnnotationStore, FontFamily};
use crate::compositor::{
    dimension_badge_rect, text_bold_btn_rect, text_color_btn_rect, text_font_pill_rect,
    text_italic_btn_rect,
};
use crate::dirty::DirtyRegion;
use crate::ini::Language;
use crate::raster::snap_angle_45;
use crate::toolbar::{
    self, ColorPickerHit, ToolbarButton, COLOR_POPUP_H, COLOR_POPUP_W, WHEEL_COLORS,
};
use crate::{RawImage, Rect, ToolKind};

/// Result returned by the interactive overlay window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAction {
    Cancel,
    Save(Rect),
    SaveAs(Rect),
    Copy(Rect),
    Pin(Rect),
    Record(Rect),
    Upload(Rect),
    OpenExternal(Rect),
}

/// Overlay startup options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayConfig {
    pub accept_on_select: bool,
    pub accept_as_copy: bool,
    pub last_region: Option<Rect>,
    pub dim_alpha: u8,
    pub hidden_buttons_mask: u32,
    pub enter_uploads: bool,
    pub language: Language,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            accept_on_select: false,
            accept_as_copy: false,
            last_region: None,
            dim_alpha: 128,
            hidden_buttons_mask: 0,
            enter_uploads: false,
            language: Language::En,
        }
    }
}

/// Modifier key state for keyboard nudging, angle-locking, and shortcuts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
}

/// Platform-independent OS cursor shape derived from the active tool and pointer context.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorKind {
    Arrow,
    Crosshair,
    IBeam,
    Hand,
    Move,
    SizeNwSe,
    SizeNeSw,
    SizeNs,
    SizeEw,
    Pencil,
    Highlighter,
}

/// Platform-independent key codes handled by the overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    Escape,
    Enter,
    Backspace,
    Tab,
    Left,
    Right,
    Up,
    Down,
    KeyA,
    KeyB,
    KeyC,
    KeyG,
    KeyI,
    KeyO,
    KeyP,
    KeyS,
    KeyU,
    KeyZ,
}

/// Eight resize handles positioned on the corners and edge midpoints of `selection`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl ResizeHandle {
    pub const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    #[inline]
    pub const fn anchor_point(self, r: Rect) -> (i32, i32) {
        let x1 = r.x;
        let y1 = r.y;
        let x2 = r.x + r.w as i32 - 1;
        let y2 = r.y + r.h as i32 - 1;
        let mx = x1 + (r.w as i32) / 2;
        let my = y1 + (r.h as i32) / 2;
        match self {
            Self::TopLeft => (x1, y1),
            Self::Top => (mx, y1),
            Self::TopRight => (x2, y1),
            Self::Right => (x2, my),
            Self::BottomRight => (x2, y2),
            Self::Bottom => (mx, y2),
            Self::BottomLeft => (x1, y2),
            Self::Left => (x1, my),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    Idle,
    Creating {
        anchor_x: i32,
        anchor_y: i32,
        window_snap: Option<Rect>,
    },
    Moving { offset_x: i32, offset_y: i32 },
    Resizing { handle: ResizeHandle, origin: Rect },
    Drawing { tool: ToolKind },
    ColorSv,
    ColorHue,
}

const CORNER_HIT_RADIUS: i32 = 8; // 16x16 px hitbox for L-brackets
const EDGE_HIT_RADIUS: i32 = 6;   // 12x12 px hitbox for edge handles
const HANDLE_PAD: i32 = 16;       // Covers L-brackets + handles cleanly

/// Core interactive editor state.
pub struct AppState {
    pub selection: Option<Rect>,
    pub active_tool: ToolKind,
    pub store: AnnotationStore,
    pub active_color: u32,
    pub color_hue: u16,
    pub color_sat: u8,
    pub color_val: u8,
    pub thickness: u8,
    pub text_font_size: u16,
    pub text_font_family: FontFamily,
    pub text_bold: bool,
    pub text_italic: bool,
    pub counter_next: u16,
    pub color_picker_active: bool,
    pub color_wheel_pos: Option<(i32, i32)>,
    pub editing_text_id: Option<u16>,
    /// Signals platform layer to rasterize this text entry via GDI / FreeType.
    pub text_needs_raster: Option<u16>,
    pub config: OverlayConfig,
    pub dirty: DirtyRegion,
    pub hovered_button: Option<ToolbarButton>,
    pub cursor_pos: Option<(i32, i32)>,
    /// Visible top-level window rects in local image coordinates (top-to-bottom Z-order).
    pub window_rects: Vec<Rect>,
    /// Window currently highlighted under the pointer before a selection is created.
    pub hovered_window: Option<Rect>,
    drag: DragMode,
}

impl Default for AppState {
    fn default() -> Self {
        let (h, s, v) = toolbar::rgb_to_hsv(WHEEL_COLORS[0]);
        Self {
            selection: None,
            active_tool: ToolKind::Select,
            store: AnnotationStore::new(),
            active_color: WHEEL_COLORS[0],
            color_hue: h,
            color_sat: s,
            color_val: v,
            thickness: 3,
            text_font_size: 24,
            text_font_family: FontFamily::Sans,
            text_bold: false,
            text_italic: false,
            counter_next: 1,
            color_picker_active: false,
            color_wheel_pos: None,
            editing_text_id: None,
            text_needs_raster: None,
            config: OverlayConfig::default(),
            dirty: DirtyRegion::new(),
            hovered_button: None,
            cursor_pos: None,
            window_rects: Vec::new(),
            hovered_window: None,
            drag: DragMode::Idle,
        }
    }
}

impl AppState {
    #[must_use]
    pub fn with_config(config: OverlayConfig, screen_w: u32, screen_h: u32) -> Self {
        let screen = Rect::new(0, 0, screen_w, screen_h);
        let restored = config.last_region.and_then(|r| r.intersect(screen));
        let mut dirty = DirtyRegion::new();
        dirty.mark_full(screen_w, screen_h);
        Self {
            selection: restored,
            config,
            dirty,
            ..Self::default()
        }
    }

    /// Registers visible top-level window bounds (in local image coords, top-to-bottom Z-order)
    /// for hover-to-select window capture.
    pub fn set_window_rects(&mut self, rects: Vec<Rect>) {
        self.window_rects = rects;
    }

    fn window_at(&self, x: i32, y: i32) -> Option<Rect> {
        self.window_rects
            .iter()
            .copied()
            .find(|r| x >= r.x && y >= r.y && x < r.x + r.w as i32 && y < r.y + r.h as i32)
    }

    fn mark_window_hover_dirty(&mut self, r: Option<Rect>, screen_w: u32, screen_h: u32) {
        if let Some(wr) = r {
            if !wr.is_empty() {
                let padded = Rect::new(
                    wr.x - 4,
                    wr.y - 4,
                    wr.w.saturating_add(8),
                    wr.h.saturating_add(8),
                );
                self.dirty.mark(padded);
                self.dirty.mark(dimension_badge_rect(wr, screen_w, screen_h));
            }
        }
    }

    #[inline]
    pub const fn is_creating(&self) -> bool {
        matches!(self.drag, DragMode::Creating { .. })
    }

    #[inline]
    pub const fn is_editing_text(&self) -> bool {
        self.editing_text_id.is_some()
    }

    /// Returns true if `(x, y)` lies over any floating UI chrome (color picker, text pill, or toolbar).
    fn is_over_ui(&self, x: i32, y: i32) -> bool {
        if let Some((cx, cy)) = self.color_wheel_pos {
            let r = toolbar::color_wheel_rect(cx, cy);
            if x >= r.x && y >= r.y && x < r.x + r.w as i32 && y < r.y + r.h as i32 {
                return true;
            }
        }
        if let Some(tid) = self.editing_text_id {
            if let Some(pill) = text_font_pill_rect(self, tid) {
                if x >= pill.x
                    && y >= pill.y
                    && x < pill.x + pill.w as i32
                    && y < pill.y + pill.h as i32
                {
                    return true;
                }
            }
        }
        self.hovered_button.is_some()
    }

    /// Returns the preview radius (in px) for brush/area tools (`Pencil`, `Marker`, `Line`,
    /// `Arrow`, `Counter`, `Pixelate`, `Blur`, or active Eyedropper).
    #[must_use]
    pub fn brush_preview_radius(&self) -> Option<f32> {
        let (x, y) = self.cursor_pos?;
        if self.is_creating() || self.is_over_ui(x, y) {
            return None;
        }
        if self.color_picker_active {
            return Some(8.0);
        }
        if self.selection.is_none() {
            return None;
        }
        match self.active_tool {
            ToolKind::Pencil
            | ToolKind::Line
            | ToolKind::Arrow
            | ToolKind::RectOutline
            | ToolKind::RectFilled
            | ToolKind::Circle => Some(((self.thickness as f32) * 0.5).max(3.5)),
            ToolKind::Marker => Some(((self.thickness.saturating_mul(3)).max(12) as f32) * 0.5),
            ToolKind::Counter => Some(((self.thickness as i32 * 2 + 12).max(16)) as f32),
            ToolKind::Pixelate => Some((((self.thickness as u32 * 2 + 6).clamp(6, 32)) as f32) * 0.5),
            ToolKind::Blur => Some(((self.thickness as u32 + 2).clamp(2, 16)) as f32),
            _ => None,
        }
    }

    /// Returns the dirty bounding rect of the brush preview indicator (plus custom pen cursor) around `cursor_pos`.
    #[must_use]
    pub fn brush_preview_rect(&self) -> Option<Rect> {
        let (x, y) = self.cursor_pos?;
        let r = self.brush_preview_radius()?;
        let pad = (r as i32) + 4;
        let has_pen_cursor = !self.color_picker_active
            && matches!(self.active_tool, ToolKind::Pencil | ToolKind::Marker);
        let has_size_badge = !self.color_picker_active
            && matches!(
                self.active_tool,
                ToolKind::Pencil
                    | ToolKind::Marker
                    | ToolKind::Line
                    | ToolKind::Arrow
                    | ToolKind::RectOutline
                    | ToolKind::RectFilled
                    | ToolKind::Circle
            );
        let top_pad = if has_pen_cursor { pad.max(24) } else { pad };
        let right_pad = if has_size_badge {
            pad.max(66)
        } else if has_pen_cursor {
            pad.max(24)
        } else {
            pad
        };
        let bottom_pad = if has_size_badge { pad.max(36) } else { pad };
        Some(Rect::new(
            x - pad,
            y - top_pad,
            (pad + right_pad + 1) as u32,
            (top_pad + bottom_pad + 1) as u32,
        ))
    }

    /// Computes the context-sensitive OS cursor shape for the current tool and pointer position.
    #[must_use]
    pub fn desired_cursor(&self) -> CursorKind {
        if let Some((x, y)) = self.cursor_pos {
            if let Some((cx, cy)) = self.color_wheel_pos {
                match toolbar::color_picker_hit_test(cx, cy, x, y) {
                    Some(ColorPickerHit::SvSquare { .. } | ColorPickerHit::HueSlider { .. }) => {
                        return CursorKind::Crosshair;
                    }
                    Some(
                        ColorPickerHit::Preset(_)
                        | ColorPickerHit::Eyedropper
                        | ColorPickerHit::Close,
                    ) => {
                        return CursorKind::Hand;
                    }
                    Some(ColorPickerHit::Inside) => return CursorKind::Arrow,
                    None => {}
                }
            }
            if let Some(tid) = self.editing_text_id {
                if let Some(pill) = text_font_pill_rect(self, tid) {
                    if x >= pill.x
                        && y >= pill.y
                        && x < pill.x + pill.w as i32
                        && y < pill.y + pill.h as i32
                    {
                        return CursorKind::Hand;
                    }
                }
            }
        }

        if self.hovered_button.is_some() {
            return CursorKind::Hand;
        }
        if self.color_picker_active {
            return CursorKind::Crosshair;
        }

        match self.active_tool {
            ToolKind::Text => CursorKind::IBeam,
            ToolKind::Pencil => CursorKind::Pencil,
            ToolKind::Marker => CursorKind::Highlighter,
            ToolKind::Select => {
                if let Some((x, y)) = self.cursor_pos {
                    if let Some(handle) = self.hit_test_handle(x, y) {
                        return match handle {
                            ResizeHandle::TopLeft | ResizeHandle::BottomRight => {
                                CursorKind::SizeNwSe
                            }
                            ResizeHandle::TopRight | ResizeHandle::BottomLeft => {
                                CursorKind::SizeNeSw
                            }
                            ResizeHandle::Top | ResizeHandle::Bottom => CursorKind::SizeNs,
                            ResizeHandle::Left | ResizeHandle::Right => CursorKind::SizeEw,
                        };
                    }
                    if let Some(sel) = self.selection {
                        if x >= sel.x
                            && y >= sel.y
                            && x < sel.x + sel.w as i32
                            && y < sel.y + sel.h as i32
                        {
                            return CursorKind::Move;
                        }
                    }
                }
                CursorKind::Crosshair
            }
            _ => CursorKind::Crosshair,
        }
    }

    fn mark_selection_visuals(&mut self, sel: Option<Rect>, screen_w: u32, screen_h: u32) {
        if let Some(r) = sel {
            if !r.is_empty() {
                let padded = Rect::new(
                    r.x - HANDLE_PAD,
                    r.y - HANDLE_PAD,
                    r.w.saturating_add((HANDLE_PAD * 2) as u32),
                    r.h.saturating_add((HANDLE_PAD * 2) as u32),
                );
                self.dirty.mark(padded);
                self.dirty.mark(dimension_badge_rect(r, screen_w, screen_h));
                self.dirty
                    .mark(toolbar::toolbar_visual_rect(r, screen_w, screen_h));
                if let Some(btn) = self.hovered_button {
                    self.dirty.mark(toolbar::tooltip_rect(
                        r,
                        screen_w,
                        screen_h,
                        btn,
                        self.config.language,
                    ));
                }
            }
        }
    }

    #[must_use]
    pub fn hit_test_handle(&self, x: i32, y: i32) -> Option<ResizeHandle> {
        let sel = self.selection?;
        if sel.is_empty() {
            return None;
        }
        for handle in ResizeHandle::ALL {
            let (hx, hy) = handle.anchor_point(sel);
            let rad = match handle {
                ResizeHandle::TopLeft
                | ResizeHandle::TopRight
                | ResizeHandle::BottomLeft
                | ResizeHandle::BottomRight => CORNER_HIT_RADIUS,
                _ => EDGE_HIT_RADIUS,
            };
            if (x - hx).abs() <= rad && (y - hy).abs() <= rad {
                return Some(handle);
            }
        }
        None
    }

    /// Updates `active_color` (and syncs HSV), updates live Text, and invalidates toolbar & picker.
    pub fn set_active_color(&mut self, color: u32, screen_w: u32, screen_h: u32) {
        let solid = color | 0xFF00_0000;
        let (h, s, v) = toolbar::rgb_to_hsv(solid);
        if s > 0 {
            self.color_hue = h;
        }
        self.color_sat = s;
        self.color_val = v;
        self.apply_active_color_visuals(solid, screen_w, screen_h);
    }

    /// Updates `active_color` directly from HSV sliders without losing hue on grayscale values.
    pub fn set_active_hsv(&mut self, h: u16, s: u8, v: u8, screen_w: u32, screen_h: u32) {
        self.color_hue = h % 360;
        self.color_sat = s;
        self.color_val = v;
        let solid = toolbar::hsv_to_rgb(self.color_hue, s, v);
        self.apply_active_color_visuals(solid, screen_w, screen_h);
    }

    fn apply_active_color_visuals(&mut self, solid: u32, screen_w: u32, screen_h: u32) {
        self.active_color = solid;
        if let Some(tid) = self.editing_text_id {
            if self.store.set_text_color(tid, solid) {
                self.mark_text_dirty(tid);
            }
        }
        if let Some(sel) = self.selection {
            if !sel.is_empty() {
                self.dirty
                    .mark(toolbar::toolbar_visual_rect(sel, screen_w, screen_h));
            }
        }
        if let Some((cx, cy)) = self.color_wheel_pos {
            self.dirty.mark(toolbar::color_wheel_rect(cx, cy));
        }
    }

    /// Samples a color from `bg` when Color Picker (`G`) is active.
    pub fn pick_color_at(&mut self, bg: &RawImage, x: i32, y: i32) -> bool {
        if !self.color_picker_active {
            return false;
        }
        if x >= 0 && y >= 0 && (x as u32) < bg.width && (y as u32) < bg.height {
            let px = bg.pixels[(y as usize) * (bg.width as usize) + (x as usize)];
            self.set_active_color(px, bg.width, bg.height);
        }
        self.color_picker_active = false;
        if let Some((cx, cy)) = self.color_wheel_pos {
            self.dirty.mark(toolbar::color_wheel_rect(cx, cy));
        }
        true
    }

    /// Handles right-click: toggles Color Wheel if selection exists, otherwise cancels overlay.
    pub fn handle_right_click(
        &mut self,
        x: i32,
        y: i32,
        screen_w: u32,
        screen_h: u32,
    ) -> Option<OverlayAction> {
        if self.selection.is_none() {
            return Some(OverlayAction::Cancel);
        }
        if let Some((ox, oy)) = self.color_wheel_pos.take() {
            self.dirty.mark(toolbar::color_wheel_rect(ox, oy));
            return None;
        }
        let half_w = COLOR_POPUP_W / 2 + 6;
        let half_h = COLOR_POPUP_H / 2 + 6;
        let cx = x.clamp(half_w, (screen_w as i32 - half_w).max(half_w));
        let cy = y.clamp(half_h, (screen_h as i32 - half_h).max(half_h));
        self.color_wheel_pos = Some((cx, cy));
        self.dirty.mark(toolbar::color_wheel_rect(cx, cy));
        None
    }

    /// Handles mouse wheel scroll: adjusts Text font size, Counter number, or stroke thickness.
    pub fn handle_mouse_wheel(&mut self, delta: i32) {
        if delta == 0 {
            return;
        }
        let step: i32 = if delta > 0 { 1 } else { -1 };
        if self.editing_text_id.is_some() || self.active_tool == ToolKind::Text {
            let next = (self.text_font_size as i32 + step * 2).clamp(12, 96) as u16;
            if next != self.text_font_size {
                self.text_font_size = next;
                if let Some(tid) = self.editing_text_id {
                    self.mark_text_dirty(tid);
                    if let Some(entry) = self.store.text_entry_mut(tid) {
                        entry.font_size = next;
                    }
                    self.text_needs_raster = Some(tid);
                    self.mark_text_dirty(tid);
                }
            }
        } else if self.active_tool == ToolKind::Counter {
            let next = (self.counter_next as i32 + step).clamp(1, 99) as u16;
            self.counter_next = next;
        } else {
            let old_brush = self.brush_preview_rect();
            let next = (self.thickness as i32 + step).clamp(1, 24) as u8;
            self.thickness = next;
            if let Some(r) = old_brush {
                self.dirty.mark(r);
            }
            if let Some(r) = self.brush_preview_rect() {
                self.dirty.mark(r);
            }
        }
    }

    /// Cycles the active Text font family (`Sans` → `Serif` → `Mono`) and re-rasterizes live.
    pub fn cycle_text_font(&mut self) {
        self.text_font_family = self.text_font_family.next();
        if let Some(tid) = self.editing_text_id {
            self.mark_text_dirty(tid);
            if let Some(entry) = self.store.text_entry_mut(tid) {
                entry.font_family = self.text_font_family;
            }
            self.text_needs_raster = Some(tid);
            self.mark_text_dirty(tid);
        }
    }

    /// Toggles Bold (`Ctrl+B` or clicking `B` pill) and re-rasterizes live.
    pub fn toggle_text_bold(&mut self) {
        self.text_bold = !self.text_bold;
        if let Some(tid) = self.editing_text_id {
            self.mark_text_dirty(tid);
            if let Some(entry) = self.store.text_entry_mut(tid) {
                entry.bold = self.text_bold;
            }
            self.text_needs_raster = Some(tid);
            self.mark_text_dirty(tid);
        }
    }

    /// Toggles Italic (`Ctrl+I` or clicking `I` pill) and re-rasterizes live.
    pub fn toggle_text_italic(&mut self) {
        self.text_italic = !self.text_italic;
        if let Some(tid) = self.editing_text_id {
            self.mark_text_dirty(tid);
            if let Some(entry) = self.store.text_entry_mut(tid) {
                entry.italic = self.text_italic;
            }
            self.text_needs_raster = Some(tid);
            self.mark_text_dirty(tid);
        }
    }

    fn finish_text_edit(&mut self) {
        if let Some(old_id) = self.editing_text_id.take() {
            self.mark_text_dirty(old_id);
        }
    }

    /// Handles left mouse button press.
    pub fn handle_mouse_down(
        &mut self,
        x: i32,
        y: i32,
        screen_w: u32,
        screen_h: u32,
    ) -> Option<OverlayAction> {
        let x = x.clamp(0, (screen_w as i32 - 1).max(0));
        let y = y.clamp(0, (screen_h as i32 - 1).max(0));

        // 1. Active HSV Color Picker popup takes priority.
        if let Some((cx, cy)) = self.color_wheel_pos {
            match toolbar::color_picker_hit_test(cx, cy, x, y) {
                Some(ColorPickerHit::SvSquare { s, v }) => {
                    self.set_active_hsv(self.color_hue, s, v, screen_w, screen_h);
                    self.drag = DragMode::ColorSv;
                }
                Some(ColorPickerHit::HueSlider { h }) => {
                    self.set_active_hsv(h, self.color_sat, self.color_val, screen_w, screen_h);
                    self.drag = DragMode::ColorHue;
                }
                Some(ColorPickerHit::Preset(color)) => {
                    self.set_active_color(color, screen_w, screen_h);
                }
                Some(ColorPickerHit::Eyedropper) => {
                    self.color_wheel_pos = None;
                    self.color_picker_active = true;
                    self.dirty.mark(toolbar::color_wheel_rect(cx, cy));
                }
                Some(ColorPickerHit::Close) | None => {
                    self.color_wheel_pos = None;
                    self.dirty.mark(toolbar::color_wheel_rect(cx, cy));
                }
                Some(ColorPickerHit::Inside) => {}
            }
            return None;
        }

        // 1b. Clicking the live Text font/size/B/I/Color pill controls style without closing edit mode.
        if let Some(tid) = self.editing_text_id {
            if let Some(pill) = text_font_pill_rect(self, tid) {
                if x >= pill.x
                    && y >= pill.y
                    && x < pill.x + pill.w as i32
                    && y < pill.y + pill.h as i32
                {
                    let b_rect = text_bold_btn_rect(pill);
                    let i_rect = text_italic_btn_rect(pill);
                    let c_rect = text_color_btn_rect(pill);
                    if x >= c_rect.x && x < c_rect.x + c_rect.w as i32 {
                        let off = COLOR_POPUP_H / 2 + 10;
                        let wy = if pill.y >= COLOR_POPUP_H + 16 {
                            pill.y - off
                        } else {
                            pill.y + pill.h as i32 + off
                        };
                        let _ = self.handle_right_click(
                            c_rect.x + (c_rect.w as i32) / 2,
                            wy,
                            screen_w,
                            screen_h,
                        );
                    } else if x >= b_rect.x && x < b_rect.x + b_rect.w as i32 {
                        self.toggle_text_bold();
                    } else if x >= i_rect.x && x < i_rect.x + i_rect.w as i32 {
                        self.toggle_text_italic();
                    } else {
                        self.cycle_text_font();
                    }
                    return None;
                }
            }
        }

        // 2. Toolbar click.
        if let Some(sel) = self.selection {
            if !sel.is_empty() {
                if let Some(btn) = toolbar::hit_test_masked(
                    sel,
                    screen_w,
                    screen_h,
                    x,
                    y,
                    self.config.hidden_buttons_mask,
                ) {
                    if btn == ToolbarButton::ColorSwatch {
                        // Keep live Text editing open and pop HSV Color Picker cleanly above/below the bar.
                        let bar = toolbar::toolbar_rect(sel, screen_w, screen_h);
                        let br = toolbar::button_rect(bar, ToolbarButton::ColorSwatch);
                        let wx = br.x + (br.w as i32) / 2;
                        let off = COLOR_POPUP_H / 2 + 10;
                        let wy = if bar.y >= COLOR_POPUP_H + 16 {
                            bar.y - off
                        } else {
                            bar.y + bar.h as i32 + off
                        };
                        let _ = self.handle_right_click(wx, wy, screen_w, screen_h);
                        return None;
                    }
                    self.finish_text_edit();
                    if let Some(tool) = btn.as_tool() {
                        // Clicking the already-active drawing tool toggles back to Select/Resize mode.
                        self.active_tool = if self.active_tool == tool {
                            ToolKind::Select
                        } else {
                            tool
                        };
                        self.dirty
                            .mark(toolbar::toolbar_visual_rect(sel, screen_w, screen_h));
                        return None;
                    }
                    match btn {
                        ToolbarButton::Undo => {
                            self.perform_undo();
                            self.dirty
                                .mark(toolbar::toolbar_visual_rect(sel, screen_w, screen_h));
                            return None;
                        }
                        ToolbarButton::Redo => {
                            self.perform_redo();
                            self.dirty
                                .mark(toolbar::toolbar_visual_rect(sel, screen_w, screen_h));
                            return None;
                        }
                        _ => return btn.to_action(sel),
                    }
                }
            }
        }

        // 3. Drawing tools (when a non-Select tool is active and selection exists).
        if self.active_tool != ToolKind::Select && self.selection.is_some() {
            let pt = (
                x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            );
            self.finish_text_edit();

            match self.active_tool {
                ToolKind::Pencil => {
                    let id = self.store.begin_pencil_stroke(pt);
                    let ann = Annotation {
                        kind: ToolKind::Pencil,
                        color: self.active_color,
                        thickness: self.thickness,
                        p1: pt,
                        p2: pt,
                        extra_id: id,
                    };
                    self.store.push(ann);
                    self.dirty.mark(self.store.bounds(&ann));
                    self.drag = DragMode::Drawing {
                        tool: ToolKind::Pencil,
                    };
                }
                ToolKind::Counter => {
                    let val = self.counter_next;
                    self.counter_next = (val + 1).min(99);
                    let ann = Annotation {
                        kind: ToolKind::Counter,
                        color: self.active_color,
                        thickness: self.thickness,
                        p1: pt,
                        p2: pt,
                        extra_id: val,
                    };
                    self.store.push(ann);
                    self.dirty.mark(self.store.bounds(&ann));
                }
                ToolKind::Text => {
                    let id = self.store.alloc_text(
                        self.text_font_size,
                        self.text_font_family,
                        self.text_bold,
                        self.text_italic,
                    );
                    let ann = Annotation {
                        kind: ToolKind::Text,
                        color: self.active_color,
                        thickness: self.thickness,
                        p1: pt,
                        p2: pt,
                        extra_id: id,
                    };
                    self.store.push(ann);
                    self.editing_text_id = Some(id);
                    self.text_needs_raster = Some(id);
                    self.dirty.mark(self.store.bounds(&ann));
                }
                tool => {
                    let ann = Annotation {
                        kind: tool,
                        color: self.active_color,
                        thickness: self.thickness,
                        p1: pt,
                        p2: pt,
                        extra_id: 0,
                    };
                    self.store.push(ann);
                    self.dirty.mark(self.store.bounds(&ann));
                    self.drag = DragMode::Drawing { tool };
                }
            }
            return None;
        }

        // 4. Resize handle hit (Select mode).
        if let Some(handle) = self.hit_test_handle(x, y) {
            if let Some(origin) = self.selection {
                self.drag = DragMode::Resizing { handle, origin };
                return None;
            }
        }

        // 5. Inside selection -> move selection (Select mode).
        if let Some(sel) = self.selection {
            if x >= sel.x && y >= sel.y && x < sel.x + sel.w as i32 && y < sel.y + sel.h as i32 {
                self.drag = DragMode::Moving {
                    offset_x: x - sel.x,
                    offset_y: y - sel.y,
                };
                return None;
            }
        }

        // 6. Start new drag selection (or click-to-snap hovered window if released without dragging).
        let prev = self.selection;
        let snap = if prev.is_none() {
            self.hovered_window.or_else(|| self.window_at(x, y))
        } else {
            None
        };
        let old_hw = self.hovered_window.take();
        self.mark_window_hover_dirty(old_hw, screen_w, screen_h);
        self.mark_selection_visuals(prev, screen_w, screen_h);
        self.hovered_button = None;
        self.selection = Some(Rect::new(x, y, 1, 1));
        self.drag = DragMode::Creating {
            anchor_x: x,
            anchor_y: y,
            window_snap: snap,
        };
        self.mark_selection_visuals(self.selection, screen_w, screen_h);
        None
    }

    /// Handles pointer movement (with optional modifier state for 45°/90° angle locking).
    pub fn handle_mouse_move(
        &mut self,
        x: i32,
        y: i32,
        screen_w: u32,
        screen_h: u32,
    ) {
        self.handle_mouse_move_with_mods(x, y, Modifiers::default(), screen_w, screen_h);
    }

    pub fn handle_mouse_move_with_mods(
        &mut self,
        x: i32,
        y: i32,
        mods: Modifiers,
        screen_w: u32,
        screen_h: u32,
    ) {
        let x = x.clamp(0, (screen_w as i32 - 1).max(0));
        let y = y.clamp(0, (screen_h as i32 - 1).max(0));
        let old_brush = self.brush_preview_rect();
        self.cursor_pos = Some((x, y));

        match self.drag {
            DragMode::Idle => {
                if self.selection.is_none() {
                    let new_hw = self.window_at(x, y);
                    if new_hw != self.hovered_window {
                        let old_hw = self.hovered_window;
                        self.hovered_window = new_hw;
                        self.mark_window_hover_dirty(old_hw, screen_w, screen_h);
                        self.mark_window_hover_dirty(new_hw, screen_w, screen_h);
                    }
                }
                let mask = self.config.hidden_buttons_mask;
                let new_hover = self
                    .selection
                    .filter(|s| !s.is_empty())
                    .and_then(|s| toolbar::hit_test_masked(s, screen_w, screen_h, x, y, mask));
                if new_hover != self.hovered_button {
                    let old_hover = self.hovered_button;
                    self.hovered_button = new_hover;
                    if let Some(s) = self.selection {
                        self.dirty
                            .mark(toolbar::toolbar_visual_rect(s, screen_w, screen_h));
                        if let Some(old_btn) = old_hover {
                            self.dirty.mark(toolbar::tooltip_rect(
                                s,
                                screen_w,
                                screen_h,
                                old_btn,
                                self.config.language,
                            ));
                        }
                        if let Some(new_btn) = new_hover {
                            self.dirty.mark(toolbar::tooltip_rect(
                                s,
                                screen_w,
                                screen_h,
                                new_btn,
                                self.config.language,
                            ));
                        }
                    }
                }
            }
            DragMode::Creating {
                anchor_x,
                anchor_y,
                window_snap,
            } => {
                let prev = self.selection;
                let x1 = anchor_x.min(x);
                let y1 = anchor_y.min(y);
                let x2 = anchor_x.max(x);
                let y2 = anchor_y.max(y);
                let next = Rect::new(x1, y1, (x2 - x1 + 1) as u32, (y2 - y1 + 1) as u32);
                if window_snap.is_some() && ((x - anchor_x).abs() >= 5 || (y - anchor_y).abs() >= 5)
                {
                    self.drag = DragMode::Creating {
                        anchor_x,
                        anchor_y,
                        window_snap: None,
                    };
                }
                if prev != Some(next) {
                    self.mark_selection_visuals(prev, screen_w, screen_h);
                    self.selection = Some(next);
                    self.mark_selection_visuals(self.selection, screen_w, screen_h);
                }
            }
            DragMode::Moving { offset_x, offset_y } => {
                let Some(prev) = self.selection else {
                    return;
                };
                let max_x = (screen_w as i32 - prev.w as i32).max(0);
                let max_y = (screen_h as i32 - prev.h as i32).max(0);
                let nx = (x - offset_x).clamp(0, max_x);
                let ny = (y - offset_y).clamp(0, max_y);
                let next = Rect::new(nx, ny, prev.w, prev.h);
                if next != prev {
                    self.mark_selection_visuals(Some(prev), screen_w, screen_h);
                    self.selection = Some(next);
                    self.mark_selection_visuals(Some(next), screen_w, screen_h);
                }
            }
            DragMode::Resizing { handle, origin } => {
                let prev = self.selection;
                let next = apply_resize(origin, handle, x, y, screen_w, screen_h);
                if prev != Some(next) {
                    self.mark_selection_visuals(prev, screen_w, screen_h);
                    self.selection = Some(next);
                    self.mark_selection_visuals(Some(next), screen_w, screen_h);
                }
            }
            DragMode::Drawing { tool } => {
                let pt = (
                    x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                    y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                );
                let Some(old_ann) = self.store.active().last().copied() else {
                    return;
                };
                let old_bounds = self.store.bounds(&old_ann);

                if tool == ToolKind::Pencil {
                    self.store.append_pencil_point(old_ann.extra_id, pt);
                    if let Some(last) = self.store.last_active_mut() {
                        last.p2 = pt;
                    }
                } else {
                    let snapped = if mods.ctrl && (tool == ToolKind::Line || tool == ToolKind::Arrow)
                    {
                        snap_angle_45(old_ann.p1, pt)
                    } else {
                        pt
                    };
                    if let Some(last) = self.store.last_active_mut() {
                        last.p2 = snapped;
                    }
                }

                if let Some(new_ann) = self.store.active().last().copied() {
                    self.dirty.mark(old_bounds);
                    self.dirty.mark(self.store.bounds(&new_ann));
                }
            }
            DragMode::ColorSv => {
                if let Some((cx, cy)) = self.color_wheel_pos {
                    let (s, v) = toolbar::color_picker_sv_from_pos(cx, cy, x, y);
                    self.set_active_hsv(self.color_hue, s, v, screen_w, screen_h);
                }
            }
            DragMode::ColorHue => {
                if let Some((_, cy)) = self.color_wheel_pos {
                    let h = toolbar::color_picker_hue_from_pos(cy, y);
                    self.set_active_hsv(h, self.color_sat, self.color_val, screen_w, screen_h);
                }
            }
        }

        let new_brush = self.brush_preview_rect();
        if old_brush != new_brush {
            if let Some(r) = old_brush {
                self.dirty.mark(r);
            }
            if let Some(r) = new_brush {
                self.dirty.mark(r);
            }
        }
    }

    /// Handles left mouse button release.
    pub fn handle_mouse_up(
        &mut self,
        _x: i32,
        _y: i32,
        screen_w: u32,
        screen_h: u32,
    ) -> Option<OverlayAction> {
        let snap_window = match self.drag {
            DragMode::Creating {
                window_snap: Some(wr),
                ..
            } => Some(wr),
            _ => None,
        };
        let was_creating = self.is_creating();
        self.drag = DragMode::Idle;

        if let Some(wr) = snap_window {
            let prev = self.selection;
            self.mark_selection_visuals(prev, screen_w, screen_h);
            self.selection = Some(wr);
            self.mark_selection_visuals(self.selection, screen_w, screen_h);
        }

        if let Some(sel) = self.selection {
            if !sel.is_empty() {
                if was_creating {
                    self.dirty
                        .mark(toolbar::toolbar_visual_rect(sel, screen_w, screen_h));
                }
                self.config.last_region = Some(sel);
                if was_creating && self.config.accept_on_select {
                    return Some(if self.config.accept_as_copy {
                        OverlayAction::Copy(sel)
                    } else {
                        OverlayAction::Save(sel)
                    });
                }
            }
        }
        None
    }

    /// Appends UTF-8 text (including Vietnamese IME composition results) to active text entry.
    pub fn handle_text_input(&mut self, text: &str) {
        let Some(id) = self.editing_text_id else {
            return;
        };
        if text.is_empty() {
            return;
        }
        if let Some(entry) = self.store.text_entry_mut(id) {
            entry.text.push_str(text);
            self.text_needs_raster = Some(id);
        }
        self.mark_text_dirty(id);
    }

    /// Removes the last UTF-8 character from the active text entry.
    pub fn handle_backspace(&mut self) {
        let Some(id) = self.editing_text_id else {
            return;
        };
        self.mark_text_dirty(id);
        if let Some(entry) = self.store.text_entry_mut(id) {
            entry.text.pop();
            self.text_needs_raster = Some(id);
        }
    }

    /// Marks the bounding box of text entry `id` dirty (call after OS rasterizer updates bitmap).
    pub fn mark_text_dirty(&mut self, id: u16) {
        for ann in self.store.active() {
            if ann.kind == ToolKind::Text && ann.extra_id == id {
                let b = self.store.bounds(ann);
                self.dirty.mark(b);
                break;
            }
        }
    }

    pub fn perform_undo(&mut self) {
        if let Some(ann) = self.store.undo() {
            self.dirty.mark(self.store.bounds(&ann));
        }
    }

    pub fn perform_redo(&mut self) {
        if let Some(ann) = self.store.redo() {
            self.dirty.mark(self.store.bounds(&ann));
        }
    }

    /// Handles keyboard input: Escape, Enter, Ctrl+Z / Ctrl+Shift+Z, G, Ctrl+C/S/P, 1px arrows.
    pub fn handle_key_down(
        &mut self,
        key: KeyCode,
        mods: Modifiers,
        screen_w: u32,
        screen_h: u32,
    ) -> Option<OverlayAction> {
        if self.editing_text_id.is_some() {
            match key {
                KeyCode::Escape | KeyCode::Enter => {
                    self.finish_text_edit();
                    return None;
                }
                KeyCode::Backspace => {
                    self.handle_backspace();
                    return None;
                }
                KeyCode::Tab => {
                    self.cycle_text_font();
                    return None;
                }
                KeyCode::KeyB if mods.ctrl => {
                    self.toggle_text_bold();
                    return None;
                }
                KeyCode::KeyI if mods.ctrl => {
                    self.toggle_text_italic();
                    return None;
                }
                _ => return None,
            }
        }

        match key {
            KeyCode::Escape => {
                if let Some((cx, cy)) = self.color_wheel_pos.take() {
                    self.dirty.mark(toolbar::color_wheel_rect(cx, cy));
                    return None;
                }
                if self.color_picker_active {
                    self.color_picker_active = false;
                    return None;
                }
                Some(OverlayAction::Cancel)
            }
            KeyCode::Enter => self.selection.filter(|s| !s.is_empty()).map(|r| {
                if self.config.enter_uploads {
                    OverlayAction::Upload(r)
                } else {
                    OverlayAction::Save(r)
                }
            }),
            KeyCode::KeyA if mods.ctrl => {
                // Ctrl+A: select the entire virtual screen immediately.
                let old_hw = self.hovered_window.take();
                self.mark_window_hover_dirty(old_hw, screen_w, screen_h);
                let prev = self.selection;
                self.mark_selection_visuals(prev, screen_w, screen_h);
                self.selection = Some(Rect::new(0, 0, screen_w, screen_h));
                self.dirty.mark_full(screen_w, screen_h);
                None
            }
            KeyCode::KeyZ if mods.ctrl && mods.shift => {
                self.perform_redo();
                None
            }
            KeyCode::KeyZ if mods.ctrl => {
                self.perform_undo();
                None
            }
            KeyCode::KeyG if !mods.ctrl => {
                self.color_picker_active = !self.color_picker_active;
                None
            }
            KeyCode::KeyS if mods.ctrl && mods.shift => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::SaveAs),
            KeyCode::KeyS if mods.ctrl => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::Save),
            KeyCode::KeyC if mods.ctrl => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::Copy),
            KeyCode::KeyO if mods.ctrl => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::OpenExternal),
            KeyCode::KeyP if mods.ctrl => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::Pin),
            KeyCode::KeyU if mods.ctrl => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::Upload),
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down => {
                let prev = self.selection?;
                if prev.is_empty() {
                    return None;
                }
                let next = nudge_rect(prev, key, mods, screen_w, screen_h);
                if next != prev {
                    self.mark_selection_visuals(Some(prev), screen_w, screen_h);
                    self.selection = Some(next);
                    self.config.last_region = Some(next);
                    self.mark_selection_visuals(Some(next), screen_w, screen_h);
                }
                None
            }
            _ => None,
        }
    }
}

fn apply_resize(
    origin: Rect,
    handle: ResizeHandle,
    mx: i32,
    my: i32,
    screen_w: u32,
    screen_h: u32,
) -> Rect {
    let mut x1 = origin.x;
    let mut y1 = origin.y;
    let mut x2 = origin.x + origin.w as i32 - 1;
    let mut y2 = origin.y + origin.h as i32 - 1;

    match handle {
        ResizeHandle::TopLeft => {
            x1 = mx;
            y1 = my;
        }
        ResizeHandle::Top => {
            y1 = my;
        }
        ResizeHandle::TopRight => {
            x2 = mx;
            y1 = my;
        }
        ResizeHandle::Right => {
            x2 = mx;
        }
        ResizeHandle::BottomRight => {
            x2 = mx;
            y2 = my;
        }
        ResizeHandle::Bottom => {
            y2 = my;
        }
        ResizeHandle::BottomLeft => {
            x1 = mx;
            y2 = my;
        }
        ResizeHandle::Left => {
            x1 = mx;
        }
    }

    let left = x1.min(x2).clamp(0, (screen_w as i32 - 1).max(0));
    let right = x1.max(x2).clamp(0, (screen_w as i32 - 1).max(0));
    let top = y1.min(y2).clamp(0, (screen_h as i32 - 1).max(0));
    let bottom = y1.max(y2).clamp(0, (screen_h as i32 - 1).max(0));
    Rect::new(left, top, (right - left + 1) as u32, (bottom - top + 1) as u32)
}

fn nudge_rect(r: Rect, key: KeyCode, mods: Modifiers, screen_w: u32, screen_h: u32) -> Rect {
    let sw = screen_w as i32;
    let sh = screen_h as i32;

    if mods.ctrl && mods.shift {
        match key {
            KeyCode::Left => Rect::new(r.x, r.y, r.w.saturating_sub(1).max(1), r.h),
            KeyCode::Right => {
                if r.w > 1 {
                    Rect::new(r.x + 1, r.y, r.w - 1, r.h)
                } else {
                    r
                }
            }
            KeyCode::Up => Rect::new(r.x, r.y, r.w, r.h.saturating_sub(1).max(1)),
            KeyCode::Down => {
                if r.h > 1 {
                    Rect::new(r.x, r.y + 1, r.w, r.h - 1)
                } else {
                    r
                }
            }
            _ => r,
        }
    } else if mods.shift {
        match key {
            KeyCode::Left => {
                if r.x > 0 {
                    Rect::new(r.x - 1, r.y, r.w + 1, r.h)
                } else {
                    r
                }
            }
            KeyCode::Right => {
                if r.x + (r.w as i32) < sw {
                    Rect::new(r.x, r.y, r.w + 1, r.h)
                } else {
                    r
                }
            }
            KeyCode::Up => {
                if r.y > 0 {
                    Rect::new(r.x, r.y - 1, r.w, r.h + 1)
                } else {
                    r
                }
            }
            KeyCode::Down => {
                if r.y + (r.h as i32) < sh {
                    Rect::new(r.x, r.y, r.w, r.h + 1)
                } else {
                    r
                }
            }
            _ => r,
        }
    } else {
        let max_x = (sw - r.w as i32).max(0);
        let max_y = (sh - r.h as i32).max(0);
        match key {
            KeyCode::Left => Rect::new((r.x - 1).clamp(0, max_x), r.y, r.w, r.h),
            KeyCode::Right => Rect::new((r.x + 1).clamp(0, max_x), r.y, r.w, r.h),
            KeyCode::Up => Rect::new(r.x, (r.y - 1).clamp(0, max_y), r.w, r.h),
            KeyCode::Down => Rect::new(r.x, (r.y + 1).clamp(0, max_y), r.w, r.h),
            _ => r,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn drag_create_and_accept_on_select() {
        let cfg = OverlayConfig {
            accept_on_select: true,
            accept_as_copy: false,
            last_region: None,
            ..OverlayConfig::default()
        };
        let mut st = AppState::with_config(cfg, 1920, 1080);
        assert_eq!(st.handle_mouse_down(200, 150, 1920, 1080), None);
        st.handle_mouse_move(100, 250, 1920, 1080);
        let action = st.handle_mouse_up(100, 250, 1920, 1080);
        assert_eq!(action, Some(OverlayAction::Save(Rect::new(100, 150, 101, 101))));
        assert_eq!(st.config.last_region, Some(Rect::new(100, 150, 101, 101)));
    }

    #[test]
    fn move_and_resize_handles_work() {
        let mut st = AppState::with_config(
            OverlayConfig {
                last_region: Some(Rect::new(100, 100, 200, 100)),
                ..OverlayConfig::default()
            },
            1920,
            1080,
        );
        st.handle_mouse_down(150, 150, 1920, 1080);
        st.handle_mouse_move(200, 180, 1920, 1080);
        st.handle_mouse_up(200, 180, 1920, 1080);
        assert_eq!(st.selection, Some(Rect::new(150, 130, 200, 100)));

        assert_eq!(st.hit_test_handle(349, 229), Some(ResizeHandle::BottomRight));
        st.handle_mouse_down(349, 229, 1920, 1080);
        st.handle_mouse_move(400, 280, 1920, 1080);
        st.handle_mouse_up(400, 280, 1920, 1080);
        assert_eq!(st.selection, Some(Rect::new(150, 130, 251, 151)));
    }

    #[test]
    fn arrow_keys_nudge_expand_and_shrink_by_1px() {
        let mut st = AppState::with_config(
            OverlayConfig {
                last_region: Some(Rect::new(50, 50, 100, 80)),
                ..OverlayConfig::default()
            },
            1920,
            1080,
        );

        st.handle_key_down(KeyCode::Right, Modifiers::default(), 1920, 1080);
        assert_eq!(st.selection, Some(Rect::new(51, 50, 100, 80)));

        st.handle_key_down(
            KeyCode::Down,
            Modifiers {
                shift: true,
                ctrl: false,
            },
            1920,
            1080,
        );
        assert_eq!(st.selection, Some(Rect::new(51, 50, 100, 81)));

        st.handle_key_down(
            KeyCode::Left,
            Modifiers {
                shift: true,
                ctrl: true,
            },
            1920,
            1080,
        );
        assert_eq!(st.selection, Some(Rect::new(51, 50, 99, 81)));
    }

    #[test]
    fn drawing_undo_redo_wheel_picker_and_vietnamese_text() {
        let bg = RawImage::new(400, 400, vec![0xFF12_3456u32; 400 * 400].into_boxed_slice());
        let mut st = AppState::with_config(
            OverlayConfig {
                last_region: Some(Rect::new(20, 20, 300, 300)),
                ..OverlayConfig::default()
            },
            400,
            400,
        );

        // Toggle Color Picker (`G`) and pick pixel color from bg.
        st.handle_key_down(KeyCode::KeyG, Modifiers::default(), 400, 400);
        assert!(st.color_picker_active);
        assert!(st.pick_color_at(&bg, 50, 50));
        assert_eq!(st.active_color, 0xFF12_3456);

        // Wheel adjusts thickness, and adjusts counter_next when Counter tool is active.
        st.handle_mouse_wheel(120);
        assert_eq!(st.thickness, 4);
        st.active_tool = ToolKind::Counter;
        st.handle_mouse_wheel(120);
        assert_eq!(st.counter_next, 2);

        // Place Counter, then Undo (Ctrl+Z) and Redo (Ctrl+Shift+Z).
        st.handle_mouse_down(100, 100, 400, 400);
        assert_eq!(st.store.len(), 1);
        st.handle_key_down(KeyCode::KeyZ, Modifiers { shift: false, ctrl: true }, 400, 400);
        assert_eq!(st.store.len(), 0);
        st.handle_key_down(KeyCode::KeyZ, Modifiers { shift: true, ctrl: true }, 400, 400);
        assert_eq!(st.store.len(), 1);

        // Vietnamese UTF-8 text entry + backspace + font size wheel + Tab font family cycle.
        st.active_tool = ToolKind::Text;
        st.handle_mouse_down(120, 120, 400, 400);
        st.handle_text_input("Tiếng Việt");
        st.handle_backspace();
        let tid = st.editing_text_id.unwrap();
        assert_eq!(st.store.text_entry(tid).unwrap().text, "Tiếng Việ");
        st.handle_mouse_wheel(120);
        assert_eq!(st.store.text_entry(tid).unwrap().font_size, 26);
        st.handle_key_down(KeyCode::Tab, Modifiers::default(), 400, 400);
        assert_eq!(st.store.text_entry(tid).unwrap().font_family, FontFamily::Serif);
        st.handle_key_down(KeyCode::KeyB, Modifiers { shift: false, ctrl: true }, 400, 400);
        st.handle_key_down(KeyCode::KeyI, Modifiers { shift: false, ctrl: true }, 400, 400);
        assert!(st.store.text_entry(tid).unwrap().bold);
        assert!(st.store.text_entry(tid).unwrap().italic);
    }

    #[test]
    fn color_selection_applies_to_draw_highlight_and_live_text() {
        let mut st = AppState::with_config(
            OverlayConfig {
                last_region: Some(Rect::new(40, 80, 700, 400)),
                ..OverlayConfig::default()
            },
            1280,
            720,
        );

        // Start typing Text, then click toolbar ColorSwatch -> must NOT close text editing.
        st.active_tool = ToolKind::Text;
        st.handle_mouse_down(200, 200, 1280, 720);
        let tid = st.editing_text_id.unwrap();
        let bar = toolbar::toolbar_rect(st.selection.unwrap(), 1280, 720);
        let sw = toolbar::button_rect(bar, ToolbarButton::ColorSwatch);
        st.handle_mouse_down(sw.x + 5, sw.y + 5, 1280, 720);
        assert_eq!(st.editing_text_id, Some(tid));
        let (wx, wy) = st.color_wheel_pos.expect("color picker should open");
        let bx = wx - COLOR_POPUP_W / 2;
        let by = wy - COLOR_POPUP_H / 2;

        // Drag Hue slider to green (~120°) and pick full saturation/value in SV square -> custom color!
        st.handle_mouse_down(bx + 190, by + 48, 1280, 720);
        st.handle_mouse_move(bx + 190, by + 48, 1280, 720);
        st.handle_mouse_up(bx + 190, by + 48, 1280, 720);
        st.handle_mouse_down(bx + 175, by + 10, 1280, 720);
        st.handle_mouse_up(bx + 175, by + 10, 1280, 720);
        let picked = st.active_color;
        assert_ne!(picked, WHEEL_COLORS[0]);
        assert_eq!(st.editing_text_id, Some(tid));
        let text_ann = st
            .store
            .active()
            .iter()
            .rev()
            .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)
            .unwrap();
        assert_eq!(text_ann.color, picked);

        // Close picker by clicking outside, then Highlight (Marker) inherits the custom color.
        st.handle_mouse_down(5, 5, 1280, 720);
        assert!(st.color_wheel_pos.is_none());
        st.active_tool = ToolKind::Marker;
        st.handle_mouse_down(100, 150, 1280, 720);
        assert_eq!(st.store.active().last().unwrap().color, picked);

        st.set_active_color(WHEEL_COLORS[3], 1280, 720); // Green
        st.active_tool = ToolKind::Pencil;
        st.handle_mouse_down(140, 180, 1280, 720);
        assert_eq!(st.store.active().last().unwrap().color, WHEEL_COLORS[3]);

        // Context-sensitive cursor and brush size preview ring.
        st.handle_mouse_move(250, 250, 1280, 720);
        assert_eq!(st.desired_cursor(), CursorKind::Pencil);
        assert!(st.brush_preview_radius().is_some());

        st.active_tool = ToolKind::Marker;
        assert_eq!(st.desired_cursor(), CursorKind::Highlighter);
        assert!(st.brush_preview_radius().unwrap() >= 6.0);

        st.active_tool = ToolKind::RectOutline;
        assert!(st.brush_preview_radius().is_some());
        assert!(st.brush_preview_rect().unwrap().w >= 66);

        st.active_tool = ToolKind::Circle;
        assert!(st.brush_preview_radius().is_some());

        st.active_tool = ToolKind::Text;
        assert_eq!(st.desired_cursor(), CursorKind::IBeam);
        assert!(st.brush_preview_radius().is_none());

        st.active_tool = ToolKind::Select;
        assert_eq!(st.desired_cursor(), CursorKind::Move);
    }

    #[test]
    fn hover_click_snaps_window_and_ctrl_a_selects_fullscreen() {
        let mut st = AppState::with_config(OverlayConfig::default(), 1920, 1080);
        let top_win = Rect::new(100, 100, 600, 400);
        let back_win = Rect::new(50, 50, 900, 700);
        st.set_window_rects(alloc::vec![top_win, back_win]);

        // Hovering inside overlapping region highlights the topmost Z-order window.
        st.handle_mouse_move(200, 200, 1920, 1080);
        assert_eq!(st.hovered_window, Some(top_win));

        // Clicking without dragging snaps selection cleanly to that window.
        st.handle_mouse_down(200, 200, 1920, 1080);
        st.handle_mouse_up(200, 200, 1920, 1080);
        assert_eq!(st.selection, Some(top_win));
        assert_eq!(st.hovered_window, None);

        // Ctrl+A selects the entire screen.
        st.handle_key_down(
            KeyCode::KeyA,
            Modifiers {
                shift: false,
                ctrl: true,
            },
            1920,
            1080,
        );
        assert_eq!(st.selection, Some(Rect::new(0, 0, 1920, 1080)));
    }
}
