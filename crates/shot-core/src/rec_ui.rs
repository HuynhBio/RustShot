//! Recording state machine, frame-pacing timer, and Floating Mini Control Bar (`record.md` 1A).
//!
//! Pure `#![no_std]` + `alloc`, zero OS dependencies.

use alloc::vec::Vec;

use crate::annotation::{
    apply_obb_resize as live_apply_resize, atan2_deg, caption_anchor_for_shape_at,
    hit_test_obb_handle as live_hit_obb_handle, hit_test_rotate_handle as live_hit_rotate_handle,
    is_box_resizable as live_is_box_shape, Annotation, AnnotationStore, FontFamily, OrientedBox,
    RotateOrigin as LiveRotateOrigin, StrokeStyle, TextPosition, ToolKind, ToolStyleMap,
};
use crate::math::round_i32 as live_round_deg;
use crate::mouse_fx::{CursorShape, MouseFxConfig, LARGE_CURSOR_COLORS};
use crate::raster::{
    draw_capsule_aa, draw_circle_fill_aa, draw_circle_ring_aa, draw_oriented_selection_box,
    draw_rounded_rect_fill_aa, draw_rounded_rect_stroke_aa, render_annotations_band,
    render_annotations_band_if, render_filters_onto_transparent_overlay,
};
use crate::state::ResizeHandle;
use crate::toolbar::{
    self, draw_ascii_5x7, ColorPickerHit, COLOR_POPUP_W, WHEEL_COLORS,
};
use crate::{theme, Rect};

/// Mini control bar logical dimensions at `dpi_scale = 1.0`.
pub const REC_BAR_W: u32 = 328;
pub const REC_BAR_H: u32 = 34;
pub const REC_BAR_H_FX: u32 = 68;
pub const REC_BAR_H_FX_COLOR: u32 = 94;
pub const REC_BAR_DRAW_H: u32 = 54;
pub const REC_BAR_PICKER_H: u32 = (toolbar::color_popup_height(ToolKind::Arrow) as u32) + 10;
pub const REC_BAR_MAX_H: u32 = REC_BAR_H_FX_COLOR + REC_BAR_DRAW_H + REC_BAR_PICKER_H;

/// Six high-contrast colors for live on-screen drawing during recording.
pub const LIVE_DRAW_COLORS: [u32; 6] = [
    0xFFEA_580C, // Brand Orange
    0xFFEF_4444, // Red
    0xFFFA_CC15, // Yellow
    0xFF22_C55E, // Green
    0xFF38_BDF8, // Sky Blue
    0xFFFF_FFFF, // White
];

