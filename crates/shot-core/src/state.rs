use alloc::vec::Vec;

use crate::{Annotation, Rect, ToolKind};

/// Result returned by the interactive overlay window (Phase 2+).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAction {
    Cancel,
    Save(Rect),
    Copy(Rect),
    Pin(Rect),
}

/// Core interactive editor state (populated in Phase 2/3).
pub struct AppState {
    pub selection: Option<Rect>,
    pub active_tool: ToolKind,
    pub annotations: Vec<Annotation>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            selection: None,
            active_tool: ToolKind::Select,
            annotations: Vec::new(),
        }
    }
}

