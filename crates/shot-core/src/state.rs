//! Platform-independent interactive overlay state machine (Phase 2).
//!
//! Supports drag-selection, 8 resize handles, drag-move, 1px arrow nudging
//! (`← ↑ ↓ →`, `Shift`, `Ctrl+Shift`), Last Region, and Accept-on-Select.

use alloc::vec::Vec;

use crate::dirty::DirtyRegion;
use crate::toolbar::{self, ToolbarButton};
use crate::{Annotation, Rect, ToolKind};

/// Result returned by the interactive overlay window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAction {
    Cancel,
    Save(Rect),
    Copy(Rect),
    Pin(Rect),
}

/// Overlay startup options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OverlayConfig {
    /// Immediately accept (save/copy) as soon as mouse button is released after selecting.
    pub accept_on_select: bool,
    /// If `true` and `accept_on_select` triggers, emit `Copy` instead of `Save`.
    pub accept_as_copy: bool,
    /// Restored previous region, if available.
    pub last_region: Option<Rect>,
}

/// Modifier key state for keyboard nudging and shortcuts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
}

/// Platform-independent key codes handled by the overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    Escape,
    Enter,
    Left,
    Right,
    Up,
    Down,
    KeyC,
    KeyS,
    KeyP,
}

/// Eight resize handles positioned on the corners and edge midpoints of `selection`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl ResizeHandle {
    pub const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    /// Center coordinate of this handle on `r`.
    #[inline]
    pub const fn anchor_point(self, r: Rect) -> (i32, i32) {
        let x1 = r.x;
        let y1 = r.y;
        let x2 = r.x + r.w as i32 - 1;
        let y2 = r.y + r.h as i32 - 1;
        let mx = x1 + (r.w as i32) / 2;
        let my = y1 + (r.h as i32) / 2;
        match self {
            Self::TopLeft => (x1, y1),
            Self::Top => (mx, y1),
            Self::TopRight => (x2, y1),
            Self::Right => (x2, my),
            Self::BottomRight => (x2, y2),
            Self::Bottom => (mx, y2),
            Self::BottomLeft => (x1, y2),
            Self::Left => (x1, my),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    Idle,
    Creating { anchor_x: i32, anchor_y: i32 },
    Moving { offset_x: i32, offset_y: i32 },
    Resizing { handle: ResizeHandle, origin: Rect },
}

const HANDLE_HIT_RADIUS: i32 = 7;
const HANDLE_PAD: i32 = 6;

/// Core interactive editor state.
pub struct AppState {
    pub selection: Option<Rect>,
    pub active_tool: ToolKind,
    pub annotations: Vec<Annotation>,
    pub config: OverlayConfig,
    pub dirty: DirtyRegion,
    pub hovered_button: Option<ToolbarButton>,
    drag: DragMode,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            selection: None,
            active_tool: ToolKind::Select,
            annotations: Vec::new(),
            config: OverlayConfig::default(),
            dirty: DirtyRegion::new(),
            hovered_button: None,
            drag: DragMode::Idle,
        }
    }
}

impl AppState {
    /// Creates an `AppState` configured with `OverlayConfig`, restoring `last_region` if valid.
    #[must_use]
    pub fn with_config(config: OverlayConfig, screen_w: u32, screen_h: u32) -> Self {
        let screen = Rect::new(0, 0, screen_w, screen_h);
        let restored = config.last_region.and_then(|r| r.intersect(screen));
        let mut dirty = DirtyRegion::new();
        dirty.mark_full(screen_w, screen_h);
        Self {
            selection: restored,
            config,
            dirty,
            ..Self::default()
        }
    }

    #[inline]
    pub const fn is_creating(&self) -> bool {
        matches!(self.drag, DragMode::Creating { .. })
    }

    /// Marks the visual footprint (selection + handles + toolbar) of `sel` as dirty.
    fn mark_selection_visuals(&mut self, sel: Option<Rect>, screen_w: u32, screen_h: u32) {
        if let Some(r) = sel {
            if !r.is_empty() {
                let padded = Rect::new(
                    r.x - HANDLE_PAD,
                    r.y - HANDLE_PAD,
                    r.w.saturating_add((HANDLE_PAD * 2) as u32),
                    r.h.saturating_add((HANDLE_PAD * 2) as u32),
                );
                self.dirty.mark(padded);
                self.dirty.mark(toolbar::toolbar_rect(r, screen_w, screen_h));
            }
        }
    }

