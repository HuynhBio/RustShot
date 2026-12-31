//! Pin-to-screen coordinator (Phase 4).
//!
//! Extracts the selected (and optionally annotated) region into a compact `RawImage`,
//! drops the full-screen framebuffer, and opens an Always-on-Top floating window.

use shot_core::raster::bake_annotations_for_export;
use shot_core::{AnnotationStore, RawImage, Rect};
use shot_platform::PlatformBackend;

/// Opens a borderless Always-on-Top pin window for `crop` (with baked annotations).
pub fn open_pinned_region(
    backend: &impl PlatformBackend,
    bg: RawImage,
    crop: Rect,
    store: &AnnotationStore,
) -> Result<(), i32> {
    let pos = (bg.origin_x + crop.x, bg.origin_y + crop.y);
    let pinned = bake_annotations_for_export(&bg, crop, store);
    // Explicitly release full-screen capture buffer before entering pin window event loop.
    drop(bg);
    backend.open_pin_window(pinned, pos)
}

