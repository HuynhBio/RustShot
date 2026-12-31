/// Supported annotation tool kinds (Phase 3 rasterizer).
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
    /// Sequence index for `Counter`, or index into auxiliary point/text storage.
    pub extra_id: u16,
}