    /// Hit-tests the 8 resize handles around `self.selection`.
    #[must_use]
    pub fn hit_test_handle(&self, x: i32, y: i32) -> Option<ResizeHandle> {
        let sel = self.selection?;
        if sel.is_empty() {
            return None;
        }
        for handle in ResizeHandle::ALL {
            let (hx, hy) = handle.anchor_point(sel);
            if (x - hx).abs() <= HANDLE_HIT_RADIUS && (y - hy).abs() <= HANDLE_HIT_RADIUS {
                return Some(handle);
            }
        }
        None
    }

    /// Handles left mouse button press at local overlay coordinates `(x, y)`.
    pub fn handle_mouse_down(
        &mut self,
        x: i32,
        y: i32,
        screen_w: u32,
        screen_h: u32,
    ) -> Option<OverlayAction> {
        let x = x.clamp(0, (screen_w as i32 - 1).max(0));
        let y = y.clamp(0, (screen_h as i32 - 1).max(0));

        // 1. Toolbar click has highest priority when selection is present.
        if let Some(sel) = self.selection {
            if !sel.is_empty() {
                if let Some(btn) = toolbar::hit_test(sel, screen_w, screen_h, x, y) {
                    return Some(btn.to_action(sel));
                }
            }
        }

        // 2. Resize handle hit.
        if let Some(handle) = self.hit_test_handle(x, y) {
            if let Some(origin) = self.selection {
                self.drag = DragMode::Resizing { handle, origin };
                return None;
            }
        }

        // 3. Inside selection -> move selection.
        if let Some(sel) = self.selection {
            if x >= sel.x && y >= sel.y && x < sel.x + sel.w as i32 && y < sel.y + sel.h as i32 {
                self.drag = DragMode::Moving {
                    offset_x: x - sel.x,
                    offset_y: y - sel.y,
                };
                return None;
            }
        }

        // 4. Start new drag selection.
        let prev = self.selection;
        self.mark_selection_visuals(prev, screen_w, screen_h);
        self.hovered_button = None;
        self.selection = Some(Rect::new(x, y, 1, 1));
        self.drag = DragMode::Creating {
            anchor_x: x,
            anchor_y: y,
        };
        self.mark_selection_visuals(self.selection, screen_w, screen_h);
        None
    }

    /// Handles pointer movement at local overlay coordinates `(x, y)`.
    pub fn handle_mouse_move(&mut self, x: i32, y: i32, screen_w: u32, screen_h: u32) {
        let x = x.clamp(0, (screen_w as i32 - 1).max(0));
        let y = y.clamp(0, (screen_h as i32 - 1).max(0));

        match self.drag {
            DragMode::Idle => {
                let new_hover = self
                    .selection
                    .filter(|s| !s.is_empty())
                    .and_then(|s| toolbar::hit_test(s, screen_w, screen_h, x, y));
                if new_hover != self.hovered_button {
                    self.hovered_button = new_hover;
                    if let Some(s) = self.selection {
                        self.dirty.mark(toolbar::toolbar_rect(s, screen_w, screen_h));
                    }
                }
            }
            DragMode::Creating { anchor_x, anchor_y } => {
                let prev = self.selection;
                let x1 = anchor_x.min(x);
                let y1 = anchor_y.min(y);
                let x2 = anchor_x.max(x);
                let y2 = anchor_y.max(y);
                let next = Rect::new(x1, y1, (x2 - x1 + 1) as u32, (y2 - y1 + 1) as u32);
                if prev != Some(next) {
                    self.mark_selection_visuals(prev, screen_w, screen_h);
                    self.selection = Some(next);
                    self.mark_selection_visuals(self.selection, screen_w, screen_h);
                }
            }
            DragMode::Moving { offset_x, offset_y } => {
                let Some(prev) = self.selection else {
                    return;
                };
                let max_x = (screen_w as i32 - prev.w as i32).max(0);
                let max_y = (screen_h as i32 - prev.h as i32).max(0);
                let nx = (x - offset_x).clamp(0, max_x);
                let ny = (y - offset_y).clamp(0, max_y);
                let next = Rect::new(nx, ny, prev.w, prev.h);
                if next != prev {
                    self.mark_selection_visuals(Some(prev), screen_w, screen_h);
                    self.selection = Some(next);
                    self.mark_selection_visuals(Some(next), screen_w, screen_h);
                }
            }
            DragMode::Resizing { handle, origin } => {
                let prev = self.selection;
                let next = apply_resize(origin, handle, x, y, screen_w, screen_h);
                if prev != Some(next) {
                    self.mark_selection_visuals(prev, screen_w, screen_h);
                    self.selection = Some(next);
                    self.mark_selection_visuals(Some(next), screen_w, screen_h);
                }
            }
        }
    }