/// Full 15-tool live drawing palette matching screenshot mode (Select + 13 draw tools + Eraser).
pub const LIVE_DRAW_TOOLS: [ToolKind; 15] = [
    ToolKind::Select,
    ToolKind::Pencil,
    ToolKind::Line,
    ToolKind::Arrow,
    ToolKind::Dimension,
    ToolKind::Marker,
    ToolKind::RectOutline,
    ToolKind::RectFilled,
    ToolKind::Circle,
    ToolKind::CircleFilled,
    ToolKind::Counter,
    ToolKind::Pixelate,
    ToolKind::Blur,
    ToolKind::Text,
    ToolKind::Eraser,
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum LiveDragMode {
    None,
    Drawing,
    Erasing { last_x: i32, last_y: i32 },
    Moving { idx: usize, last_x: i32, last_y: i32 },
    EditingPoint { idx: usize, is_p2: bool },
    Rotating { idx: usize, start_angle_deg: f32 },
    ResizingPencil { idx: usize, handle: ResizeHandle, origin_obb: OrientedBox },
    ResizingBox { idx: usize, handle: ResizeHandle, origin_obb: OrientedBox },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveColorDrag {
    None,
    Sv,
    Hue,
    Size,
}

/// Live on-screen annotation state active during screen recording (zero external crates).
#[derive(Clone, Debug)]
pub struct LiveDrawState {
    pub enabled: bool,
    pub tool: ToolKind,
    pub tool_styles: ToolStyleMap,
    pub color_idx: u8,
    pub active_color: u32,
    pub stroke_style: StrokeStyle,
    pub color_hue: u16,
    pub color_sat: u8,
    pub color_val: u8,
    pub color_picker_open: bool,
    pub popup_color_pos: Option<(i32, i32)>,
    pub popup_tool: ToolKind,
    pub color_drag: LiveColorDrag,
    pub thickness: u8,
    pub eraser_radius: u8,
    pub counter_next: u16,
    pub drawing: bool,
    pub selected_ann: Option<usize>,
    drag: LiveDragMode,
    active_pencil_id: Option<u16>,
    pencil_resize_origin: Vec<(i16, i16)>,
    rotate_origin: Option<LiveRotateOrigin>,
    pub editing_text_id: Option<u16>,
    pub pending_caption_anchor: Option<(i32, i32, i32, bool)>,
    pub caption_source_ann: Option<Annotation>,
    pub caption_source_idx: Option<usize>,
    pub text_needs_raster: Option<u16>,
    pub text_font_size: u16,
    pub text_font_family: FontFamily,
    pub text_bold: bool,
    pub text_italic: bool,
    pub store: AnnotationStore,
}

impl PartialEq for LiveDrawState {
    fn eq(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && self.tool == other.tool
            && self.color_idx == other.color_idx
            && self.thickness == other.thickness
            && self.drawing == other.drawing
            && self.selected_ann == other.selected_ann
            && self.store == other.store
    }
}

impl Eq for LiveDrawState {}

impl Default for LiveDrawState {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveDrawState {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            enabled: false,
            tool: ToolKind::Pencil,
            tool_styles: ToolStyleMap::new(FontFamily::Sans),
            color_idx: 0,
            active_color: WHEEL_COLORS[0],
            stroke_style: StrokeStyle::Solid,
            color_hue: 21,
            color_sat: 242,
            color_val: 234,
            color_picker_open: false,
            popup_color_pos: None,
            popup_tool: ToolKind::Pencil,
            color_drag: LiveColorDrag::None,
            thickness: 3,
            eraser_radius: 14,
            counter_next: 1,
            drawing: false,
            selected_ann: None,
            drag: LiveDragMode::None,
            active_pencil_id: None,
            pencil_resize_origin: Vec::new(),
            rotate_origin: None,
            editing_text_id: None,
            pending_caption_anchor: None,
            caption_source_ann: None,
            caption_source_idx: None,
            text_needs_raster: None,
            text_font_size: 24,
            text_font_family: FontFamily::Sans,
            text_bold: false,
            text_italic: false,
            store: AnnotationStore::new(),
        }
    }

    #[inline]
    #[must_use]
    pub const fn color(&self) -> u32 {
        self.active_color
    }

    /// Returns the tool whose style can currently be edited, or `None` when in plain `Select`
    /// mode with no annotation selected and no text being edited.
    #[inline]
    #[must_use]
    pub fn active_style_tool(&self) -> Option<ToolKind> {
        if self.editing_text_id.is_some() {
            return Some(ToolKind::Text);
        }
        if self.tool == ToolKind::Select {
            if let Some(sel_idx) = self.selected_ann {
                if let Some(ann) = self.store.get(sel_idx) {
                    return Some(ann.kind);
                }
            }
            return None;
        }
        Some(self.tool)
    }

    #[inline]
    fn style_target_tool(&self) -> ToolKind {
        if self.popup_color_pos.is_some() {
            return self.popup_tool;
        }
        self.active_style_tool().unwrap_or(self.tool)
    }

    pub fn sync_from_tool_style(&mut self, tool: ToolKind) {
        let st = self.tool_styles.get(tool);
        if tool.has_color() {
            self.active_color = st.color | 0xFF00_0000;
            let (h, s, v) = toolbar::rgb_to_hsv(self.active_color);
            if s > 0 {
                self.color_hue = h;
            }
            self.color_sat = s;
            self.color_val = v;
        }
        match tool {
            ToolKind::Text => {
                self.text_font_size = st.size as u16;
                self.text_font_family = st.font_family;
                self.text_bold = st.bold;
                self.text_italic = st.italic;
            }
            ToolKind::Eraser => {
                self.eraser_radius = st.size;
            }
            t if t.has_size() => {
                self.thickness = st.size;
            }
            _ => {}
        }
        if tool.supports_stroke_style() {
            self.stroke_style = st.stroke_style;
        }
    }

    /// Sets any arbitrary ARGB8888 color (syncing HSV sliders, per-tool style, and selected shape/text).
    pub fn set_active_color(&mut self, color: u32) {
        let col = color | 0xFF00_0000;
        let (h, s, v) = toolbar::rgb_to_hsv(col);
        let target = self.style_target_tool();
        self.tool_styles.get_mut(target).color = col;
        self.active_color = col;
        if s > 0 {
            self.color_hue = h;
        }
        self.color_sat = s;
        self.color_val = v;
        if let Some(tid) = self.editing_text_id {
            let _ = self.store.set_text_color(tid, col);
        } else if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get_mut(sel_idx) {
                ann.color = col;
            }
        }
    }

    /// Updates active color directly from HSV `(h, s, v)` while dragging the picker.
    pub fn set_active_hsv(&mut self, h: u16, s: u8, v: u8) {
        self.color_hue = h % 360;
        self.color_sat = s;
        self.color_val = v;
        let col = toolbar::hsv_to_rgb(self.color_hue, s, v);
        let target = self.style_target_tool();
        self.tool_styles.get_mut(target).color = col;
        self.active_color = col;
        if let Some(tid) = self.editing_text_id {
            let _ = self.store.set_text_color(tid, col);
        } else if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get_mut(sel_idx) {
                ann.color = col;
            }
        }
    }

    pub fn set_tool_size(&mut self, tool: ToolKind, size: u8) {
        let (min_s, max_s) = tool.size_range();
        let clamped = size.clamp(min_s, max_s);
        self.tool_styles.get_mut(tool).size = clamped;
        match tool {
            ToolKind::Text => {
                self.text_font_size = clamped as u16;
                if let Some(tid) = self.editing_text_id {
                    if let Some(entry) = self.store.text_entry_mut(tid) {
                        entry.font_size = clamped as u16;
                    }
                    self.text_needs_raster = Some(tid);
                } else if let Some(sel_idx) = self.selected_ann {
                    if let Some(ann) = self.store.get(sel_idx).copied() {
                        if ann.kind == ToolKind::Text {
                            if let Some(entry) = self.store.text_entry_mut(ann.extra_id) {
                                entry.font_size = clamped as u16;
                            }
                            self.text_needs_raster = Some(ann.extra_id);
                        }
                    }
                }
            }
            ToolKind::Eraser => self.eraser_radius = clamped,
            _ => {
                self.thickness = clamped;
                if let Some(sel_idx) = self.selected_ann {
                    if let Some(ann) = self.store.get_mut(sel_idx) {
                        if ann.kind != ToolKind::Text {
                            ann.thickness = clamped;
                        }
                    }
                }
            }
        }
    }

    pub fn set_tool_stroke_style(&mut self, tool: ToolKind, style: StrokeStyle) {
        self.tool_styles.get_mut(tool).stroke_style = style;
        self.stroke_style = style;
        if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get_mut(sel_idx) {
                if ann.kind.supports_stroke_style() {
                    ann.stroke_style = style;
                }
            }
        }
    }

    pub fn set_tool_text_pos(&mut self, tool: ToolKind, pos: TextPosition) {
        self.tool_styles.get_mut(tool).text_pos = pos;
        if let Some(src_ann) = self.caption_source_ann {
            if src_ann.kind == tool {
                if let Some((ax, ay, angle_mdeg, centered)) =
                    caption_anchor_for_shape_at(&src_ann, self.text_font_size, pos)
                {
                    if self.pending_caption_anchor.is_some() {
                        self.pending_caption_anchor = Some((ax, ay, angle_mdeg, centered));
                    }
                    if let Some(tid) = self.editing_text_id {
                        if let Some(idx) = self
                            .store
                            .active()
                            .iter()
                            .rposition(|a| a.kind == ToolKind::Text && a.extra_id == tid)
                        {
                            if let Some(ann) = self.store.get_mut(idx) {
                                let pt = (
                                    ax.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                                    ay.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                                );
                                ann.p1 = pt;
                                ann.p2 = pt;
                            }
                        }
                        if let Some(entry) = self.store.text_entry_mut(tid) {
                            entry.angle_mdeg = angle_mdeg;
                            entry.centered = centered;
                            entry.caption_pos = pos;
                            entry.caption_offset = (0, 0);
                        }
                    }
                }
            }
        } else if let Some(sel_idx) = self.selected_ann {
            if self.store.get(sel_idx).is_some_and(|a| a.kind == tool) {
                for i in 0..self.store.len() {
                    if let Some(ann) = self.store.get(i).copied() {
                        if ann.kind == ToolKind::Text {
                            if let Some(entry) = self.store.text_entry_mut(ann.extra_id) {
                                if entry.parent_idx == Some(sel_idx) {
                                    entry.caption_pos = pos;
                                    entry.caption_offset = (0, 0);
                                }
                            }
                        }
                    }
                }
                self.store.sync_captions_for_parent(sel_idx);
            }
        }
    }

    pub fn nudge_editing_text(&mut self, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        let Some(tid) = self.editing_text_id else {
            return;
        };
        if let Some(idx) = self
            .store
            .active()
            .iter()
            .rposition(|a| a.kind == ToolKind::Text && a.extra_id == tid)
        {
            if let Some(ann) = self.store.get_mut(idx) {
                let nx = (ann.p1.0 as i32 + dx).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                let ny = (ann.p1.1 as i32 + dy).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
                ann.p1 = (nx, ny);
                ann.p2 = (nx, ny);
            }
            self.store.add_caption_screen_offset(tid, dx, dy);
        }
    }

    pub fn set_text_font_family(&mut self, family: FontFamily) {
        self.text_font_family = family;
        self.tool_styles.get_mut(ToolKind::Text).font_family = family;
        let tid_opt = self.editing_text_id.or_else(|| {
            self.selected_ann
                .and_then(|i| self.store.get(i))
                .filter(|a| a.kind == ToolKind::Text)
                .map(|a| a.extra_id)
        });
        if let Some(tid) = tid_opt {
            if let Some(entry) = self.store.text_entry_mut(tid) {
                entry.font_family = family;
            }
            self.text_needs_raster = Some(tid);
        }
    }

    pub fn set_tool(&mut self, tool: ToolKind) {
        if tool != ToolKind::Text {
            self.finish_text_edit();
        }
        if tool != ToolKind::Select {
            self.selected_ann = None;
            self.rotate_origin = None;
        }
        let next = if self.tool == tool && tool != ToolKind::Select {
            ToolKind::Select
        } else {
            tool
        };
        self.tool = next;
        if next == ToolKind::Select {
            self.color_picker_open = false;
            self.popup_color_pos = None;
            self.color_drag = LiveColorDrag::None;
        }
        self.sync_from_tool_style(next);
    }

    pub fn cycle_tool(&mut self) {
        let pos = LIVE_DRAW_TOOLS
            .iter()
            .position(|&t| t == self.tool)
            .unwrap_or(0);
        let next = LIVE_DRAW_TOOLS[(pos + 1) % LIVE_DRAW_TOOLS.len()];
        self.finish_text_edit();
        self.tool = next;
        if next == ToolKind::Select {
            self.color_picker_open = false;
            self.popup_color_pos = None;
            self.color_drag = LiveColorDrag::None;
        }
        self.sync_from_tool_style(next);
    }

    pub fn set_color_idx(&mut self, idx: u8) {
        self.color_idx = idx % (LIVE_DRAW_COLORS.len() as u8);
        let col = LIVE_DRAW_COLORS[self.color_idx as usize];
        self.set_active_color(col);
    }

    /// Handles right-click on the live-draw canvas: toggles the floating per-tool Color & Style
    /// Picker right at `(lx, ly)` (matching screenshot mode), or falls back to the Mini Control
    /// Bar's embedded picker if the recording region is smaller than the popup.
    pub fn handle_right_click(&mut self, lx: i32, ly: i32, region_w: u32, region_h: u32) -> bool {
        if !self.enabled {
            return false;
        }
        if self.popup_color_pos.take().is_some() {
            self.color_drag = LiveColorDrag::None;
            return true;
        }
        let Some(target) = self.active_style_tool() else {
            return false;
        };
        self.popup_tool = target;
        self.sync_from_tool_style(target);
        let ph = toolbar::color_popup_height(target);
        let min_w = (COLOR_POPUP_W + 12) as u32;
        let min_h = (ph + 12) as u32;
        if region_w >= min_w && region_h >= min_h {
            let half_w = COLOR_POPUP_W / 2 + 6;
            let half_h = ph / 2 + 6;
            let cx = lx.clamp(half_w, (region_w as i32 - half_w).max(half_w));
            let cy = ly.clamp(half_h, (region_h as i32 - half_h).max(half_h));
            self.popup_color_pos = Some((cx, cy));
            self.color_picker_open = false;
            self.color_drag = LiveColorDrag::None;
        } else {
            self.color_picker_open = !self.color_picker_open;
            self.color_drag = LiveColorDrag::None;
        }
        true
    }

    fn apply_picker_hit(&mut self, tool: ToolKind, hit: Option<ColorPickerHit>, close_embedded: bool) -> bool {
        match hit {
            Some(ColorPickerHit::SvSquare { s, v }) => {
                self.set_active_hsv(self.color_hue, s, v);
                self.color_drag = LiveColorDrag::Sv;
                true
            }
            Some(ColorPickerHit::HueSlider { h }) => {
                self.set_active_hsv(h, self.color_sat, self.color_val);
                self.color_drag = LiveColorDrag::Hue;
                true
            }
            Some(ColorPickerHit::Preset(col)) => {
                self.set_active_color(col);
                true
            }
            Some(ColorPickerHit::SizeSlider { size }) => {
                self.set_tool_size(tool, size);
                self.color_drag = LiveColorDrag::Size;
                true
            }
            Some(ColorPickerHit::SizeStep(dir)) => {
                let cur = self.tool_styles.get(tool).size as i32;
                let step = tool.size_step() as i32 * (dir as i32);
                let next = (cur + step).clamp(1, 255) as u8;
                self.set_tool_size(tool, next);
                true
            }
            Some(ColorPickerHit::StrokeStyle(st)) => {
                self.set_tool_stroke_style(tool, st);
                true
            }
            Some(ColorPickerHit::TextPosition(pos)) => {
                self.set_tool_text_pos(tool, pos);
                true
            }
            Some(ColorPickerHit::FontFamily(fam)) => {
                self.set_text_font_family(fam);
                true
            }
            Some(ColorPickerHit::ToggleBold) => {
                self.toggle_text_bold();
                true
            }
            Some(ColorPickerHit::ToggleItalic) => {
                self.toggle_text_italic();
                true
            }
            Some(ColorPickerHit::Close | ColorPickerHit::Eyedropper) => {
                if close_embedded {
                    self.color_picker_open = false;
                } else {
                    self.popup_color_pos = None;
                }
                self.color_drag = LiveColorDrag::None;
                true
            }
            Some(ColorPickerHit::Inside) => true,
            None => {
                if !close_embedded {
                    self.popup_color_pos = None;
                    self.color_drag = LiveColorDrag::None;
                }
                !close_embedded
            }
        }
    }

    /// Handles left-button press when the right-click floating Color & Style Picker is open.
    /// Returns `true` if the popup consumed the click.
    pub fn handle_popup_color_down(&mut self, lx: i32, ly: i32) -> bool {
        let Some((cx, cy)) = self.popup_color_pos else {
            return false;
        };
        let ptool = self.popup_tool;
        let hit = toolbar::color_picker_hit_test_for_tool(cx, cy, lx, ly, ptool);
        self.apply_picker_hit(ptool, hit, false)
    }

    /// Updates SV/Hue/Size drag on the right-click floating Picker; returns `true` if active.
    pub fn handle_popup_color_drag(&mut self, lx: i32, ly: i32) -> bool {
        let Some((cx, cy)) = self.popup_color_pos else {
            return false;
        };
        let ptool = self.popup_tool;
        match self.color_drag {
            LiveColorDrag::Sv => {
                let (s, v) = toolbar::color_picker_sv_from_pos_for_tool(cx, cy, lx, ly, ptool);
                self.set_active_hsv(self.color_hue, s, v);
                true
            }
            LiveColorDrag::Hue => {
                let h = toolbar::color_picker_hue_from_pos_for_tool(cy, ly, ptool);
                self.set_active_hsv(h, self.color_sat, self.color_val);
                true
            }
            LiveColorDrag::Size => {
                let sz = toolbar::color_picker_size_from_pos(cx, lx, ptool);
                self.set_tool_size(ptool, sz);
                true
            }
            LiveColorDrag::None => false,
        }
    }

    /// Closes the right-click floating HSV Color Picker if open; returns `true` if it was open.
    pub fn close_popup_color(&mut self) -> bool {
        if self.popup_color_pos.take().is_some() {
            self.color_drag = LiveColorDrag::None;
            true
        } else {
            false
        }
    }

    /// Starts a live stroke, Text entry, or Select/Move/Resize drag at `(lx, ly)` (region-local).
    pub fn begin_stroke(&mut self, lx: i32, ly: i32) {
        let p = (
            lx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            ly.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        );
        self.finish_text_edit();

        if self.tool == ToolKind::Select {
            // 1. Check rotation knob & resize handles on currently selected annotation.
            if let Some(sel_idx) = self.selected_ann {
                if let Some(ann) = self.store.get(sel_idx).copied() {
                    let obb = self.store.oriented_box(&ann);
                    if ann.kind.is_rotatable() && live_hit_rotate_handle(&obb, lx, ly) {
                        let pencil_pts = if ann.kind.is_freehand() {
                            self.store.pencil_points(ann.extra_id).to_vec()
                        } else {
                            Vec::new()
                        };
                        self.rotate_origin = Some(LiveRotateOrigin {
                            idx: sel_idx,
                            deg: 0,
                            base_rot_deg: ann.rot_deg,
                            cx: obb.cx,
                            cy: obb.cy,
                            p1: ann.p1,
                            p2: ann.p2,
                            pencil_pts,
                        });
                        let start_angle_deg = atan2_deg(lx as f32 - obb.cx, ly as f32 - obb.cy);
                        self.drag = LiveDragMode::Rotating {
                            idx: sel_idx,
                            start_angle_deg,
                        };
                        self.drawing = true;
                        return;
                    }
                    if ann.kind.is_freehand() {
                        if let Some(handle) = live_hit_obb_handle(&obb, lx, ly) {
                            self.rotate_origin = None;
                            self.pencil_resize_origin =
                                self.store.pencil_points(ann.extra_id).to_vec();
                            self.drag = LiveDragMode::ResizingPencil {
                                idx: sel_idx,
                                handle,
                                origin_obb: obb,
                            };
                            self.drawing = true;
                            return;
                        }
                    } else if live_is_box_shape(ann.kind) {
                        if let Some(handle) = live_hit_obb_handle(&obb, lx, ly) {
                            self.rotate_origin = None;
                            self.drag = LiveDragMode::ResizingBox {
                                idx: sel_idx,
                                handle,
                                origin_obb: obb,
                            };
                            self.drawing = true;
                            return;
                        }
                    } else if ann.kind != ToolKind::Text && ann.kind != ToolKind::Counter {
                        let d1 = (lx - ann.p1.0 as i32).abs().max((ly - ann.p1.1 as i32).abs());
                        let d2 = (lx - ann.p2.0 as i32).abs().max((ly - ann.p2.1 as i32).abs());
                        if d2 <= 10 {
                            self.rotate_origin = None;
                            self.drag = LiveDragMode::EditingPoint { idx: sel_idx, is_p2: true };
                            self.drawing = true;
                            return;
                        }
                        if d1 <= 10 {
                            self.rotate_origin = None;
                            self.drag = LiveDragMode::EditingPoint { idx: sel_idx, is_p2: false };
                            self.drawing = true;
                            return;
                        }
                    }
                }
            }
            // 2. Hit-test existing drawn annotations (topmost first).
            if let Some(hit_idx) = self.store.hit_test(lx, ly) {
                let was_same = self.selected_ann == Some(hit_idx);
                if !was_same {
                    self.rotate_origin = None;
                }
                self.selected_ann = Some(hit_idx);
                if let Some(ann) = self.store.get(hit_idx).copied() {
                    if was_same && ann.kind == ToolKind::Text {
                        self.editing_text_id = Some(ann.extra_id);
                        self.drawing = false;
                        self.drag = LiveDragMode::None;
                        return;
                    }
                }
                self.drag = LiveDragMode::Moving {
                    idx: hit_idx,
                    last_x: lx,
                    last_y: ly,
                };
                self.drawing = true;
                return;
            }
            self.selected_ann = None;
            self.rotate_origin = None;
            self.drag = LiveDragMode::None;
            self.drawing = false;
            return;
        }

        if self.tool == ToolKind::Eraser {
            self.selected_ann = None;
            self.rotate_origin = None;
            self.erase_sweep(lx, ly, lx, ly);
            self.drag = LiveDragMode::Erasing { last_x: lx, last_y: ly };
            self.drawing = true;
            return;
        }

        self.selected_ann = None;
        self.rotate_origin = None;
        match self.tool {
            ToolKind::Pencil | ToolKind::Marker | ToolKind::Blur => {
                let tool = self.tool;
                self.drawing = true;
                self.drag = LiveDragMode::Drawing;
                let pid = self.store.begin_pencil_stroke(p);
                self.active_pencil_id = Some(pid);
                self.store.push(Annotation {
                    kind: tool,
                    color: self.color(),
                    thickness: self.thickness.max(2),
                    stroke_style: if tool.supports_stroke_style() {
                        self.stroke_style
                    } else {
                        StrokeStyle::Solid
                    },
                    p1: p,
                    p2: p,
                    extra_id: pid,
                    rot_deg: 0,
                });
            }
            ToolKind::Counter => {
                self.drawing = false;
                self.drag = LiveDragMode::None;
                self.active_pencil_id = None;
                let val = self.counter_next;
                self.counter_next = (val + 1).min(99);
                self.store.push(Annotation {
                    kind: ToolKind::Counter,
                    color: self.color(),
                    thickness: self.thickness,
                    stroke_style: StrokeStyle::Solid,
                    p1: p,
                    p2: p,
                    extra_id: val,
                    rot_deg: 0,
                });
            }
            ToolKind::Text => {
                self.drawing = false;
                self.drag = LiveDragMode::None;
                self.active_pencil_id = None;
                let tid = self.store.alloc_text(
                    self.text_font_size,
                    self.text_font_family,
                    self.text_bold,
                    self.text_italic,
                );
                self.store.push(Annotation {
                    kind: ToolKind::Text,
                    color: self.color(),
                    thickness: self.thickness,
                    stroke_style: StrokeStyle::Solid,
                    p1: p,
                    p2: p,
                    extra_id: tid,
                    rot_deg: 0,
                });
                self.editing_text_id = Some(tid);
                self.text_needs_raster = Some(tid);
            }
            tool => {
                self.drawing = true;
                self.drag = LiveDragMode::Drawing;
                self.active_pencil_id = None;
                self.store.push(Annotation {
                    kind: tool,
                    color: self.color(),
                    thickness: self.thickness,
                    stroke_style: if tool.supports_stroke_style() {
                        self.stroke_style
                    } else {
                        StrokeStyle::Solid
                    },
                    p1: p,
                    p2: p,
                    extra_id: 0,
                    rot_deg: 0,
                });
            }
        }
    }

    /// Adjusts stroke thickness (`1–24 px`) or Text font size (`12–96 px`) via mouse wheel.
    pub fn handle_mouse_wheel(&mut self, delta: i32) {
        if delta == 0 {
            return;
        }
        let step: i32 = if delta > 0 { 1 } else { -1 };
        if self.editing_text_id.is_some() || self.tool == ToolKind::Text {
            self.adjust_text_size(delta);
        } else if self.tool == ToolKind::Eraser {
            self.eraser_radius = (self.eraser_radius as i32 + step * 3).clamp(6, 48) as u8;
        } else if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get(sel_idx).copied() {
                if ann.kind == ToolKind::Text {
                    let tid = ann.extra_id;
                    if let Some(entry) = self.store.text_entry_mut(tid) {
                        let next = (entry.font_size as i32 + step * 2).clamp(12, 96) as u16;
                        entry.font_size = next;
                        self.text_font_size = next;
                    }
                    self.text_needs_raster = Some(tid);
                } else if let Some(m) = self.store.get_mut(sel_idx) {
                    let next = (m.thickness as i32 + step).clamp(1, 24) as u8;
                    m.thickness = next;
                    self.thickness = next;
                }
            }
        } else {
            self.thickness = (self.thickness as i32 + step).clamp(1, 24) as u8;
        }
    }

    /// Losslessly rotates the currently selected annotation by `±15°` (zero cumulative drift).
    pub fn rotate_selected(&mut self, ccw: bool) -> bool {
        let Some(sel_idx) = self.selected_ann else {
            return false;
        };
        let Some(old_ann) = self.store.get(sel_idx).copied() else {
            return false;
        };
        let need_new = self
            .rotate_origin
            .as_ref()
            .is_none_or(|o| o.idx != sel_idx);
        if need_new {
            let obb = self.store.oriented_box(&old_ann);
            let pencil_pts = if old_ann.kind.is_freehand() {
                self.store.pencil_points(old_ann.extra_id).to_vec()
            } else {
                Vec::new()
            };
            self.rotate_origin = Some(LiveRotateOrigin {
                idx: sel_idx,
                deg: 0,
                base_rot_deg: old_ann.rot_deg,
                cx: obb.cx,
                cy: obb.cy,
                p1: old_ann.p1,
                p2: old_ann.p2,
                pencil_pts,
            });
        }
        if let Some(ref mut orig) = self.rotate_origin {
            let delta = if ccw { -15 } else { 15 };
            orig.deg = (orig.deg + delta).rem_euclid(360);
            self.store.apply_rotation_from_snapshot(
                sel_idx,
                orig.p1,
                orig.p2,
                &orig.pencil_pts,
                orig.base_rot_deg,
                orig.cx,
                orig.cy,
                orig.deg,
            );
            return true;
        }
        false
    }

    /// Sweeps the vector partial eraser along `(x0, y0) -> (x1, y1)` in Live Record Draw.
    fn erase_sweep(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        if self
            .store
            .erase_sweep_line(x0, y0, x1, y1, self.eraser_radius as f32)
            .is_some()
        {
            self.selected_ann = None;
            self.rotate_origin = None;
        }
    }

    /// Deletes the currently selected annotation (`Delete` / `Backspace`).
    pub fn delete_selected(&mut self) -> bool {
        let Some(sel_idx) = self.selected_ann.take() else {
            return false;
        };
        self.rotate_origin = None;
        self.store.remove_at(sel_idx).is_some()
    }

    /// Re-opens Text editing when pressing `Enter` on a selected Text annotation.
    pub fn edit_selected_text(&mut self) -> bool {
        let Some(sel_idx) = self.selected_ann else {
            return false;
        };
        if let Some(ann) = self.store.get(sel_idx).copied() {
            if ann.kind == ToolKind::Text {
                self.editing_text_id = Some(ann.extra_id);
                return true;
            }
        }
        false
    }

    /// Returns `true` when actively typing Text OR right after drawing an Arrow/Dimension/Shape
    /// so the user can immediately type a note without switching to the Text tool.
    #[inline]
    #[must_use]
    pub const fn can_accept_text_input(&self) -> bool {
        self.editing_text_id.is_some() || self.pending_caption_anchor.is_some()
    }

    /// Appends UTF-8 text (including Vietnamese) to the active live Text annotation, or spawns
    /// a new live caption at `pending_caption_anchor` immediately after drawing an Arrow/Shape.
    pub fn handle_text_input(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let tid = if let Some(existing) = self.editing_text_id {
            existing
        } else if let Some((ax, ay, angle_mdeg, centered)) = self.pending_caption_anchor.take() {
            let new_id = self.store.alloc_text(
                self.text_font_size,
                self.text_font_family,
                self.text_bold,
                self.text_italic,
            );
            let cap_pos = self
                .caption_source_ann
                .map_or(TextPosition::Top, |a| self.tool_styles.get(a.kind).text_pos);
            if let Some(entry) = self.store.text_entry_mut(new_id) {
                entry.angle_mdeg = angle_mdeg;
                entry.centered = centered;
                entry.parent_idx = self.caption_source_idx;
                entry.caption_pos = cap_pos;
                entry.caption_offset = (0, 0);
            }
            let pt = (
                ax.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                ay.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            );
            self.store.push(Annotation {
                kind: ToolKind::Text,
                color: self.color(),
                thickness: 3,
                stroke_style: StrokeStyle::Solid,
                p1: pt,
                p2: pt,
                extra_id: new_id,
                rot_deg: 0,
            });
            self.editing_text_id = Some(new_id);
            new_id
        } else {
            return;
        };
        if let Some(entry) = self.store.text_entry_mut(tid) {
            entry.text.push_str(text);
            self.text_needs_raster = Some(tid);
        }
    }

    /// Deletes the last UTF-8 character from the active live Text annotation.
    pub fn handle_backspace(&mut self) {
        let Some(tid) = self.editing_text_id else {
            return;
        };
        if let Some(entry) = self.store.text_entry_mut(tid) {
            entry.text.pop();
            self.text_needs_raster = Some(tid);
        }
    }

    /// Cycles font family (`Sans` -> `Serif` -> `Mono`) on the active live Text annotation.
    pub fn cycle_text_font(&mut self) {
        self.set_text_font_family(self.text_font_family.next());
    }

    /// Adjusts live text font size via mouse wheel (`10..=96`).
    pub fn adjust_text_size(&mut self, delta: i32) {
        let step = if delta > 0 { 2i32 } else { -2i32 };
        let next = ((self.text_font_size as i32) + step).clamp(10, 96) as u8;
        self.set_tool_size(ToolKind::Text, next);
    }

    pub fn toggle_text_bold(&mut self) {
        self.text_bold = !self.text_bold;
        self.tool_styles.get_mut(ToolKind::Text).bold = self.text_bold;
        let tid_opt = self.editing_text_id.or_else(|| {
            self.selected_ann
                .and_then(|i| self.store.get(i))
                .filter(|a| a.kind == ToolKind::Text)
                .map(|a| a.extra_id)
        });
        if let Some(tid) = tid_opt {
            if let Some(entry) = self.store.text_entry_mut(tid) {
                entry.bold = self.text_bold;
                self.text_needs_raster = Some(tid);
            }
        }
    }

    pub fn toggle_text_italic(&mut self) {
        self.text_italic = !self.text_italic;
        self.tool_styles.get_mut(ToolKind::Text).italic = self.text_italic;
        let tid_opt = self.editing_text_id.or_else(|| {
            self.selected_ann
                .and_then(|i| self.store.get(i))
                .filter(|a| a.kind == ToolKind::Text)
                .map(|a| a.extra_id)
        });
        if let Some(tid) = tid_opt {
            if let Some(entry) = self.store.text_entry_mut(tid) {
                entry.italic = self.text_italic;
                self.text_needs_raster = Some(tid);
            }
        }
    }

    pub fn finish_text_edit(&mut self) {
        self.editing_text_id = None;
        self.pending_caption_anchor = None;
        self.caption_source_ann = None;
        self.caption_source_idx = None;
    }

    /// Updates the in-progress live stroke or Select move/resize drag to `(lx, ly)`.
    pub fn update_stroke(&mut self, lx: i32, ly: i32) {
        if !self.drawing {
            return;
        }
        let p = (
            lx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            ly.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        );
        match self.drag {
            LiveDragMode::Drawing => {
                if let Some(pid) = self.active_pencil_id {
                    self.store.append_pencil_point(pid, p);
                    if let Some(last) = self.store.last_active_mut() {
                        last.p2 = p;
                    }
                } else if let Some(last) = self.store.last_active_mut() {
                    last.p2 = p;
                }
            }
            LiveDragMode::Erasing { last_x, last_y } => {
                self.erase_sweep(last_x, last_y, lx, ly);
                self.drag = LiveDragMode::Erasing { last_x: lx, last_y: ly };
            }
            LiveDragMode::Moving { idx, last_x, last_y } => {
                let dx = lx - last_x;
                let dy = ly - last_y;
                if dx != 0 || dy != 0 {
                    self.rotate_origin = None;
                    self.store.translate(idx, dx, dy);
                    self.drag = LiveDragMode::Moving { idx, last_x: lx, last_y: ly };
                }
            }
            LiveDragMode::EditingPoint { idx, is_p2 } => {
                if let Some(ann) = self.store.get_mut(idx) {
                    if is_p2 {
                        ann.p2 = p;
                    } else {
                        ann.p1 = p;
                    }
                }
                self.store.sync_captions_for_parent(idx);
            }
            LiveDragMode::Rotating {
                idx,
                start_angle_deg,
            } => {
                if let Some(ref mut orig) = self.rotate_origin {
                    let cur_angle = atan2_deg(lx as f32 - orig.cx, ly as f32 - orig.cy);
                    orig.deg = live_round_deg(cur_angle - start_angle_deg).rem_euclid(360);
                    self.store.apply_rotation_from_snapshot(
                        idx,
                        orig.p1,
                        orig.p2,
                        &orig.pencil_pts,
                        orig.base_rot_deg,
                        orig.cx,
                        orig.cy,
                        orig.deg,
                    );
                }
            }
            LiveDragMode::ResizingPencil {
                idx,
                handle,
                origin_obb,
            } => {
                let (local_x, local_y) = origin_obb.screen_to_local(lx, ly);
                let next_local = live_apply_resize(origin_obb.local_rect, handle, local_x, local_y);
                self.store.scale_pencil_oriented(
                    idx,
                    &self.pencil_resize_origin,
                    origin_obb,
                    next_local,
                );
            }
            LiveDragMode::ResizingBox {
                idx,
                handle,
                origin_obb,
            } => {
                let (local_x, local_y) = origin_obb.screen_to_local(lx, ly);
                let next_local = live_apply_resize(origin_obb.local_rect, handle, local_x, local_y);
                self.store.resize_box_oriented(idx, origin_obb, next_local);
            }
            LiveDragMode::None => {}
        }
    }

    /// Finishes the active stroke and arms `pending_caption_anchor` (centered & aligned along
    /// the shaft for Arrow/Dimension/Line, centered for Box/Circle) for immediate caption typing.
    pub fn end_stroke(&mut self) {
        let was_drawing = self.drag == LiveDragMode::Drawing;
        self.drawing = false;
        self.drag = LiveDragMode::None;
        self.active_pencil_id = None;
        if !was_drawing {
            return;
        }
        if let Some(ann) = self.store.active().last().copied() {
            if ann.kind.supports_caption() {
                let parent_idx = self.store.len().saturating_sub(1);
                let pos = self.tool_styles.get(ann.kind).text_pos;
                self.pending_caption_anchor =
                    caption_anchor_for_shape_at(&ann, self.text_font_size, pos);
                self.caption_source_ann = Some(ann);
                self.caption_source_idx = Some(parent_idx);
            }
        }
    }

    /// Undoes the most recent live stroke.
    pub fn undo(&mut self) {
        self.end_stroke();
        self.finish_text_edit();
        self.selected_ann = None;
        self.rotate_origin = None;
        let _ = self.store.undo();
    }

    /// Redoes the most recently undone live stroke.
    pub fn redo(&mut self) {
        self.end_stroke();
        self.finish_text_edit();
        self.selected_ann = None;
        self.rotate_origin = None;
        let _ = self.store.redo();
    }

    /// Clears all live strokes from the screen and video.
    pub fn clear(&mut self) {
        self.end_stroke();
        self.finish_text_edit();
        self.selected_ann = None;
        self.rotate_origin = None;
        self.counter_next = 1;
        self.store = AnnotationStore::new();
    }

    /// Composites all active live strokes & blur/pixelate redaction regions onto a `(w × h)`
    /// captured video frame (region-local coords).
    pub fn render_on_frame(&self, pixels: &mut [u32], w: u32, h: u32) {
        if self.store.is_empty() || w == 0 || h == 0 || pixels.len() < (w as usize) * (h as usize) {
            return;
        }
        render_annotations_band(pixels, Rect::new(0, 0, w, h), &self.store);
    }

    /// Applies ONLY pixel-dependent privacy filters (`Pixelate` and `Blur`) onto a captured video
    /// frame (used on Linux X11 when non-filter vector strokes were already captured via `X11LiveOverlay`).
    pub fn render_filters_only_on_frame(&self, pixels: &mut [u32], w: u32, h: u32) {
        if self.store.is_empty() || w == 0 || h == 0 || pixels.len() < (w as usize) * (h as usize) {
            return;
        }
        render_annotations_band_if(pixels, Rect::new(0, 0, w, h), &self.store, |k| {
            matches!(k, ToolKind::Pixelate | ToolKind::Blur)
        });
    }

    /// Renders live preview onto a true 32-bit ARGB composited overlay (Linux X11 `X11LiveOverlay`).
    ///
    /// Skips running `Pixelate`/`Blur` on the transparent `0x0000_0000` buffer (which would turn
    /// transparent pixels into solid black `0xFF00_0000`!) and instead draws non-intrusive
    /// translucent indicators so `XShmGetImage` captures the real underlying pixels for real blurring.
    pub fn render_preview_on_argb_overlay(&self, pixels: &mut [u32], w: u32, h: u32) {
        if (self.store.is_empty() && self.popup_color_pos.is_none())
            || w == 0
            || h == 0
            || pixels.len() < (w as usize) * (h as usize)
        {
            return;
        }
        let band = Rect::new(0, 0, w, h);
        if !self.store.is_empty() {
            render_annotations_band_if(pixels, band, &self.store, |k| {
                !matches!(k, ToolKind::Pixelate | ToolKind::Blur)
            });
        }
        if self.enabled {
            for ann in self.store.active() {
                if ann.kind == ToolKind::Pixelate {
                    let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32);
                    let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32);
                    let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32);
                    let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32);
                    let rw = (x2 - x1).max(2) as f32;
                    let rh = (y2 - y1).max(2) as f32;
                    draw_rounded_rect_stroke_aa(
                        pixels,
                        band,
                        x1 as f32,
                        y1 as f32,
                        rw,
                        rh,
                        2.0,
                        1.0,
                        0x99EA_580C,
                    );
                } else if ann.kind == ToolKind::Blur {
                    // Subtle translucent frost trail while Live Draw is open; leaves real pixels
                    // visible underneath so the video frame receives true smooth blur.
                    let half_w = ((ann.thickness.saturating_mul(3)).max(12) as f32) * 0.5;
                    let pts = self.store.pencil_points(ann.extra_id);
                    if pts.len() >= 2 {
                        for seg in pts.windows(2) {
                            draw_capsule_aa(
                                pixels,
                                band,
                                seg[0].0 as f32 + 0.5,
                                seg[0].1 as f32 + 0.5,
                                seg[1].0 as f32 + 0.5,
                                seg[1].1 as f32 + 0.5,
                                half_w,
                                0x26FF_FFFF,
                            );
                        }
                    } else {
                        draw_capsule_aa(
                            pixels,
                            band,
                            ann.p1.0 as f32 + 0.5,
                            ann.p1.1 as f32 + 0.5,
                            ann.p2.0 as f32 + 0.5,
                            ann.p2.1 as f32 + 0.5,
                            half_w,
                            0x26FF_FFFF,
                        );
                    }
                }
            }
        }
        if let Some(tid) = self.editing_text_id {
            if let Some(ann) = self
                .store
                .active()
                .iter()
                .rev()
                .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)
            {
                let (gw, gh) = self
                    .store
                    .text_entry(tid)
                    .map_or((0, self.text_font_size as i32), |e| {
                        (e.width as i32, (e.height as i32).max(e.font_size as i32))
                    });
                let cx = (ann.p1.0 as i32 + gw + 2) as f32;
                let cy0 = ann.p1.1 as f32;
                let cy1 = cy0 + (gh.max(16) as f32);
                draw_capsule_aa(pixels, band, cx, cy0, cx, cy1, 1.0, theme::ACCENT_ORANGE);
            }
        }
        if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get(sel_idx) {
                let obb = self.store.oriented_box(ann);
                let is_box = matches!(
                    ann.kind,
                    ToolKind::Pencil
                        | ToolKind::Marker
                        | ToolKind::Blur
                        | ToolKind::RectOutline
                        | ToolKind::RectFilled
                        | ToolKind::Circle
                        | ToolKind::CircleFilled
                        | ToolKind::Pixelate
                );
                draw_oriented_selection_box(pixels, band, &obb, is_box, ann.kind.is_rotatable());
            }
        }
        if let Some((cx, cy)) = self.popup_color_pos {
            let tool = self.popup_tool;
            let style = self.tool_styles.get(tool);
            toolbar::render_color_popup_band(
                pixels,
                band,
                cx,
                cy,
                tool,
                style,
                self.color_hue,
                self.color_sat,
                self.color_val,
            );
        }
    }

    /// Returns `true` if any active live annotation is a `Pixelate` or `Blur` filter.
    #[inline]
    #[must_use]
    pub fn has_privacy_filters(&self) -> bool {
        self.store
            .active()
            .iter()
            .any(|a| matches!(a.kind, ToolKind::Pixelate | ToolKind::Blur))
    }

    /// Renders live preview onto a per-pixel alpha transparent overlay (`hwnd_draw` on Windows).
    ///
    /// When `bg_pixels` (`w × h` real desktop pixels) is provided, `Pixelate` and `Blur` render
    /// **real live mosaic & smooth blur** directly on screen instead of dark placeholder shapes.
    pub fn render_preview_on_overlay_with_bg(
        &self,
        pixels: &mut [u32],
        w: u32,
        h: u32,
        bg_pixels: Option<&[u32]>,
    ) {
        if (self.store.is_empty() && self.popup_color_pos.is_none())
            || w == 0
            || h == 0
            || pixels.len() < (w as usize) * (h as usize)
        {
            return;
        }
        let band = Rect::new(0, 0, w, h);
        if !self.store.is_empty() {
            if let Some(bg) = bg_pixels {
                render_filters_onto_transparent_overlay(pixels, bg, w, h, &self.store);
            }
            render_annotations_band_if(pixels, band, &self.store, |k| {
                !matches!(k, ToolKind::Pixelate | ToolKind::Blur)
            });
        }
        if bg_pixels.is_none() {
            for ann in self.store.active() {
                if ann.kind == ToolKind::Pixelate {
                    let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32);
                    let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32);
                    let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32);
                    let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32);
                    let rw = (x2 - x1).max(2) as f32;
                    let rh = (y2 - y1).max(2) as f32;
                    draw_rounded_rect_stroke_aa(
                        pixels,
                        band,
                        x1 as f32,
                        y1 as f32,
                        rw,
                        rh,
                        2.0,
                        1.0,
                        theme::ACCENT_ORANGE,
                    );
                }
            }
        }
        // Draw live orange caret when actively typing a Text annotation (never baked into video).
        if let Some(tid) = self.editing_text_id {
            if let Some(ann) = self
                .store
                .active()
                .iter()
                .rev()
                .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)
            {
                let (gw, gh) = self
                    .store
                    .text_entry(tid)
                    .map_or((0, self.text_font_size as i32), |e| {
                        (e.width as i32, (e.height as i32).max(e.font_size as i32))
                    });
                let cx = (ann.p1.0 as i32 + gw + 2) as f32;
                let cy0 = ann.p1.1 as f32;
                let cy1 = cy0 + (gh.max(16) as f32);
                draw_capsule_aa(pixels, band, cx, cy0, cx, cy1, 1.0, theme::ACCENT_ORANGE);
            }
        }
        // Draw oriented selection outline + grab handles + rotation knob (screen-only).
        if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get(sel_idx) {
                let obb = self.store.oriented_box(ann);
                let is_box = matches!(
                    ann.kind,
                    ToolKind::Pencil
                        | ToolKind::Marker
                        | ToolKind::Blur
                        | ToolKind::RectOutline
                        | ToolKind::RectFilled
                        | ToolKind::Circle
                        | ToolKind::CircleFilled
                        | ToolKind::Pixelate
                );
                draw_oriented_selection_box(pixels, band, &obb, is_box, ann.kind.is_rotatable());
            }
        }
        // Draw floating right-click HSV Color Picker directly on the overlay when open.
        if let Some((cx, cy)) = self.popup_color_pos {
            let tool = self.popup_tool;
            let style = self.tool_styles.get(tool);
            toolbar::render_color_popup_band(
                pixels,
                band,
                cx,
                cy,
                tool,
                style,
                self.color_hue,
                self.color_sat,
                self.color_val,
            );
        }
    }

    /// Renders live preview onto a color-keyed transparent overlay (`hwnd_draw` on Windows):
    /// normal strokes render directly, while `ToolKind::Pixelate` redaction zones draw a crisp
    /// dark mosaic indicator frame so the user sees which areas are censored on screen.
    pub fn render_preview_on_overlay(&self, pixels: &mut [u32], w: u32, h: u32) {
        if (self.store.is_empty() && self.popup_color_pos.is_none())
            || w == 0
            || h == 0
            || pixels.len() < (w as usize) * (h as usize)
        {
            return;
        }
        let band = Rect::new(0, 0, w, h);
        if !self.store.is_empty() {
            render_annotations_band(pixels, band, &self.store);
        }
        for ann in self.store.active() {
            if ann.kind == ToolKind::Pixelate {
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32);
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32);
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32);
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32);
                let rw = (x2 - x1).max(2) as f32;
                let rh = (y2 - y1).max(2) as f32;
                draw_rounded_rect_fill_aa(pixels, band, x1 as f32, y1 as f32, rw, rh, 2.0, 0xFF20_242C);
                draw_rounded_rect_stroke_aa(
                    pixels,
                    band,
                    x1 as f32,
                    y1 as f32,
                    rw,
                    rh,
                    2.0,
                    1.0,
                    theme::ACCENT_ORANGE,
                );
            } else if ann.kind == ToolKind::Blur {
                // On transparent overlay, draw a frosted dark stroke indicator so the user sees
                // the live blur brush trail (the actual video frame receives the smooth 2-pass blur).
                let half_w = ((ann.thickness.saturating_mul(3)).max(12) as f32) * 0.5;
                let pts = self.store.pencil_points(ann.extra_id);
                if pts.len() >= 2 {
                    for seg in pts.windows(2) {
                        draw_capsule_aa(
                            pixels,
                            band,
                            seg[0].0 as f32 + 0.5,
                            seg[0].1 as f32 + 0.5,
                            seg[1].0 as f32 + 0.5,
                            seg[1].1 as f32 + 0.5,
                            half_w,
                            0xFF26_2C36,
                        );
                    }
                } else {
                    draw_capsule_aa(
                        pixels,
                        band,
                        ann.p1.0 as f32 + 0.5,
                        ann.p1.1 as f32 + 0.5,
                        ann.p2.0 as f32 + 0.5,
                        ann.p2.1 as f32 + 0.5,
                        half_w,
                        0xFF26_2C36,
                    );
                }
            }
        }
        // Draw live orange caret when actively typing a Text annotation (never baked into video).
        if let Some(tid) = self.editing_text_id {
            if let Some(ann) = self
                .store
                .active()
                .iter()
                .rev()
                .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)
            {
                let (gw, gh) = self
                    .store
                    .text_entry(tid)
                    .map_or((0, self.text_font_size as i32), |e| {
                        (e.width as i32, (e.height as i32).max(e.font_size as i32))
                    });
                let cx = (ann.p1.0 as i32 + gw + 2) as f32;
                let cy0 = ann.p1.1 as f32;
                let cy1 = cy0 + (gh.max(16) as f32);
                draw_capsule_aa(pixels, band, cx, cy0, cx, cy1, 1.0, theme::ACCENT_ORANGE);
            }
        }
        // Draw oriented selection outline + grab handles + rotation knob (screen-only).
        if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get(sel_idx) {
                let obb = self.store.oriented_box(ann);
                let is_box = ann.kind.is_freehand() || live_is_box_shape(ann.kind);
                draw_oriented_selection_box(pixels, band, &obb, is_box, ann.kind.is_rotatable());
                if !is_box && ann.kind != ToolKind::Text && ann.kind != ToolKind::Counter {
                    for pt in [ann.p1, ann.p2] {
                        draw_circle_fill_aa(pixels, band, pt.0 as f32, pt.1 as f32, 5.0, theme::WHITE);
                        draw_circle_ring_aa(
                            pixels,
                            band,
                            pt.0 as f32,
                            pt.1 as f32,
                            5.0,
                            1.1,
                            theme::ACCENT_ORANGE,
                        );
                    }
                }
            }
        }
        // Right-click floating per-tool Color & Style Picker (screen-only, never baked into video).
        if let Some((cx, cy)) = self.popup_color_pos {
            let ptool = self.popup_tool;
            let style = self.tool_styles.get(ptool);
            toolbar::render_color_popup_band(
                pixels,
                band,
                cx,
                cy,
                ptool,
                style,
                self.color_hue,
                self.color_sat,
                self.color_val,
            );
        }
    }
}

