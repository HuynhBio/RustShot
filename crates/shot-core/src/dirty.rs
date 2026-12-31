//! Dirty-rectangle tracking and bounded-scratch banded iteration.
//!
//! Guarantees Single-Buffer + Dirty-Rect compositing never allocates more than
//! `SCRATCH_BUF_BYTES` (~512 KB) regardless of screen resolution.

use crate::Rect;

/// Maximum scratch buffer size in `u32` BGRA pixels (`131_072 * 4 = 524_288` bytes = 512 KB).
pub const SCRATCH_BUF_PIXELS: usize = 131_072;

/// Tracks the minimal invalidated screen region that needs recompositing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtyRegion {
    rect: Option<Rect>,
}

impl DirtyRegion {
    #[inline]
    pub const fn new() -> Self {
        Self { rect: None }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.rect.is_none()
    }

    #[inline]
    pub const fn peek(&self) -> Option<Rect> {
        self.rect
    }

    /// Marks `r` as dirty, merging it with any pending dirty rectangle.
    pub fn mark(&mut self, r: Rect) {
        if r.is_empty() {
            return;
        }
        self.rect = Some(match self.rect {
            Some(existing) => existing.union(r),
            None => r,
        });
    }

    /// Marks the entire surface `(0, 0, width, height)` as dirty.
    pub fn mark_full(&mut self, width: u32, height: u32) {
        self.mark(Rect::new(0, 0, width, height));
    }

    /// Takes and clears the pending dirty rectangle, clamped to `(0, 0, width, height)`.
    pub fn take_clamped(&mut self, width: u32, height: u32) -> Option<Rect> {
        let pending = self.rect.take()?;
        pending.intersect(Rect::new(0, 0, width, height))
    }

    /// Splits `dirty` into horizontal bands so each band has `band.w * band.h <= max_pixels`.
    pub fn for_each_band<F>(dirty: Rect, max_pixels: usize, mut f: F)
    where
        F: FnMut(Rect),
    {
        if dirty.is_empty() || max_pixels == 0 {
            return;
        }
        let w = dirty.w as usize;
        let max_rows = (max_pixels / w).max(1).min(dirty.h as usize) as u32;
        let mut y_off = 0u32;
        while y_off < dirty.h {
            let band_h = (dirty.h - y_off).min(max_rows);
            f(Rect::new(dirty.x, dirty.y + y_off as i32, dirty.w, band_h));
            y_off += band_h;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn dirty_region_merges_and_clamps() {
        let mut dr = DirtyRegion::new();
        assert!(dr.is_empty());
        dr.mark(Rect::new(-10, 5, 30, 20));
        dr.mark(Rect::new(100, 50, 40, 60));
        let taken = dr.take_clamped(120, 100);
        assert_eq!(taken, Some(Rect::new(0, 5, 120, 95)));
        assert!(dr.is_empty());
    }

    #[test]
    fn dirty_region_ignores_empty_rects() {
        let mut dr = DirtyRegion::new();
        dr.mark(Rect::new(10, 10, 0, 50));
        dr.mark(Rect::new(10, 10, 50, 0));
        assert!(dr.is_empty());
    }

    #[test]
    fn banded_iteration_covers_4k_within_512kb_budget() {
        let full_4k = Rect::new(0, 0, 3840, 2160);
        let mut bands = Vec::new();
        DirtyRegion::for_each_band(full_4k, SCRATCH_BUF_PIXELS, |b| bands.push(b));

        assert!(bands.len() > 1);
        let mut expected_y = 0i32;
        let mut total_rows = 0u32;
        for b in &bands {
            assert_eq!(b.x, 0);
            assert_eq!(b.w, 3840);
            assert_eq!(b.y, expected_y);
            assert!((b.w as usize) * (b.h as usize) <= SCRATCH_BUF_PIXELS);
            expected_y += b.h as i32;
            total_rows += b.h;
        }
        assert_eq!(total_rows, 2160);
    }
}