    /// Handles left mouse button release.
    pub fn handle_mouse_up(
        &mut self,
        _x: i32,
        _y: i32,
        screen_w: u32,
        screen_h: u32,
    ) -> Option<OverlayAction> {
        let was_creating = self.is_creating();
        self.drag = DragMode::Idle;

        if let Some(sel) = self.selection {
            if !sel.is_empty() {
                // Toolbar now becomes visible after creating finishes.
                if was_creating {
                    self.dirty.mark(toolbar::toolbar_rect(sel, screen_w, screen_h));
                }
                self.config.last_region = Some(sel);
                if was_creating && self.config.accept_on_select {
                    return Some(if self.config.accept_as_copy {
                        OverlayAction::Copy(sel)
                    } else {
                        OverlayAction::Save(sel)
                    });
                }
            }
        }
        None
    }

    /// Handles keyboard input: Escape, Enter, Ctrl+C/S/P, and 1px arrow nudging.
    pub fn handle_key_down(
        &mut self,
        key: KeyCode,
        mods: Modifiers,
        screen_w: u32,
        screen_h: u32,
    ) -> Option<OverlayAction> {
        match key {
            KeyCode::Escape => Some(OverlayAction::Cancel),
            KeyCode::Enter => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::Save),
            KeyCode::KeyS if mods.ctrl => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::Save),
            KeyCode::KeyC if mods.ctrl => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::Copy),
            KeyCode::KeyP if mods.ctrl => self
                .selection
                .filter(|s| !s.is_empty())
                .map(OverlayAction::Pin),
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down => {
                let prev = self.selection?;
                if prev.is_empty() {
                    return None;
                }
                let next = nudge_rect(prev, key, mods, screen_w, screen_h);
                if next != prev {
                    self.mark_selection_visuals(Some(prev), screen_w, screen_h);
                    self.selection = Some(next);
                    self.config.last_region = Some(next);
                    self.mark_selection_visuals(Some(next), screen_w, screen_h);
                }
                None
            }
            _ => None,
        }
    }
}

fn apply_resize(
    origin: Rect,
    handle: ResizeHandle,
    mx: i32,
    my: i32,
    screen_w: u32,
    screen_h: u32,
) -> Rect {
    let mut x1 = origin.x;
    let mut y1 = origin.y;
    let mut x2 = origin.x + origin.w as i32 - 1;
    let mut y2 = origin.y + origin.h as i32 - 1;

    match handle {
        ResizeHandle::TopLeft => {
            x1 = mx;
            y1 = my;
        }
        ResizeHandle::Top => {
            y1 = my;
        }
        ResizeHandle::TopRight => {
            x2 = mx;
            y1 = my;
        }
        ResizeHandle::Right => {
            x2 = mx;
        }
        ResizeHandle::BottomRight => {
            x2 = mx;
            y2 = my;
        }
        ResizeHandle::Bottom => {
            y2 = my;
        }
        ResizeHandle::BottomLeft => {
            x1 = mx;
            y2 = my;
        }
        ResizeHandle::Left => {
            x1 = mx;
        }
    }

    let left = x1.min(x2).clamp(0, (screen_w as i32 - 1).max(0));
    let right = x1.max(x2).clamp(0, (screen_w as i32 - 1).max(0));
    let top = y1.min(y2).clamp(0, (screen_h as i32 - 1).max(0));
    let bottom = y1.max(y2).clamp(0, (screen_h as i32 - 1).max(0));
    Rect::new(left, top, (right - left + 1) as u32, (bottom - top + 1) as u32)
}

