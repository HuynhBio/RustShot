#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod ai;
pub mod annotation;
pub mod canvas;
pub mod compositor;
pub mod dirty;
pub mod filter;
pub mod fmt_ascii;
pub mod gif;
pub mod ini;
pub(crate) mod math;
pub mod mouse_fx;
pub mod raster;
pub mod rec_ui;
pub mod scroll;
pub mod settings_bar;
pub mod shortcuts;
pub mod state;
pub mod theme;
pub mod toolbar;

use alloc::boxed::Box;

pub use ai::{AiConfig, AiProfile, BgEnginePref, OcrEnginePref};
pub use annotation::{
    Annotation, AnnotationStore, FontFamily, StrokeStyle, TextGlyphEntry, TextPosition, ToolKind,
    ToolStyle, ToolStyleMap,
};
pub use dirty::{DirtyRegion, SCRATCH_BUF_PIXELS};
pub use filter::BgRemoveMode;
pub use ini::{AppConfig, DefaultCaptureMode, Language};
pub use state::{AppState, CursorKind, KeyCode, Modifiers, OverlayAction, OverlayConfig, ResizeHandle};
pub use toolbar::ToolbarButton;

/// Platform-agnostic integer error codes (avoids `core::fmt` bloat in release builds).
pub mod err {
    pub const ERR_INVALID_ARG: i32 = -1;
    pub const ERR_UNSUPPORTED: i32 = -2;
    pub const ERR_NO_DISPLAY: i32 = -3;
    pub const ERR_CAPTURE_FAILED: i32 = -4;
    pub const ERR_ENCODE_FAILED: i32 = -5;
    pub const ERR_IO_FAILED: i32 = -6;
    pub const ERR_SCREEN_NOT_FOUND: i32 = -7;
    pub const ERR_LIBRARY_LOAD: i32 = -8;
    pub const ERR_ALLOC_FAILED: i32 = -9;
    pub const ERR_CANCELLED: i32 = -10;
}

/// Axis-aligned rectangle supporting negative and positive virtual-desktop coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    #[inline]
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    #[inline]
    pub const fn right(&self) -> i64 {
        (self.x as i64) + (self.w as i64)
    }

    #[inline]
    pub const fn bottom(&self) -> i64 {
        (self.y as i64) + (self.h as i64)
    }

    #[inline]
    #[must_use]
    pub const fn contains(&self, px: i32, py: i32) -> bool {
        (px as i64) >= (self.x as i64)
            && (px as i64) < self.right()
            && (py as i64) >= (self.y as i64)
            && (py as i64) < self.bottom()
    }

    /// Computes the intersection of two rectangles, returning `None` if disjoint or empty.
    #[must_use]
    pub fn intersect(&self, other: Self) -> Option<Self> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let x1 = if self.x > other.x { self.x } else { other.x } as i64;
        let y1 = if self.y > other.y { self.y } else { other.y } as i64;
        let x2 = self.right().min(other.right());
        let y2 = self.bottom().min(other.bottom());
        if x2 <= x1 || y2 <= y1 {
            return None;
        }
        Some(Self {
            x: x1 as i32,
            y: y1 as i32,
            w: (x2 - x1) as u32,
            h: (y2 - y1) as u32,
        })
    }

    /// Computes the bounding rectangle enclosing both rectangles.
    #[must_use]
    pub fn union(&self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return *self;
        }
        let x1 = (self.x as i64).min(other.x as i64);
        let y1 = (self.y as i64).min(other.y as i64);
        let x2 = self.right().max(other.right());
        let y2 = self.bottom().max(other.bottom());
        Self {
            x: x1 as i32,
            y: y1 as i32,
            w: (x2 - x1).min(u32::MAX as i64) as u32,
            h: (y2 - y1).min(u32::MAX as i64) as u32,
        }
    }
}

/// Physical monitor metadata in virtual desktop pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    pub index: usize,
    pub bounds: Rect,
    /// Scale factor in thousandths (1000 = 100%, 1500 = 150%, 2000 = 200%).
    pub scale_milli: u32,
    pub primary: bool,
}

/// Single captured screen buffer in native BGRA8888 layout (4 bytes/pixel: `0xAARRGGBB` on little-endian).
pub struct RawImage {
    pub width: u32,
    pub height: u32,
    /// Virtual desktop origin X (may be negative on multi-monitor setups).
    pub origin_x: i32,
    /// Virtual desktop origin Y (may be negative on multi-monitor setups).
    pub origin_y: i32,
    pub pixels: Box<[u32]>,
}

impl RawImage {
    /// Creates a `RawImage` at origin `(0, 0)`.
    #[must_use]
    pub fn new(width: u32, height: u32, pixels: Box<[u32]>) -> Self {
        Self {
            width,
            height,
            origin_x: 0,
            origin_y: 0,
            pixels,
        }
    }

    /// Creates a `RawImage` with explicit virtual desktop origin coordinates.
    #[must_use]
    pub fn with_origin(
        origin_x: i32,
        origin_y: i32,
        width: u32,
        height: u32,
        pixels: Box<[u32]>,
    ) -> Self {
        Self {
            width,
            height,
            origin_x,
            origin_y,
            pixels,
        }
    }

    /// Returns the local image-space bounds `(0, 0, width, height)`.
    #[inline]
    pub const fn full_rect(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    /// Returns the virtual-desktop-space bounds `(origin_x, origin_y, width, height)`.
    #[inline]
    pub const fn virtual_rect(&self) -> Rect {
        Rect::new(self.origin_x, self.origin_y, self.width, self.height)
    }

    /// Clamps a local-space crop rectangle to `[0..width, 0..height]`.
    #[must_use]
    pub fn clamp_crop(&self, crop: Rect) -> Option<Rect> {
        self.full_rect().intersect(crop)
    }

    /// Computes the bounding box of a list of monitor rectangles.
    #[must_use]
    pub fn virtual_bounds(monitors: &[MonitorInfo]) -> Option<Rect> {
        let mut iter = monitors.iter();
        let first = iter.next()?.bounds;
        let mut acc = first;
        for m in iter {
            acc = acc.union(m.bounds);
        }
        if acc.is_empty() {
            None
        } else {
            Some(acc)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn rect_union_handles_negative_multi_monitor_coords() {
        let left = Rect::new(-1920, -200, 1920, 1080);
        let primary = Rect::new(0, 0, 2560, 1440);
        let combined = left.union(primary);
        assert_eq!(combined, Rect::new(-1920, -200, 4480, 1640));
    }

    #[test]
    fn rect_intersect_clamps_correctly() {
        let img = Rect::new(0, 0, 1920, 1080);
        let crop = Rect::new(-100, 50, 500, 2000);
        assert_eq!(img.intersect(crop), Some(Rect::new(0, 50, 400, 1030)));
    }

    #[test]
    fn rect_intersect_disjoint_returns_none() {
        let a = Rect::new(0, 0, 100, 100);
        let b = Rect::new(100, 0, 50, 50);
        assert_eq!(a.intersect(b), None);
    }

    #[test]
    fn raw_image_virtual_and_local_rects() {
        let pixels = vec![0xFF11_2233u32; 4 * 2].into_boxed_slice();
        let img = RawImage::with_origin(-1920, 0, 4, 2, pixels);
        assert_eq!(img.full_rect(), Rect::new(0, 0, 4, 2));
        assert_eq!(img.virtual_rect(), Rect::new(-1920, 0, 4, 2));
        assert_eq!(img.clamp_crop(Rect::new(2, 0, 10, 10)), Some(Rect::new(2, 0, 2, 2)));
    }
}