const COL_REC_RED: u32 = 0xFFEF_4444;
const COL_REC_RED_DIM: u32 = 0x66EF_4444;
const COL_PILL_BG: u32 = 0xFF23_262F;
const COL_PILL_HOVER: u32 = 0xFF2E_323D;

/// Rounds `rect` dimensions down to even numbers (`w & !1`, `h & !1`) required by H.264 / NV12.
/// Returns `None` if either aligned dimension is `< 2`.
#[inline]
#[must_use]
pub const fn align_even_rect(r: Rect) -> Option<Rect> {
    let w = r.w & !1;
    let h = r.h & !1;
    if w < 2 || h < 2 {
        None
    } else {
        Some(Rect::new(r.x, r.y, w, h))
    }
}

/// Pure `#![no_std]` integer BT.601 conversion from BGRA8888 (`w × h`) to NV12 (`w * h * 3 / 2`).
/// Caller must ensure `w` and `h` are even (`>= 2`), `bgra.len() >= w * h`, and `nv12.len() >= w * h * 3 / 2`.
pub fn bgra_to_nv12(bgra: &[u32], w: usize, h: usize, nv12: &mut [u8]) {
    let y_plane_len = w * h;
    let uv_plane_len = y_plane_len / 2;
    if w < 2 || h < 2 || (w & 1) != 0 || (h & 1) != 0 {
        return;
    }
    if bgra.len() < y_plane_len || nv12.len() < y_plane_len + uv_plane_len {
        return;
    }

    let (y_plane, uv_plane) = nv12.split_at_mut(y_plane_len);

    // Single-pass 2-row fused conversion: each 2×2 BGRA block is read from RAM once
    // to emit all 4 luma (Y) samples and 1 interleaved (U, V) pair (cuts memory traffic by 50%).
    let half_h = h / 2;
    let half_w = w / 2;
    for cy in 0..half_h {
        let r0 = (cy * 2) * w;
        let r1 = r0 + w;
        let uv_row = cy * w;
        for cx in 0..half_w {
            let x0 = cx * 2;
            let p0 = bgra[r0 + x0];
            let p1 = bgra[r0 + x0 + 1];
            let p2 = bgra[r1 + x0];
            let p3 = bgra[r1 + x0 + 1];

            let b0 = (p0 & 0xFF) as i32;
            let g0 = ((p0 >> 8) & 0xFF) as i32;
            let r0c = ((p0 >> 16) & 0xFF) as i32;
            y_plane[r0 + x0] = (((66 * r0c + 129 * g0 + 25 * b0 + 128) >> 8) + 16).clamp(16, 235) as u8;

            let b1 = (p1 & 0xFF) as i32;
            let g1 = ((p1 >> 8) & 0xFF) as i32;
            let r1c = ((p1 >> 16) & 0xFF) as i32;
            y_plane[r0 + x0 + 1] = (((66 * r1c + 129 * g1 + 25 * b1 + 128) >> 8) + 16).clamp(16, 235) as u8;

            let b2 = (p2 & 0xFF) as i32;
            let g2 = ((p2 >> 8) & 0xFF) as i32;
            let r2c = ((p2 >> 16) & 0xFF) as i32;
            y_plane[r1 + x0] = (((66 * r2c + 129 * g2 + 25 * b2 + 128) >> 8) + 16).clamp(16, 235) as u8;

            let b3 = (p3 & 0xFF) as i32;
            let g3 = ((p3 >> 8) & 0xFF) as i32;
            let r3c = ((p3 >> 16) & 0xFF) as i32;
            y_plane[r1 + x0 + 1] = (((66 * r3c + 129 * g3 + 25 * b3 + 128) >> 8) + 16).clamp(16, 235) as u8;

            let b = (b0 + b1 + b2 + b3) >> 2;
            let g = (g0 + g1 + g2 + g3) >> 2;
            let r = (r0c + r1c + r2c + r3c) >> 2;

            let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            uv_plane[uv_row + x0] = u.clamp(16, 240) as u8;
            uv_plane[uv_row + x0 + 1] = v.clamp(16, 240) as u8;
        }
    }
}