/// Applies 1px keyboard nudging:
/// - Bare arrow: move 1px.
/// - `Shift` + arrow: expand by 1px in arrow direction.
/// - `Ctrl+Shift` + arrow: shrink by 1px from opposite/arrow edge (min 1px).
fn nudge_rect(r: Rect, key: KeyCode, mods: Modifiers, screen_w: u32, screen_h: u32) -> Rect {
    let sw = screen_w as i32;
    let sh = screen_h as i32;

    if mods.ctrl && mods.shift {
        // Shrink by 1px.
        match key {
            KeyCode::Left => Rect::new(r.x, r.y, r.w.saturating_sub(1).max(1), r.h),
            KeyCode::Right => {
                if r.w > 1 {
                    Rect::new(r.x + 1, r.y, r.w - 1, r.h)
                } else {
                    r
                }
            }
            KeyCode::Up => Rect::new(r.x, r.y, r.w, r.h.saturating_sub(1).max(1)),
            KeyCode::Down => {
                if r.h > 1 {
                    Rect::new(r.x, r.y + 1, r.w, r.h - 1)
                } else {
                    r
                }
            }
            _ => r,
        }
    } else if mods.shift {
        // Expand by 1px.
        match key {
            KeyCode::Left => {
                if r.x > 0 {
                    Rect::new(r.x - 1, r.y, r.w + 1, r.h)
                } else {
                    r
                }
            }
            KeyCode::Right => {
                if r.x + (r.w as i32) < sw {
                    Rect::new(r.x, r.y, r.w + 1, r.h)
                } else {
                    r
                }
            }
            KeyCode::Up => {
                if r.y > 0 {
                    Rect::new(r.x, r.y - 1, r.w, r.h + 1)
                } else {
                    r
                }
            }
            KeyCode::Down => {
                if r.y + (r.h as i32) < sh {
                    Rect::new(r.x, r.y, r.w, r.h + 1)
                } else {
                    r
                }
            }
            _ => r,
        }
    } else {
        // Move by 1px, clamped to screen bounds.
        let max_x = (sw - r.w as i32).max(0);
        let max_y = (sh - r.h as i32).max(0);
        match key {
            KeyCode::Left => Rect::new((r.x - 1).clamp(0, max_x), r.y, r.w, r.h),
            KeyCode::Right => Rect::new((r.x + 1).clamp(0, max_x), r.y, r.w, r.h),
            KeyCode::Up => Rect::new(r.x, (r.y - 1).clamp(0, max_y), r.w, r.h),
            KeyCode::Down => Rect::new(r.x, (r.y + 1).clamp(0, max_y), r.w, r.h),
            _ => r,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_create_and_accept_on_select() {
        let cfg = OverlayConfig {
            accept_on_select: true,
            accept_as_copy: false,
            last_region: None,
        };
        let mut st = AppState::with_config(cfg, 1920, 1080);
        assert_eq!(st.handle_mouse_down(200, 150, 1920, 1080), None);
        st.handle_mouse_move(100, 250, 1920, 1080);
        let action = st.handle_mouse_up(100, 250, 1920, 1080);
        assert_eq!(action, Some(OverlayAction::Save(Rect::new(100, 150, 101, 101))));
        assert_eq!(st.config.last_region, Some(Rect::new(100, 150, 101, 101)));
    }

    #[test]
    fn move_and_resize_handles_work() {
        let mut st = AppState::with_config(
            OverlayConfig {
                last_region: Some(Rect::new(100, 100, 200, 100)),
                ..OverlayConfig::default()
            },
            1920,
            1080,
        );
        // Drag interior to move by (+50, +30).
        st.handle_mouse_down(150, 150, 1920, 1080);
        st.handle_mouse_move(200, 180, 1920, 1080);
        st.handle_mouse_up(200, 180, 1920, 1080);
        assert_eq!(st.selection, Some(Rect::new(150, 130, 200, 100)));

        // Grab BottomRight handle at (349, 229) and drag to (400, 280).
        assert_eq!(st.hit_test_handle(349, 229), Some(ResizeHandle::BottomRight));
        st.handle_mouse_down(349, 229, 1920, 1080);
        st.handle_mouse_move(400, 280, 1920, 1080);
        st.handle_mouse_up(400, 280, 1920, 1080);
        assert_eq!(st.selection, Some(Rect::new(150, 130, 251, 151)));
    }

    #[test]
    fn arrow_keys_nudge_expand_and_shrink_by_1px() {
        let mut st = AppState::with_config(
            OverlayConfig {
                last_region: Some(Rect::new(50, 50, 100, 80)),
                ..OverlayConfig::default()
            },
            1920,
            1080,
        );

        // Bare arrow -> move 1px right.
        st.handle_key_down(KeyCode::Right, Modifiers::default(), 1920, 1080);
        assert_eq!(st.selection, Some(Rect::new(51, 50, 100, 80)));

        // Shift + Down -> expand height by 1px.
        st.handle_key_down(
            KeyCode::Down,
            Modifiers {
                shift: true,
                ctrl: false,
            },
            1920,
            1080,
        );
        assert_eq!(st.selection, Some(Rect::new(51, 50, 100, 81)));

        // Ctrl+Shift + Left -> shrink width by 1px.
        st.handle_key_down(
            KeyCode::Left,
            Modifiers {
                shift: true,
                ctrl: true,
            },
            1920,
            1080,
        );
        assert_eq!(st.selection, Some(Rect::new(51, 50, 99, 81)));
    }
}
