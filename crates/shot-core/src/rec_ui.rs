//! Recording state machine, frame-pacing timer, and Floating Mini Control Bar (`record.md` 1A).
//!
//! Pure `#![no_std]` + `alloc`, zero OS dependencies.

use core::ops::{Deref, DerefMut};

use crate::annotation::{StrokeStyle, TextPosition, ToolKind};
use crate::canvas::{CanvasPointerOutcome, DrawCanvas};
use crate::mouse_fx::{CursorShape, MouseFxConfig, LARGE_CURSOR_COLORS};
use crate::raster::{
    draw_capsule_aa, draw_circle_fill_aa, draw_circle_ring_aa, draw_rounded_rect_fill_aa,
    draw_rounded_rect_stroke_aa, render_annotations_band, render_annotations_band_if,
    render_filters_onto_transparent_overlay,
};
use crate::state::Modifiers;
use crate::toolbar::{self, draw_ascii_5x7, ColorPickerHit, COLOR_POPUP_W};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveColorDrag {
    None,
    Sv,
    Hue,
    Size,
}

/// Live on-screen annotation state active during screen recording.
///
/// Embeds [`DrawCanvas`] (shared 1:1 with Screenshot mode) via `Deref`/`DerefMut` and only adds
/// recording-specific toggle & color-picker popup state.
#[derive(Clone, Debug)]
pub struct LiveDrawState {
    pub enabled: bool,
    pub color_idx: u8,
    pub color_picker_open: bool,
    pub popup_color_pos: Option<(i32, i32)>,
    pub popup_tool: ToolKind,
    pub color_drag: LiveColorDrag,
    pub canvas: DrawCanvas,
}

impl Deref for LiveDrawState {
    type Target = DrawCanvas;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.canvas
    }
}

impl DerefMut for LiveDrawState {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.canvas
    }
}