/// Output container format (`Mp4` hardware-accelerated in 1B; `Gif` built-in LZW in 1A).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecordFormat {
    #[default]
    Mp4,
    Gif,
}

impl RecordFormat {
    #[inline]
    #[must_use]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Gif => Self::Mp4,
            Self::Mp4 => Self::Gif,
        }
    }

    #[inline]
    #[must_use]
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Gif => b"GIF",
            Self::Mp4 => b"MP4",
        }
    }

    #[inline]
    #[must_use]
    pub const fn default_fps(self) -> u32 {
        match self {
            Self::Gif => 15,
            Self::Mp4 => 30,
        }
    }
}

/// Lifecycle phase of a screen recording session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordPhase {
    Idle,
    Countdown { remaining_ms: u32 },
    Recording,
    Paused,
    Finalizing,
}

/// Mixes `src` stereo 16-bit PCM samples into `dst` with saturating arithmetic (no clipping wrap).
pub fn mix_pcm_i16_stereo(dst: &mut [i16], src: &[i16]) {
    let n = dst.len().min(src.len());
    for i in 0..n {
        let sum = (dst[i] as i32) + (src[i] as i32);
        dst[i] = sum.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    }
}

/// Hit target inside the Floating Mini Control Bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecBarHit {
    Drag,
    ToggleFormat,
    ToggleSystemAudio,
    ToggleMic,
    ToggleFxDrawer,
    ToggleLiveDraw,
    PauseResume,
    Stop,
    ToggleFxSpotlight,
    ToggleFxLargeCursor,
    ToggleFxClickRipple,
    ToggleFxMouseHud,
    ToggleFxClickSound,
    ToggleFxMagnifier,
    ToggleFxCursorShape,
    SelectFxColor(u8),
    SelectDrawTool(u8),
    CycleDrawTool,
    ToggleDrawColorPicker,
    DrawColorPickerArea,
    SelectDrawColor(u8),
    DrawUndo,
    DrawRedo,
    DrawClear,
}

