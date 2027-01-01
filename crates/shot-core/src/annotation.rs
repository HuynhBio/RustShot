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
#[derive(Default)]
pub struct AnnotationStore {
    items: Vec<Annotation>,
    active_len: usize,
    pencil_points: Vec<(i16, i16)>,
    pencil_ranges: Vec<(u32, u32)>,
    texts: Vec<TextGlyphEntry>,
}

impl AnnotationStore {
    #[inline]
    pub fn new() -> Self {
        Self::default()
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