impl PartialEq for LiveDrawState {
    fn eq(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && self.color_idx == other.color_idx
            && self.canvas == other.canvas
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
            color_idx: 0,
            color_picker_open: false,
            popup_color_pos: None,
            popup_tool: ToolKind::Pencil,
            color_drag: LiveColorDrag::None,
            canvas: DrawCanvas::new(),
        }
    }

    #[inline]
    fn style_target_tool(&self) -> ToolKind {
        if self.popup_color_pos.is_some() {
            return self.popup_tool;
        }
        self.canvas.active_style_tool().unwrap_or(self.canvas.tool)
    }

    /// Sets any arbitrary ARGB8888 color (syncing HSV sliders, per-tool style, and selected shape/text).
    pub fn set_active_color(&mut self, color: u32) {
        let target = self.style_target_tool();
        self.canvas.set_active_color_for(target, color);
    }

    /// Updates active color directly from HSV `(h, s, v)` while dragging the picker.
    pub fn set_active_hsv(&mut self, h: u16, s: u8, v: u8) {
        let target = self.style_target_tool();
        self.canvas.set_active_hsv_for(target, h, s, v);
    }

    pub fn set_tool_stroke_style(&mut self, tool: ToolKind, style: StrokeStyle) {
        self.canvas.set_stroke_style_for(tool, style);
    }

    pub fn set_tool_text_pos(&mut self, tool: ToolKind, pos: TextPosition) {
        self.canvas
            .set_tool_text_pos(tool, pos, u16::MAX as u32, u16::MAX as u32);
    }

    pub fn nudge_editing_text(&mut self, dx: i32, dy: i32) {
        self.canvas
            .nudge_editing_text(dx, dy, u16::MAX as u32, u16::MAX as u32);
    }

    pub fn set_tool(&mut self, tool: ToolKind) {
        if tool != ToolKind::Text {
            self.canvas.finish_text_edit();
        }
        let next = if self.canvas.tool == tool && tool != ToolKind::Select {
            ToolKind::Select
        } else {
            tool
        };
        self.canvas.set_tool(next);
        if next == ToolKind::Select {
            self.color_picker_open = false;
            self.popup_color_pos = None;
            self.color_drag = LiveColorDrag::None;
        }
    }

    pub fn cycle_tool(&mut self) {
        let pos = LIVE_DRAW_TOOLS
            .iter()
            .position(|&t| t == self.canvas.tool)
            .unwrap_or(0);
        let next = LIVE_DRAW_TOOLS[(pos + 1) % LIVE_DRAW_TOOLS.len()];
        self.canvas.finish_text_edit();
        self.canvas.set_tool(next);
        if next == ToolKind::Select {
            self.color_picker_open = false;
            self.popup_color_pos = None;
            self.color_drag = LiveColorDrag::None;
        }
    }

    pub fn set_color_idx(&mut self, idx: u8) {
        self.color_idx = idx % (LIVE_DRAW_COLORS.len() as u8);
        let col = LIVE_DRAW_COLORS[self.color_idx as usize];
        self.set_active_color(col);
    }

    fn open_popup_color_for(
        &mut self,
        target: ToolKind,
        lx: i32,
        ly: i32,
        region_w: u32,
        region_h: u32,
    ) {
        self.popup_tool = target;
        self.canvas.sync_from_tool_style(target);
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
        let Some(target) = self.canvas.active_style_tool() else {
            return false;
        };
        self.open_popup_color_for(target, lx, ly, region_w, region_h);
        true
    }

    fn apply_picker_hit(
        &mut self,
        tool: ToolKind,
        hit: Option<ColorPickerHit>,
        close_embedded: bool,
    ) -> bool {
        match hit {
            Some(ColorPickerHit::SvSquare { s, v }) => {
                self.set_active_hsv(self.canvas.color_hue, s, v);
                self.color_drag = LiveColorDrag::Sv;
                true
            }
            Some(ColorPickerHit::HueSlider { h }) => {
                self.set_active_hsv(h, self.canvas.color_sat, self.canvas.color_val);
                self.color_drag = LiveColorDrag::Hue;
                true
            }
            Some(ColorPickerHit::Preset(col)) => {
                self.set_active_color(col);
                true
            }
            Some(ColorPickerHit::SizeSlider { size }) => {
                self.canvas.set_tool_size(tool, size);
                self.color_drag = LiveColorDrag::Size;
                true
            }
            Some(ColorPickerHit::SizeStep(dir)) => {
                let cur = self.canvas.tool_styles.get(tool).size as i32;
                let step = tool.size_step() as i32 * (dir as i32);
                let next = (cur + step).clamp(1, 255) as u8;
                self.canvas.set_tool_size(tool, next);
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
            Some(ColorPickerHit::DoubleArrow(dbl)) => {
                self.canvas.set_arrow_double_head(dbl);
                true
            }
            Some(ColorPickerHit::FontFamily(fam)) => {
                self.canvas.set_text_font_family(fam);
                true
            }
            Some(ColorPickerHit::ToggleBold) => {
                self.canvas.toggle_text_bold();
                true
            }
            Some(ColorPickerHit::ToggleItalic) => {
                self.canvas.toggle_text_italic();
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
                self.set_active_hsv(self.canvas.color_hue, s, v);
                true
            }
            LiveColorDrag::Hue => {
                let h = toolbar::color_picker_hue_from_pos_for_tool(cy, ly, ptool);
                self.set_active_hsv(h, self.canvas.color_sat, self.canvas.color_val);
                true
            }
            LiveColorDrag::Size => {
                let sz = toolbar::color_picker_size_from_pos(cx, lx, ptool);
                self.canvas.set_tool_size(ptool, sz);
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

    /// Starts a live stroke, text mini-toolbar click, or Select/Move/Rotate/Resize drag.
    pub fn begin_stroke_in(&mut self, lx: i32, ly: i32, region_w: u32, region_h: u32) {
        if let CanvasPointerOutcome::OpenTextColorPicker(px, py) =
            self.canvas.begin_pointer(lx, ly, region_w, region_h)
        {
            self.open_popup_color_for(ToolKind::Text, px, py, region_w, region_h);
        }
    }

    /// Starts a live stroke with unbounded region clamp (convenience wrapper).
    pub fn begin_stroke(&mut self, lx: i32, ly: i32) {
        self.begin_stroke_in(lx, ly, u16::MAX as u32, u16::MAX as u32);
    }

    /// Updates the in-progress live stroke/drag with Screenshot-identical `Shift` snapping.
    pub fn update_stroke_with_mods(
        &mut self,
        lx: i32,
        ly: i32,
        mods: Modifiers,
        region_w: u32,
        region_h: u32,
    ) {
        let _ = self.canvas.move_pointer(lx, ly, mods, region_w, region_h);
    }

    /// Updates the in-progress live stroke without modifier keys.
    pub fn update_stroke(&mut self, lx: i32, ly: i32) {
        self.update_stroke_with_mods(lx, ly, Modifiers::default(), u16::MAX as u32, u16::MAX as u32);
    }

    /// Finishes the active stroke and arms `pending_caption_anchor`.
    pub fn end_stroke(&mut self) {
        self.canvas.end_pointer();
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

    /// Shared screen-only chrome (floating Text Edit mini-toolbar + OBB selection handles +
    /// right-click floating HSV Color Picker) rendered on top of live overlays.
    fn render_overlay_chrome(&self, pixels: &mut [u32], band: Rect) {
        self.canvas.render_editing_text_ui(pixels, band);
        self.canvas.render_selection_chrome(pixels, band);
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

    /// Renders live preview onto a true 32-bit ARGB composited overlay when no desktop background
    /// snapshot is available.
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
        self.render_overlay_chrome(pixels, band);
    }

    /// Renders live preview onto a per-pixel alpha transparent overlay (`hwnd_draw` on Windows,
    /// `X11LiveOverlay` on Linux X11). When `bg_pixels` (`w × h` real desktop pixels) is provided,
    /// `Pixelate` and `Blur` execute the exact Screenshot algorithms directly on screen.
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
        self.render_overlay_chrome(pixels, band);
    }

    /// Renders live preview onto a color-keyed transparent overlay (legacy fallback).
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
        self.render_overlay_chrome(pixels, band);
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

    /// Returns `true` when the Large Cursor mouse FX should be displayed.
    ///
    /// Priority order:
    /// 1. Active drawing tools (`live_draw.enabled && tool != ToolKind::Select`) — highest priority
    /// 2. Large Cursor FX (`mouse_fx.large_cursor`)
    /// 3. `Select` pointer mode (`ToolKind::Select`) — lower priority than Large Cursor FX
    #[inline]
    #[must_use]
    pub const fn effective_large_cursor(&self) -> bool {
        self.mouse_fx.large_cursor
            && !(self.live_draw.enabled
                && !matches!(self.live_draw.canvas.tool, ToolKind::Select))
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
        let ph = toolbar::color_popup_height(self.live_draw.canvas.tool);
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
                let ph = toolbar::color_popup_height(self.live_draw.canvas.tool) as u32;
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
            let (bg, fg, border_col) = if tool == ToolKind::Select {
                const COL_SELECT_ACCENT: u32 = 0xFF38_BDF8;
                const COL_SELECT_TINT: u32 = 0x3838_BDF8;
                let bg = if active {
                    COL_SELECT_TINT
                } else if state.hovered == Some(hit) {
                    COL_PILL_HOVER
                } else {
                    COL_PILL_BG
                };
                let fg = if active {
                    COL_SELECT_ACCENT
                } else if state.hovered == Some(hit) {
                    theme::WHITE
                } else {
                    0xFFD1_D5DB
                };
                (bg, fg, COL_SELECT_ACCENT)
            } else if tool.has_color() {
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
                draw_rounded_rect_stroke_aa(buf, band, bx, by, 19.0, 22.0, 5.0, 0.85, border_col);
            }
            if i == 0 {
                // Visual separator isolating the explicit Select mode button from drawing tools.
                draw_capsule_aa(buf, band, bx + 20.0, by + 3.0, bx + 20.0, by + 19.0, 0.45, theme::SURFACE_BORDER);
            }
            match tool {
                ToolKind::Select => {
                    // Crisp, bold pointer-arrow icon (explicit Select mode indicator).
                    draw_capsule_aa(buf, band, cx - 3.6, cy - 6.0, cx - 3.6, cy + 4.8, 1.0, fg);
                    draw_capsule_aa(buf, band, cx - 3.6, cy - 6.0, cx + 4.8, cy + 1.0, 1.0, fg);
                    draw_capsule_aa(buf, band, cx - 3.6, cy + 4.8, cx - 0.4, cy + 1.8, 0.95, fg);
                    draw_capsule_aa(buf, band, cx - 0.4, cy + 1.8, cx + 4.8, cy + 1.0, 0.95, fg);
                    draw_capsule_aa(buf, band, cx - 1.5, cy - 2.0, cx + 0.5, cy + 0.5, 1.35, fg);
                    draw_capsule_aa(buf, band, cx + 0.4, cy + 2.0, cx + 3.0, cy + 6.0, 1.05, fg);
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

        // Row B: Active Select badge or Color Swatch pill + UNDO / REDO / CLR
        let row_b = dy + 28.0;
        let cp_open = state.live_draw.color_picker_open;
        let plain_select = state.live_draw.active_style_tool().is_none();
        let cp_bg = if plain_select {
            0x2838_BDF8
        } else if cp_open {
            theme::ACTIVE_TINT
        } else if state.hovered == Some(RecBarHit::ToggleDrawColorPicker) {
            COL_PILL_HOVER
        } else {
            COL_PILL_BG
        };
        draw_rounded_rect_fill_aa(buf, band, 11.0, row_b, 105.0, 20.0, 5.0, cp_bg);
        if plain_select {
            draw_rounded_rect_stroke_aa(buf, band, 11.0, row_b, 105.0, 20.0, 5.0, 0.65, 0xFF38_BDF8);
            draw_circle_fill_aa(buf, band, 23.0, row_b + 10.0, 3.8, 0xFF38_BDF8);
            draw_ascii_5x7(buf, band, 34, (row_b as i32) + 7, b"SELECT", 0xFF38_BDF8);
        } else {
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
        }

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