/// Initial recording session configuration passed from CLI / app into the platform backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordInitOptions {
    pub format: RecordFormat,
    pub fps: u32,
    pub system_audio: bool,
    pub mic: bool,
    pub mouse_fx: MouseFxConfig,
    pub draw_enabled: bool,
    pub initial_tool: Option<ToolKind>,
    pub initial_color: Option<u32>,
    pub initial_size: Option<u8>,
    pub initial_stroke: Option<StrokeStyle>,
    pub initial_caption_pos: Option<TextPosition>,
}

impl RecordInitOptions {
    #[must_use]
    pub const fn new(format: RecordFormat) -> Self {
        Self {
            format,
            fps: format.default_fps(),
            system_audio: false,
            mic: false,
            mouse_fx: MouseFxConfig::new(),
            draw_enabled: false,
            initial_tool: None,
            initial_color: None,
            initial_size: None,
            initial_stroke: None,
            initial_caption_pos: None,
        }
    }
}

/// Recording session state machine with monotonic microsecond frame pacing & A/V sync clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordSessionState {
    pub phase: RecordPhase,
    pub format: RecordFormat,
    pub capture_system_audio: bool,
    pub capture_mic: bool,
    pub mouse_fx: MouseFxConfig,
    pub live_draw: LiveDrawState,
    pub target_fps: u32,
    pub elapsed_us: u64,
    pub last_tick_us: u64,
    pub next_frame_us: u64,
    pub frames_captured: u32,
    pub audio_samples_written: u64,
    pub last_audio_end_100ns: i64,
    pub hovered: Option<RecBarHit>,
}

impl RecordSessionState {
    /// Creates a pre-record (`Idle`) session configured from [`RecordInitOptions`].
    #[must_use]
    pub fn from_init(init: &RecordInitOptions) -> Self {
        let mut s = Self::idle(init.format);
        s.target_fps = init.fps.clamp(5, 60);
        s.capture_system_audio = init.system_audio;
        s.capture_mic = init.mic;
        s.mouse_fx = init.mouse_fx;
        s.live_draw.enabled = init.draw_enabled;
        if let Some(tool) = init.initial_tool {
            s.live_draw.tool = tool;
            s.live_draw.sync_from_tool_style(tool);
        }
        let target = s.live_draw.tool;
        if let Some(col) = init.initial_color {
            s.live_draw.set_active_color(col);
        }
        if let Some(sz) = init.initial_size {
            s.live_draw.set_tool_size(target, sz);
        }
        if let Some(st) = init.initial_stroke {
            if target.supports_stroke_style() {
                s.live_draw.set_tool_stroke_style(target, st);
            }
        }
        if let Some(pos) = init.initial_caption_pos {
            if target.supports_caption() {
                s.live_draw.set_tool_text_pos(target, pos);
            }
        }
        s
    }

    /// Creates a pre-record (`Idle`) session so the user can pick `MP4`/`GIF` and audio before starting.
    #[must_use]
    pub const fn idle(format: RecordFormat) -> Self {
        Self {
            phase: RecordPhase::Idle,
            format,
            capture_system_audio: false,
            capture_mic: false,
            mouse_fx: MouseFxConfig::new(),
            live_draw: LiveDrawState::new(),
            target_fps: format.default_fps(),
            elapsed_us: 0,
            last_tick_us: 0,
            next_frame_us: 0,
            frames_captured: 0,
            audio_samples_written: 0,
            last_audio_end_100ns: 0,
            hovered: None,
        }
    }

    /// Transitions from `Idle` to `Recording` using the currently selected `format`'s default FPS.
    /// Automatically expands the 6 mouse effects tray beneath the Cursor button on record start.
    pub fn start_recording(&mut self, now_us: u64, fps_override: u32) {
        let fps = if fps_override == 0 {
            self.format.default_fps()
        } else {
            fps_override
        };
        self.target_fps = if fps > 60 { 60 } else { fps };
        self.phase = RecordPhase::Recording;
        self.mouse_fx.drawer_open = true;
        self.elapsed_us = 0;
        self.last_tick_us = now_us;
        self.next_frame_us = now_us;
        self.frames_captured = 0;
        self.audio_samples_written = 0;
        self.last_audio_end_100ns = 0;
    }

    /// Creates a new recording session (starts immediately in `Recording` when `countdown_ms == 0`).
    #[must_use]
    pub const fn new(format: RecordFormat, fps: u32, now_us: u64, countdown_ms: u32) -> Self {
        let safe_fps = if fps == 0 { 15 } else if fps > 60 { 60 } else { fps };
        let phase = if countdown_ms > 0 {
            RecordPhase::Countdown {
                remaining_ms: countdown_ms,
            }
        } else {
            RecordPhase::Recording
        };
        Self {
            phase,
            format,
            capture_system_audio: false,
            capture_mic: false,
            mouse_fx: MouseFxConfig::new(),
            live_draw: LiveDrawState::new(),
            target_fps: safe_fps,
            elapsed_us: 0,
            last_tick_us: now_us,
            next_frame_us: now_us,
            frames_captured: 0,
            audio_samples_written: 0,
            last_audio_end_100ns: 0,
            hovered: None,
        }
    }

    /// Top Y coordinate of the Live Draw sub-row when `live_draw.enabled` is true.
    #[inline]
    #[must_use]
    pub const fn draw_row_y(&self) -> u32 {
        if !self.mouse_fx.drawer_open {
            REC_BAR_H
        } else if self.mouse_fx.large_cursor {
            REC_BAR_H_FX_COLOR
        } else {
            REC_BAR_H_FX
        }
    }

    /// Center `(cx, cy)` of the embedded HSV Color Picker when `live_draw.color_picker_open` is true.
    #[inline]
    #[must_use]
    pub const fn color_picker_center(&self) -> (i32, i32) {
        let top = (self.draw_row_y() + REC_BAR_DRAW_H) as i32;
        let ph = toolbar::color_popup_height(self.live_draw.tool);
        ((REC_BAR_W / 2) as i32, top + ph / 2 + 4)
    }

    /// Current dynamic logical height of the Mini Control Bar (`34`..=`REC_BAR_MAX_H`).
    #[inline]
    #[must_use]
    pub const fn bar_height(&self) -> u32 {
        let base = self.draw_row_y();
        if self.live_draw.enabled {
            let h = base + REC_BAR_DRAW_H;
            if self.live_draw.color_picker_open {
                let ph = toolbar::color_popup_height(self.live_draw.tool) as u32;
                h + ph + 10
            } else {
                h
            }
        } else {
            base
        }
    }

    /// Handles pointer press inside the embedded per-tool Color & Style Picker; returns `true` if handled.
    pub fn handle_color_picker_down(&mut self, x: i32, y: i32) -> bool {
        if !(self.live_draw.enabled && self.live_draw.color_picker_open) {
            return false;
        }
        let (cx, cy) = self.color_picker_center();
        let tool = self.live_draw.tool;
        let hit = toolbar::color_picker_hit_test_for_tool(cx, cy, x, y, tool);
        self.live_draw.apply_picker_hit(tool, hit, true)
    }

    /// Updates embedded Color & Style Picker drag during pointer movement; returns `true` if changed.
    pub fn handle_color_picker_drag(&mut self, x: i32, y: i32) -> bool {
        if !(self.live_draw.enabled && self.live_draw.color_picker_open) {
            return false;
        }
        let (cx, cy) = self.color_picker_center();
        let tool = self.live_draw.tool;
        match self.live_draw.color_drag {
            LiveColorDrag::Sv => {
                let (s, v) = toolbar::color_picker_sv_from_pos_for_tool(cx, cy, x, y, tool);
                self.live_draw.set_active_hsv(self.live_draw.color_hue, s, v);
                true
            }
            LiveColorDrag::Hue => {
                let h = toolbar::color_picker_hue_from_pos_for_tool(cy, y, tool);
                self.live_draw
                    .set_active_hsv(h, self.live_draw.color_sat, self.live_draw.color_val);
                true
            }
            LiveColorDrag::Size => {
                let sz = toolbar::color_picker_size_from_pos(cx, x, tool);
                self.live_draw.set_tool_size(tool, sz);
                true
            }
            LiveColorDrag::None => false,
        }
    }

    /// Ends any active HSV Color Picker drag.
    pub fn end_color_picker_drag(&mut self) {
        self.live_draw.color_drag = LiveColorDrag::None;
    }

    /// Applies any mouse-effect or live-draw button click; returns `true` if `hit` was handled.
    pub fn apply_fx_click(&mut self, hit: RecBarHit) -> bool {
        match hit {
            RecBarHit::ToggleFxDrawer => {
                self.mouse_fx.drawer_open = !self.mouse_fx.drawer_open;
                true
            }
            RecBarHit::ToggleLiveDraw => {
                self.live_draw.enabled = !self.live_draw.enabled;
                if !self.live_draw.enabled {
                    self.live_draw.end_stroke();
                    self.live_draw.color_picker_open = false;
                    self.live_draw.popup_color_pos = None;
                    self.live_draw.color_drag = LiveColorDrag::None;
                }
                true
            }
            RecBarHit::ToggleFxSpotlight => {
                self.mouse_fx.spotlight = !self.mouse_fx.spotlight;
                true
            }
            RecBarHit::ToggleFxLargeCursor => {
                self.mouse_fx.large_cursor = !self.mouse_fx.large_cursor;
                true
            }
            RecBarHit::ToggleFxClickRipple => {
                self.mouse_fx.click_ripple = !self.mouse_fx.click_ripple;
                true
            }
            RecBarHit::ToggleFxMouseHud => {
                self.mouse_fx.mouse_hud = !self.mouse_fx.mouse_hud;
                true
            }
            RecBarHit::ToggleFxClickSound => {
                self.mouse_fx.click_sound = !self.mouse_fx.click_sound;
                true
            }
            RecBarHit::ToggleFxMagnifier => {
                self.mouse_fx.magnifier = !self.mouse_fx.magnifier;
                true
            }
            RecBarHit::ToggleFxCursorShape => {
                self.mouse_fx.cursor_shape = self.mouse_fx.cursor_shape.toggle();
                true
            }
            RecBarHit::SelectFxColor(idx) => {
                self.mouse_fx.set_color_idx(idx);
                true
            }
            RecBarHit::SelectDrawTool(idx) => {
                if let Some(&t) = LIVE_DRAW_TOOLS.get(idx as usize) {
                    self.live_draw.set_tool(t);
                }
                true
            }
            RecBarHit::CycleDrawTool => {
                self.live_draw.cycle_tool();
                true
            }
            RecBarHit::ToggleDrawColorPicker => {
                if self.live_draw.color_picker_open {
                    self.live_draw.color_picker_open = false;
                } else if self.live_draw.active_style_tool().is_some() {
                    self.live_draw.color_picker_open = true;
                }
                self.live_draw.popup_color_pos = None;
                self.live_draw.color_drag = LiveColorDrag::None;
                true
            }
            RecBarHit::SelectDrawColor(idx) => {
                self.live_draw.set_color_idx(idx);
                true
            }
            RecBarHit::DrawUndo => {
                self.live_draw.undo();
                true
            }
            RecBarHit::DrawRedo => {
                self.live_draw.redo();
                true
            }
            RecBarHit::DrawClear => {
                self.live_draw.clear();
                true
            }
            _ => false,
        }
    }

    /// Returns `true` if either System Audio or Microphone is enabled for MP4 capture.
    #[inline]
    #[must_use]
    pub const fn has_audio(&self) -> bool {
        self.capture_system_audio || self.capture_mic
    }

    /// Toggles System Audio loopback capture (muted by default).
    pub fn toggle_system_audio(&mut self) {
        if self.phase != RecordPhase::Finalizing {
            self.capture_system_audio = !self.capture_system_audio;
        }
    }

    /// Toggles Microphone capture (muted by default).
    pub fn toggle_mic(&mut self) {
        if self.phase != RecordPhase::Finalizing {
            self.capture_mic = !self.capture_mic;
        }
    }

    /// Computes strictly monotonic audio PTS (in 100ns units) anchored to the video `elapsed_us` timeline.
    /// Automatically resyncs forward if silence or pause/resume causes drift `> 40 ms`, preventing A/V drift
    /// while guaranteeing `IMFSinkWriter` never sees a backwards timestamp.
    pub fn next_audio_pts_100ns(&mut self, stereo_frames: u64, sample_rate: u32) -> i64 {
        let rate = sample_rate.max(1) as u128;
        let video_pts_100ns = (self.elapsed_us as i64).saturating_mul(10);
        let stream_pts_100ns =
            ((self.audio_samples_written as u128 * 10_000_000u128) / rate) as i64;
        let drift = (video_pts_100ns - stream_pts_100ns).abs();
        let raw_pts = if drift > 400_000 {
            self.audio_samples_written = ((self.elapsed_us as u128) * rate / 1_000_000u128) as u64;
            video_pts_100ns
        } else {
            stream_pts_100ns
        };
        let pts = raw_pts.max(self.last_audio_end_100ns);
        let dur_100ns = ((stereo_frames as u128 * 10_000_000u128) / rate) as i64;
        self.last_audio_end_100ns = pts.saturating_add(dur_100ns);
        self.audio_samples_written = self.audio_samples_written.saturating_add(stereo_frames);
        pts
    }

    /// Frame interval in microseconds (`1_000_000 / target_fps`).
    #[inline]
    #[must_use]
    pub const fn frame_interval_us(&self) -> u64 {
        1_000_000u64 / (self.target_fps as u64)
    }

    /// Frame interval in milliseconds (for OS timers like Win32 `SetTimer` / Linux `poll`).
    #[inline]
    #[must_use]
    pub const fn frame_interval_ms(&self) -> u32 {
        let ms = 1000u32 / self.target_fps;
        if ms < 16 { 16 } else { ms }
    }

    /// Frame delay in GIF centiseconds (1/100 s).
    #[inline]
    #[must_use]
    pub const fn gif_delay_cs(&self) -> u16 {
        let cs = (100 + self.target_fps / 2) / self.target_fps;
        if cs < 2 { 2 } else { cs as u16 }
    }

    /// Advances session clock to `now_us` and returns `true` when a new frame should be captured.
    pub fn tick(&mut self, now_us: u64) -> bool {
        let dt = now_us.saturating_sub(self.last_tick_us);
        self.last_tick_us = now_us;

        match self.phase {
            RecordPhase::Countdown { remaining_ms } => {
                let dec_ms = (dt / 1000) as u32;
                if dec_ms >= remaining_ms {
                    self.phase = RecordPhase::Recording;
                    self.next_frame_us = now_us;
                } else {
                    self.phase = RecordPhase::Countdown {
                        remaining_ms: remaining_ms - dec_ms,
                    };
                }
                false
            }
            RecordPhase::Recording => {
                self.elapsed_us = self.elapsed_us.saturating_add(dt);
                if now_us >= self.next_frame_us {
                    let step = self.frame_interval_us();
                    self.next_frame_us = now_us.saturating_add(step);
                    self.frames_captured = self.frames_captured.saturating_add(1);
                    true
                } else {
                    false
                }
            }
            RecordPhase::Idle | RecordPhase::Paused | RecordPhase::Finalizing => false,
        }
    }

