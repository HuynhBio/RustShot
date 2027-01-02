//! Flat vector annotation storage with zero-bitmap Undo/Redo (Phase 3).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::math::{
    ceil_i32 as ceil_f32_i32, floor_i32 as floor_f32_i32, round_i32 as round_f32_i32, sin_cos_deg,
    sqrt_f32 as sqrt_approx,
};
use crate::{Rect, ResizeHandle};

/// Preset text/caption position relative to a drawn shape (`Arrow`, `Line`, `Dimension`,
/// `RectOutline`, `RectFilled`, `Circle`, `CircleFilled`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextPosition {
    #[default]
    Top = 0,
    Center = 1,
    Bottom = 2,
    /// Near `p1` for linear tools (`Arrow`/`Line`/`Dimension`), or Left side for closed shapes.
    Start = 3,
    /// Near `p2` for linear tools (`Arrow`/`Line`/`Dimension`), or Right side for closed shapes.
    End = 4,
}

impl TextPosition {
    pub const ALL: [Self; 5] = [Self::Top, Self::Center, Self::Bottom, Self::Start, Self::End];

    #[inline]
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Top => Self::Center,
            Self::Center => Self::Bottom,
            Self::Bottom => Self::Start,
            Self::Start => Self::End,
            Self::End => Self::Top,
        }
    }

    #[inline]
    #[must_use]
    pub const fn short_label(self, is_linear: bool) -> &'static [u8] {
        match (self, is_linear) {
            (Self::Top, _) => b"TOP",
            (Self::Center, _) => b"MID",
            (Self::Bottom, _) => b"BOT",
            (Self::Start, true) => b"STA",
            (Self::Start, false) => b"LFT",
            (Self::End, true) => b"END",
            (Self::End, false) => b"RGT",
        }
    }
}

/// Stroke pattern for line/outline annotation tools (`Solid`, `Dashed`, `Dotted`, `DashDot`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StrokeStyle {
    #[default]
    Solid = 0,
    Dashed = 1,
    Dotted = 2,
    DashDot = 3,
}

impl StrokeStyle {
    pub const ALL: [Self; 4] = [Self::Solid, Self::Dashed, Self::Dotted, Self::DashDot];

    #[inline]
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Solid => Self::Dashed,
            Self::Dashed => Self::Dotted,
            Self::Dotted => Self::DashDot,
            Self::DashDot => Self::Solid,
        }
    }
}

/// Supported annotation tool kinds (matches `rustshot.md` Section 5.2).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Select = 0,
    Pencil = 1,
    Line = 2,
    Arrow = 3,
    Dimension = 4,
    Marker = 5,
    RectOutline = 6,
    RectFilled = 7,
    Circle = 8,
    CircleFilled = 9,
    Pixelate = 10,
    Blur = 11,
    Counter = 12,
    Text = 13,
    Eraser = 14,
}

impl ToolKind {
    pub const COUNT: usize = 15;

    /// Returns `true` for freehand polyline stroke tools (`Pencil`, `Marker`, and `Blur` brush).
    #[inline]
    #[must_use]
    pub const fn is_freehand(self) -> bool {
        matches!(self, Self::Pencil | Self::Marker | Self::Blur)
    }

    /// Returns `true` for annotation shapes that support interactive OBB rotation.
    #[inline]
    #[must_use]
    pub const fn is_rotatable(self) -> bool {
        matches!(
            self,
            Self::Pencil
                | Self::Marker
                | Self::Blur
                | Self::RectOutline
                | Self::RectFilled
                | Self::Circle
                | Self::CircleFilled
                | Self::Line
                | Self::Arrow
                | Self::Dimension
        )
    }

    /// Returns `true` for tools that have an independent user-selectable color.
    #[inline]
    #[must_use]
    pub const fn has_color(self) -> bool {
        matches!(
            self,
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
                | Self::Text
        )
    }

    /// Returns `true` for tools that have an adjustable size (thickness, font size, or radius).
    #[inline]
    #[must_use]
    pub const fn has_size(self) -> bool {
        !matches!(self, Self::Select)
    }

    /// Returns `true` for tools that support Solid / Dashed / Dotted / DashDot stroke styles.
    #[inline]
    #[must_use]
    pub const fn supports_stroke_style(self) -> bool {
        matches!(
            self,
            Self::Pencil
                | Self::Line
                | Self::Arrow
                | Self::Dimension
                | Self::RectOutline
                | Self::Circle
        )
    }

    /// Returns `true` for shapes that support instant post-draw text captions & position presets.
    #[inline]
    #[must_use]
    pub const fn supports_caption(self) -> bool {
        matches!(
            self,
            Self::Arrow
                | Self::Dimension
                | Self::Line
                | Self::RectOutline
                | Self::RectFilled
                | Self::Circle
                | Self::CircleFilled
        )
    }

    /// Returns `true` for linear caption shapes (`Arrow`, `Dimension`, `Line`).
    #[inline]
    #[must_use]
    pub const fn is_linear_caption(self) -> bool {
        matches!(self, Self::Arrow | Self::Dimension | Self::Line)
    }

    /// Returns `(min_size, max_size)` for this tool's size control.
    #[inline]
    #[must_use]
    pub const fn size_range(self) -> (u8, u8) {
        match self {
            Self::Text => (10, 96),
            Self::Eraser => (4, 48),
            Self::Pixelate => (1, 16),
            _ => (1, 24),
        }
    }

    /// Returns the increment/decrement step when clicking `[-]` / `[+]` or scrolling.
    #[inline]
    #[must_use]
    pub const fn size_step(self) -> u8 {
        match self {
            Self::Text | Self::Eraser => 2,
            _ => 1,
        }
    }
}

/// Per-tool independent style configuration (color, size, stroke pattern, and text typography).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolStyle {
    /// ARGB8888 color (opaque).
    pub color: u32,
    /// Stroke thickness (`1..=24`), font size (`10..=96` for `Text`), blur/pixelate level (`1..=16`),
    /// or eraser radius (`4..=48`).
    pub size: u8,
    pub stroke_style: StrokeStyle,
    pub text_pos: TextPosition,
    pub font_family: FontFamily,
    pub bold: bool,
    pub italic: bool,
    /// When `true` on `ToolKind::Arrow`, draws arrowheads on both ends (`<--- --->`).
    pub double_arrow: bool,
}

impl ToolStyle {
    #[must_use]
    pub const fn default_for(tool: ToolKind, default_font: FontFamily) -> Self {
        let color = match tool {
            ToolKind::Pencil | ToolKind::RectFilled | ToolKind::Select => 0xFFEA_580C, // Rust Orange
            ToolKind::Line | ToolKind::Arrow | ToolKind::RectOutline | ToolKind::Counter | ToolKind::Text => {
                0xFFEF_4444 // Crimson Red
            }
            ToolKind::Dimension | ToolKind::CircleFilled => 0xFF3B_82F6, // Sky Blue
            ToolKind::Marker => 0xFFEA_B308,                              // Highlighter Yellow
            ToolKind::Circle => 0xFF22_C55E,                              // Emerald Green
            ToolKind::Pixelate | ToolKind::Blur | ToolKind::Eraser => 0xFF9C_A3AF,
        };
        let size = match tool {
            ToolKind::Text => 24,
            ToolKind::Eraser => 14,
            ToolKind::Pixelate | ToolKind::Blur => 6,
            ToolKind::Marker => 4,
            ToolKind::Dimension => 2,
            _ => 3,
        };
        let text_pos = match tool {
            ToolKind::RectFilled | ToolKind::CircleFilled => TextPosition::Center,
            _ => TextPosition::Top,
        };
        Self {
            color,
            size,
            stroke_style: StrokeStyle::Solid,
            text_pos,
            font_family: default_font,
            bold: false,
            italic: false,
            double_arrow: false,
        }
    }
}

/// Fixed-size zero-allocation map storing an independent [`ToolStyle`] for every [`ToolKind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolStyleMap {
    styles: [ToolStyle; ToolKind::COUNT],
}

impl Default for ToolStyleMap {
    fn default() -> Self {
        Self::new(FontFamily::Sans)
    }
}

impl ToolStyleMap {
    #[must_use]
    pub const fn new(default_font: FontFamily) -> Self {
        Self {
            styles: [
                ToolStyle::default_for(ToolKind::Select, default_font),
                ToolStyle::default_for(ToolKind::Pencil, default_font),
                ToolStyle::default_for(ToolKind::Line, default_font),
                ToolStyle::default_for(ToolKind::Arrow, default_font),
                ToolStyle::default_for(ToolKind::Dimension, default_font),
                ToolStyle::default_for(ToolKind::Marker, default_font),
                ToolStyle::default_for(ToolKind::RectOutline, default_font),
                ToolStyle::default_for(ToolKind::RectFilled, default_font),
                ToolStyle::default_for(ToolKind::Circle, default_font),
                ToolStyle::default_for(ToolKind::CircleFilled, default_font),
                ToolStyle::default_for(ToolKind::Pixelate, default_font),
                ToolStyle::default_for(ToolKind::Blur, default_font),
                ToolStyle::default_for(ToolKind::Counter, default_font),
                ToolStyle::default_for(ToolKind::Text, default_font),
                ToolStyle::default_for(ToolKind::Eraser, default_font),
            ],
        }
    }

    #[inline]
    #[must_use]
    pub const fn get(&self, tool: ToolKind) -> ToolStyle {
        self.styles[tool as usize]
    }

    #[inline]
    pub fn get_mut(&mut self, tool: ToolKind) -> &mut ToolStyle {
        &mut self.styles[tool as usize]
    }

    #[inline]
    #[must_use]
    pub const fn color(&self, tool: ToolKind) -> u32 {
        self.styles[tool as usize].color
    }
}

/// Compact vector annotation stored in a flat `Vec<Annotation>` for zero-bitmap undo/redo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub kind: ToolKind,
    /// ARGB8888 color.
    pub color: u32,
    pub thickness: u8,
    pub stroke_style: StrokeStyle,
    pub p1: (i16, i16),
    pub p2: (i16, i16),
    /// Sequence number for `Counter`, or index into `pencil_ranges` / `texts`.
    pub extra_id: u16,
    /// Clockwise rotation in whole degrees (`0..360`, where `0` = unrotated).
    pub rot_deg: u16,
}

/// Distance in pixels from an OBB's top-center edge to its interactive rotation handle.
pub const ROTATE_HANDLE_OFFSET: f32 = 24.0;

/// Pure `#![no_std]` `(cos θ, sin θ)` for any integer degree (`deg` wrapped to `0..360`).
#[inline]
#[must_use]
pub fn cos_sin_deg(deg: i32) -> (f32, f32) {
    let d = deg.rem_euclid(360);
    match d {
        0 => (1.0, 0.0),
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        _ => {
            let (s, c) = sin_cos_deg(d as f32);
            (c, s)
        }
    }
}

/// Pure `#![no_std]` full-circle `atan2(dy, dx)` in degrees `(-180.0..=180.0]`.
#[must_use]
pub fn atan2_deg(dx: f32, dy: f32) -> f32 {
    if dx == 0.0 && dy == 0.0 {
        return 0.0;
    }
    let ax = dx.abs();
    let ay = dy.abs();
    let atan_unit = |t: f32| -> f32 {
        let t2 = t * t;
        t * (0.999_866 + t2 * (-0.330_299 + t2 * (0.180_141 + t2 * (-0.085_133 + t2 * 0.020_835))))
    };
    let mut rad = if ax >= ay {
        atan_unit(ay / ax)
    } else {
        core::f32::consts::FRAC_PI_2 - atan_unit(ax / ay)
    };
    if dx < 0.0 {
        rad = core::f32::consts::PI - rad;
    }
    if dy < 0.0 {
        rad = -rad;
    }
    rad * (180.0 / core::f32::consts::PI)
}

#[inline]
fn round_f32_i16(v: f32) -> i16 {
    round_f32_i32(v).clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

/// Immutable un-rotated snapshot of a selected annotation shared by screenshot (`AppState`)
/// and live-recording (`LiveDrawState`) editors for zero-drift repeated rotations.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RotateOrigin {
    pub idx: usize,
    pub deg: i32,
    pub base_rot_deg: u16,
    pub cx: f32,
    pub cy: f32,
    pub p1: (i16, i16),
    pub p2: (i16, i16),
    pub pencil_pts: Vec<(i16, i16)>,
}

#[inline]
pub(crate) const fn is_box_resizable(kind: ToolKind) -> bool {
    matches!(
        kind,
        ToolKind::RectOutline
            | ToolKind::RectFilled
            | ToolKind::Circle
            | ToolKind::CircleFilled
            | ToolKind::Pixelate
    )
}

#[inline]
pub(crate) fn hit_test_obb_handle(obb: &OrientedBox, x: i32, y: i32) -> Option<ResizeHandle> {
    for (i, &(hx, hy)) in obb.handles().iter().enumerate() {
        if (x - hx).abs() <= 8 && (y - hy).abs() <= 8 {
            return Some(ResizeHandle::ALL[i]);
        }
    }
    None
}

