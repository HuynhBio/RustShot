//! Flat vector annotation storage with zero-bitmap Undo/Redo (Phase 3).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::Rect;

/// Supported annotation tool kinds (matches `rustshot.md` Section 5.2).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Select,
    Pencil,
    Line,
    Arrow,
    Dimension,
    Marker,
    RectOutline,
    RectFilled,
    Circle,
    Pixelate,
    Blur,
    Counter,
    Text,
}

/// Compact vector annotation stored in a flat `Vec<Annotation>` for zero-bitmap undo/redo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub kind: ToolKind,
    /// ARGB8888 color.
    pub color: u32,
    pub thickness: u8,
    pub p1: (i16, i16),
    pub p2: (i16, i16),
    /// Sequence number for `Counter`, or index into `pencil_ranges` / `texts`.
    pub extra_id: u16,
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
    pub width: u32,
    pub height: u32,
    /// 8-bit coverage alpha mask (`width * height`).
    pub alpha: Box<[u8]>,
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

    /// Removes the active annotation at `idx` (discarding redo branch) and returns it.
    pub fn remove_at(&mut self, idx: usize) -> Option<Annotation> {
        if idx >= self.active_len {
            return None;
        }
        self.items.truncate(self.active_len);
        let removed = self.items.remove(idx);
        self.active_len = self.items.len();
        Some(removed)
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
        if ann.kind == ToolKind::Pencil {
            let pid = ann.extra_id as usize;
            if let Some(&(start, len)) = self.pencil_ranges.get(pid) {
                let s = start as usize;
                let e = s.saturating_add(len as usize).min(self.pencil_points.len());
                for pt in &mut self.pencil_points[s..e] {
                    pt.0 = clamp16(pt.0 as i32 + dx);
                    pt.1 = clamp16(pt.1 as i32 + dy);
                }
            }
        }
    }

    /// Rotates annotation `idx` by `+15°` (clockwise) or `-15°` (`ccw = true`) around its center
    /// using fixed-point integer trigonometry (`cos 15° = 9659/10000`, `sin 15° = 2588/10000`).
    pub fn rotate_15deg(&mut self, idx: usize, ccw: bool) {
        if idx >= self.active_len {
            return;
        }
        let b = self.bounds(&self.items[idx]);
        let cx = b.x + (b.w as i32) / 2;
        let cy = b.y + (b.h as i32) / 2;
        const COS15: i64 = 9659;
        let sin15: i64 = if ccw { -2588 } else { 2588 };
        let rot = |pt: (i16, i16)| -> (i16, i16) {
            let dx = (pt.0 as i64) - (cx as i64);
            let dy = (pt.1 as i64) - (cy as i64);
            let nx = cx as i64 + (dx * COS15 - dy * sin15) / 10_000;
            let ny = cy as i64 + (dx * sin15 + dy * COS15) / 10_000;
            (
                nx.clamp(i16::MIN as i64, i16::MAX as i64) as i16,
                ny.clamp(i16::MIN as i64, i16::MAX as i64) as i16,
            )
        };
        let ann = &mut self.items[idx];
        match ann.kind {
            ToolKind::RectOutline | ToolKind::RectFilled | ToolKind::Circle | ToolKind::Pixelate | ToolKind::Blur => {
                // Swap width & height around center (90° aspect rotation for axis-aligned boxes).
                let hw = ((ann.p2.0 as i32) - (ann.p1.0 as i32)).abs() / 2;
                let hh = ((ann.p2.1 as i32) - (ann.p1.1 as i32)).abs() / 2;
                ann.p1 = (
                    (cx - hh).clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                    (cy - hw).clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                );
                ann.p2 = (
                    (cx + hh).clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                    (cy + hw).clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                );
            }
            ToolKind::Pencil => {
                ann.p1 = rot(ann.p1);
                ann.p2 = rot(ann.p2);
                let pid = ann.extra_id as usize;
                if let Some(&(start, len)) = self.pencil_ranges.get(pid) {
                    let s = start as usize;
                    let e = s.saturating_add(len as usize).min(self.pencil_points.len());
                    for pt in &mut self.pencil_points[s..e] {
                        *pt = rot(*pt);
                    }
                }
            }
            _ => {
                ann.p1 = rot(ann.p1);
                ann.p2 = rot(ann.p2);
            }
        }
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
                ToolKind::Line | ToolKind::Arrow | ToolKind::Dimension | ToolKind::Marker => {
                    let tol = (ann.thickness as i64 + 8).max(10);
                    seg_dist_sq(x, y, ann.p1, ann.p2) <= tol * tol
                }
                ToolKind::Pencil => {
                    let pts = self.pencil_points(ann.extra_id);
                    let tol = (ann.thickness as i64 + 8).max(10);
                    let tol2 = tol * tol;
                    if pts.len() == 1 {
                        seg_dist_sq(x, y, pts[0], pts[0]) <= tol2
                    } else {
                        pts.windows(2).any(|w| seg_dist_sq(x, y, w[0], w[1]) <= tol2)
                    }
                }
                ToolKind::Select => false,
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

    /// Computes a conservative screen-space bounding rectangle for `ann` (for `DirtyRect`).
    #[must_use]
    pub fn bounds(&self, ann: &Annotation) -> Rect {
        let pad = (ann.thickness as i32).max(2) + 8;
        match ann.kind {
            ToolKind::Pencil => {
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
                    ann.p1.0 as i32 - r - 2,
                    ann.p1.1 as i32 - r - 2,
                    ((r + 2) * 2 + 1) as u32,
                    ((r + 2) * 2 + 1) as u32,
                )
            }
            ToolKind::Text => {
                let (w, h) = self
                    .text_entry(ann.extra_id)
                    .map(|t| (t.width.max(180), t.height.max(t.font_size as u32 + 6)))
                    .unwrap_or((180, 26));
                // Include 32px headroom above the box for the live Font/Size/B/I/Color pill.
                Rect::new(ann.p1.0 as i32 - 8, ann.p1.1 as i32 - 32, w + 28, h + 44)
            }
            ToolKind::Marker => {
                let m_pad = ((ann.thickness as i32 * 3).max(12) / 2) + 4;
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32) - m_pad;
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32) - m_pad;
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32) + m_pad;
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32) + m_pad;
                Rect::new(x1, y1, (x2 - x1 + 1).max(1) as u32, (y2 - y1 + 1).max(1) as u32)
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
            p1: (0, 0),
            p2: (10, 10),
            extra_id: 0,
        };
        let a2 = Annotation {
            kind: ToolKind::RectOutline,
            color: 0xFF00_FF00,
            thickness: 2,
            p1: (20, 20),
            p2: (50, 50),
            extra_id: 0,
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
                p1: (i as i16 * 5, 10),
                p2: (i as i16 * 5 + 39, 49),
                extra_id: id,
            });
        }
        assert_eq!(store.len(), 50);
        // Gate 3: 50 consecutive strokes must increase RAM by < 100 KB.
        assert!(store.estimated_heap_bytes() < 100 * 1024);
    }
}