    /// Toggles `Recording ↔ Paused` and resets frame pacing on resume.
    pub fn toggle_pause(&mut self, now_us: u64) {
        self.last_tick_us = now_us;
        match self.phase {
            RecordPhase::Recording => self.phase = RecordPhase::Paused,
            RecordPhase::Paused => {
                self.phase = RecordPhase::Recording;
                self.next_frame_us = now_us;
            }
            _ => {}
        }
    }

    /// Transitions to `Finalizing` so the host loop stops capturing and flushes the file.
    pub fn request_stop(&mut self) {
        self.phase = RecordPhase::Finalizing;
    }

    /// Toggles format between `GIF` and `MP4` (allowed before finalizing).
    pub fn toggle_format(&mut self) {
        if self.phase != RecordPhase::Finalizing {
            self.format = self.format.toggle();
        }
    }

    /// Formats `elapsed_us` as ASCII `MM:SS` (`[u8; 5]`) without `core::fmt`.
    #[must_use]
    pub const fn format_mm_ss(&self) -> [u8; 5] {
        let total_secs = self.elapsed_us / 1_000_000;
        let mins = (total_secs / 60) % 100;
        let secs = total_secs % 60;
        [
            b'0' + (mins / 10) as u8,
            b'0' + (mins % 10) as u8,
            b':',
            b'0' + (secs / 10) as u8,
            b'0' + (secs % 10) as u8,
        ]
    }

    /// Hit-tests local coordinates `(x, y)` inside the Floating Mini Control Bar (including
    /// the expandable 6-effect tray and Large Cursor shape/color sub-row).
    #[must_use]
    pub const fn hit_test_for(&self, x: i32, y: i32) -> RecBarHit {
        if y >= 4 && y < 30 {
            if x >= 88 && x < 128 {
                return RecBarHit::ToggleFormat;
            } else if x >= 134 && x < 160 {
                return RecBarHit::ToggleSystemAudio;
            } else if x >= 164 && x < 190 {
                return RecBarHit::ToggleMic;
            } else if x >= 194 && x < 220 {
                return RecBarHit::ToggleFxDrawer;
            } else if x >= 224 && x < 250 {
                return RecBarHit::ToggleLiveDraw;
            } else if x >= 256 && x < 286 {
                return RecBarHit::PauseResume;
            } else if x >= 292 && x < 322 {
                return RecBarHit::Stop;
            }
            return RecBarHit::Drag;
        }
        if self.mouse_fx.drawer_open && y >= 37 && y < 63 {
            // 6 effect pills across row 1: x = 13 + i * 51, width = 46.
            let rel = x - 13;
            if rel >= 0 {
                let idx = rel / 51;
                let off = rel % 51;
                if off < 46 {
                    return match idx {
                        0 => RecBarHit::ToggleFxSpotlight,
                        1 => RecBarHit::ToggleFxLargeCursor,
                        2 => RecBarHit::ToggleFxClickRipple,
                        3 => RecBarHit::ToggleFxMouseHud,
                        4 => RecBarHit::ToggleFxClickSound,
                        5 => RecBarHit::ToggleFxMagnifier,
                        _ => RecBarHit::Drag,
                    };
                }
            }
        }
        if self.mouse_fx.drawer_open && self.mouse_fx.large_cursor && y >= 66 && y < 89 {
            if x >= 13 && x < 86 {
                return RecBarHit::ToggleFxCursorShape;
            }
            let rel = x - 104;
            if rel >= 0 {
                let idx = rel / 36;
                if idx < 6 {
                    return RecBarHit::SelectFxColor(idx as u8);
                }
            }
        }
        if self.live_draw.enabled {
            let dy = self.draw_row_y() as i32;
            // Row A (`dy + 2..dy + 24`): 15 tool icons (`Select` + 13 draw tools + `Eraser`, `x = 8 + i * 21`, width `19`).
            if y > dy && y < dy + 25 {
                let rel = x - 8;
                if rel >= 0 {
                    let idx = rel / 21;
                    let off = rel % 21;
                    if idx < (LIVE_DRAW_TOOLS.len() as i32) && off < 19 {
                        return RecBarHit::SelectDrawTool(idx as u8);
                    }
                }
            }
            // Row B (`dy + 28..dy + 50`): Color Swatch pill (opens HSV picker) + UNDO / REDO / CLR.
            if y >= dy + 26 && y < dy + 52 {
                if x >= 11 && x < 116 {
                    return RecBarHit::ToggleDrawColorPicker;
                }
                if x >= 124 && x < 182 {
                    return RecBarHit::DrawUndo;
                }
                if x >= 188 && x < 246 {
                    return RecBarHit::DrawRedo;
                }
                if x >= 252 && x < 317 {
                    return RecBarHit::DrawClear;
                }
            }
            if self.live_draw.color_picker_open && y >= dy + (REC_BAR_DRAW_H as i32) {
                return RecBarHit::DrawColorPickerArea;
            }
        }
        RecBarHit::Drag
    }

    /// Static hit-test for the collapsed top row (backwards-compatible helper).
    #[must_use]
    pub const fn hit_test(x: i32, y: i32) -> RecBarHit {
        if y < 4 || y >= 30 {
            return RecBarHit::Drag;
        }
        if x >= 88 && x < 128 {
            RecBarHit::ToggleFormat
        } else if x >= 134 && x < 160 {
            RecBarHit::ToggleSystemAudio
        } else if x >= 164 && x < 190 {
            RecBarHit::ToggleMic
        } else if x >= 194 && x < 220 {
            RecBarHit::ToggleFxDrawer
        } else if x >= 224 && x < 250 {
            RecBarHit::ToggleLiveDraw
        } else if x >= 256 && x < 286 {
            RecBarHit::PauseResume
        } else if x >= 292 && x < 322 {
            RecBarHit::Stop
        } else {
            RecBarHit::Drag
        }
    }