#[inline]
pub(crate) fn hit_test_rotate_handle(obb: &OrientedBox, x: i32, y: i32) -> bool {
    let (rx, ry) = obb.rotate_handle();
    let dx = x - rx;
    let dy = y - ry;
    dx * dx + dy * dy <= 11 * 11
}

pub(crate) fn apply_obb_resize(origin: Rect, handle: ResizeHandle, lx: i32, ly: i32) -> Rect {
    let mut x1 = origin.x;
    let mut y1 = origin.y;
    let mut x2 = origin.x + origin.w as i32 - 1;
    let mut y2 = origin.y + origin.h as i32 - 1;
    match handle {
        ResizeHandle::TopLeft => { x1 = lx; y1 = ly; }
        ResizeHandle::Top => { y1 = ly; }
        ResizeHandle::TopRight => { x2 = lx; y1 = ly; }
        ResizeHandle::Right => { x2 = lx; }
        ResizeHandle::BottomRight => { x2 = lx; y2 = ly; }
        ResizeHandle::Bottom => { y2 = ly; }
        ResizeHandle::BottomLeft => { x1 = lx; y2 = ly; }
        ResizeHandle::Left => { x1 = lx; }
    }
    let left = x1.min(x2);
    let right = x1.max(x2);
    let top = y1.min(y2);
    let bottom = y1.max(y2);
    Rect::new(
        left,
        top,
        (right - left + 1).max(4) as u32,
        (bottom - top + 1).max(4) as u32,
    )
}

/// Oriented Bounding Box (OBB) of an annotation that rotates along with the object
/// instead of regenerating a larger axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrientedBox {
    /// Four corners in screen space: `[TopLeft, TopRight, BottomRight, BottomLeft]`.
    pub corners: [(f32, f32); 4],
    /// Screen-space center X.
    pub cx: f32,
    /// Screen-space center Y.
    pub cy: f32,
    /// Unrotated local rectangle centered at `(cx, cy)`.
    pub local_rect: Rect,
    /// Clockwise rotation in whole degrees (`0..360`).
    pub rot_deg: u16,
}

impl OrientedBox {
    /// Creates an axis-aligned `OrientedBox` directly from `r`.
    #[must_use]
    pub fn from_rect(r: Rect) -> Self {
        let x0 = r.x as f32;
        let y0 = r.y as f32;
        let x1 = (r.x + r.w as i32 - 1) as f32;
        let y1 = (r.y + r.h as i32 - 1) as f32;
        Self {
            corners: [(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
            cx: (x0 + x1) * 0.5,
            cy: (y0 + y1) * 0.5,
            local_rect: r,
            rot_deg: 0,
        }
    }

    /// Creates an `OrientedBox` by rotating `r` around its center by `rot_deg` degrees clockwise.
    #[must_use]
    pub fn from_rect_rotated(r: Rect, rot_deg: u16) -> Self {
        let rot_deg = rot_deg % 360;
        if rot_deg == 0 {
            return Self::from_rect(r);
        }
        let cx = r.x as f32 + (r.w as f32 - 1.0) * 0.5;
        let cy = r.y as f32 + (r.h as f32 - 1.0) * 0.5;
        let hw = (r.w as f32 - 1.0) * 0.5;
        let hh = (r.h as f32 - 1.0) * 0.5;
        let (c, s) = cos_sin_deg(rot_deg as i32);
        let xform = |lx: f32, ly: f32| (cx + lx * c - ly * s, cy + lx * s + ly * c);
        Self {
            corners: [
                xform(-hw, -hh),
                xform(hw, -hh),
                xform(hw, hh),
                xform(-hw, hh),
            ],
            cx,
            cy,
            local_rect: r,
            rot_deg,
        }
    }

    /// Returns the 8 grab-handle anchor points in screen space in `ResizeHandle::ALL` order:
    /// `[TopLeft, Top, TopRight, Right, BottomRight, Bottom, BottomLeft, Left]`.
    #[must_use]
    pub fn handles(&self) -> [(i32, i32); 8] {
        let [tl, tr, br, bl] = self.corners;
        let pt = |(x, y): (f32, f32)| (round_f32_i32(x), round_f32_i32(y));
        let mid = |a: (f32, f32), b: (f32, f32)| {
            (round_f32_i32((a.0 + b.0) * 0.5), round_f32_i32((a.1 + b.1) * 0.5))
        };
        [
            pt(tl),
            mid(tl, tr),
            pt(tr),
            mid(tr, br),
            pt(br),
            mid(br, bl),
            pt(bl),
            mid(bl, tl),
        ]
    }

    /// Returns the `(stem_base, knob_center)` screen positions for the interactive rotation handle
    /// extending `ROTATE_HANDLE_OFFSET` pixels outward from the top-center of this OBB.
    #[must_use]
    pub fn rotate_handle_geometry(&self) -> ((f32, f32), (f32, f32)) {
        let [tl, tr, _br, bl] = self.corners;
        let top_mx = (tl.0 + tr.0) * 0.5;
        let top_my = (tl.1 + tr.1) * 0.5;
        let vx = bl.0 - tl.0;
        let vy = bl.1 - tl.1;
        let vlen = sqrt_approx(vx * vx + vy * vy);
        let (nx, ny) = if vlen > 1e-3 {
            (-vx / vlen, -vy / vlen)
        } else {
            let (c, s) = cos_sin_deg(self.rot_deg as i32);
            (s, -c)
        };
        let base = (top_mx + nx * 2.0, top_my + ny * 2.0);
        let knob = (
            top_mx + nx * ROTATE_HANDLE_OFFSET,
            top_my + ny * ROTATE_HANDLE_OFFSET,
        );
        (base, knob)
    }

    /// Returns the integer screen-space center `(x, y)` of the interactive rotation handle.
    #[inline]
    #[must_use]
    pub fn rotate_handle(&self) -> (i32, i32) {
        let (_, (kx, ky)) = self.rotate_handle_geometry();
        (round_f32_i32(kx), round_f32_i32(ky))
    }

    /// Transforms a screen point `(x, y)` into this box's unrotated local coordinate space
    /// (centered around `(self.cx, self.cy)`).
    #[inline]
    #[must_use]
    pub fn screen_to_local(&self, x: i32, y: i32) -> (i32, i32) {
        if self.rot_deg % 360 == 0 {
            return (x, y);
        }
        let (c, s) = cos_sin_deg(self.rot_deg as i32);
        let dx = x as f32 - self.cx;
        let dy = y as f32 - self.cy;
        (
            round_f32_i32(self.cx + dx * c + dy * s),
            round_f32_i32(self.cy - dx * s + dy * c),
        )
    }

    /// Returns a conservative axis-aligned bounding box covering all 4 corners + `pad` pixels.
    #[must_use]
    pub fn aabb(&self, pad: i32) -> Rect {
        let mut min_x = self.corners[0].0;
        let mut max_x = min_x;
        let mut min_y = self.corners[0].1;
        let mut max_y = min_y;
        for &(x, y) in &self.corners[1..] {
            if x < min_x {
                min_x = x;
            }
            if x > max_x {
                max_x = x;
            }
            if y < min_y {
                min_y = y;
            }
            if y > max_y {
                max_y = y;
            }
        }
        let x0 = floor_f32_i32(min_x) - pad;
        let y0 = floor_f32_i32(min_y) - pad;
        let x1 = ceil_f32_i32(max_x) + pad;
        let y1 = ceil_f32_i32(max_y) + pad;
        Rect::new(x0, y0, (x1 - x0 + 1).max(1) as u32, (y1 - y0 + 1).max(1) as u32)
    }

    /// Returns `true` when the OBB edges are strictly axis-aligned (`rot_deg == 0` and horizontal top).
    #[inline]
    #[must_use]
    pub fn is_axis_aligned(&self) -> bool {
        self.rot_deg % 360 == 0
            && (self.corners[0].1 - self.corners[1].1).abs() < 1e-3
            && (self.corners[0].0 - self.corners[3].0).abs() < 1e-3
    }
}

/// Built-in font family presets for the Text tool (mapped to OS native fonts).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontFamily {
    #[default]
    Sans = 0,
    Serif = 1,
    Mono = 2,
}

impl FontFamily {
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Sans => Self::Serif,
            Self::Serif => Self::Mono,
            Self::Mono => Self::Sans,
        }
    }

    #[inline]
    pub const fn as_ascii(self) -> &'static [u8] {
        match self {
            Self::Sans => b"SANS",
            Self::Serif => b"SERIF",
            Self::Mono => b"MONO",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("sans") || s.eq_ignore_ascii_case("sans-serif") {
            Some(Self::Sans)
        } else if s.eq_ignore_ascii_case("serif") {
            Some(Self::Serif)
        } else if s.eq_ignore_ascii_case("mono") || s.eq_ignore_ascii_case("monospace") {
            Some(Self::Mono)
        } else {
            None
        }
    }
}

/// Rasterized alpha-mask glyph run produced by OS text engine (GDI on Win32 / FreeType on Linux).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextGlyphEntry {
    pub text: String,
    pub font_size: u16,
    pub font_family: FontFamily,
    pub bold: bool,
    pub italic: bool,
    /// Rotation angle in millidegrees (`-90_000..=90_000`), `0` = horizontal.
    pub angle_mdeg: i32,
    /// When `true`, `Annotation.p1` is the center `(cx, cy)` of the text run rather than top-left.
    pub centered: bool,
    /// Parent shape index in `AnnotationStore::items` if this text is a shape caption.
    pub parent_idx: Option<usize>,
    /// Preset position relative to `parent_idx`.
    pub caption_pos: TextPosition,
    /// Manual nudge/drag offset `(dx, dy)` in the caption's local rotated frame.
    pub caption_offset: (i16, i16),
    pub width: u32,
    pub height: u32,
    /// 8-bit coverage alpha mask (`width * height`).
    pub alpha: Box<[u8]>,
}

/// Pure `#![no_std]` `(sin θ, cos θ)` for `mdeg` in millidegrees (`-90_000..=90_000`).
#[inline]
#[must_use]
pub fn sin_cos_mdeg(mdeg: i32) -> (f32, f32) {
    let rad = (mdeg.clamp(-90_000, 90_000) as f32) * (core::f32::consts::PI / 180_000.0);
    let x2 = rad * rad;
    let s = rad * (1.0 - x2 * (1.0 / 6.0 - x2 * (1.0 / 120.0 - x2 / 5040.0)));
    let c = 1.0 - x2 * (0.5 - x2 * (1.0 / 24.0 - x2 / 720.0));
    (s, c)
}

/// Pure `#![no_std]` angle of vector `(dx, dy)` in millidegrees, normalized to `(-90_000, +90_000]`
/// so text aligned along any line or arrow is always right-side-up.
#[must_use]
pub fn atan2_mdeg_upright(dx: f32, dy: f32) -> i32 {
    if dx == 0.0 && dy == 0.0 {
        return 0;
    }
    let ax = if dx < 0.0 { -dx } else { dx };
    let ay = if dy < 0.0 { -dy } else { dy };
    let atan_unit = |t: f32| -> f32 {
        let t2 = t * t;
        t * (0.999_866 + t2 * (-0.330_299 + t2 * (0.180_141 + t2 * (-0.085_133 + t2 * 0.020_835))))
    };
    let mut rad = if ax >= ay {
        atan_unit(ay / ax)
    } else {
        core::f32::consts::FRAC_PI_2 - atan_unit(ax / ay)
    };
    if dx < 0.0 {
        rad = core::f32::consts::PI - rad;
    }
    if dy < 0.0 {
        rad = -rad;
    }
    let mut deg = rad * (180.0 / core::f32::consts::PI);
    while deg > 90.0 {
        deg -= 180.0;
    }
    while deg <= -90.0 {
        deg += 180.0;
    }
    // Snap within ±1.5° of horizontal or vertical to exact 0° / 90° for crisp text.
    if deg.abs() < 1.5 {
        return 0;
    }
    if (deg - 90.0).abs() < 1.5 {
        return 90_000;
    }
    (deg * 1000.0) as i32
}

/// Smart caption anchor `(cx, cy, angle_mdeg, centered)` for immediate post-draw typing on
/// Arrows, Dimension bars, Lines, and Box/Circle shapes using the shape's default position.
#[must_use]
pub fn caption_anchor_for_shape(ann: &Annotation, font_size: u16) -> Option<(i32, i32, i32, bool)> {
    let default_pos = match ann.kind {
        ToolKind::RectFilled | ToolKind::CircleFilled => TextPosition::Center,
        _ => TextPosition::Top,
    };
    caption_anchor_for_shape_at(ann, font_size, default_pos)
}

