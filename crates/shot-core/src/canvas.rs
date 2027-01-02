//! Unified, platform-independent 2D annotation & drawing canvas engine shared by both
//! Screenshot mode (`AppState`) and Screen Recording Live Draw (`LiveDrawState`).
//!
//! Pure `#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`, zero OS dependencies.

use alloc::vec::Vec;

use crate::annotation::{
    apply_obb_resize, atan2_deg, caption_anchor_for_shape_at, hit_test_obb_handle,
    hit_test_rotate_handle, is_box_resizable, Annotation, AnnotationStore, FontFamily,
    OrientedBox, RotateOrigin, StrokeStyle, TextPosition, ToolKind, ToolStyleMap,
};
use crate::compositor::{
    text_bold_btn_rect, text_color_btn_rect, text_italic_btn_rect, text_pos_btn_rect,
};
use crate::fmt_ascii::format_u64;
use crate::math::round_i32;
use crate::raster::{
    draw_circle_fill_aa, draw_circle_ring_aa, draw_oriented_selection_box, snap_angle_45,
};
use crate::state::{CursorKind, KeyCode, Modifiers, ResizeHandle};
use crate::theme::{self, fill_rounded_rect_clipped, put_blend, stroke_rounded_rect_clipped};
use crate::toolbar::{self, WHEEL_COLORS};
use crate::Rect;