    /// Updates hover state; returns `true` if a repaint is needed.
    pub fn handle_mouse_move(&mut self, x: i32, y: i32) -> bool {
        let hit = self.hit_test_for(x, y);
        let next = if hit == RecBarHit::Drag {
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

/// Computes the ideal screen position of the Mini Control Bar strictly OUTSIDE `region`
/// (below `region` with an 8px gap, or above if near the bottom of `desktop`).
#[must_use]
pub fn rec_bar_position(region: Rect, desktop: Rect) -> (i32, i32) {
    let bw = REC_BAR_W as i32;
    let bh = REC_BAR_H as i32;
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

/// Renders the Floating Mini Control Bar (`REC_BAR_W × state.bar_height()`) into BGRA8888 `buf`.
pub fn render_rec_bar(buf: &mut [u32], state: &RecordSessionState) {
    let w = REC_BAR_W;
    let h = state.bar_height();
    let band = Rect::new(0, 0, w, h);
    let need = (w as usize) * (h as usize);
    if buf.len() < need {
        return;
    }

    for px in buf[..need].iter_mut() {
        *px = 0xFF18_1A1F;
    }

    // Outer pill surface + 1px border (`radius = 8px`).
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

    // 1. Status indicator dot (`x = 17, y = 17, r = 4.2`) + `READY` / `MM:SS`.
    let is_idle = state.phase == RecordPhase::Idle;
    let blink_on = (state.elapsed_us / 500_000) % 2 == 0;
    let dot_col = match state.phase {
        RecordPhase::Idle => theme::ACCENT_ORANGE,
        RecordPhase::Recording if blink_on => COL_REC_RED,
        RecordPhase::Recording => COL_REC_RED_DIM,
        RecordPhase::Paused => 0xFFFF_CC00, // Amber when paused
        _ => COL_REC_RED_DIM,
    };
    draw_circle_fill_aa(buf, band, 17.0, 17.0, 4.2, dot_col);

    if is_idle {
        draw_ascii_5x7(buf, band, 30, 13, b"READY", theme::ICON_DEFAULT);
    } else {
        let mmss = state.format_mm_ss();
        draw_ascii_5x7(buf, band, 30, 13, &mmss, theme::WHITE);
    }

    // 3. Format toggle pill (`MP4` / `GIF`, `x = 88..128, y = 5..29`).
    let fmt_bg = if state.hovered == Some(RecBarHit::ToggleFormat) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let fmt_border = if is_idle {
        theme::ACCENT_ORANGE
    } else {
        theme::SURFACE_BORDER
    };
    draw_rounded_rect_fill_aa(buf, band, 88.0, 5.0, 40.0, 24.0, 6.0, fmt_bg);
    draw_rounded_rect_stroke_aa(buf, band, 88.0, 5.0, 40.0, 24.0, 6.0, 0.65, fmt_border);
    draw_ascii_5x7(
        buf,
        band,
        99,
        13,
        state.format.as_bytes(),
        if is_idle { theme::WHITE } else { theme::ICON_DEFAULT },
    );

    // 4a. System Audio Loopback toggle (`x = 134..160, y = 5..29`, muted by default).
    let sys_active = state.capture_system_audio && state.format == RecordFormat::Mp4;
    let sys_bg = if sys_active {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(RecBarHit::ToggleSystemAudio) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let sys_col = if sys_active {
        theme::ACCENT_ORANGE
    } else if state.hovered == Some(RecBarHit::ToggleSystemAudio) {
        theme::WHITE
    } else {
        0xFF9C_A3AF
    };
    draw_rounded_rect_fill_aa(buf, band, 134.0, 5.0, 26.0, 24.0, 6.0, sys_bg);
    // Compact speaker cone icon at (147, 17).
    draw_capsule_aa(buf, band, 141.0, 15.0, 141.0, 19.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 141.0, 15.0, 144.0, 15.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 141.0, 19.0, 144.0, 19.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 144.0, 15.0, 148.0, 12.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 144.0, 19.0, 148.0, 22.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 148.0, 12.0, 148.0, 22.0, 0.75, sys_col);
    if sys_active {
        draw_capsule_aa(buf, band, 151.5, 14.5, 151.5, 19.5, 0.7, sys_col);
        draw_capsule_aa(buf, band, 154.0, 13.0, 154.0, 21.0, 0.7, sys_col);
    } else {
        // Muted diagonal slash
        draw_capsule_aa(buf, band, 140.0, 22.0, 154.0, 12.0, 0.75, COL_REC_RED_DIM);
    }

    // 4b. Microphone toggle (`x = 164..190, y = 5..29`, muted by default).
    let mic_active = state.capture_mic && state.format == RecordFormat::Mp4;
    let mic_bg = if mic_active {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(RecBarHit::ToggleMic) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let mic_col = if mic_active {
        theme::ACCENT_ORANGE
    } else if state.hovered == Some(RecBarHit::ToggleMic) {
        theme::WHITE
    } else {
        0xFF9C_A3AF
    };
    draw_rounded_rect_fill_aa(buf, band, 164.0, 5.0, 26.0, 24.0, 6.0, mic_bg);
    // Compact mic capsule + stand at (177, 17).
    draw_rounded_rect_stroke_aa(buf, band, 174.5, 10.5, 5.0, 8.0, 2.5, 0.75, mic_col);
    draw_capsule_aa(buf, band, 172.5, 17.0, 174.5, 20.0, 0.7, mic_col);
    draw_capsule_aa(buf, band, 181.5, 17.0, 179.5, 20.0, 0.7, mic_col);
    draw_capsule_aa(buf, band, 174.5, 20.0, 179.5, 20.0, 0.7, mic_col);
    draw_capsule_aa(buf, band, 177.0, 20.0, 177.0, 23.0, 0.75, mic_col);
    draw_capsule_aa(buf, band, 174.5, 23.0, 179.5, 23.0, 0.75, mic_col);
    if !mic_active {
        draw_capsule_aa(buf, band, 170.5, 22.0, 183.5, 12.0, 0.75, COL_REC_RED_DIM);
    }

    // 4c. Cursor Effects drawer button (`x = 194..220, y = 5..29`).
    let fx_active = state.mouse_fx.drawer_open || state.mouse_fx.any_enabled();
    let fx_bg = if fx_active {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(RecBarHit::ToggleFxDrawer) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let fx_col = if fx_active {
        theme::ACCENT_ORANGE
    } else if state.hovered == Some(RecBarHit::ToggleFxDrawer) {
        theme::WHITE
    } else {
        0xFF9C_A3AF
    };
    draw_rounded_rect_fill_aa(buf, band, 194.0, 5.0, 26.0, 24.0, 6.0, fx_bg);
    // Compact pointer arrow icon at (207, 17).
    draw_capsule_aa(buf, band, 203.0, 10.5, 203.0, 22.0, 0.85, fx_col);
    draw_capsule_aa(buf, band, 203.0, 10.5, 212.5, 18.0, 0.85, fx_col);
    draw_capsule_aa(buf, band, 203.0, 22.0, 206.5, 18.5, 0.85, fx_col);
    draw_capsule_aa(buf, band, 206.5, 18.5, 212.5, 18.0, 0.85, fx_col);
    draw_capsule_aa(buf, band, 207.5, 19.0, 210.5, 23.5, 0.85, fx_col);

    // 4d. Live Draw toggle button (`x = 224..250, y = 5..29`, Pencil icon).
    let draw_active = state.live_draw.enabled;
    let draw_bg = if draw_active {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(RecBarHit::ToggleLiveDraw) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let draw_col = if draw_active {
        theme::ACCENT_ORANGE
    } else if state.hovered == Some(RecBarHit::ToggleLiveDraw) {
        theme::WHITE
    } else {
        0xFF9C_A3AF
    };
    draw_rounded_rect_fill_aa(buf, band, 224.0, 5.0, 26.0, 24.0, 6.0, draw_bg);
    // Crisp diagonal pencil icon at (237, 17).
    draw_capsule_aa(buf, band, 232.0, 21.5, 241.5, 12.0, 1.1, draw_col);
    draw_capsule_aa(buf, band, 231.0, 22.5, 233.5, 22.0, 0.75, draw_col);
    draw_capsule_aa(buf, band, 239.5, 11.0, 242.5, 14.0, 0.85, draw_col);

    // 5. Start (when Idle) or Pause/Resume button (`x = 256..286, y = 5..29`).
    let pause_bg = if state.hovered == Some(RecBarHit::PauseResume) {
        if is_idle { theme::CLOSE_HOVER_BG } else { COL_PILL_HOVER }
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 256.0, 5.0, 30.0, 24.0, 6.0, pause_bg);
    if is_idle {
        draw_circle_fill_aa(buf, band, 271.0, 17.0, 5.2, COL_REC_RED);
    } else {
        let pcol = if state.hovered == Some(RecBarHit::PauseResume) {
            theme::WHITE
        } else {
            theme::ICON_DEFAULT
        };
        if state.phase == RecordPhase::Paused {
            draw_capsule_aa(buf, band, 267.0, 11.5, 267.0, 22.5, 0.9, pcol);
            draw_capsule_aa(buf, band, 267.0, 11.5, 276.5, 17.0, 0.9, pcol);
            draw_capsule_aa(buf, band, 267.0, 22.5, 276.5, 17.0, 0.9, pcol);
        } else {
            draw_capsule_aa(buf, band, 267.5, 11.5, 267.5, 22.5, 1.1, pcol);
            draw_capsule_aa(buf, band, 274.5, 11.5, 274.5, 22.5, 1.1, pcol);
        }
    }

    // 6. Cancel (`×` when Idle) or Stop (`■` when Recording) button (`x = 292..322, y = 5..29`).
    let stop_bg = if state.hovered == Some(RecBarHit::Stop) {
        theme::CLOSE_HOVER_BG
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 292.0, 5.0, 30.0, 24.0, 6.0, stop_bg);
    if is_idle {
        let xcol = if state.hovered == Some(RecBarHit::Stop) {
            theme::CLOSE_HOVER_ICON
        } else {
            theme::ICON_DEFAULT
        };
        draw_capsule_aa(buf, band, 303.0, 13.0, 311.0, 21.0, 0.85, xcol);
        draw_capsule_aa(buf, band, 311.0, 13.0, 303.0, 21.0, 0.85, xcol);
    } else {
        draw_rounded_rect_fill_aa(buf, band, 301.5, 11.5, 11.0, 11.0, 2.0, COL_REC_RED);
    }

    // 7. Expandable 6-effect tray beneath the Cursor button (`y = 37..63`).
    if state.mouse_fx.drawer_open {
        draw_capsule_aa(buf, band, 10.0, 34.5, (w as f32) - 10.0, 34.5, 0.5, theme::SURFACE_BORDER);

        let fx_items: [(RecBarHit, bool); 6] = [
            (RecBarHit::ToggleFxSpotlight, state.mouse_fx.spotlight),
            (RecBarHit::ToggleFxLargeCursor, state.mouse_fx.large_cursor),
            (RecBarHit::ToggleFxClickRipple, state.mouse_fx.click_ripple),
            (RecBarHit::ToggleFxMouseHud, state.mouse_fx.mouse_hud),
            (RecBarHit::ToggleFxClickSound, state.mouse_fx.click_sound),
            (RecBarHit::ToggleFxMagnifier, state.mouse_fx.magnifier),
        ];

        for (i, &(hit, on)) in fx_items.iter().enumerate() {
            let bx = 13.0 + (i as f32) * 51.0;
            let by = 38.0;
            let cx = bx + 23.0;
            let cy = by + 12.0;
            let bg = if on {
                theme::ACTIVE_TINT
            } else if state.hovered == Some(hit) {
                COL_PILL_HOVER
            } else {
                COL_PILL_BG
            };
            let fg = if on {
                theme::ACCENT_ORANGE
            } else if state.hovered == Some(hit) {
                theme::WHITE
            } else {
                0xFF9C_A3AF
            };
            draw_rounded_rect_fill_aa(buf, band, bx, by, 46.0, 24.0, 6.0, bg);
            if on {
                draw_rounded_rect_stroke_aa(buf, band, bx, by, 46.0, 24.0, 6.0, 0.6, theme::ACCENT_ORANGE);
            }

            match i {
                0 => {
                    draw_circle_fill_aa(buf, band, cx, cy, 6.5, if on { 0x55FA_CC15 } else { 0x339C_A3AF });
                    draw_circle_ring_aa(buf, band, cx, cy, 6.5, 0.9, fg);
                    draw_circle_fill_aa(buf, band, cx, cy, 2.2, fg);
                }
                1 => {
                    let ccol = if on { state.mouse_fx.cursor_color() } else { fg };
                    draw_capsule_aa(buf, band, cx - 4.5, cy - 6.0, cx - 4.5, cy + 5.5, 1.15, ccol);
                    draw_capsule_aa(buf, band, cx - 4.5, cy - 6.0, cx + 5.5, cy + 1.5, 1.15, ccol);
                    draw_capsule_aa(buf, band, cx - 4.5, cy + 5.5, cx - 0.5, cy + 2.0, 1.15, ccol);
                    draw_capsule_aa(buf, band, cx - 0.5, cy + 2.0, cx + 5.5, cy + 1.5, 1.15, ccol);
                    draw_capsule_aa(buf, band, cx + 0.5, cy + 2.5, cx + 3.5, cy + 7.0, 1.15, ccol);
                }
                2 => {
                    draw_circle_ring_aa(buf, band, cx, cy, 7.2, 0.8, fg);
                    draw_circle_ring_aa(buf, band, cx, cy, 3.8, 0.9, fg);
                    draw_circle_fill_aa(buf, band, cx, cy, 1.5, fg);
                }
                3 => {
                    draw_rounded_rect_stroke_aa(buf, band, cx - 5.5, cy - 7.5, 11.0, 15.0, 5.0, 0.95, fg);
                    draw_capsule_aa(buf, band, cx - 5.0, cy - 1.0, cx + 5.0, cy - 1.0, 0.65, fg);
                    draw_capsule_aa(buf, band, cx, cy - 7.0, cx, cy - 1.0, 0.65, fg);
                }
                4 => {
                    draw_capsule_aa(buf, band, cx - 6.0, cy - 2.0, cx - 3.0, cy - 2.0, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 6.0, cy + 2.0, cx - 3.0, cy + 2.0, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 6.0, cy - 2.0, cx - 6.0, cy + 2.0, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 3.0, cy - 2.0, cx + 1.0, cy - 5.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 3.0, cy + 2.0, cx + 1.0, cy + 5.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx + 1.0, cy - 5.5, cx + 1.0, cy + 5.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx + 4.5, cy - 2.8, cx + 4.5, cy + 2.8, 0.8, fg);
                    draw_capsule_aa(buf, band, cx + 7.2, cy - 4.5, cx + 7.2, cy + 4.5, 0.8, fg);
                }
                _ => {
                    draw_circle_ring_aa(buf, band, cx - 1.8, cy - 1.8, 5.2, 1.05, fg);
                    draw_capsule_aa(buf, band, cx + 2.2, cy + 2.2, cx + 6.8, cy + 6.8, 1.15, fg);
                }
            }
        }

        // 8. Large Cursor sub-row (`y = 66..88`): Arrow/Hand toggle + 6 color dots.
        if state.mouse_fx.large_cursor {
            let sh_bg = if state.hovered == Some(RecBarHit::ToggleFxCursorShape) {
                COL_PILL_HOVER
            } else {
                COL_PILL_BG
            };
            draw_rounded_rect_fill_aa(buf, band, 13.0, 66.0, 73.0, 22.0, 6.0, sh_bg);
            draw_rounded_rect_stroke_aa(buf, band, 13.0, 66.0, 73.0, 22.0, 6.0, 0.55, theme::SURFACE_BORDER);
            let shape_lbl: &[u8] = match state.mouse_fx.cursor_shape {
                CursorShape::Arrow => b"ARROW",
                CursorShape::Hand => b"HAND",
            };
            draw_ascii_5x7(buf, band, 28, 74, shape_lbl, theme::WHITE);

            for (ci, &col) in LARGE_CURSOR_COLORS.iter().enumerate() {
                let dcx = 122.0 + (ci as f32) * 36.0;
                let dcy = 77.0;
                let selected = state.mouse_fx.cursor_color_idx as usize == ci;
                draw_circle_fill_aa(buf, band, dcx, dcy, 7.0, col);
                if selected {
                    draw_circle_ring_aa(buf, band, dcx, dcy, 9.2, 1.1, theme::WHITE);
                } else if state.hovered == Some(RecBarHit::SelectFxColor(ci as u8)) {
                    draw_circle_ring_aa(buf, band, dcx, dcy, 8.8, 0.8, 0xAAFF_FFFF);
                }
            }
        }
    }

    // 9. Live Draw 2-row palette (`y = draw_row_y..+54`):
    //    Row A: Full 11 drawing tools matching screenshot mode (PEN, LIN, ARR, DIM, MRK, BOX, FIL, CIR, DSC, NUM, BLR).
    //    Row B: 6 quick colors + UNDO / REDO / CLR.
    if state.live_draw.enabled {
        let dy = state.draw_row_y() as f32;
        draw_capsule_aa(buf, band, 10.0, dy - 0.5, (w as f32) - 10.0, dy - 0.5, 0.5, theme::SURFACE_BORDER);

        for (i, &tool) in LIVE_DRAW_TOOLS.iter().enumerate() {
            let bx = 8.0 + (i as f32) * 21.0;
            let by = dy + 2.0;
            let cx = bx + 9.5;
            let cy = by + 11.0;
            let active = state.live_draw.tool == tool;
            let hit = RecBarHit::SelectDrawTool(i as u8);
            let (bg, fg, border_col) = if tool.has_color() {
                let tcol = state.live_draw.tool_styles.color(tool) | 0xFF00_0000;
                let is_dark = toolbar::color_luminance(tcol) < 52;
                let bg = if active {
                    if is_dark { 0x48FF_FFFF } else { theme::ACTIVE_TINT }
                } else if state.hovered == Some(hit) {
                    if is_dark { 0x3CFF_FFFF } else { COL_PILL_HOVER }
                } else if is_dark {
                    0x28FF_FFFF
                } else {
                    COL_PILL_BG
                };
                let bcol = if is_dark { theme::ACCENT_ORANGE } else { tcol };
                (bg, tcol, bcol)
            } else {
                let bg = if active {
                    theme::ACTIVE_TINT
                } else if state.hovered == Some(hit) {
                    COL_PILL_HOVER
                } else {
                    COL_PILL_BG
                };
                let fg = if active {
                    theme::ACCENT_ORANGE
                } else if state.hovered == Some(hit) {
                    theme::WHITE
                } else {
                    0xFF9C_A3AF
                };
                (bg, fg, theme::ACCENT_ORANGE)
            };
            draw_rounded_rect_fill_aa(buf, band, bx, by, 19.0, 22.0, 5.0, bg);
            if active {
                draw_rounded_rect_stroke_aa(buf, band, bx, by, 19.0, 22.0, 5.0, 0.6, border_col);
            }
            match tool {
                ToolKind::Select => {
                    draw_capsule_aa(buf, band, cx - 3.5, cy - 5.5, cx - 3.5, cy + 4.5, 0.85, fg);
                    draw_capsule_aa(buf, band, cx - 3.5, cy - 5.5, cx + 4.5, cy + 1.2, 0.85, fg);
                    draw_capsule_aa(buf, band, cx - 3.5, cy + 4.5, cx - 0.3, cy + 1.8, 0.85, fg);
                    draw_capsule_aa(buf, band, cx - 0.3, cy + 1.8, cx + 4.5, cy + 1.2, 0.85, fg);
                    draw_capsule_aa(buf, band, cx + 0.5, cy + 2.0, cx + 2.8, cy + 5.8, 0.85, fg);
                }
                ToolKind::Pencil => {
                    draw_capsule_aa(buf, band, cx - 4.5, cy + 4.5, cx + 4.5, cy - 4.5, 1.0, fg);
                    draw_capsule_aa(buf, band, cx - 5.5, cy + 5.5, cx - 3.2, cy + 5.0, 0.7, fg);
                }
                ToolKind::Line => {
                    draw_capsule_aa(buf, band, cx - 5.0, cy + 4.5, cx + 5.0, cy - 4.5, 0.9, fg);
                    draw_circle_fill_aa(buf, band, cx - 5.0, cy + 4.5, 1.5, fg);
                    draw_circle_fill_aa(buf, band, cx + 5.0, cy - 4.5, 1.5, fg);
                }
                ToolKind::Arrow => {
                    draw_capsule_aa(buf, band, cx - 5.0, cy + 4.5, cx + 5.0, cy - 4.5, 0.9, fg);
                    draw_capsule_aa(buf, band, cx + 0.5, cy - 4.5, cx + 5.0, cy - 4.5, 0.9, fg);
                    draw_capsule_aa(buf, band, cx + 5.0, cy - 4.5, cx + 5.0, cy + 0.0, 0.9, fg);
                }
                ToolKind::Dimension => {
                    draw_capsule_aa(buf, band, cx - 6.5, cy - 3.5, cx - 6.5, cy + 3.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx + 6.5, cy - 3.5, cx + 6.5, cy + 3.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 5.5, cy, cx + 5.5, cy, 0.85, fg);
                    draw_capsule_aa(buf, band, cx - 3.0, cy - 2.2, cx - 5.5, cy, 0.75, fg);
                    draw_capsule_aa(buf, band, cx - 3.0, cy + 2.2, cx - 5.5, cy, 0.75, fg);
                    draw_capsule_aa(buf, band, cx + 3.0, cy - 2.2, cx + 5.5, cy, 0.75, fg);
                    draw_capsule_aa(buf, band, cx + 3.0, cy + 2.2, cx + 5.5, cy, 0.75, fg);
                }
                ToolKind::Marker => {
                    draw_capsule_aa(buf, band, cx - 4.0, cy + 3.0, cx + 4.0, cy - 4.5, 2.0, fg);
                    draw_capsule_aa(buf, band, cx - 5.5, cy + 5.5, cx + 4.5, cy + 5.5, 0.85, fg);
                }
                ToolKind::RectOutline => {
                    draw_rounded_rect_stroke_aa(buf, band, cx - 6.0, cy - 4.5, 12.0, 9.0, 1.5, 0.95, fg);
                }
                ToolKind::RectFilled => {
                    draw_rounded_rect_fill_aa(buf, band, cx - 6.0, cy - 4.5, 12.0, 9.0, 1.5, fg);
                }
                ToolKind::Circle => {
                    draw_circle_ring_aa(buf, band, cx, cy, 5.2, 0.95, fg);
                }
                ToolKind::CircleFilled => {
                    draw_circle_fill_aa(buf, band, cx, cy, 5.4, fg);
                }
                ToolKind::Counter => {
                    draw_circle_ring_aa(buf, band, cx, cy, 5.4, 0.85, fg);
                    draw_capsule_aa(buf, band, cx, cy - 2.8, cx, cy + 2.8, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 1.6, cy - 1.6, cx, cy - 2.8, 0.75, fg);
                }
                ToolKind::Text => {
                    draw_capsule_aa(buf, band, cx - 4.8, cy - 4.5, cx + 4.8, cy - 4.5, 0.95, fg);
                    draw_capsule_aa(buf, band, cx, cy - 4.5, cx, cy + 4.8, 0.95, fg);
                    draw_capsule_aa(buf, band, cx - 2.2, cy + 4.8, cx + 2.2, cy + 4.8, 0.85, fg);
                }
                ToolKind::Eraser => {
                    draw_capsule_aa(buf, band, cx - 5.0, cy + 0.5, cx + 0.5, cy - 5.0, 0.85, fg);
                    draw_capsule_aa(buf, band, cx + 0.5, cy - 5.0, cx + 5.0, cy - 0.5, 0.85, fg);
                    draw_capsule_aa(buf, band, cx + 5.0, cy - 0.5, cx - 0.5, cy + 5.0, 0.85, fg);
                    draw_capsule_aa(buf, band, cx - 5.0, cy + 0.5, cx - 0.5, cy + 5.0, 0.85, fg);
                    draw_capsule_aa(buf, band, cx - 2.2, cy - 2.2, cx + 2.2, cy + 2.2, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 1.0, cy + 5.0, cx + 5.5, cy + 5.0, 0.8, fg);
                }
                ToolKind::Blur => {
                    draw_circle_fill_aa(buf, band, cx - 1.5, cy - 1.0, 4.0, (fg & 0x00FF_FFFF) | 0x4400_0000);
                    draw_circle_fill_aa(buf, band, cx - 1.5, cy - 1.0, 2.2, (fg & 0x00FF_FFFF) | 0x8800_0000);
                    draw_capsule_aa(buf, band, cx + 1.0, cy + 1.0, cx + 5.0, cy - 3.5, 1.1, fg);
                    draw_capsule_aa(buf, band, cx - 4.5, cy + 5.0, cx + 4.5, cy + 5.0, 0.8, fg);
                }
                _ => {
                    // Pixelate 2×2 mosaic badge
                    draw_rounded_rect_fill_aa(buf, band, cx - 5.0, cy - 5.0, 4.5, 4.5, 0.8, fg);
                    draw_rounded_rect_fill_aa(buf, band, cx + 0.5, cy + 0.5, 4.5, 4.5, 0.8, fg);
                    draw_rounded_rect_fill_aa(buf, band, cx + 0.5, cy - 5.0, 4.5, 4.5, 0.8, 0x669C_A3AF);
                    draw_rounded_rect_fill_aa(buf, band, cx - 5.0, cy + 0.5, 4.5, 4.5, 0.8, 0x669C_A3AF);
                }
            }
        }

        // Row B: Color Swatch pill (toggles full HSV Color Picker) + UNDO / REDO / CLR
        let row_b = dy + 28.0;
        let cp_open = state.live_draw.color_picker_open;
        let cp_bg = if cp_open {
            theme::ACTIVE_TINT
        } else if state.hovered == Some(RecBarHit::ToggleDrawColorPicker) {
            COL_PILL_HOVER
        } else {
            COL_PILL_BG
        };
        draw_rounded_rect_fill_aa(buf, band, 11.0, row_b, 105.0, 20.0, 5.0, cp_bg);
        if cp_open {
            draw_rounded_rect_stroke_aa(buf, band, 11.0, row_b, 105.0, 20.0, 5.0, 0.65, theme::ACCENT_ORANGE);
        }
        draw_circle_fill_aa(buf, band, 24.0, row_b + 10.0, 6.2, state.live_draw.color());
        draw_circle_ring_aa(buf, band, 24.0, row_b + 10.0, 7.0, 0.9, theme::WHITE);
        draw_ascii_5x7(
            buf,
            band,
            38,
            (row_b as i32) + 7,
            b"COLOR",
            if cp_open { theme::ACCENT_ORANGE } else { theme::WHITE },
        );

        let u_bg = if state.hovered == Some(RecBarHit::DrawUndo) { COL_PILL_HOVER } else { COL_PILL_BG };
        draw_rounded_rect_fill_aa(buf, band, 124.0, row_b, 58.0, 20.0, 5.0, u_bg);
        draw_ascii_5x7(buf, band, 141, (row_b as i32) + 7, b"UNDO", theme::ICON_DEFAULT);

        let r_bg = if state.hovered == Some(RecBarHit::DrawRedo) { COL_PILL_HOVER } else { COL_PILL_BG };
        draw_rounded_rect_fill_aa(buf, band, 188.0, row_b, 58.0, 20.0, 5.0, r_bg);
        draw_ascii_5x7(buf, band, 205, (row_b as i32) + 7, b"REDO", theme::ICON_DEFAULT);

        let c_bg = if state.hovered == Some(RecBarHit::DrawClear) { theme::CLOSE_HOVER_BG } else { COL_PILL_BG };
        draw_rounded_rect_fill_aa(buf, band, 252.0, row_b, 65.0, 20.0, 5.0, c_bg);
        draw_ascii_5x7(buf, band, 275, (row_b as i32) + 7, b"CLR", theme::ICON_DEFAULT);

        // Row C (when open): Identical per-tool Color & Style Picker as Screenshot mode!
        if cp_open {
            let (cx, cy) = state.color_picker_center();
            let tool = state.live_draw.tool;
            let style = state.live_draw.tool_styles.get(tool);
            toolbar::render_color_popup_band(
                buf,
                band,
                cx,
                cy,
                tool,
                style,
                state.live_draw.color_hue,
                state.live_draw.color_sat,
                state.live_draw.color_val,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn recording_state_machine_pacing_pause_and_mm_ss() {
        let mut st = RecordSessionState::new(RecordFormat::Gif, 15, 1_000_000, 0);
        assert_eq!(st.phase, RecordPhase::Recording);
        assert_eq!(st.gif_delay_cs(), 7);
        assert!(st.tick(1_000_000)); // first frame immediately
        assert!(!st.tick(1_020_000)); // too early (< 66.6 ms)
        assert!(st.tick(1_070_000)); // second frame
        assert_eq!(st.frames_captured, 2);

        // Advance to 65 seconds elapsed -> "01:05"
        st.elapsed_us = 65_000_000;
        assert_eq!(&st.format_mm_ss(), b"01:05");

        // Pause halts frame capture; resume restarts it
        st.toggle_pause(2_000_000);
        assert_eq!(st.phase, RecordPhase::Paused);
        assert!(!st.tick(3_000_000));
        st.toggle_pause(3_000_000);
        assert_eq!(st.phase, RecordPhase::Recording);
        assert!(st.tick(3_000_000));

        // Format toggle & Stop
        st.toggle_format();
        assert_eq!(st.format, RecordFormat::Mp4);
        st.request_stop();
        assert_eq!(st.phase, RecordPhase::Finalizing);
    }

    #[test]
    fn rec_bar_hit_test_positioning_and_render() {
        assert_eq!(RecordSessionState::hit_test(105, 17), RecBarHit::ToggleFormat);
        assert_eq!(RecordSessionState::hit_test(147, 17), RecBarHit::ToggleSystemAudio);
        assert_eq!(RecordSessionState::hit_test(177, 17), RecBarHit::ToggleMic);
        assert_eq!(RecordSessionState::hit_test(207, 17), RecBarHit::ToggleFxDrawer);
        assert_eq!(RecordSessionState::hit_test(237, 17), RecBarHit::ToggleLiveDraw);
        assert_eq!(RecordSessionState::hit_test(271, 17), RecBarHit::PauseResume);
        assert_eq!(RecordSessionState::hit_test(307, 17), RecBarHit::Stop);
        assert_eq!(RecordSessionState::hit_test(40, 17), RecBarHit::Drag);

        // Verify expandable 6-effect tray, Large Cursor sub-row, and Live Draw sub-row.
        let mut fx_st = RecordSessionState::idle(RecordFormat::Mp4);
        assert_eq!(fx_st.bar_height(), REC_BAR_H);
        fx_st.start_recording(1_000, 30);
        assert!(fx_st.mouse_fx.drawer_open);
        assert_eq!(fx_st.bar_height(), REC_BAR_H_FX);
        assert_eq!(fx_st.hit_test_for(30, 50), RecBarHit::ToggleFxSpotlight);
        assert_eq!(fx_st.hit_test_for(76, 50), RecBarHit::ToggleFxLargeCursor);
        assert_eq!(fx_st.hit_test_for(280, 50), RecBarHit::ToggleFxMagnifier);
        assert!(fx_st.apply_fx_click(RecBarHit::ToggleFxLargeCursor));
        assert_eq!(fx_st.bar_height(), REC_BAR_H_FX_COLOR);
        assert_eq!(fx_st.hit_test_for(40, 76), RecBarHit::ToggleFxCursorShape);
        assert_eq!(fx_st.hit_test_for(122, 76), RecBarHit::SelectFxColor(0));
        assert!(fx_st.apply_fx_click(RecBarHit::SelectFxColor(3)));
        assert_eq!(fx_st.mouse_fx.cursor_color_idx, 3);
        assert!(fx_st.apply_fx_click(RecBarHit::ToggleLiveDraw));
        assert_eq!(fx_st.bar_height(), REC_BAR_H_FX_COLOR + REC_BAR_DRAW_H);
        assert!(fx_st.apply_fx_click(RecBarHit::ToggleDrawColorPicker));
        assert!(fx_st.bar_height() <= REC_BAR_MAX_H);
        fx_st.live_draw.set_tool(ToolKind::Arrow);
        assert_eq!(fx_st.bar_height(), REC_BAR_MAX_H);
        fx_st.live_draw.set_tool(ToolKind::Pencil);
        fx_st.live_draw.begin_stroke(10, 10);
        fx_st.live_draw.update_stroke(80, 60);
        fx_st.live_draw.end_stroke();
        assert_eq!(fx_st.live_draw.store.len(), 1);
        let mut frame = vec![0xFF20_242Cu32; 100 * 100];
        fx_st.live_draw.render_on_frame(&mut frame, 100, 100);
        assert!(frame.iter().any(|&p| p != 0xFF20_242C));
        fx_st.live_draw.undo();
        assert!(fx_st.live_draw.store.is_empty());
        // Verify live privacy blur (`BLR` / `ToolKind::Pixelate`) censors video frame pixels.
        fx_st.live_draw.tool = ToolKind::Pixelate;
        fx_st.live_draw.begin_stroke(10, 10);
        fx_st.live_draw.update_stroke(50, 50);
        fx_st.live_draw.end_stroke();
        let mut checkerboard = vec![0xFF10_1010u32; 100 * 100];
        for i in (0..checkerboard.len()).step_by(2) {
            checkerboard[i] = 0xFFF0_F0F0;
        }
        let before = checkerboard.clone();
        fx_st.live_draw.render_on_frame(&mut checkerboard, 100, 100);
        assert_ne!(checkerboard, before);
        // Verify Blur Brush (index 12) & Eraser (index 14) button hit-tests + swipe deletion in Live Draw.
        let dy = fx_st.draw_row_y() as i32;
        assert_eq!(fx_st.hit_test_for(8 + 12 * 21 + 5, dy + 10), RecBarHit::SelectDrawTool(12));
        assert_eq!(fx_st.hit_test_for(8 + 14 * 21 + 5, dy + 10), RecBarHit::SelectDrawTool(14));
        assert!(fx_st.apply_fx_click(RecBarHit::SelectDrawTool(14)));
        assert_eq!(fx_st.live_draw.tool, ToolKind::Eraser);
        fx_st.live_draw.begin_stroke(5, 5);
        fx_st.live_draw.update_stroke(30, 30);
        fx_st.live_draw.end_stroke();
        assert!(fx_st.live_draw.store.is_empty());
        let mut fx_buf = vec![0u32; (REC_BAR_W as usize) * (REC_BAR_MAX_H as usize)];
        render_rec_bar(&mut fx_buf, &fx_st);
        assert!(fx_buf.contains(&COL_REC_RED));

        // Verify saturating PCM mixer & A/V sync PTS drift resync.
        let mut a = [30_000i16, -30_000];
        mix_pcm_i16_stereo(&mut a, &[10_000, -10_000]);
        assert_eq!(a, [i16::MAX, i16::MIN]);

        let mut st = RecordSessionState::new(RecordFormat::Mp4, 30, 0, 0);
        assert!(!st.has_audio());
        st.toggle_system_audio();
        assert!(st.has_audio());
        st.elapsed_us = 1_000_000; // 1.0s video elapsed -> snaps audio PTS to 10_000_000 (100ns)
        assert_eq!(st.next_audio_pts_100ns(960, 48_000), 10_000_000);
        assert_eq!(st.audio_samples_written, 48_960);

        let region = Rect::new(200, 200, 400, 300);
        let desktop = Rect::new(0, 0, 1920, 1080);
        let (_, by) = rec_bar_position(region, desktop);
        assert!(by >= region.y + region.h as i32);

        let mut buf = vec![0u32; (REC_BAR_W as usize) * (REC_BAR_H as usize)];
        render_rec_bar(&mut buf, &st);
        assert!(buf.contains(&COL_REC_RED));
    }

    #[test]
    fn align_even_rect_handles_odd_and_tiny_dimensions() {
        assert_eq!(
            align_even_rect(Rect::new(11, -5, 1919, 1079)),
            Some(Rect::new(11, -5, 1918, 1078))
        );
        assert_eq!(
            align_even_rect(Rect::new(0, 0, 1920, 1080)),
            Some(Rect::new(0, 0, 1920, 1080))
        );
        assert_eq!(align_even_rect(Rect::new(0, 0, 1, 100)), None);
        assert_eq!(align_even_rect(Rect::new(0, 0, 100, 1)), None);
    }

    #[test]
    fn bgra_to_nv12_converts_black_white_and_primary_colors() {
        // 4×2 pure white -> Y=235, U=128, V=128
        let white = vec![0xFFFF_FFFFu32; 4 * 2];
        let mut nv12 = vec![0u8; 4 * 2 * 3 / 2];
        bgra_to_nv12(&white, 4, 2, &mut nv12);
        assert!(nv12[..8].iter().all(|&y| y == 235));
        assert!(nv12[8..].iter().all(|&uv| uv == 128));

        // 4×2 pure black -> Y=16, U=128, V=128
        let black = vec![0xFF00_0000u32; 4 * 2];
        bgra_to_nv12(&black, 4, 2, &mut nv12);
        assert!(nv12[..8].iter().all(|&y| y == 16));
        assert!(nv12[8..].iter().all(|&uv| uv == 128));
    }

    #[test]
    fn live_draw_right_click_toggles_floating_hsv_picker() {
        let mut ld = LiveDrawState::new();
        assert!(!ld.handle_right_click(200, 200, 800, 600));
        ld.enabled = true;
        // Right-click on a normal region opens floating HSV popup at clamped position.
        assert!(ld.handle_right_click(200, 200, 800, 600));
        assert_eq!(ld.popup_color_pos, Some((200, 200)));
        // Renders onto overlay even with 0 strokes, but never into recorded video frames.
        let mut overlay = vec![0u32; 400 * 400];
        ld.render_preview_on_overlay(&mut overlay, 400, 400);
        assert!(overlay.iter().any(|&p| p != 0));
        let mut video = vec![0u32; 400 * 400];
        ld.render_on_frame(&mut video, 400, 400);
        assert!(video.iter().all(|&p| p == 0));
        // Clicking outside dismisses popup.
        assert!(ld.handle_popup_color_down(5, 5));
        assert_eq!(ld.popup_color_pos, None);
        // On tiny region smaller than popup, falls back to toggling bar embedded picker.
        assert!(ld.handle_right_click(40, 40, 120, 80));
        assert_eq!(ld.popup_color_pos, None);
        assert!(ld.color_picker_open);
    }
}