/// Computes the caption anchor `(cx, cy, angle_mdeg, centered)` for `ann` at a specific
/// user-selected [`TextPosition`] (`Top`, `Center`, `Bottom`, `Start`/Left, `End`/Right).
#[must_use]
pub fn caption_anchor_for_shape_at(
    ann: &Annotation,
    font_size: u16,
    pos: TextPosition,
) -> Option<(i32, i32, i32, bool)> {
    let fh = font_size as f32;
    match ann.kind {
        ToolKind::Arrow | ToolKind::Dimension | ToolKind::Line => {
            let x1 = ann.p1.0 as f32;
            let y1 = ann.p1.1 as f32;
            let x2 = ann.p2.0 as f32;
            let y2 = ann.p2.1 as f32;
            let angle_mdeg = atan2_mdeg_upright(x2 - x1, y2 - y1);
            let (sin_a, cos_a) = sin_cos_mdeg(angle_mdeg);
            let off = fh * 0.5 + (ann.thickness as f32) * 0.5 + 8.0;
            let (bx, by, normal_scale) = match pos {
                TextPosition::Top => ((x1 + x2) * 0.5, (y1 + y2) * 0.5, 1.0f32),
                TextPosition::Center => ((x1 + x2) * 0.5, (y1 + y2) * 0.5, 0.0f32),
                TextPosition::Bottom => ((x1 + x2) * 0.5, (y1 + y2) * 0.5, -1.0f32),
                TextPosition::Start => (x1 + (x2 - x1) * 0.18, y1 + (y2 - y1) * 0.18, 1.0f32),
                TextPosition::End => (x1 + (x2 - x1) * 0.82, y1 + (y2 - y1) * 0.82, 1.0f32),
            };
            let cx = (bx + sin_a * off * normal_scale + 0.5) as i32;
            let cy = (by - cos_a * off * normal_scale + 0.5) as i32;
            Some((cx.max(8), cy.max(8), angle_mdeg, true))
        }
        ToolKind::RectOutline
        | ToolKind::RectFilled
        | ToolKind::Circle
        | ToolKind::CircleFilled => {
            let min_x = ann.p1.0.min(ann.p2.0) as i32;
            let max_x = ann.p1.0.max(ann.p2.0) as i32;
            let min_y = ann.p1.1.min(ann.p2.1) as i32;
            let max_y = ann.p1.1.max(ann.p2.1) as i32;
            let cx = (min_x + max_x) / 2;
            let cy = (min_y + max_y) / 2;
            let half_h = (font_size as i32) / 2 + 8;
            let pad_x = (font_size as i32) + 14;
            let (ux, uy) = match pos {
                TextPosition::Top => {
                    let y = if ann.rot_deg % 360 == 0 && min_y < half_h + 6 {
                        min_y + half_h
                    } else {
                        min_y - half_h
                    };
                    (cx, y)
                }
                TextPosition::Center => (cx, cy),
                TextPosition::Bottom => (cx, max_y + half_h),
                TextPosition::Start => (min_x - pad_x, cy),
                TextPosition::End => (max_x + pad_x, cy),
            };
            let rot = (ann.rot_deg % 360) as i32;
            if rot == 0 {
                Some((ux.max(8), uy.max(8), 0, true))
            } else {
                // Orbit caption anchor around shape center `(cx, cy)` by `rot_deg`, and keep
                // caption text upright in `(-90°, +90°]` aligned with the rotated shape!
                let (c, s) = cos_sin_deg(rot);
                let lx = (ux - cx) as f32;
                let ly = (uy - cy) as f32;
                let rx = (cx as f32 + lx * c - ly * s + 0.5) as i32;
                let ry = (cy as f32 + lx * s + ly * c + 0.5) as i32;
                let mut d = rot;
                if d > 180 {
                    d -= 360;
                }
                if d > 90 {
                    d -= 180;
                } else if d < -90 {
                    d += 180;
                }
                Some((rx.max(8), ry.max(8), d * 1000, true))
            }
        }
        _ => None,
    }
}

/// Computes the continuous 360° caption anchor & frame `(ax, ay, frame_deg, text_angle_mdeg, centered)`
/// for `ann`. Unlike `caption_anchor_for_shape_at`, both `(ax, ay)` and `frame_deg` vary smoothly
/// across all 360° without 180° flips at `±90°`, while `text_angle_mdeg` stays upright in `(-90°, +90°]`
/// so glyphs remain readable.
fn continuous_caption_anchor(
    ann: &Annotation,
    font_size: u16,
    pos: TextPosition,
) -> Option<(f32, f32, f32, i32, bool)> {
    let fh = font_size as f32;
    match ann.kind {
        ToolKind::Arrow | ToolKind::Dimension | ToolKind::Line => {
            let x1 = ann.p1.0 as f32;
            let y1 = ann.p1.1 as f32;
            let x2 = ann.p2.0 as f32;
            let y2 = ann.p2.1 as f32;
            let frame_deg = atan2_deg(x2 - x1, y2 - y1);
            let text_angle_mdeg = atan2_mdeg_upright(x2 - x1, y2 - y1);
            let (sin_f, cos_f) = crate::math::sin_cos_deg(frame_deg);
            let off = fh * 0.5 + (ann.thickness as f32) * 0.5 + 8.0;
            let (bx, by, normal_scale) = match pos {
                TextPosition::Top => ((x1 + x2) * 0.5, (y1 + y2) * 0.5, 1.0f32),
                TextPosition::Center => ((x1 + x2) * 0.5, (y1 + y2) * 0.5, 0.0f32),
                TextPosition::Bottom => ((x1 + x2) * 0.5, (y1 + y2) * 0.5, -1.0f32),
                TextPosition::Start => (x1 + (x2 - x1) * 0.18, y1 + (y2 - y1) * 0.18, 1.0f32),
                TextPosition::End => (x1 + (x2 - x1) * 0.82, y1 + (y2 - y1) * 0.82, 1.0f32),
            };
            let ax = bx + sin_f * off * normal_scale;
            let ay = by - cos_f * off * normal_scale;
            Some((ax, ay, frame_deg, text_angle_mdeg, true))
        }
        ToolKind::RectOutline
        | ToolKind::RectFilled
        | ToolKind::Circle
        | ToolKind::CircleFilled => {
            let min_x = ann.p1.0.min(ann.p2.0) as f32;
            let max_x = ann.p1.0.max(ann.p2.0) as f32;
            let min_y = ann.p1.1.min(ann.p2.1) as f32;
            let max_y = ann.p1.1.max(ann.p2.1) as f32;
            let cx = (min_x + max_x) * 0.5;
            let cy = (min_y + max_y) * 0.5;
            let half_h = (font_size as f32) * 0.5 + 8.0;
            let pad_x = (font_size as f32) + 14.0;
            let (ux, uy) = match pos {
                TextPosition::Top => (cx, min_y - half_h),
                TextPosition::Center => (cx, cy),
                TextPosition::Bottom => (cx, max_y + half_h),
                TextPosition::Start => (min_x - pad_x, cy),
                TextPosition::End => (max_x + pad_x, cy),
            };
            let rot = (ann.rot_deg % 360) as i32;
            let frame_deg = rot as f32;
            let (sin_f, cos_f) = crate::math::sin_cos_deg(frame_deg);
            let lx = ux - cx;
            let ly = uy - cy;
            let ax = cx + lx * cos_f - ly * sin_f;
            let ay = cy + lx * sin_f + ly * cos_f;
            let mut d = rot;
            if d > 180 {
                d -= 360;
            }
            if d > 90 {
                d -= 180;
            } else if d < -90 {
                d += 180;
            }
            Some((ax, ay, frame_deg, d * 1000, true))
        }
        _ => None,
    }
}

/// Flat annotation store with O(1) cursor-based Undo/Redo and auxiliary pools.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnnotationStore {
    items: Vec<Annotation>,
    active_len: usize,
    pencil_points: Vec<(i16, i16)>,
    pencil_ranges: Vec<(u32, u32)>,
    texts: Vec<TextGlyphEntry>,
}

