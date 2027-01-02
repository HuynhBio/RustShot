//! Pin-to-screen coordinator (Phase 4).
//!
//! Extracts the selected (and optionally annotated) region into a compact `RawImage`,
//! drops the full-screen framebuffer, and opens an Always-on-Top floating window.

use shot_core::filter::{BgRemoveMask, NonAiBgAlgo};
use shot_core::raster::bake_export_with_mask_algo;
use shot_core::{AnnotationStore, BgRemoveMode, RawImage, Rect};
use shot_platform::PlatformBackend;

/// Opens a borderless Always-on-Top pin window for `crop` (with baked annotations & optional BG removal).
#[allow(clippy::too_many_arguments)]
pub fn open_pinned_region(
    backend: &impl PlatformBackend,
    bg: RawImage,
    crop: Rect,
    store: &AnnotationStore,
    bg_mode: BgRemoveMode,
    bg_tol: u8,
    bg_algo: NonAiBgAlgo,
    precomputed_mask: Option<&BgRemoveMask>,
) -> Result<(), i32> {
    let pos = (bg.origin_x + crop.x, bg.origin_y + crop.y);
    let pinned = bake_export_with_mask_algo(&bg, crop, store, bg_mode, bg_tol, bg_algo, precomputed_mask);
    // Explicitly release full-screen capture buffer before entering pin window event loop.
    drop(bg);
    backend.open_pin_window(pinned, pos)
}