/// Result of a pointer-down event on [`DrawCanvas`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasPointerOutcome {
    /// Event handled internally (stroke started, object selected, text pill button clicked, etc.).
    Handled,
    /// User clicked the color swatch inside the floating text edit mini-toolbar; host should open
    /// the per-tool color picker for `ToolKind::Text` at `(x, y)`.
    OpenTextColorPicker(i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CanvasDragMode {
    None,
    Drawing,
    Erasing { last_x: i32, last_y: i32 },
    Moving { idx: usize, last_x: i32, last_y: i32 },
    MovingEditingText { last_x: i32, last_y: i32 },
    EditingPoint { idx: usize, is_p2: bool },
    Rotating { idx: usize, start_angle_deg: f32 },
    ResizingPencil { idx: usize, handle: ResizeHandle, origin_obb: OrientedBox },
    ResizingBox { idx: usize, handle: ResizeHandle, origin_obb: OrientedBox },
}

/// Shared 15-tool drawing, selection, rotation, resize, partial-eraser, and live text-caption
/// state machine used identically by both Screenshot and Screen Recording modes.
#[derive(Clone, Debug)]
pub struct DrawCanvas {
    pub tool: ToolKind,
    pub tool_styles: ToolStyleMap,
    pub active_color: u32,
    pub stroke_style: StrokeStyle,
    pub color_hue: u16,
    pub color_sat: u8,
    pub color_val: u8,
    pub thickness: u8,
    pub eraser_radius: u8,
    pub counter_next: u16,
    pub drawing: bool,
    pub selected_ann: Option<usize>,
    pub(crate) drag: CanvasDragMode,
    active_pencil_id: Option<u16>,
    pencil_resize_origin: Vec<(i16, i16)>,
    rotate_origin: Option<RotateOrigin>,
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

impl PartialEq for DrawCanvas {
    fn eq(&self, other: &Self) -> bool {
        self.tool == other.tool
            && self.active_color == other.active_color
            && self.thickness == other.thickness
            && self.drawing == other.drawing
            && self.selected_ann == other.selected_ann
            && self.store == other.store
    }
}

impl Eq for DrawCanvas {}

impl Default for DrawCanvas {
    fn default() -> Self {
        Self::new()
    }
}

impl DrawCanvas {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tool: ToolKind::Pencil,
            tool_styles: ToolStyleMap::new(FontFamily::Sans),
            active_color: WHEEL_COLORS[0],
            stroke_style: StrokeStyle::Solid,
            color_hue: 21,
            color_sat: 242,
            color_val: 234,
            thickness: 3,
            eraser_radius: 14,
            counter_next: 1,
            drawing: false,
            selected_ann: None,
            drag: CanvasDragMode::None,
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

    /// Syncs cached color/HSV/thickness/stroke/font fields from `tool_styles` for `tool`.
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

    /// Selects `tool` and syncs cached style fields from its per-tool style slot.
    pub fn set_tool(&mut self, tool: ToolKind) {
        self.tool = tool;
        self.sync_from_tool_style(tool);
        if tool != ToolKind::Select {
            self.selected_ann = None;
            self.rotate_origin = None;
        }
    }

    /// Sets any arbitrary ARGB8888 color for `target` (syncing HSV, per-tool style, and selected shape/text).
    pub fn set_active_color_for(&mut self, target: ToolKind, color: u32) {
        let col = color | 0xFF00_0000;
        let (h, s, v) = toolbar::rgb_to_hsv(col);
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

    /// Updates HSV directly without hue snapping when `sat == 0` or `val == 0`.
    pub fn set_active_hsv_for(&mut self, target: ToolKind, hue: u16, sat: u8, val: u8) {
        self.color_hue = hue % 360;
        self.color_sat = sat;
        self.color_val = val;
        let col = toolbar::hsv_to_rgb(self.color_hue, sat, val) | 0xFF00_0000;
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

    /// Sets the per-tool size (stroke thickness, eraser radius, or text font size) and live-updates.
    pub fn set_tool_size(&mut self, tool: ToolKind, size: u8) {
        let (lo, hi) = tool.size_range();
        let clamped = size.clamp(lo, hi);
        self.tool_styles.get_mut(tool).size = clamped;
        match tool {
            ToolKind::Text => {
                self.text_font_size = clamped as u16;
                let tid_opt = self.editing_text_id.or_else(|| {
                    self.selected_ann
                        .and_then(|i| self.store.get(i))
                        .filter(|a| a.kind == ToolKind::Text)
                        .map(|a| a.extra_id)
                });
                if let Some(tid) = tid_opt {
                    if let Some(entry) = self.store.text_entry_mut(tid) {
                        entry.font_size = clamped as u16;
                    }
                    self.text_needs_raster = Some(tid);
                }
            }
            ToolKind::Eraser => {
                self.eraser_radius = clamped;
            }
            _ => {
                self.thickness = clamped;
                if let Some(sel_idx) = self.selected_ann {
                    if let Some(ann) = self.store.get_mut(sel_idx) {
                        if ann.kind == tool {
                            ann.thickness = clamped;
                        }
                    }
                }
            }
        }
    }

    /// Toggles double-headed arrow (`<--- --->`) mode for `ToolKind::Arrow` and any selected Arrow.
    pub fn set_arrow_double_head(&mut self, double_head: bool) {
        self.tool_styles.get_mut(ToolKind::Arrow).double_arrow = double_head;
        if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get_mut(sel_idx) {
                if ann.kind == ToolKind::Arrow {
                    ann.extra_id = u16::from(double_head);
                }
            }
        }
    }

    /// Sets stroke pattern (`Solid` / `Dashed` / `Dotted` / `DashDot`) for `target` and selected shape.
    pub fn set_stroke_style_for(&mut self, target: ToolKind, style: StrokeStyle) {
        self.stroke_style = style;
        if target.supports_stroke_style() {
            self.tool_styles.get_mut(target).stroke_style = style;
        }
        if let Some(sel_idx) = self.selected_ann {
            if let Some(ann) = self.store.get_mut(sel_idx) {
                if ann.kind.supports_stroke_style() {
                    ann.stroke_style = style;
                }
            }
        }
    }

    /// Sets caption position preset for `tool` and repositions any active/pending or attached caption.
    pub fn set_tool_text_pos(&mut self, tool: ToolKind, pos: TextPosition, bounds_w: u32, bounds_h: u32) {
        self.tool_styles.get_mut(tool).text_pos = pos;
        let max_x = (bounds_w as i32 - 8).max(8);
        let max_y = (bounds_h as i32 - 8).max(8);
        if let Some(src_ann) = self.caption_source_ann {
            if src_ann.kind == tool {
                if let Some((ax, ay, angle_mdeg, centered)) =
                    caption_anchor_for_shape_at(&src_ann, self.text_font_size, pos)
                {
                    let cx = ax.clamp(8, max_x);
                    let cy = ay.clamp(8, max_y);
                    if self.pending_caption_anchor.is_some() {
                        self.pending_caption_anchor = Some((cx, cy, angle_mdeg, centered));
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
                                    cx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                                    cy.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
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

    /// Cycles caption position (`TOP -> MID -> BOT -> STA/LFT -> END/RGT`) for the active shape caption.
    pub fn cycle_caption_position(&mut self, bounds_w: u32, bounds_h: u32) {
        if let Some(src_ann) = self.caption_source_ann {
            let next = self.tool_styles.get(src_ann.kind).text_pos.next();
            self.set_tool_text_pos(src_ann.kind, next, bounds_w, bounds_h);
        }
    }

    /// Nudges the currently edited Text annotation by `(dx, dy)` pixels (arrow keys or box drag).
    pub fn nudge_editing_text(&mut self, dx: i32, dy: i32, bounds_w: u32, bounds_h: u32) {
        if dx == 0 && dy == 0 {
            return;
        }
        let Some(tid) = self.editing_text_id else {
            return;
        };
        let Some(idx) = self
            .store
            .active()
            .iter()
            .rposition(|a| a.kind == ToolKind::Text && a.extra_id == tid)
        else {
            return;
        };
        let max_x = (bounds_w as i32 - 8).max(8);
        let max_y = (bounds_h as i32 - 8).max(8);
        if let Some(ann) = self.store.get_mut(idx) {
            let nx = (ann.p1.0 as i32 + dx).clamp(8, max_x) as i16;
            let ny = (ann.p1.1 as i32 + dy).clamp(8, max_y) as i16;
            ann.p1 = (nx, ny);
            ann.p2 = (nx, ny);
        }
        self.store.add_caption_screen_offset(tid, dx, dy);
    }

    /// Sets the Text tool's font family directly and re-rasterizes active/selected text.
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
                self.text_needs_raster = Some(tid);
            }
        }
    }

    /// Cycles font family (`Sans` -> `Serif` -> `Mono`).
    pub fn cycle_text_font(&mut self) {
        self.set_text_font_family(self.text_font_family.next());
    }

    /// Adjusts text font size via mouse wheel (`10..=96`).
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

    #[inline]
    #[must_use]
    pub const fn can_accept_text_input(&self) -> bool {
        self.editing_text_id.is_some() || self.pending_caption_anchor.is_some()
    }

    /// Appends UTF-8 text to the active Text annotation, or spawns a new attached caption at
    /// `pending_caption_anchor` immediately after drawing an Arrow/Dimension/Shape.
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

    pub fn handle_backspace(&mut self) {
        let Some(tid) = self.editing_text_id else {
            return;
        };
        if let Some(entry) = self.store.text_entry_mut(tid) {
            entry.text.pop();
            self.text_needs_raster = Some(tid);
        }
    }

    /// Bounding rectangle of the active text edit box (exact match with Screenshot mode).
    #[must_use]
    pub fn text_edit_box_rect(&self, tid: u16) -> Option<Rect> {
        let ann = self
            .store
            .active()
            .iter()
            .rev()
            .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)?;
        let (tw, th, centered) = self
            .store
            .text_entry(tid)
            .map_or((0u32, self.text_font_size as u32 + 4, false), |e| {
                (e.width, e.height.max(e.font_size as u32 + 4), e.centered)
            });
        let x0 = if centered {
            ann.p1.0 as i32 - (tw.max(24) as i32) / 2
        } else {
            ann.p1.0 as i32
        };
        let y0 = if centered {
            ann.p1.1 as i32 - (th as i32) / 2
        } else {
            ann.p1.1 as i32
        };
        Some(Rect::new(x0 - 4, y0 - 4, tw.max(24) + 12, th + 8))
    }

    /// Bounding rectangle of the floating Font/Pos/B/I/Color pill above the active text box.
    #[must_use]
    pub fn text_font_pill_rect(&self, tid: u16) -> Option<Rect> {
        let ann = self
            .store
            .active()
            .iter()
            .rev()
            .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)?;
        let (centered, th) = self
            .store
            .text_entry(tid)
            .map_or((false, 24i32), |e| (e.centered, e.height.max(e.font_size as u32) as i32));
        let pill_w: i32 = if self.caption_source_ann.is_some() { 200 } else { 168 };
        let x0 = if centered {
            (ann.p1.0 as i32 - pill_w / 2).max(4)
        } else {
            (ann.p1.0 as i32 - 4).max(4)
        };
        let y0 = if centered {
            (ann.p1.1 as i32 - th / 2 - 28).max(4)
        } else {
            (ann.p1.1 as i32 - 26).max(4)
        };
        Some(Rect::new(x0, y0, pill_w as u32, 20))
    }

    /// Starts a pointer interaction (floating text mini-bar click, text box drag, select/move/
    /// rotate/resize, partial erase, or new annotation stroke) at `(lx, ly)`.
    pub fn begin_pointer(
        &mut self,
        lx: i32,
        ly: i32,
        bounds_w: u32,
        bounds_h: u32,
    ) -> CanvasPointerOutcome {
        // 0. Check floating text mini-toolbar & edit box drag when actively typing text.
        if let Some(tid) = self.editing_text_id {
            if let Some(pill) = self.text_font_pill_rect(tid) {
                if pill.contains(lx, ly) {
                    if self.caption_source_ann.is_some() && text_pos_btn_rect(pill).contains(lx, ly) {
                        self.cycle_caption_position(bounds_w, bounds_h);
                    } else if text_bold_btn_rect(pill).contains(lx, ly) {
                        self.toggle_text_bold();
                    } else if text_italic_btn_rect(pill).contains(lx, ly) {
                        self.toggle_text_italic();
                    } else if text_color_btn_rect(pill).contains(lx, ly) {
                        return CanvasPointerOutcome::OpenTextColorPicker(lx, ly);
                    } else {
                        self.cycle_text_font();
                    }
                    return CanvasPointerOutcome::Handled;
                }
            }
            if let Some(edit_box) = self.text_edit_box_rect(tid) {
                if edit_box.contains(lx, ly) {
                    self.drag = CanvasDragMode::MovingEditingText {
                        last_x: lx,
                        last_y: ly,
                    };
                    self.drawing = true;
                    return CanvasPointerOutcome::Handled;
                }
            }
        }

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
                    if ann.kind.is_rotatable() && hit_test_rotate_handle(&obb, lx, ly) {
                        let pencil_pts = if ann.kind.is_freehand() {
                            self.store.pencil_points(ann.extra_id).to_vec()
                        } else {
                            Vec::new()
                        };
                        self.rotate_origin = Some(RotateOrigin {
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
                        self.drag = CanvasDragMode::Rotating {
                            idx: sel_idx,
                            start_angle_deg,
                        };
                        self.drawing = true;
                        return CanvasPointerOutcome::Handled;
                    }
                    if ann.kind.is_freehand() {
                        if let Some(handle) = hit_test_obb_handle(&obb, lx, ly) {
                            self.rotate_origin = None;
                            self.pencil_resize_origin =
                                self.store.pencil_points(ann.extra_id).to_vec();
                            self.drag = CanvasDragMode::ResizingPencil {
                                idx: sel_idx,
                                handle,
                                origin_obb: obb,
                            };
                            self.drawing = true;
                            return CanvasPointerOutcome::Handled;
                        }
                    } else if is_box_resizable(ann.kind) {
                        if let Some(handle) = hit_test_obb_handle(&obb, lx, ly) {
                            self.rotate_origin = None;
                            self.drag = CanvasDragMode::ResizingBox {
                                idx: sel_idx,
                                handle,
                                origin_obb: obb,
                            };
                            self.drawing = true;
                            return CanvasPointerOutcome::Handled;
                        }
                    } else if ann.kind != ToolKind::Text && ann.kind != ToolKind::Counter {
                        let d1 = (lx - ann.p1.0 as i32).abs().max((ly - ann.p1.1 as i32).abs());
                        let d2 = (lx - ann.p2.0 as i32).abs().max((ly - ann.p2.1 as i32).abs());
                        if d2 <= 10 {
                            self.rotate_origin = None;
                            self.drag = CanvasDragMode::EditingPoint {
                                idx: sel_idx,
                                is_p2: true,
                            };
                            self.drawing = true;
                            return CanvasPointerOutcome::Handled;
                        }
                        if d1 <= 10 {
                            self.rotate_origin = None;
                            self.drag = CanvasDragMode::EditingPoint {
                                idx: sel_idx,
                                is_p2: false,
                            };
                            self.drawing = true;
                            return CanvasPointerOutcome::Handled;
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
                        self.drag = CanvasDragMode::None;
                        return CanvasPointerOutcome::Handled;
                    }
                }
                self.drag = CanvasDragMode::Moving {
                    idx: hit_idx,
                    last_x: lx,
                    last_y: ly,
                };
                self.drawing = true;
                return CanvasPointerOutcome::Handled;
            }
            self.selected_ann = None;
            self.rotate_origin = None;
            self.drag = CanvasDragMode::None;
            self.drawing = false;
            return CanvasPointerOutcome::Handled;
        }

        if self.tool == ToolKind::Eraser {
            self.selected_ann = None;
            self.rotate_origin = None;
            self.erase_sweep(lx, ly, lx, ly);
            self.drag = CanvasDragMode::Erasing {
                last_x: lx,
                last_y: ly,
            };
            self.drawing = true;
            return CanvasPointerOutcome::Handled;
        }

        self.selected_ann = None;
        self.rotate_origin = None;
        match self.tool {
            ToolKind::Pencil | ToolKind::Marker | ToolKind::Blur => {
                let tool = self.tool;
                self.drawing = true;
                self.drag = CanvasDragMode::Drawing;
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
                self.drag = CanvasDragMode::None;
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
                self.drag = CanvasDragMode::None;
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
                self.drag = CanvasDragMode::Drawing;
                self.active_pencil_id = None;
                let extra_id = if tool == ToolKind::Arrow {
                    u16::from(self.tool_styles.get(ToolKind::Arrow).double_arrow)
                } else {
                    0
                };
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
                    extra_id,
                    rot_deg: 0,
                });
            }
        }
        CanvasPointerOutcome::Handled
    }

    /// Updates the in-progress stroke or Select/Rotate/Resize/Text-drag operation with full
    /// Screenshot parity (`Shift` locks `Line`/`Arrow`/`Dimension` to 45° and mouse rotation to 15°).
    pub fn move_pointer(
        &mut self,
        lx: i32,
        ly: i32,
        mods: Modifiers,
        bounds_w: u32,
        bounds_h: u32,
    ) -> bool {
        if !self.drawing {
            return false;
        }
        let p = (
            lx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            ly.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        );
        match self.drag {
            CanvasDragMode::Drawing => {
                if let Some(pid) = self.active_pencil_id {
                    self.store.append_pencil_point(pid, p);
                    if let Some(last) = self.store.last_active_mut() {
                        last.p2 = p;
                    }
                } else if let Some(last) = self.store.last_active_mut() {
                    let final_p = if mods.shift
                        && matches!(
                            last.kind,
                            ToolKind::Line | ToolKind::Arrow | ToolKind::Dimension
                        ) {
                        snap_angle_45(last.p1, p)
                    } else {
                        p
                    };
                    last.p2 = final_p;
                }
            }
            CanvasDragMode::Erasing { last_x, last_y } => {
                self.erase_sweep(last_x, last_y, lx, ly);
                self.drag = CanvasDragMode::Erasing {
                    last_x: lx,
                    last_y: ly,
                };
            }
            CanvasDragMode::Moving { idx, last_x, last_y } => {
                let dx = lx - last_x;
                let dy = ly - last_y;
                if dx != 0 || dy != 0 {
                    self.rotate_origin = None;
                    self.store.translate(idx, dx, dy);
                    self.drag = CanvasDragMode::Moving {
                        idx,
                        last_x: lx,
                        last_y: ly,
                    };
                }
            }
            CanvasDragMode::MovingEditingText { last_x, last_y } => {
                let dx = lx - last_x;
                let dy = ly - last_y;
                if dx != 0 || dy != 0 {
                    self.nudge_editing_text(dx, dy, bounds_w, bounds_h);
                    self.drag = CanvasDragMode::MovingEditingText {
                        last_x: lx,
                        last_y: ly,
                    };
                }
            }
            CanvasDragMode::EditingPoint { idx, is_p2 } => {
                if let Some(ann) = self.store.get_mut(idx) {
                    let anchor = if is_p2 { ann.p1 } else { ann.p2 };
                    let final_p = if mods.shift
                        && matches!(
                            ann.kind,
                            ToolKind::Line | ToolKind::Arrow | ToolKind::Dimension
                        ) {
                        snap_angle_45(anchor, p)
                    } else {
                        p
                    };
                    if is_p2 {
                        ann.p2 = final_p;
                    } else {
                        ann.p1 = final_p;
                    }
                }
                self.store.sync_captions_for_parent(idx);
            }
            CanvasDragMode::Rotating {
                idx,
                start_angle_deg,
            } => {
                if let Some(ref mut orig) = self.rotate_origin {
                    let cur_angle = atan2_deg(lx as f32 - orig.cx, ly as f32 - orig.cy);
                    let raw_delta = cur_angle - start_angle_deg;
                    let delta_deg = if mods.shift {
                        let target = round_i32((orig.base_rot_deg as f32 + raw_delta) / 15.0) * 15;
                        target - orig.base_rot_deg as i32
                    } else {
                        round_i32(raw_delta)
                    };
                    orig.deg = delta_deg.rem_euclid(360);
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
            CanvasDragMode::ResizingPencil {
                idx,
                handle,
                origin_obb,
            } => {
                let (local_x, local_y) = origin_obb.screen_to_local(lx, ly);
                let next_local = apply_obb_resize(origin_obb.local_rect, handle, local_x, local_y);
                self.store.scale_pencil_oriented(
                    idx,
                    &self.pencil_resize_origin,
                    origin_obb,
                    next_local,
                );
            }
            CanvasDragMode::ResizingBox {
                idx,
                handle,
                origin_obb,
            } => {
                let (local_x, local_y) = origin_obb.screen_to_local(lx, ly);
                let next_local = apply_obb_resize(origin_obb.local_rect, handle, local_x, local_y);
                self.store.resize_box_oriented(idx, origin_obb, next_local);
            }
            CanvasDragMode::None => return false,
        }
        true
    }

    /// Finishes the active stroke and arms `pending_caption_anchor` for immediate caption typing.
    pub fn end_pointer(&mut self) {
        let was_drawing = self.drag == CanvasDragMode::Drawing;
        self.drawing = false;
        self.drag = CanvasDragMode::None;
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

    /// Context-sensitive OS cursor matching Screenshot mode (resize handles, rotate knob, move,
    /// text mini-bar, and active tool cursors).
    #[must_use]
    pub fn cursor_kind_at(&self, lx: i32, ly: i32) -> CursorKind {
        match self.drag {
            CanvasDragMode::Rotating { .. } => return CursorKind::Hand,
            CanvasDragMode::Moving { .. } | CanvasDragMode::MovingEditingText { .. } => {
                return CursorKind::Move;
            }
            CanvasDragMode::ResizingBox { handle, .. }
            | CanvasDragMode::ResizingPencil { handle, .. } => return handle.cursor_kind(),
            CanvasDragMode::EditingPoint { .. } => return CursorKind::Crosshair,
            _ => {}
        }
        if let Some(tid) = self.editing_text_id {
            if let Some(pill) = self.text_font_pill_rect(tid) {
                if pill.contains(lx, ly) {
                    return CursorKind::Hand;
                }
            }
            if let Some(edit_box) = self.text_edit_box_rect(tid) {
                if edit_box.contains(lx, ly) {
                    return CursorKind::Move;
                }
            }
        }
        match self.tool {
            ToolKind::Select => {
                if let Some(sel_idx) = self.selected_ann {
                    if let Some(ann) = self.store.get(sel_idx) {
                        let obb = self.store.oriented_box(ann);
                        if ann.kind.is_rotatable() && hit_test_rotate_handle(&obb, lx, ly) {
                            return CursorKind::Hand;
                        }
                        if ann.kind.is_freehand() || is_box_resizable(ann.kind) {
                            if let Some(handle) = hit_test_obb_handle(&obb, lx, ly) {
                                return handle.cursor_kind();
                            }
                        } else if ann.kind != ToolKind::Text && ann.kind != ToolKind::Counter {
                            let d1 = (lx - ann.p1.0 as i32).abs().max((ly - ann.p1.1 as i32).abs());
                            let d2 = (lx - ann.p2.0 as i32).abs().max((ly - ann.p2.1 as i32).abs());
                            if d1 <= 10 || d2 <= 10 {
                                return CursorKind::Crosshair;
                            }
                        }
                    }
                }
                if self.store.hit_test(lx, ly).is_some() {
                    CursorKind::Move
                } else {
                    CursorKind::Arrow
                }
            }
            ToolKind::Pencil => CursorKind::Pencil,
            ToolKind::Marker | ToolKind::Blur => CursorKind::Highlighter,
            ToolKind::Eraser => CursorKind::Eraser,
            ToolKind::Text => CursorKind::IBeam,
            _ => CursorKind::Crosshair,
        }
    }

    /// Maps Screenshot's default single-key tool shortcuts (when not typing text and `Ctrl` is off).
    /// Returns `true` if `key` switched the active tool.
    pub fn apply_tool_shortcut(&mut self, key: KeyCode, mods: Modifiers) -> bool {
        if mods.ctrl || self.can_accept_text_input() {
            return false;
        }
        let target = match (key, mods.shift) {
            (KeyCode::KeyV, false) => Some(ToolKind::Select),
            (KeyCode::KeyP, false) => Some(ToolKind::Pencil),
            (KeyCode::KeyL, false) => Some(ToolKind::Line),
            (KeyCode::KeyA, false) => Some(ToolKind::Arrow),
            (KeyCode::KeyD, false) => Some(ToolKind::Dimension),
            (KeyCode::KeyM, false) => Some(ToolKind::Marker),
            (KeyCode::KeyR, false) if self.selected_ann.is_none() => Some(ToolKind::RectOutline),
            (KeyCode::KeyR, true) if self.selected_ann.is_none() => Some(ToolKind::RectFilled),
            (KeyCode::KeyC, false) => Some(ToolKind::Circle),
            (KeyCode::KeyC, true) => Some(ToolKind::CircleFilled),
            (KeyCode::KeyN, false) => Some(ToolKind::Counter),
            (KeyCode::KeyX, false) => Some(ToolKind::Pixelate),
            (KeyCode::KeyB, true) => Some(ToolKind::Blur),
            (KeyCode::KeyT, false) => Some(ToolKind::Text),
            (KeyCode::KeyE, false) => Some(ToolKind::Eraser),
            _ => None,
        };
        if let Some(t) = target {
            self.set_tool(t);
            return true;
        }
        false
    }

    /// Adjusts stroke thickness (`1–24 px`), eraser radius (`6–48 px`), or Text size (`10–96 px`).
    pub fn handle_mouse_wheel(&mut self, delta: i32) {
        if delta == 0 {
            return;
        }
        let step: i32 = if delta > 0 { 1 } else { -1 };
        if self.editing_text_id.is_some() || self.tool == ToolKind::Text {
            self.adjust_text_size(delta);
        } else if self.tool == ToolKind::Eraser {
            let next = (self.eraser_radius as i32 + step * 3).clamp(6, 48) as u8;
            self.set_tool_size(ToolKind::Eraser, next);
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
            let next = (self.thickness as i32 + step).clamp(1, 24) as u8;
            self.set_tool_size(self.tool, next);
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
            self.rotate_origin = Some(RotateOrigin {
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

    pub fn delete_selected(&mut self) -> bool {
        let Some(sel_idx) = self.selected_ann.take() else {
            return false;
        };
        self.rotate_origin = None;
        self.store.remove_at(sel_idx).is_some()
    }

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

    pub fn undo(&mut self) {
        self.end_pointer();
        self.finish_text_edit();
        self.selected_ann = None;
        self.rotate_origin = None;
        let _ = self.store.undo();
    }

    pub fn redo(&mut self) {
        self.end_pointer();
        self.finish_text_edit();
        self.selected_ann = None;
        self.rotate_origin = None;
        let _ = self.store.redo();
    }

    pub fn clear(&mut self) {
        self.end_pointer();
        self.finish_text_edit();
        self.selected_ann = None;
        self.rotate_origin = None;
        self.counter_next = 1;
        self.store = AnnotationStore::new();
    }

    #[inline]
    #[must_use]
    pub fn has_privacy_filters(&self) -> bool {
        self.store
            .active()
            .iter()
            .any(|a| matches!(a.kind, ToolKind::Pixelate | ToolKind::Blur))
    }

    /// Renders Screenshot's floating text-edit frame, clickable mini-toolbar
    /// (`SANS 24PX | POS | B | I | Color`), and high-contrast I-beam caret onto `scratch`.
    pub fn render_editing_text_ui(&self, scratch: &mut [u32], band: Rect) {
        let Some(tid) = self.editing_text_id else {
            return;
        };
        render_text_edit_ui(
            scratch,
            band,
            &self.store,
            tid,
            self.caption_source_ann,
            &self.tool_styles,
            self.text_font_size,
            self.text_font_family,
            self.text_bold,
            self.text_italic,
        );
    }

    /// Renders oriented selection outline + 8 grab handles + rotation knob + linear endpoints.
    pub fn render_selection_chrome(&self, scratch: &mut [u32], band: Rect) {
        let Some(sel_idx) = self.selected_ann else {
            return;
        };
        let Some(ann) = self.store.get(sel_idx) else {
            return;
        };
        let obb = self.store.oriented_box(ann);
        let is_box = ann.kind.is_freehand() || is_box_resizable(ann.kind);
        draw_oriented_selection_box(scratch, band, &obb, is_box, ann.kind.is_rotatable());
        if !is_box && ann.kind != ToolKind::Text && ann.kind != ToolKind::Counter {
            for pt in [ann.p1, ann.p2] {
                draw_circle_fill_aa(scratch, band, pt.0 as f32, pt.1 as f32, 5.0, theme::WHITE);
                draw_circle_ring_aa(
                    scratch,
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

/// Computes the floating Font/Pos/B/I/Color pill rectangle above text annotation `tid`.
#[must_use]
pub fn text_font_pill_rect_for(
    store: &AnnotationStore,
    tid: u16,
    has_caption_source: bool,
) -> Option<Rect> {
    let ann = store
        .active()
        .iter()
        .rev()
        .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)?;
    let (centered, th) = store
        .text_entry(tid)
        .map_or((false, 24i32), |e| (e.centered, e.height.max(e.font_size as u32) as i32));
    let pill_w: i32 = if has_caption_source { 200 } else { 168 };
    let x0 = if centered {
        (ann.p1.0 as i32 - pill_w / 2).max(4)
    } else {
        (ann.p1.0 as i32 - 4).max(4)
    };
    let y0 = if centered {
        (ann.p1.1 as i32 - th / 2 - 28).max(4)
    } else {
        (ann.p1.1 as i32 - 26).max(4)
    };
    Some(Rect::new(x0, y0, pill_w as u32, 20))
}

/// Shared floating text-edit frame, clickable mini-toolbar (`SANS 24PX | POS | B | I | Color`),
/// and high-contrast I-beam caret renderer used by BOTH Screenshot (`compositor.rs`) and Record (`DrawCanvas`).
#[allow(clippy::too_many_arguments)]
pub fn render_text_edit_ui(
    scratch: &mut [u32],
    band: Rect,
    store: &AnnotationStore,
    tid: u16,
    caption_source_ann: Option<Annotation>,
    tool_styles: &ToolStyleMap,
    fallback_font_size: u16,
    fallback_font_family: FontFamily,
    fallback_bold: bool,
    fallback_italic: bool,
) {
    let Some(ann) = store
        .active()
        .iter()
        .rev()
        .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)
    else {
        return;
    };
    let (tw, th, font_size, font_family, bold, italic, centered, angle_mdeg) = store
        .text_entry(tid)
        .map(|e| {
            (
                e.width,
                e.height.max(e.font_size as u32 + 4),
                e.font_size,
                e.font_family,
                e.bold,
                e.italic,
                e.centered,
                e.angle_mdeg,
            )
        })
        .unwrap_or((
            0,
            22,
            fallback_font_size,
            fallback_font_family,
            fallback_bold,
            fallback_italic,
            false,
            0,
        ));

    let x0 = if centered {
        ann.p1.0 as i32 - (tw.max(24) as i32) / 2
    } else {
        ann.p1.0 as i32
    };
    let y0 = if centered {
        ann.p1.1 as i32 - (th as i32) / 2
    } else {
        ann.p1.1 as i32
    };
    let edit_box = Rect::new(x0 - 4, y0 - 4, tw.max(24) + 12, th + 8);
    if angle_mdeg == 0 && edit_box.intersect(band).is_some() {
        fill_rounded_rect_clipped(scratch, band, edit_box, 4, 0x8818_1A1F);
        stroke_rounded_rect_clipped(scratch, band, edit_box, 4, 0xCCEA_580C);
    }

    if let Some(pill) = text_font_pill_rect_for(store, tid, caption_source_ann.is_some()) {
        if pill.intersect(band).is_some() {
            fill_rounded_rect_clipped(scratch, band, pill, 5, theme::SURFACE_BG);
            stroke_rounded_rect_clipped(scratch, band, pill, 5, theme::SURFACE_BORDER);
            let mut label = [b' '; 20];
            let fam = font_family.as_ascii();
            let mut n = 0usize;
            for &b in fam {
                label[n] = b;
                n += 1;
            }
            label[n] = b' ';
            n += 1;
            let mut sb = [0u8; 20];
            for &b in format_u64(font_size as u64, &mut sb) {
                label[n] = b;
                n += 1;
            }
            label[n] = b'P';
            label[n + 1] = b'X';
            n += 2;
            toolbar::draw_ascii_5x7(
                scratch,
                band,
                pill.x + 7,
                pill.y + 6,
                &label[..n],
                theme::WHITE,
            );

            if let Some(src_ann) = caption_source_ann {
                let p_rect = text_pos_btn_rect(pill);
                let pos = tool_styles.get(src_ann.kind).text_pos;
                let lbl = pos.short_label(src_ann.kind.is_linear_caption());
                fill_rounded_rect_clipped(scratch, band, p_rect, 4, theme::ACTIVE_TINT);
                toolbar::draw_ascii_5x7(
                    scratch,
                    band,
                    p_rect.x + 5,
                    p_rect.y + 4,
                    lbl,
                    theme::ACCENT_ORANGE,
                );
            }

            let b_rect = text_bold_btn_rect(pill);
            if bold {
                fill_rounded_rect_clipped(scratch, band, b_rect, 4, theme::ACTIVE_TINT);
            }
            toolbar::draw_ascii_5x7(
                scratch,
                band,
                b_rect.x + 6,
                b_rect.y + 4,
                b"B",
                if bold {
                    theme::ACCENT_ORANGE
                } else {
                    theme::ICON_DEFAULT
                },
            );

            let i_rect = text_italic_btn_rect(pill);
            if italic {
                fill_rounded_rect_clipped(scratch, band, i_rect, 4, theme::ACTIVE_TINT);
            }
            toolbar::draw_ascii_5x7(
                scratch,
                band,
                i_rect.x + 6,
                i_rect.y + 4,
                b"I",
                if italic {
                    theme::ACCENT_ORANGE
                } else {
                    theme::ICON_DEFAULT
                },
            );

            let c_rect = text_color_btn_rect(pill);
            let cx = c_rect.x as f32 + (c_rect.w as f32) * 0.5;
            let cy = c_rect.y as f32 + (c_rect.h as f32) * 0.5;
            draw_circle_fill_aa(scratch, band, cx, cy, 5.0, ann.color | 0xFF00_0000);
            draw_circle_ring_aa(scratch, band, cx, cy, 5.8, 0.7, theme::WHITE);
        }
    }

    let caret_x = x0 + (tw as i32) + if tw > 0 { 2 } else { 1 };
    let caret_y0 = y0;
    let caret_y1 = y0 + (th as i32) - 1;
    for y in caret_y0..=caret_y1 {
        put_blend(scratch, band, caret_x, y, theme::ACCENT_ORANGE);
        put_blend(scratch, band, caret_x + 1, y, theme::WHITE);
    }
    for dx in -2..=3 {
        put_blend(scratch, band, caret_x + dx, caret_y0, theme::ACCENT_ORANGE);
        put_blend(scratch, band, caret_x + dx, caret_y1, theme::ACCENT_ORANGE);
    }
}