impl AnnotationStore {
    #[inline]
    pub const fn new() -> Self {
        Self {
            items: Vec::new(),
            active_len: 0,
            pencil_points: Vec::new(),
            pencil_ranges: Vec::new(),
            texts: Vec::new(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.active_len == 0
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.active_len
    }

    #[inline]
    pub fn active(&self) -> &[Annotation] {
        &self.items[..self.active_len]
    }

    #[inline]
    pub fn get(&self, idx: usize) -> Option<&Annotation> {
        if idx < self.active_len {
            self.items.get(idx)
        } else {
            None
        }
    }

    #[inline]
    pub fn get_mut(&mut self, idx: usize) -> Option<&mut Annotation> {
        if idx < self.active_len {
            self.items.get_mut(idx)
        } else {
            None
        }
    }

    /// Removes the active annotation at `idx` (discarding redo branch) and any child captions
    /// attached to it, keeping all remaining `parent_idx` links adjusted and valid.
    pub fn remove_at(&mut self, idx: usize) -> Option<Annotation> {
        if idx >= self.active_len {
            return None;
        }
        self.items.truncate(self.active_len);

        // First collect indices of any attached child captions so they are removed with their parent.
        let mut to_remove: Vec<usize> = Vec::new();
        for (i, ann) in self.items.iter().enumerate() {
            if i != idx && ann.kind == ToolKind::Text {
                if let Some(entry) = self.texts.get(ann.extra_id as usize) {
                    if entry.parent_idx == Some(idx) {
                        to_remove.push(i);
                    }
                }
            }
        }
        to_remove.push(idx);
        to_remove.sort_unstable();
        to_remove.dedup();

        let removed_target = self.items[idx];
        // Remove from highest index to lowest so earlier indices stay valid during removal.
        for &ridx in to_remove.iter().rev() {
            self.items.remove(ridx);
            // Fix up `parent_idx` on all remaining text entries.
            for entry in &mut self.texts {
                if let Some(p) = entry.parent_idx {
                    if p == ridx {
                        entry.parent_idx = None;
                    } else if p > ridx {
                        entry.parent_idx = Some(p - 1);
                    }
                }
            }
        }
        self.active_len = self.items.len();
        Some(removed_target)
    }

    /// Returns the union bounding rect of all active captions attached to `parent_idx`.
    #[must_use]
    pub fn caption_bounds_for_parent(&self, parent_idx: usize) -> Option<Rect> {
        let mut out: Option<Rect> = None;
        for ann in &self.items[..self.active_len] {
            if ann.kind == ToolKind::Text {
                if let Some(entry) = self.texts.get(ann.extra_id as usize) {
                    if entry.parent_idx == Some(parent_idx) {
                        let b = self.selection_visual_bounds(ann);
                        out = Some(match out {
                            Some(existing) => existing.union(b),
                            None => b,
                        });
                    }
                }
            }
        }
        out
    }

    /// Returns the shaft-gap interval `(g0, g1)` (in pixels along `p1 -> p2`) when a linear
    /// annotation (`Line`, `Arrow`, `Dimension`) at `parent_idx` has a non-empty attached caption
    /// sitting on the shaft (e.g. `TextPosition::Center` -> `--- text ---` / `<--- text --->`).
    #[must_use]
    pub fn center_caption_gap_for_linear(&self, parent_idx: usize) -> Option<(f32, f32)> {
        let parent = self.items.get(parent_idx)?;
        if !matches!(
            parent.kind,
            ToolKind::Line | ToolKind::Arrow | ToolKind::Dimension
        ) {
            return None;
        }
        let x1 = parent.p1.0 as f32;
        let y1 = parent.p1.1 as f32;
        let dx = parent.p2.0 as f32 - x1;
        let dy = parent.p2.1 as f32 - y1;
        let len = crate::math::sqrt_f32(dx * dx + dy * dy);
        if len < 4.0 {
            return None;
        }
        let ux = dx / len;
        let uy = dy / len;

        for (i, ann) in self.items[..self.active_len].iter().enumerate() {
            if i == parent_idx || ann.kind != ToolKind::Text {
                continue;
            }
            let Some(entry) = self.texts.get(ann.extra_id as usize) else {
                continue;
            };
            if entry.parent_idx != Some(parent_idx) || entry.text.is_empty() {
                continue;
            }
            let cx = ann.p1.0 as f32;
            let cy = ann.p1.1 as f32;
            let rx = cx - x1;
            let ry = cy - y1;
            let t_center = rx * ux + ry * uy;
            let perp = (-(rx * uy) + ry * ux).abs();
            let half_h = (entry.height.max(entry.font_size as u32) as f32) * 0.5 + 4.0;
            if perp <= half_h {
                let text_w = if entry.width > 0 {
                    entry.width as f32
                } else {
                    (entry.text.chars().count() as f32) * (entry.font_size as f32) * 0.55
                };
                let half_gap = text_w * 0.5 + 8.0;
                let g0 = (t_center - half_gap).clamp(0.0, len);
                let g1 = (t_center + half_gap).clamp(0.0, len);
                if g1 > g0 + 2.0 {
                    return Some((g0, g1));
                }
            }
        }
        None
    }

    /// Recomputes screen position & rotation angle of every active caption attached to `parent_idx`
    /// so captions automatically follow their parent shape on move, resize, and rotate.
    pub fn sync_captions_for_parent(&mut self, parent_idx: usize) {
        if parent_idx >= self.active_len {
            return;
        }
        let parent_ann = self.items[parent_idx];
        for i in 0..self.active_len {
            if i == parent_idx || self.items[i].kind != ToolKind::Text {
                continue;
            }
            let tid = self.items[i].extra_id as usize;
            let Some(entry) = self.texts.get(tid) else {
                continue;
            };
            if entry.parent_idx != Some(parent_idx) {
                continue;
            }
            let font_size = entry.font_size;
            let cap_pos = entry.caption_pos;
            let (ox, oy) = entry.caption_offset;
            if ox == 0 && oy == 0 {
                if let Some((ax, ay, angle_mdeg, centered)) =
                    caption_anchor_for_shape_at(&parent_ann, font_size, cap_pos)
                {
                    let pt = (
                        ax.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                        ay.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                    );
                    self.items[i].p1 = pt;
                    self.items[i].p2 = pt;
                    if let Some(e) = self.texts.get_mut(tid) {
                        e.angle_mdeg = angle_mdeg;
                        e.centered = centered;
                    }
                }
            } else if let Some((ax, ay, frame_deg, text_angle_mdeg, centered)) =
                continuous_caption_anchor(&parent_ann, font_size, cap_pos)
            {
                let (sin_f, cos_f) = crate::math::sin_cos_deg(frame_deg);
                let fx = ax + (ox as f32) * cos_f - (oy as f32) * sin_f;
                let fy = ay + (ox as f32) * sin_f + (oy as f32) * cos_f;
                let pt = (round_f32_i16(fx), round_f32_i16(fy));
                self.items[i].p1 = pt;
                self.items[i].p2 = pt;
                if let Some(e) = self.texts.get_mut(tid) {
                    e.angle_mdeg = text_angle_mdeg;
                    e.centered = centered;
                }
            }
        }
    }

    /// Records a manual screen-space nudge on caption `tid` into its parent shape's continuous
    /// 360° local frame so moving or rotating the parent shape smoothly preserves the user's
    /// offset through all 360° without 180° flip jumps at `±90°`.
    pub fn add_caption_screen_offset(&mut self, tid: u16, dx: i32, dy: i32) {
        let Some((parent_idx, font_size, cap_pos)) = self
            .texts
            .get(tid as usize)
            .and_then(|e| e.parent_idx.map(|p| (p, e.font_size, e.caption_pos)))
        else {
            return;
        };
        if parent_idx >= self.active_len {
            return;
        }
        let parent_ann = self.items[parent_idx];
        let Some((ax, ay, frame_deg, _, _)) =
            continuous_caption_anchor(&parent_ann, font_size, cap_pos)
        else {
            return;
        };
        let (sin_f, cos_f) = crate::math::sin_cos_deg(frame_deg);
        // Prefer exact offset derived from the caption's current screen position (zero drift);
        // fall back to delta projection if the caption item is not found.
        let cap_pos_screen = self.items[..self.active_len]
            .iter()
            .rev()
            .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)
            .map(|a| a.p1);
        if let Some(entry) = self.texts.get_mut(tid as usize) {
            if let Some((px, py)) = cap_pos_screen {
                let rx = px as f32 - ax;
                let ry = py as f32 - ay;
                let lx = rx * cos_f + ry * sin_f;
                let ly = -rx * sin_f + ry * cos_f;
                entry.caption_offset = (round_f32_i16(lx), round_f32_i16(ly));
            } else {
                let ldx = (dx as f32) * cos_f + (dy as f32) * sin_f;
                let ldy = -(dx as f32) * sin_f + (dy as f32) * cos_f;
                entry.caption_offset = (
                    (entry.caption_offset.0 as i32 + round_f32_i16(ldx) as i32)
                        .clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                    (entry.caption_offset.1 as i32 + round_f32_i16(ldy) as i32)
                        .clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                );
            }
        }
    }

    /// Sweeps [`Self::erase_partial_at`] along `(x0, y0) -> (x1, y1)` so fast drags cleanly
    /// split freehand/line strokes without skipping thin segments. Returns the union dirty rect
    /// if any annotation was modified or removed.
    pub fn erase_sweep_line(
        &mut self,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        radius: f32,
    ) -> Option<Rect> {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let dist = dx.abs().max(dy.abs());
        let step_px = ((radius * 0.5) as i32).max(4);
        let steps = (dist / step_px).clamp(1, 64);

        let mut dirty: Option<Rect> = None;
        for s in 0..=steps {
            let px = x0 + (dx * s) / steps;
            let py = y0 + (dy * s) / steps;
            if let Some(drect) = self.erase_partial_at(px, py, radius) {
                dirty = Some(match dirty {
                    Some(existing) => existing.union(drect),
                    None => drect,
                });
            }
        }
        dirty
    }

    /// Partially erases vector strokes (`Pencil`, `Marker`, `Line`) intersecting the eraser disc
    /// `(cx, cy, radius)` by splitting them cleanly at exact circle-intersection points into
    /// independent surviving sub-strokes. If no freehand/line stroke is touched, falls back to
    /// deleting the topmost rigid shape hit at `(cx, cy)`.
    ///
    /// Returns the conservative union dirty rectangle of all modified/deleted annotations.
    pub fn erase_partial_at(&mut self, cx: i32, cy: i32, radius: f32) -> Option<Rect> {
        let r = radius.max(2.0);
        let cxf = cx as f32;
        let cyf = cy as f32;
        let mut dirty: Option<Rect> = None;
        let mut mark = |rect: Rect| {
            dirty = Some(match dirty {
                Some(existing) => existing.union(rect),
                None => rect,
            });
        };

        // Pass 1: Split/trim any freehand (`Pencil` / `Marker`) or `Line` stroke touching the disc.
        // Iterating in reverse keeps lower indices stable when a stroke splits into 2+ fragments.
        let mut any_vector_cut = false;
        for idx in (0..self.active_len).rev() {
            let ann = self.items[idx];
            match ann.kind {
                ToolKind::Pencil | ToolKind::Marker | ToolKind::Blur => {
                    let old_pts = self.pencil_points(ann.extra_id);
                    if old_pts.is_empty() {
                        continue;
                    }
                    // Quick AABB reject before per-segment intersection tests.
                    let b = self.bounds(&ann);
                    let ri = ceil_f32_i32(r) + 2;
                    if cx < b.x - ri
                        || i64::from(cx) > b.right() + i64::from(ri)
                        || cy < b.y - ri
                        || i64::from(cy) > b.bottom() + i64::from(ri)
                    {
                        continue;
                    }

                    let (did_cut, flat_pts, spans) =
                        split_polyline_outside_circle(old_pts, cxf, cyf, r);
                    if !did_cut {
                        continue;
                    }
                    any_vector_cut = true;
                    mark(self.selection_visual_bounds(&ann));
                    self.items.truncate(self.active_len);

                    if spans.is_empty() {
                        self.items.remove(idx);
                    } else if spans.len() == 1 {
                        let (s0, slen) = spans[0];
                        let frag = &flat_pts[s0..s0 + slen];
                        let first = frag[0];
                        let last = frag[frag.len() - 1];
                        let old_range = self.pencil_ranges.get(ann.extra_id as usize).copied();
                        let pid = if let Some((old_start, old_len)) = old_range {
                            let os = old_start as usize;
                            let ol = old_len as usize;
                            if frag.len() <= ol && os + frag.len() <= self.pencil_points.len() {
                                self.pencil_points[os..os + frag.len()].copy_from_slice(frag);
                                self.pencil_ranges[ann.extra_id as usize] =
                                    (old_start, frag.len() as u32);
                                ann.extra_id
                            } else {
                                let start_idx = self.pencil_points.len() as u32;
                                self.pencil_points.extend_from_slice(frag);
                                let new_pid =
                                    self.pencil_ranges.len().min(u16::MAX as usize) as u16;
                                self.pencil_ranges.push((start_idx, frag.len() as u32));
                                new_pid
                            }
                        } else {
                            let start_idx = self.pencil_points.len() as u32;
                            self.pencil_points.extend_from_slice(frag);
                            let new_pid = self.pencil_ranges.len().min(u16::MAX as usize) as u16;
                            self.pencil_ranges.push((start_idx, frag.len() as u32));
                            new_pid
                        };
                        self.items[idx] = Annotation {
                            p1: first,
                            p2: last,
                            extra_id: pid,
                            ..ann
                        };
                    } else {
                        let mut new_anns = Vec::with_capacity(spans.len());
                        for (s0, slen) in spans {
                            let frag = &flat_pts[s0..s0 + slen];
                            let start_idx = self.pencil_points.len() as u32;
                            let flen = frag.len() as u32;
                            let first = frag[0];
                            let last = frag[frag.len() - 1];
                            self.pencil_points.extend_from_slice(frag);
                            let new_pid = self.pencil_ranges.len().min(u16::MAX as usize) as u16;
                            self.pencil_ranges.push((start_idx, flen));
                            new_anns.push(Annotation {
                                p1: first,
                                p2: last,
                                extra_id: new_pid,
                                ..ann
                            });
                        }
                        self.items[idx] = new_anns[0];
                        for (offset, extra) in new_anns.into_iter().skip(1).enumerate() {
                            self.items.insert(idx + 1 + offset, extra);
                        }
                    }
                    self.active_len = self.items.len();
                }
                ToolKind::Line => {
                    let (p1_opt, p2_opt, cut) =
                        clip_segment_outside_circle(ann.p1, ann.p2, cxf, cyf, r);
                    if !cut {
                        continue;
                    }
                    any_vector_cut = true;
                    mark(self.selection_visual_bounds(&ann));
                    self.items.truncate(self.active_len);

                    let mut kept = [None; 2];
                    let mut n_kept = 0usize;
                    for seg in [p1_opt, p2_opt].into_iter().flatten() {
                        let dx = (seg.1 .0 as i32) - (seg.0 .0 as i32);
                        let dy = (seg.1 .1 as i32) - (seg.0 .1 as i32);
                        if dx * dx + dy * dy >= 9 {
                            kept[n_kept] = Some(Annotation {
                                p1: seg.0,
                                p2: seg.1,
                                ..ann
                            });
                            n_kept += 1;
                        }
                    }
                    if n_kept == 0 {
                        self.items.remove(idx);
                    } else {
                        self.items[idx] = kept[0].unwrap();
                        if let Some(second) = kept[1] {
                            self.items.insert(idx + 1, second);
                        }
                    }
                    self.active_len = self.items.len();
                }
                _ => {}
            }
        }

        if any_vector_cut {
            return dirty;
        }

        // Pass 2: No freehand/line stroke touched -> fall back to erasing topmost rigid shape.
        if let Some(hit_idx) = self.hit_test(cx, cy) {
            let ann = self.items[hit_idx];
            if !ann.kind.is_freehand() && ann.kind != ToolKind::Line {
                mark(self.selection_visual_bounds(&ann));
                let _ = self.remove_at(hit_idx);
            }
        }

        dirty
    }

    /// Translates annotation `idx` by `(dx, dy)` pixels (including all Pencil polyline points).
    pub fn translate(&mut self, idx: usize, dx: i32, dy: i32) {
        if idx >= self.active_len || (dx == 0 && dy == 0) {
            return;
        }
        let clamp16 = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let ann = &mut self.items[idx];
        ann.p1 = (clamp16(ann.p1.0 as i32 + dx), clamp16(ann.p1.1 as i32 + dy));
        ann.p2 = (clamp16(ann.p2.0 as i32 + dx), clamp16(ann.p2.1 as i32 + dy));
        let kind = ann.kind;
        let extra_id = ann.extra_id;
        if kind.is_freehand() {
            let pid = extra_id as usize;
            if let Some(&(start, len)) = self.pencil_ranges.get(pid) {
                let s = start as usize;
                let e = s.saturating_add(len as usize).min(self.pencil_points.len());
                for pt in &mut self.pencil_points[s..e] {
                    pt.0 = clamp16(pt.0 as i32 + dx);
                    pt.1 = clamp16(pt.1 as i32 + dy);
                }
            }
        } else if kind == ToolKind::Text {
            self.add_caption_screen_offset(extra_id, dx, dy);
        } else {
            self.sync_captions_for_parent(idx);
        }
    }

    /// Returns the tight unpadded bounding box of a `ToolKind::Pencil` polyline (for 8-handle resize).
    #[must_use]
    pub fn pencil_tight_bounds(&self, extra_id: u16) -> Option<Rect> {
        let pts = self.pencil_points(extra_id);
        let first = *pts.first()?;
        let (mut x1, mut y1, mut x2, mut y2) = (
            first.0 as i32,
            first.1 as i32,
            first.0 as i32,
            first.1 as i32,
        );
        for &(px, py) in pts.iter().skip(1) {
            x1 = x1.min(px as i32);
            y1 = y1.min(py as i32);
            x2 = x2.max(px as i32);
            y2 = y2.max(py as i32);
        }
        Some(Rect::new(
            x1,
            y1,
            (x2 - x1 + 1).max(1) as u32,
            (y2 - y1 + 1).max(1) as u32,
        ))
    }

    /// Scales all points of Pencil annotation `idx` from an immutable `orig_pts` / `orig_bounds`
    /// snapshot into `new_bounds` (zero cumulative rounding drift during live drag).
    pub fn scale_pencil_from_snapshot(
        &mut self,
        idx: usize,
        orig_pts: &[(i16, i16)],
        orig_bounds: Rect,
        new_bounds: Rect,
    ) {
        if idx >= self.active_len || !self.items[idx].kind.is_freehand() {
            return;
        }
        let pid = self.items[idx].extra_id as usize;
        let Some(&(start, len)) = self.pencil_ranges.get(pid) else {
            return;
        };
        let s = start as usize;
        let e = s.saturating_add(len as usize).min(self.pencil_points.len());
        let count = (e - s).min(orig_pts.len());
        if count == 0 {
            return;
        }
        let ow = (orig_bounds.w as i64 - 1).max(0);
        let oh = (orig_bounds.h as i64 - 1).max(0);
        let nw = (new_bounds.w as i64 - 1).max(0);
        let nh = (new_bounds.h as i64 - 1).max(0);
        let ox = orig_bounds.x as i64;
        let oy = orig_bounds.y as i64;
        let nx0 = new_bounds.x as i64;
        let ny0 = new_bounds.y as i64;

        for i in 0..count {
            let (px, py) = orig_pts[i];
            let sx = if ow > 0 {
                nx0 + ((px as i64 - ox) * nw + ow / 2) / ow
            } else {
                nx0 + nw / 2
            };
            let sy = if oh > 0 {
                ny0 + ((py as i64 - oy) * nh + oh / 2) / oh
            } else {
                ny0 + nh / 2
            };
            self.pencil_points[s + i] = (
                sx.clamp(i16::MIN as i64, i16::MAX as i64) as i16,
                sy.clamp(i16::MIN as i64, i16::MAX as i64) as i16,
            );
        }
        let first = self.pencil_points[s];
        let last = self.pencil_points[s + count - 1];
        self.items[idx].p1 = first;
        self.items[idx].p2 = last;
    }

    /// Computes the Oriented Bounding Box (OBB) for any annotation.
    ///
    /// - Freehand strokes (`Pencil`, `Marker`) un-rotate their points by `-rot_15`, take tight
    ///   bounds in local space, and rotate those 4 corners forward by `+rot_15` so the selection
    ///   frame rotates cleanly with the stroke and keeps its exact original dimensions.
    /// - Box/Circle shapes (`RectOutline`, `RectFilled`, `Circle`, `CircleFilled`) rotate their
    ///   unrotated `p1..p2` rectangle around its center by `+rot_15`.
    /// - `Line`, `Arrow`, and `Dimension` align their OBB directly along the shaft `p1 -> p2`.
    #[must_use]
    pub fn oriented_box(&self, ann: &Annotation) -> OrientedBox {
        match ann.kind {
            ToolKind::Pencil | ToolKind::Marker | ToolKind::Blur => {
                let pts = self.pencil_points(ann.extra_id);
                if pts.is_empty() {
                    let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32);
                    let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32);
                    let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32);
                    let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32);
                    return OrientedBox::from_rect_rotated(
                        Rect::new(x1, y1, (x2 - x1 + 1).max(1) as u32, (y2 - y1 + 1).max(1) as u32),
                        ann.rot_deg,
                    );
                }
                let rot_deg = ann.rot_deg % 360;
                if rot_deg == 0 {
                    let tb = self
                        .pencil_tight_bounds(ann.extra_id)
                        .unwrap_or_else(|| self.bounds(ann));
                    return OrientedBox::from_rect(tb);
                }
                let (c, s) = cos_sin_deg(rot_deg as i32);
                let mut u_min = f32::MAX;
                let mut u_max = f32::MIN;
                let mut v_min = f32::MAX;
                let mut v_max = f32::MIN;
                for &(px, py) in pts {
                    let x = px as f32;
                    let y = py as f32;
                    let u = x * c + y * s;
                    let v = -x * s + y * c;
                    if u < u_min {
                        u_min = u;
                    }
                    if u > u_max {
                        u_max = u;
                    }
                    if v < v_min {
                        v_min = v;
                    }
                    if v > v_max {
                        v_max = v;
                    }
                }
                let uc = (u_min + u_max) * 0.5;
                let vc = (v_min + v_max) * 0.5;
                let cx = uc * c - vc * s;
                let cy = uc * s + vc * c;
                let hw = (u_max - u_min) * 0.5;
                let hh = (v_max - v_min) * 0.5;
                let fwd = |u: f32, v: f32| (u * c - v * s, u * s + v * c);
                let lx0 = round_f32_i32(cx - hw);
                let ly0 = round_f32_i32(cy - hh);
                let lw = round_f32_i32(u_max - u_min + 1.0).max(1) as u32;
                let lh = round_f32_i32(v_max - v_min + 1.0).max(1) as u32;
                OrientedBox {
                    corners: [
                        fwd(u_min, v_min),
                        fwd(u_max, v_min),
                        fwd(u_max, v_max),
                        fwd(u_min, v_max),
                    ],
                    cx,
                    cy,
                    local_rect: Rect::new(lx0, ly0, lw, lh),
                    rot_deg,
                }
            }
            ToolKind::RectOutline
            | ToolKind::RectFilled
            | ToolKind::Circle
            | ToolKind::CircleFilled => {
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32);
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32);
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32);
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32);
                let r = Rect::new(x1, y1, (x2 - x1 + 1).max(1) as u32, (y2 - y1 + 1).max(1) as u32);
                OrientedBox::from_rect_rotated(r, ann.rot_deg)
            }
            ToolKind::Pixelate => {
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32);
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32);
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32);
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32);
                OrientedBox::from_rect(Rect::new(
                    x1,
                    y1,
                    (x2 - x1 + 1).max(1) as u32,
                    (y2 - y1 + 1).max(1) as u32,
                ))
            }
            ToolKind::Line | ToolKind::Arrow | ToolKind::Dimension => {
                let x1 = ann.p1.0 as f32;
                let y1 = ann.p1.1 as f32;
                let x2 = ann.p2.0 as f32;
                let y2 = ann.p2.1 as f32;
                let dx = x2 - x1;
                let dy = y2 - y1;
                let len = sqrt_approx(dx * dx + dy * dy);
                let half_h = match ann.kind {
                    ToolKind::Line => ((ann.thickness as f32) * 0.5 + 8.0).max(10.0),
                    ToolKind::Arrow => (((ann.thickness as f32) * 3.0 + 10.0) * 0.5 + 4.0).max(12.0),
                    ToolKind::Dimension => ((ann.thickness as f32) * 2.0 + 10.0).max(14.0),
                    _ => 10.0,
                };
                if len < 1.0 {
                    let r = Rect::new(
                        round_f32_i32(x1 - half_h),
                        round_f32_i32(y1 - half_h),
                        round_f32_i32(half_h * 2.0).max(1) as u32,
                        round_f32_i32(half_h * 2.0).max(1) as u32,
                    );
                    return OrientedBox::from_rect(r);
                }
                let tx = dx / len;
                let ty = dy / len;
                let nx = -ty;
                let ny = tx;
                let ext = ((ann.thickness as f32) * 0.5 + 6.0).max(8.0);
                let sx = x1 - tx * ext;
                let sy = y1 - ty * ext;
                let ex = x2 + tx * ext;
                let ey = y2 + ty * ext;
                let cx = (x1 + x2) * 0.5;
                let cy = (y1 + y2) * 0.5;
                let full_w = round_f32_i32(len + ext * 2.0).max(1) as u32;
                let full_h = round_f32_i32(half_h * 2.0).max(1) as u32;
                OrientedBox {
                    corners: [
                        (sx - nx * half_h, sy - ny * half_h),
                        (ex - nx * half_h, ey - ny * half_h),
                        (ex + nx * half_h, ey + ny * half_h),
                        (sx + nx * half_h, sy + ny * half_h),
                    ],
                    cx,
                    cy,
                    local_rect: Rect::new(
                        round_f32_i32(cx - (full_w as f32) * 0.5),
                        round_f32_i32(cy - (full_h as f32) * 0.5),
                        full_w,
                        full_h,
                    ),
                    rot_deg: ann.rot_deg % 360,
                }
            }
            ToolKind::Text => {
                if let Some(t) = self.text_entry(ann.extra_id) {
                    if t.width > 0 && t.height > 0 && t.angle_mdeg != 0 {
                        let (sin_a, cos_a) = sin_cos_mdeg(t.angle_mdeg);
                        let wf = t.width as f32;
                        let hf = t.height as f32;
                        let cx = if t.centered {
                            ann.p1.0 as f32
                        } else {
                            ann.p1.0 as f32 + wf * 0.5
                        };
                        let cy = if t.centered {
                            ann.p1.1 as f32
                        } else {
                            ann.p1.1 as f32 + hf * 0.5
                        };
                        let hw = wf * 0.5 + 4.0;
                        let hh = hf * 0.5 + 4.0;
                        let xform = |lx: f32, ly: f32| (cx + lx * cos_a - ly * sin_a, cy + lx * sin_a + ly * cos_a);
                        return OrientedBox {
                            corners: [
                                xform(-hw, -hh),
                                xform(hw, -hh),
                                xform(hw, hh),
                                xform(-hw, hh),
                            ],
                            cx,
                            cy,
                            local_rect: Rect::new(
                                round_f32_i32(cx - hw),
                                round_f32_i32(cy - hh),
                                round_f32_i32(hw * 2.0).max(1) as u32,
                                round_f32_i32(hh * 2.0).max(1) as u32,
                            ),
                            rot_deg: 0,
                        };
                    }
                }
                OrientedBox::from_rect(self.bounds(ann))
            }
            _ => OrientedBox::from_rect(self.bounds(ann)),
        }
    }

    /// Scales all points of a freehand annotation (`Pencil`/`Marker`) along its rotated OBB axes
    /// from an immutable `orig_pts` / `orig_obb` snapshot into `next_local` (zero cumulative drift).
    pub fn scale_pencil_oriented(
        &mut self,
        idx: usize,
        orig_pts: &[(i16, i16)],
        orig_obb: OrientedBox,
        next_local: Rect,
    ) {
        if orig_obb.rot_deg % 360 == 0 {
            self.scale_pencil_from_snapshot(idx, orig_pts, orig_obb.local_rect, next_local);
            return;
        }
        if idx >= self.active_len || !self.items[idx].kind.is_freehand() {
            return;
        }
        let pid = self.items[idx].extra_id as usize;
        let Some(&(start, len)) = self.pencil_ranges.get(pid) else {
            return;
        };
        let s = start as usize;
        let e = s.saturating_add(len as usize).min(self.pencil_points.len());
        let count = (e - s).min(orig_pts.len());
        if count == 0 {
            return;
        }
        let (c, sn) = cos_sin_deg(orig_obb.rot_deg as i32);
        let orig_l = orig_obb.local_rect;
        let orig_lcx = orig_l.x as f32 + (orig_l.w as f32 - 1.0) * 0.5;
        let orig_lcy = orig_l.y as f32 + (orig_l.h as f32 - 1.0) * 0.5;
        let next_lcx = next_local.x as f32 + (next_local.w as f32 - 1.0) * 0.5;
        let next_lcy = next_local.y as f32 + (next_local.h as f32 - 1.0) * 0.5;
        let dlx = next_lcx - orig_lcx;
        let dly = next_lcy - orig_lcy;
        let new_cx = orig_obb.cx + dlx * c - dly * sn;
        let new_cy = orig_obb.cy + dlx * sn + dly * c;

        let ohw = (orig_l.w as f32 - 1.0) * 0.5;
        let ohh = (orig_l.h as f32 - 1.0) * 0.5;
        let nhw = (next_local.w as f32 - 1.0) * 0.5;
        let nhh = (next_local.h as f32 - 1.0) * 0.5;
        let sx = if ohw > 0.5 { nhw / ohw } else { 0.0 };
        let sy = if ohh > 0.5 { nhh / ohh } else { 0.0 };

        for i in 0..count {
            let (px, py) = orig_pts[i];
            let dx = px as f32 - orig_obb.cx;
            let dy = py as f32 - orig_obb.cy;
            let lx = (dx * c + dy * sn) * sx;
            let ly = (-dx * sn + dy * c) * sy;
            let wx = new_cx + lx * c - ly * sn;
            let wy = new_cy + lx * sn + ly * c;
            self.pencil_points[s + i] = (round_f32_i16(wx), round_f32_i16(wy));
        }
        let first = self.pencil_points[s];
        let last = self.pencil_points[s + count - 1];
        self.items[idx].p1 = first;
        self.items[idx].p2 = last;
    }

    /// Resizes a box/circle annotation along its rotated OBB axes from `orig_obb` to `next_local`,
    /// keeping the opposite edge/corner pinned in screen space.
    pub fn resize_box_oriented(&mut self, idx: usize, orig_obb: OrientedBox, next_local: Rect) {
        if idx >= self.active_len {
            return;
        }
        let ann = &mut self.items[idx];
        if orig_obb.rot_deg % 360 == 0 {
            ann.p1 = (
                next_local.x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                next_local.y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            );
            ann.p2 = (
                (next_local.x + next_local.w as i32 - 1)
                    .clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                (next_local.y + next_local.h as i32 - 1)
                    .clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            );
            self.sync_captions_for_parent(idx);
            return;
        }
        let (c, sn) = cos_sin_deg(orig_obb.rot_deg as i32);
        let orig_l = orig_obb.local_rect;
        let orig_lcx = orig_l.x as f32 + (orig_l.w as f32 - 1.0) * 0.5;
        let orig_lcy = orig_l.y as f32 + (orig_l.h as f32 - 1.0) * 0.5;
        let next_lcx = next_local.x as f32 + (next_local.w as f32 - 1.0) * 0.5;
        let next_lcy = next_local.y as f32 + (next_local.h as f32 - 1.0) * 0.5;
        let dlx = next_lcx - orig_lcx;
        let dly = next_lcy - orig_lcy;
        let new_cx = orig_obb.cx + dlx * c - dly * sn;
        let new_cy = orig_obb.cy + dlx * sn + dly * c;
        let hw = (next_local.w as f32 - 1.0) * 0.5;
        let hh = (next_local.h as f32 - 1.0) * 0.5;
        ann.p1 = (round_f32_i16(new_cx - hw), round_f32_i16(new_cy - hh));
        ann.p2 = (round_f32_i16(new_cx + hw), round_f32_i16(new_cy + hh));
        self.sync_captions_for_parent(idx);
    }

    /// Losslessly rotates annotation `idx` by `deg` degrees (smooth 1° precision) from an immutable
    /// snapshot `(orig_p1, orig_p2, orig_pts, base_rot_deg)` around fixed center `(cx, cy)`.
    /// Updates `ann.rot_deg` so the Oriented Bounding Box rotates smoothly with zero drift.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_rotation_from_snapshot(
        &mut self,
        idx: usize,
        orig_p1: (i16, i16),
        orig_p2: (i16, i16),
        orig_pts: &[(i16, i16)],
        base_rot_deg: u16,
        cx: f32,
        cy: f32,
        deg: i32,
    ) {
        if idx >= self.active_len {
            return;
        }
        let delta_deg = deg.rem_euclid(360);
        let new_rot_deg = ((base_rot_deg as i32 + delta_deg).rem_euclid(360)) as u16;
        let (cos_a, sin_a) = cos_sin_deg(delta_deg);
        let rot = |pt: (i16, i16)| -> (i16, i16) {
            if delta_deg == 0 {
                return pt;
            }
            let dx = (pt.0 as f32) - cx;
            let dy = (pt.1 as f32) - cy;
            (
                round_f32_i16(cx + dx * cos_a - dy * sin_a),
                round_f32_i16(cy + dx * sin_a + dy * cos_a),
            )
        };

        let ann = &mut self.items[idx];
        match ann.kind {
            ToolKind::RectOutline
            | ToolKind::RectFilled
            | ToolKind::Circle
            | ToolKind::CircleFilled => {
                // Keep unrotated `p1/p2` intact and store the exact 1° orientation in `rot_deg`
                // so both the shape and its OBB rotate smoothly with zero distortion.
                ann.p1 = orig_p1;
                ann.p2 = orig_p2;
                ann.rot_deg = new_rot_deg;
            }
            ToolKind::Pixelate => {
                // Filter bands remain axis-aligned; toggle aspect ratio on odd 15° steps.
                let swapped = (((delta_deg + 7) / 15) & 1) != 0;
                let hw = ((orig_p2.0 as f32) - (orig_p1.0 as f32)).abs() * 0.5;
                let hh = ((orig_p2.1 as f32) - (orig_p1.1 as f32)).abs() * 0.5;
                let (rx, ry) = if swapped { (hh, hw) } else { (hw, hh) };
                ann.p1 = (round_f32_i16(cx - rx), round_f32_i16(cy - ry));
                ann.p2 = (round_f32_i16(cx + rx), round_f32_i16(cy + ry));
                ann.rot_deg = 0;
            }
            ToolKind::Pencil | ToolKind::Marker | ToolKind::Blur => {
                ann.p1 = rot(orig_p1);
                ann.p2 = rot(orig_p2);
                ann.rot_deg = new_rot_deg;
                let pid = ann.extra_id as usize;
                if let Some(&(start, len)) = self.pencil_ranges.get(pid) {
                    let s = start as usize;
                    let e = s.saturating_add(len as usize).min(self.pencil_points.len());
                    let count = (e - s).min(orig_pts.len());
                    for i in 0..count {
                        self.pencil_points[s + i] = rot(orig_pts[i]);
                    }
                }
            }
            _ => {
                ann.p1 = rot(orig_p1);
                ann.p2 = rot(orig_p2);
                ann.rot_deg = new_rot_deg;
            }
        }
        self.sync_captions_for_parent(idx);
    }

    /// Rotates annotation `idx` by `+15°` (clockwise) or `-15°` (`ccw = true`) around its OBB center.
    pub fn rotate_15deg(&mut self, idx: usize, ccw: bool) {
        if idx >= self.active_len {
            return;
        }
        let ann = self.items[idx];
        let obb = self.oriented_box(&ann);
        let pts = if ann.kind.is_freehand() {
            self.pencil_points(ann.extra_id).to_vec()
        } else {
            Vec::new()
        };
        self.apply_rotation_from_snapshot(
            idx,
            ann.p1,
            ann.p2,
            &pts,
            ann.rot_deg,
            obb.cx,
            obb.cy,
            if ccw { -15 } else { 15 },
        );
    }

    /// Hit-tests active annotations from topmost (newest) to bottommost, returning the index.
    #[must_use]
    pub fn hit_test(&self, x: i32, y: i32) -> Option<usize> {
        let seg_dist_sq = |px: i32, py: i32, a: (i16, i16), b: (i16, i16)| -> i64 {
            let ax = a.0 as i64;
            let ay = a.1 as i64;
            let bx = b.0 as i64;
            let by = b.1 as i64;
            let abx = bx - ax;
            let aby = by - ay;
            let apx = px as i64 - ax;
            let apy = py as i64 - ay;
            let len2 = abx * abx + aby * aby;
            if len2 == 0 {
                return apx * apx + apy * apy;
            }
            let num = (apx * abx + apy * aby).clamp(0, len2);
            let cx = ax * len2 + abx * num;
            let cy = ay * len2 + aby * num;
            let dx = (px as i64 * len2 - cx) / len2;
            let dy = (py as i64 * len2 - cy) / len2;
            dx * dx + dy * dy
        };

        for idx in (0..self.active_len).rev() {
            let ann = &self.items[idx];
            let hit = match ann.kind {
                ToolKind::Line | ToolKind::Arrow | ToolKind::Dimension => {
                    let tol = (ann.thickness as i64 + 8).max(10);
                    seg_dist_sq(x, y, ann.p1, ann.p2) <= tol * tol
                }
                ToolKind::Pencil | ToolKind::Marker | ToolKind::Blur => {
                    let pts = self.pencil_points(ann.extra_id);
                    let tol = if matches!(ann.kind, ToolKind::Marker | ToolKind::Blur) {
                        (((ann.thickness as i64) * 3).max(12) / 2 + 6).max(10)
                    } else {
                        (ann.thickness as i64 + 8).max(10)
                    };
                    let tol2 = tol * tol;
                    if pts.is_empty() {
                        seg_dist_sq(x, y, ann.p1, ann.p2) <= tol2
                    } else if pts.len() == 1 {
                        seg_dist_sq(x, y, pts[0], pts[0]) <= tol2
                    } else {
                        pts.windows(2).any(|w| seg_dist_sq(x, y, w[0], w[1]) <= tol2)
                    }
                }
                ToolKind::RectOutline
                | ToolKind::RectFilled
                | ToolKind::Circle
                | ToolKind::CircleFilled
                    if ann.rot_deg % 360 != 0 =>
                {
                    let obb = self.oriented_box(ann);
                    let (lx, ly) = obb.screen_to_local(x, y);
                    let r = obb.local_rect;
                    let pad = (ann.thickness as i32 / 2 + 4).max(4);
                    lx >= r.x - pad
                        && i64::from(lx) <= r.right() + i64::from(pad)
                        && ly >= r.y - pad
                        && i64::from(ly) <= r.bottom() + i64::from(pad)
                }
                ToolKind::Select | ToolKind::Eraser => false,
                _ => {
                    let r = self.bounds(ann);
                    x >= r.x - 4
                        && i64::from(x) <= r.right() + 4
                        && y >= r.y - 4
                        && i64::from(y) <= r.bottom() + 4
                }
            };
            if hit {
                return Some(idx);
            }
        }
        None
    }

    #[inline]
    pub fn can_undo(&self) -> bool {
        self.active_len > 0
    }

    #[inline]
    pub fn can_redo(&self) -> bool {
        self.active_len < self.items.len()
    }

    /// Pushes a new annotation, discarding any previously undone redo branch.
    pub fn push(&mut self, ann: Annotation) -> usize {
        if self.active_len < self.items.len() {
            self.items.truncate(self.active_len);
        }
        self.items.push(ann);
        self.active_len = self.items.len();
        self.active_len - 1
    }

    /// Returns a mutable reference to the most recently pushed active annotation.
    #[inline]
    pub fn last_active_mut(&mut self) -> Option<&mut Annotation> {
        if self.active_len == 0 {
            None
        } else {
            self.items.get_mut(self.active_len - 1)
        }
    }

    /// Undoes the last active annotation, returning it for `DirtyRect` invalidation.
    pub fn undo(&mut self) -> Option<Annotation> {
        if self.active_len == 0 {
            return None;
        }
        self.active_len -= 1;
        self.items.get(self.active_len).copied()
    }

    /// Redoes the next undone annotation, returning it for `DirtyRect` invalidation.
    pub fn redo(&mut self) -> Option<Annotation> {
        if self.active_len >= self.items.len() {
            return None;
        }
        let ann = self.items[self.active_len];
        self.active_len += 1;
        Some(ann)
    }

    /// Starts a new polyline in the flat pencil point pool and returns its `extra_id`.
    pub fn begin_pencil_stroke(&mut self, start: (i16, i16)) -> u16 {
        let start_idx = self.pencil_points.len() as u32;
        self.pencil_points.push(start);
        let id = self.pencil_ranges.len();
        self.pencil_ranges.push((start_idx, 1));
        id.min(u16::MAX as usize) as u16
    }

    /// Appends a point to the current pencil stroke `id`.
    pub fn append_pencil_point(&mut self, id: u16, pt: (i16, i16)) {
        let idx = id as usize;
        if let Some(range) = self.pencil_ranges.get_mut(idx) {
            if let Some(&last) = self.pencil_points.last() {
                if last == pt {
                    return;
                }
            }
            self.pencil_points.push(pt);
            range.1 = range.1.saturating_add(1);
        }
    }

    /// Returns the point slice for a pencil stroke `id`.
    #[inline]
    pub fn pencil_points(&self, id: u16) -> &[(i16, i16)] {
        let Some(&(start, len)) = self.pencil_ranges.get(id as usize) else {
            return &[];
        };
        let s = start as usize;
        let e = s.saturating_add(len as usize).min(self.pencil_points.len());
        &self.pencil_points[s..e]
    }

    /// Allocates a new text entry and returns its `extra_id`.
    pub fn alloc_text(
        &mut self,
        font_size: u16,
        font_family: FontFamily,
        bold: bool,
        italic: bool,
    ) -> u16 {
        let id = self.texts.len();
        self.texts.push(TextGlyphEntry {
            text: String::new(),
            font_size,
            font_family,
            bold,
            italic,
            angle_mdeg: 0,
            centered: false,
            parent_idx: None,
            caption_pos: TextPosition::Top,
            caption_offset: (0, 0),
            width: 0,
            height: 0,
            alpha: Box::new([]),
        });
        id.min(u16::MAX as usize) as u16
    }

    #[inline]
    pub fn text_entry(&self, id: u16) -> Option<&TextGlyphEntry> {
        self.texts.get(id as usize)
    }

    #[inline]
    pub fn text_entry_mut(&mut self, id: u16) -> Option<&mut TextGlyphEntry> {
        self.texts.get_mut(id as usize)
    }

    /// Updates the color of the active Text annotation with `extra_id == tid` live.
    pub fn set_text_color(&mut self, tid: u16, color: u32) -> bool {
        if let Some(ann) = self.items[..self.active_len]
            .iter_mut()
            .rev()
            .find(|a| a.kind == ToolKind::Text && a.extra_id == tid)
        {
            ann.color = color | 0xFF00_0000;
            return true;
        }
        false
    }

    /// Computes a conservative screen-space bounding rectangle for `ann` (for `DirtyRect` & culling).
    #[must_use]
    pub fn bounds(&self, ann: &Annotation) -> Rect {
        let pad = (ann.thickness as i32).max(2) + 10;
        match ann.kind {
            ToolKind::Pencil => {
                if ann.rot_deg % 360 != 0 {
                    return self.oriented_box(ann).aabb(pad);
                }
                let pts = self.pencil_points(ann.extra_id);
                if pts.is_empty() {
                    return Rect::new(
                        ann.p1.0 as i32 - pad,
                        ann.p1.1 as i32 - pad,
                        (pad * 2) as u32,
                        (pad * 2) as u32,
                    );
                }
                let mut min_x = pts[0].0 as i32;
                let mut max_x = min_x;
                let mut min_y = pts[0].1 as i32;
                let mut max_y = min_y;
                for &(x, y) in pts {
                    min_x = min_x.min(x as i32);
                    max_x = max_x.max(x as i32);
                    min_y = min_y.min(y as i32);
                    max_y = max_y.max(y as i32);
                }
                Rect::new(
                    min_x - pad,
                    min_y - pad,
                    (max_x - min_x + pad * 2 + 1) as u32,
                    (max_y - min_y + pad * 2 + 1) as u32,
                )
            }
            ToolKind::Counter => {
                let r = (ann.thickness as i32 * 2 + 12).max(16);
                Rect::new(
                    ann.p1.0 as i32 - r - 4,
                    ann.p1.1 as i32 - r - 4,
                    ((r + 4) * 2 + 1) as u32,
                    ((r + 4) * 2 + 1) as u32,
                )
            }
            ToolKind::Text => {
                if let Some(t) = self.text_entry(ann.extra_id) {
                    let w = t.width.max(180) as f32;
                    let h = t.height.max(t.font_size as u32 + 6) as f32;
                    if t.centered || t.angle_mdeg != 0 {
                        let (sin_a, cos_a) = sin_cos_mdeg(t.angle_mdeg);
                        let half_w = ((w * cos_a.abs() + h * sin_a.abs()) * 0.5 + 24.0) as i32;
                        let half_h = ((w * sin_a.abs() + h * cos_a.abs()) * 0.5 + 36.0) as i32;
                        Rect::new(
                            ann.p1.0 as i32 - half_w,
                            ann.p1.1 as i32 - half_h,
                            (half_w * 2 + 2) as u32,
                            (half_h * 2 + 2) as u32,
                        )
                    } else {
                        Rect::new(
                            ann.p1.0 as i32 - 8,
                            ann.p1.1 as i32 - 32,
                            (w as u32) + 28,
                            (h as u32) + 44,
                        )
                    }
                } else {
                    Rect::new(ann.p1.0 as i32 - 8, ann.p1.1 as i32 - 32, 208, 70)
                }
            }
            ToolKind::Marker | ToolKind::Blur => {
                let m_pad = ((ann.thickness as i32 * 3).max(12) / 2) + 8;
                if ann.rot_deg % 360 != 0 {
                    return self.oriented_box(ann).aabb(m_pad);
                }
                let pts = self.pencil_points(ann.extra_id);
                if !pts.is_empty() {
                    let mut min_x = pts[0].0 as i32;
                    let mut max_x = min_x;
                    let mut min_y = pts[0].1 as i32;
                    let mut max_y = min_y;
                    for &(x, y) in pts {
                        min_x = min_x.min(x as i32);
                        max_x = max_x.max(x as i32);
                        min_y = min_y.min(y as i32);
                        max_y = max_y.max(y as i32);
                    }
                    return Rect::new(
                        min_x - m_pad,
                        min_y - m_pad,
                        (max_x - min_x + m_pad * 2 + 1) as u32,
                        (max_y - min_y + m_pad * 2 + 1) as u32,
                    );
                }
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32) - m_pad;
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32) - m_pad;
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32) + m_pad;
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32) + m_pad;
                Rect::new(x1, y1, (x2 - x1 + 1).max(1) as u32, (y2 - y1 + 1).max(1) as u32)
            }
            ToolKind::Arrow => {
                // Arrowhead wings extend `head_w = (thickness * 3 + 10) / 2 + 2` + stroke radius.
                let a_pad = (ann.thickness as i32) * 2 + 16;
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32) - a_pad;
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32) - a_pad;
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32) + a_pad;
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32) + a_pad;
                Rect::new(x1, y1, (x2 - x1 + 1).max(1) as u32, (y2 - y1 + 1).max(1) as u32)
            }
            ToolKind::Dimension => {
                // Extension ticks extend `tick_half = thickness * 2 + 7` + stroke radius.
                let d_pad = (ann.thickness as i32) * 3 + 18;
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32) - d_pad;
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32) - d_pad;
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32) + d_pad;
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32) + d_pad;
                Rect::new(x1, y1, (x2 - x1 + 1).max(1) as u32, (y2 - y1 + 1).max(1) as u32)
            }
            ToolKind::RectOutline
            | ToolKind::RectFilled
            | ToolKind::Circle
            | ToolKind::CircleFilled
                if ann.rot_deg % 360 != 0 =>
            {
                self.oriented_box(ann).aabb(pad)
            }
            _ => {
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32) - pad;
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32) - pad;
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32) + pad;
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32) + pad;
                Rect::new(x1, y1, (x2 - x1 + 1).max(1) as u32, (y2 - y1 + 1).max(1) as u32)
            }
        }
    }

    /// Computes the exact conservative dirty/visibility rectangle covering an annotation PLUS
    /// its oriented selection frame, 8 grab handles, and protruding rotation stem/knob.
    #[must_use]
    pub fn selection_visual_bounds(&self, ann: &Annotation) -> Rect {
        let base = self.bounds(ann);
        let mut r = Rect::new(
            base.x - 10,
            base.y - 10,
            base.w.saturating_add(20),
            base.h.saturating_add(20),
        );
        let obb = self.oriented_box(ann);
        r = r.union(obb.aabb(12));
        if ann.kind.is_rotatable() {
            let (kx, ky) = obb.rotate_handle();
            r = r.union(Rect::new(kx - 14, ky - 14, 29, 29));
        }
        r
    }

    /// Estimates heap memory used by all annotations and point/text pools in bytes.
    #[must_use]
    pub fn estimated_heap_bytes(&self) -> usize {
        let items_b = self.items.capacity() * core::mem::size_of::<Annotation>();
        let pts_b = self.pencil_points.capacity() * core::mem::size_of::<(i16, i16)>();
        let ranges_b = self.pencil_ranges.capacity() * core::mem::size_of::<(u32, u32)>();
        let text_b: usize = self
            .texts
            .iter()
            .map(|t| t.text.capacity() + t.alpha.len())
            .sum();
        items_b + pts_b + ranges_b + text_b
    }
}

type ClipSeg = ((i16, i16), (i16, i16));

/// Clips segment `a -> b` against the open eraser circle `(cx, cy, r)`.
/// Returns `(before_cut_seg, after_cut_seg, did_cut)`.
fn clip_segment_outside_circle(
    a: (i16, i16),
    b: (i16, i16),
    cx: f32,
    cy: f32,
    r: f32,
) -> (Option<ClipSeg>, Option<ClipSeg>, bool) {
    let ax = a.0 as f32;
    let ay = a.1 as f32;
    let bx = b.0 as f32;
    let by = b.1 as f32;
    let dx = bx - ax;
    let dy = by - ay;
    let fx = ax - cx;
    let fy = ay - cy;
    let aa = dx * dx + dy * dy;
    let cc = fx * fx + fy * fy - r * r;
    if aa < 1e-6 {
        return if cc > 0.0 {
            (Some((a, b)), None, false)
        } else {
            (None, None, true)
        };
    }
    let bb = 2.0 * (fx * dx + fy * dy);
    let disc = bb * bb - 4.0 * aa * cc;
    if disc <= 0.0 {
        return (Some((a, b)), None, false);
    }
    let s = sqrt_approx(disc);
    let inv2a = 0.5 / aa;
    let t1 = (-bb - s) * inv2a;
    let t2 = (-bb + s) * inv2a;
    if t2 <= 0.0 || t1 >= 1.0 {
        return (Some((a, b)), None, false);
    }
    if t1 <= 0.0 && t2 >= 1.0 {
        return (None, None, true);
    }
    let pt_at = |t: f32| (round_f32_i16(ax + dx * t), round_f32_i16(ay + dy * t));
    if t1 > 0.0 && t2 < 1.0 {
        (Some((a, pt_at(t1))), Some((pt_at(t2), b)), true)
    } else if t1 > 0.0 {
        (Some((a, pt_at(t1))), None, true)
    } else {
        (None, Some((pt_at(t2), b)), true)
    }
}

type PolylineSplit = (bool, Vec<(i16, i16)>, Vec<(usize, usize)>);

/// Splits a freehand polyline into 0, 1, or more surviving sub-polylines outside `(cx, cy, r)`
/// using a single flat point buffer + `(start, len)` span list (zero nested `Vec<Vec<_>>` allocs,
/// and zero allocations at all when no segment intersects the eraser circle).
fn split_polyline_outside_circle(
    pts: &[(i16, i16)],
    cx: f32,
    cy: f32,
    r: f32,
) -> PolylineSplit {
    if pts.is_empty() {
        return (false, Vec::new(), Vec::new());
    }
    if pts.len() == 1 {
        let dx = pts[0].0 as f32 - cx;
        let dy = pts[0].1 as f32 - cy;
        if dx * dx + dy * dy <= r * r {
            return (true, Vec::new(), Vec::new());
        }
        return (false, Vec::new(), Vec::new());
    }

    // Fast zero-alloc reject when no segment intersects `(cx, cy, r)`.
    let any_cut = pts
        .windows(2)
        .any(|w| clip_segment_outside_circle(w[0], w[1], cx, cy, r).2);
    if !any_cut {
        return (false, Vec::new(), Vec::new());
    }

    let mut flat: Vec<(i16, i16)> = Vec::with_capacity(pts.len() + 4);
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(4);
    let mut cur_start = 0usize;

    let flush = |flat: &mut Vec<(i16, i16)>, spans: &mut Vec<(usize, usize)>, cur_start: &mut usize| {
        let seg = &flat[*cur_start..];
        if seg.len() >= 2 {
            let mut total_span = 0i32;
            for w in seg.windows(2) {
                total_span += (w[1].0 as i32 - w[0].0 as i32)
                    .abs()
                    .max((w[1].1 as i32 - w[0].1 as i32).abs());
            }
            if total_span >= 2 {
                spans.push((*cur_start, seg.len()));
                *cur_start = flat.len();
                return;
            }
        }
        flat.truncate(*cur_start);
    };

    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (p1_opt, p2_opt, cut) = clip_segment_outside_circle(a, b, cx, cy, r);
        if !cut {
            if flat.len() == cur_start {
                flat.push(a);
            }
            if flat.last() != Some(&b) {
                flat.push(b);
            }
        } else {
            if let Some((s0, s1)) = p1_opt {
                if flat.len() == cur_start {
                    flat.push(s0);
                }
                if flat.last() != Some(&s1) {
                    flat.push(s1);
                }
            }
            flush(&mut flat, &mut spans, &mut cur_start);
            if let Some((s0, s1)) = p2_opt {
                flat.push(s0);
                if s1 != s0 {
                    flat.push(s1);
                }
            }
        }
    }
    flush(&mut flat, &mut spans, &mut cur_start);
    (true, flat, spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_and_branch_truncation() {
        let mut store = AnnotationStore::new();
        let a1 = Annotation {
            kind: ToolKind::Line,
            color: 0xFFFF_0000,
            thickness: 3,
            stroke_style: StrokeStyle::Solid,
            p1: (0, 0),
            p2: (10, 10),
            extra_id: 0,
            rot_deg: 0,
        };
        let a2 = Annotation {
            kind: ToolKind::RectOutline,
            color: 0xFF00_FF00,
            thickness: 2,
            stroke_style: StrokeStyle::Solid,
            p1: (20, 20),
            p2: (50, 50),
            extra_id: 0,
            rot_deg: 0,
        };

        store.push(a1);
        store.push(a2);
        assert_eq!(store.len(), 2);

        assert_eq!(store.undo(), Some(a2));
        assert_eq!(store.len(), 1);
        assert!(store.can_redo());

        assert_eq!(store.redo(), Some(a2));
        assert_eq!(store.len(), 2);

        // Undo then push a new item -> truncates old redo branch.
        store.undo();
        store.push(a1);
        assert!(!store.can_redo());
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn fifty_strokes_stay_far_under_100kb() {
        let mut store = AnnotationStore::new();
        for i in 0..50u16 {
            let id = store.begin_pencil_stroke((i as i16 * 5, 10));
            for step in 1..40i16 {
                store.append_pencil_point(id, (i as i16 * 5 + step, 10 + step));
            }
            store.push(Annotation {
                kind: ToolKind::Pencil,
                color: 0xFFFF_0000,
                thickness: 3,
                stroke_style: StrokeStyle::Solid,
                p1: (i as i16 * 5, 10),
                p2: (i as i16 * 5 + 39, 49),
                extra_id: id,
                rot_deg: 0,
            });
        }
        assert_eq!(store.len(), 50);
        // Gate 3: 50 consecutive strokes must increase RAM by < 100 KB.
        assert!(store.estimated_heap_bytes() < 100 * 1024);
    }

    #[test]
    fn oriented_box_rotates_with_pencil_and_rect_without_aabb_bloat() {
        let mut store = AnnotationStore::new();
        // Horizontal 100×20 Pencil bar.
        let pid = store.begin_pencil_stroke((100, 100));
        store.append_pencil_point(pid, (200, 100));
        store.append_pencil_point(pid, (200, 120));
        store.append_pencil_point(pid, (100, 120));
        let p_idx = store.push(Annotation {
            kind: ToolKind::Pencil,
            color: 0xFFFF_0000,
            thickness: 3,
            stroke_style: StrokeStyle::Solid,
            p1: (100, 100),
            p2: (100, 120),
            extra_id: pid,
            rot_deg: 0,
        });
        let obb0 = store.oriented_box(store.get(p_idx).unwrap());
        assert_eq!(obb0.local_rect.w, 101);
        assert_eq!(obb0.local_rect.h, 21);

        // Rotate +45° (3 × 15°): OBB keeps ~101×21 dimensions and rotates its corners (NOT AABB!).
        for _ in 0..3 {
            store.rotate_15deg(p_idx, false);
        }
        let ann_p = *store.get(p_idx).unwrap();
        assert_eq!(ann_p.rot_deg, 45);
        let obb45 = store.oriented_box(&ann_p);
        assert!(!obb45.is_axis_aligned());
        assert!((obb45.local_rect.w as i32 - 101).abs() <= 2);
        assert!((obb45.local_rect.h as i32 - 21).abs() <= 2);
        // Meanwhile the naive AABB would have inflated to ~85×85!
        let aabb45 = obb45.aabb(0);
        assert!(aabb45.h > 70, "expected rotated AABB height > 70, got {}", aabb45.h);

        // Rectangle also rotates smoothly by 45° while keeping unrotated local width/height.
        let r_idx = store.push(Annotation {
            kind: ToolKind::RectOutline,
            color: 0xFF00_FF00,
            thickness: 4,
            stroke_style: StrokeStyle::Solid,
            p1: (100, 200),
            p2: (200, 240),
            extra_id: 0,
            rot_deg: 0,
        });
        for _ in 0..3 {
            store.rotate_15deg(r_idx, false);
        }
        let ann_r = *store.get(r_idx).unwrap();
        assert_eq!(ann_r.rot_deg, 45);
        let robb = store.oriented_box(&ann_r);
        assert_eq!(robb.local_rect.w, 101);
        assert_eq!(robb.local_rect.h, 41);
        assert!(!robb.is_axis_aligned());
        // Hit-test inside rotated rect center succeeds, while old unrotated bottom-left corner misses.
        assert_eq!(store.hit_test(150, 220), Some(r_idx));
        assert_ne!(store.hit_test(102, 238), Some(r_idx));
    }

    #[test]
    fn partial_eraser_splits_pencil_and_line_into_independent_segments() {
        let mut store = AnnotationStore::new();
        // Background rectangle beneath the pencil stroke.
        store.push(Annotation {
            kind: ToolKind::RectOutline,
            color: 0xFF00_FF00,
            thickness: 3,
            stroke_style: StrokeStyle::Solid,
            p1: (50, 50),
            p2: (250, 150),
            extra_id: 0,
            rot_deg: 0,
        });
        // Long horizontal Pencil stroke from x=60..240 at y=100 (only 2 vertices!).
        let pid = store.begin_pencil_stroke((60, 100));
        store.append_pencil_point(pid, (240, 100));
        store.push(Annotation {
            kind: ToolKind::Pencil,
            color: 0xFFFF_0000,
            thickness: 4,
            stroke_style: StrokeStyle::Solid,
            p1: (60, 100),
            p2: (240, 100),
            extra_id: pid,
            rot_deg: 0,
        });
        // Horizontal Line from x=60..240 at y=200.
        store.push(Annotation {
            kind: ToolKind::Line,
            color: 0xFF00_00FF,
            thickness: 3,
            stroke_style: StrokeStyle::Solid,
            p1: (60, 200),
            p2: (240, 200),
            extra_id: 0,
            rot_deg: 0,
        });

        // Erase middle of Pencil stroke at (150, 100) with radius 20:
        // -> splits Pencil into 2 strokes (60..130 and 170..240) AND keeps background Rect intact!
        assert!(store.erase_partial_at(150, 100, 20.0).is_some());
        assert_eq!(store.len(), 4); // Rect + Left Pencil + Right Pencil + Line
        assert_eq!(store.get(0).unwrap().kind, ToolKind::RectOutline);
        let left_pts = store.pencil_points(store.get(1).unwrap().extra_id);
        let right_pts = store.pencil_points(store.get(2).unwrap().extra_id);
        assert_eq!(left_pts[0], (60, 100));
        assert!((left_pts[left_pts.len() - 1].0 - 130).abs() <= 1);
        assert!((right_pts[0].0 - 170).abs() <= 1);
        assert_eq!(right_pts[right_pts.len() - 1], (240, 100));
        // Middle gap is now empty (not hit by Pencil), while both halves are independently selectable!
        assert_eq!(store.hit_test(90, 100), Some(1));
        assert_eq!(store.hit_test(210, 100), Some(2));
        assert_eq!(store.hit_test(150, 100), Some(0)); // falls through to Rect beneath

        // Erase middle of Line at (150, 200) with radius 15 -> splits Line into 2 Lines!
        assert!(store.erase_partial_at(150, 200, 15.0).is_some());
        assert_eq!(store.len(), 5);
        assert_eq!(store.get(3).unwrap().p1, (60, 200));
        assert!((store.get(3).unwrap().p2.0 - 135).abs() <= 1);
        assert!((store.get(4).unwrap().p1.0 - 165).abs() <= 1);
        assert_eq!(store.get(4).unwrap().p2, (240, 200));

        // Erasing directly on the Rect (no Pencil/Line there) deletes the whole Rect.
        assert!(store.erase_partial_at(150, 50, 14.0).is_some());
        assert_eq!(store.len(), 4);
        assert!(store.active().iter().all(|a| a.kind != ToolKind::RectOutline));
    }

    #[test]
    fn manually_moved_caption_rotates_continuously_360_without_jumping() {
        let mut store = AnnotationStore::new();
        // 1. RectOutline centered at (200, 200)
        let rect_idx = store.push(Annotation {
            kind: ToolKind::RectOutline,
            color: 0xFFFF_0000,
            thickness: 3,
            stroke_style: StrokeStyle::Solid,
            p1: (150, 170),
            p2: (250, 230),
            extra_id: 0,
            rot_deg: 0,
        });
        let tid = store.alloc_text(20, FontFamily::Sans, false, false);
        let (ax, ay, angle_mdeg, centered) =
            caption_anchor_for_shape_at(store.get(rect_idx).unwrap(), 20, TextPosition::Top)
                .unwrap();
        if let Some(e) = store.text_entry_mut(tid) {
            e.parent_idx = Some(rect_idx);
            e.caption_pos = TextPosition::Top;
            e.angle_mdeg = angle_mdeg;
            e.centered = centered;
        }
        let cap_idx = store.push(Annotation {
            kind: ToolKind::Text,
            color: 0xFFFF_0000,
            thickness: 2,
            stroke_style: StrokeStyle::Solid,
            p1: (ax as i16, ay as i16),
            p2: (ax as i16, ay as i16),
            extra_id: tid,
            rot_deg: 0,
        });

        // Manually drag caption by (+60, -40) with mouse.
        store.translate(cap_idx, 60, -40);
        let start_pt = store.get(cap_idx).unwrap().p1;
        let dx0 = (start_pt.0 as i32 - 200) as f32;
        let dy0 = (start_pt.1 as i32 - 200) as f32;
        let r0 = crate::math::sqrt_f32(dx0 * dx0 + dy0 * dy0);

        let mut prev_pt = start_pt;
        for deg in (10..=360).step_by(10) {
            if let Some(a) = store.get_mut(rect_idx) {
                a.rot_deg = (deg % 360) as u16;
            }
            store.sync_captions_for_parent(rect_idx);
            let cur_pt = store.get(cap_idx).unwrap().p1;
            let step_dx = (cur_pt.0 as i32 - prev_pt.0 as i32) as f32;
            let step_dy = (cur_pt.1 as i32 - prev_pt.1 as i32) as f32;
            let step_dist = crate::math::sqrt_f32(step_dx * step_dx + step_dy * step_dy);
            // 10° step on radius ~105px is ~18.3px; any 180° flip jump would be > 100px!
            assert!(
                step_dist < 25.0,
                "caption jumped at deg={deg}: prev={prev_pt:?} cur={cur_pt:?} dist={step_dist}"
            );
            let r_cur = crate::math::sqrt_f32(
                ((cur_pt.0 as i32 - 200) as f32) * ((cur_pt.0 as i32 - 200) as f32)
                    + ((cur_pt.1 as i32 - 200) as f32) * ((cur_pt.1 as i32 - 200) as f32),
            );
            assert!(
                (r_cur - r0).abs() <= 2.5,
                "orbit radius drifted at deg={deg}: r0={r0} r_cur={r_cur}"
            );
            prev_pt = cur_pt;
        }
        // Full 360° returns to exact starting point.
        assert!((prev_pt.0 - start_pt.0).abs() <= 1 && (prev_pt.1 - start_pt.1).abs() <= 1);

        // 2. Arrow centered at (300, 300) rotated continuously 0° -> 360° with manual caption offset.
        let arrow_idx = store.push(Annotation {
            kind: ToolKind::Arrow,
            color: 0xFF00_FF00,
            thickness: 3,
            stroke_style: StrokeStyle::Solid,
            p1: (250, 300),
            p2: (350, 300),
            extra_id: 0,
            rot_deg: 0,
        });
        let tid2 = store.alloc_text(20, FontFamily::Sans, false, false);
        let (ax2, ay2, ang2, cen2) =
            caption_anchor_for_shape_at(store.get(arrow_idx).unwrap(), 20, TextPosition::Top)
                .unwrap();
        if let Some(e) = store.text_entry_mut(tid2) {
            e.parent_idx = Some(arrow_idx);
            e.caption_pos = TextPosition::Top;
            e.angle_mdeg = ang2;
            e.centered = cen2;
        }
        let cap2_idx = store.push(Annotation {
            kind: ToolKind::Text,
            color: 0xFF00_FF00,
            thickness: 2,
            stroke_style: StrokeStyle::Solid,
            p1: (ax2 as i16, ay2 as i16),
            p2: (ax2 as i16, ay2 as i16),
            extra_id: tid2,
            rot_deg: 0,
        });
        store.translate(cap2_idx, 45, -35);
        let start2 = store.get(cap2_idx).unwrap().p1;
        let mut prev2 = start2;
        for deg in (10..=360).step_by(10) {
            let (s, c) = crate::math::sin_cos_deg(deg as f32);
            if let Some(a) = store.get_mut(arrow_idx) {
                a.p1 = (round_f32_i16(300.0 - 50.0 * c), round_f32_i16(300.0 - 50.0 * s));
                a.p2 = (round_f32_i16(300.0 + 50.0 * c), round_f32_i16(300.0 + 50.0 * s));
            }
            store.sync_captions_for_parent(arrow_idx);
            let cur2 = store.get(cap2_idx).unwrap().p1;
            let step_dx = (cur2.0 as i32 - prev2.0 as i32) as f32;
            let step_dy = (cur2.1 as i32 - prev2.1 as i32) as f32;
            let step_dist = crate::math::sqrt_f32(step_dx * step_dx + step_dy * step_dy);
            assert!(
                step_dist < 25.0,
                "arrow caption jumped at deg={deg}: prev={prev2:?} cur={cur2:?} dist={step_dist}"
            );
            prev2 = cur2;
        }
        assert!((prev2.0 - start2.0).abs() <= 2 && (prev2.1 - start2.1).abs() <= 2);
    }
}
