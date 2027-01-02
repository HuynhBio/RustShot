//! Single-Buffer + Banded Dirty-Rect Compositor (`theme.md` Spec).
//!
//! Renders dimmed background, active annotations, hairline frame + 4 Rust Orange
//! L-brackets + 4 white edge circles, Dimension Pill Badge, Unified Single-Row Toolbar,
//! Hover Tooltip, and Color Wheel — all clipped strictly to `band` (<= 512 KB).

use crate::filter::{apply_bg_remove_at, composite_over_checkerboard, BgRemoveMode};
use crate::fmt_ascii::format_u64;
use crate::raster::render_annotations_band_with_bg;
use crate::state::ResizeHandle;
use crate::theme::{
    self, fill_circle_clipped, fill_rounded_rect_clipped, put_blend, stroke_rounded_rect_clipped,
};
use crate::toolbar;
use crate::{AppState, RawImage, Rect, ToolKind};

const BRACKET_LEN: i32 = 14;
const BRACKET_THICK: i32 = 3;
const BADGE_H: u32 = 24;
const BADGE_PAD_X: u32 = 8;
const BADGE_GAP: i32 = 8;

/// Dims an opaque BGRA8888 pixel by 50% using pure integer bit-shift (zero float/div).
#[inline]
pub const fn dim_pixel(px: u32) -> u32 {
    ((px >> 1) & 0x007F_7F7F) | 0xFF00_0000
}

/// Dims an opaque BGRA8888 pixel by `dim_alpha` (0 = unchanged, 128 = 50% fast shift, 255 = black).
#[inline]
pub const fn dim_pixel_alpha(px: u32, dim_alpha: u8) -> u32 {
    if dim_alpha == 128 {
        return dim_pixel(px);
    }
    if dim_alpha == 0 {
        return px | 0xFF00_0000;
    }
    let keep = (255u32).saturating_sub(dim_alpha as u32);
    let r = (((px >> 16) & 0xFF) * keep) >> 8;
    let g = (((px >> 8) & 0xFF) * keep) >> 8;
    let b = ((px & 0xFF) * keep) >> 8;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

/// Formats `"<w> * <h>"` (where `*` renders as `×` in `glyph_5x7`) into a stack buffer.
fn format_dim_label(w: u32, h: u32, out: &mut [u8; 32]) -> usize {
    let mut wb = [0u8; 20];
    let mut hb = [0u8; 20];
    let ws = format_u64(w as u64, &mut wb);
    let hs = format_u64(h as u64, &mut hb);
    let mut n = 0usize;
    for &b in ws {
        out[n] = b;
        n += 1;
    }
    out[n] = b' ';
    out[n + 1] = b'*';
    out[n + 2] = b' ';
    n += 3;
    for &b in hs {
        out[n] = b;
        n += 1;
    }
    n
}

/// Computes the screen-space bounding rectangle of the Dimension Pill Badge (`theme.md` 2.2).
#[must_use]
pub fn dimension_badge_rect(selection: Rect, screen_w: u32, screen_h: u32) -> Rect {
    let mut tmp = [0u8; 32];
    let chars = format_dim_label(selection.w, selection.h, &mut tmp) as u32;
    let w = BADGE_PAD_X * 2 + chars * 6;
    let h = BADGE_H;

    let (x, y) = if selection.y >= (h as i32) + 12 {
        (selection.x, selection.y - (h as i32) - BADGE_GAP)
    } else {
        // Auto-flip inside top-left corner of selection when near top screen edge.
        (selection.x + 8, selection.y + 8)
    };

    let max_x = (screen_w as i32 - w as i32 - 4).max(0);
    let max_y = (screen_h as i32 - h as i32 - 4).max(0);
    Rect::new(x.clamp(4.min(max_x), max_x), y.clamp(4.min(max_y), max_y), w, h)
}

/// Composites `band` (in local image coordinates) into `scratch`.
pub fn composite_band(bg: &RawImage, state: &AppState, band: Rect, scratch: &mut [u32]) {
    if band.is_empty() {
        return;
    }
    let bw = band.w as usize;
    let bh = band.h as usize;
    if scratch.len() < bw * bh {
        return;
    }

    let bg_stride = bg.width as usize;
    let sel = state.selection;
    let lit = sel.or(state.hovered_window);
    let dim_alpha = state.config.dim_alpha;

    // 1. Base pass: copy from single `bg` buffer, dimming everything outside `lit`.
    // Clamp horizontal band bounds once and split each lit row into 3 branchless spans
    // (`[col_lo..lit_c0]` dimmed, `[lit_c0..lit_c1]` un-dimmed/bg-removed, `[lit_c1..col_hi]` dimmed)
    // so LLVM can auto-vectorize (SIMD) and elide per-pixel bounds checks.
    let col_lo = if band.x < 0 { (-band.x) as usize } else { 0 }.min(bw);
    let col_hi = ((bg.width as i32 - band.x).max(0) as usize).min(bw);
    if col_lo < col_hi {
        let lit_bounds = lit.map(|s| {
            let c0 = (s.x - band.x).clamp(col_lo as i32, col_hi as i32) as usize;
            let c1 = (s.x + s.w as i32 - band.x).clamp(col_lo as i32, col_hi as i32) as usize;
            (s, c0, c1)
        });
        let use_bg_remove_global = match lit_bounds {
            Some((s, _, _)) => {
                state.bg_remove_mode.is_active()
                    && sel == Some(s)
                    && state.bg_remove_cache_rect == Some(s)
                    && state.bg_remove_mask.alpha.len() == (s.w as usize) * (s.h as usize)
            }
            None => false,
        };
        let dim_span = |dst: &mut [u32], src: &[u32]| {
            if dim_alpha == 128 {
                for (d, &p) in dst.iter_mut().zip(src.iter()) {
                    *d = dim_pixel(p);
                }
            } else if dim_alpha == 0 {
                for (d, &p) in dst.iter_mut().zip(src.iter()) {
                    *d = p | 0xFF00_0000;
                }
            } else {
                for (d, &p) in dst.iter_mut().zip(src.iter()) {
                    *d = dim_pixel_alpha(p, dim_alpha);
                }
            }
        };

        for row in 0..bh {
            let sy = band.y + row as i32;
            if sy < 0 || sy as u32 >= bg.height {
                continue;
            }
            let src_row_off = (sy as usize) * bg_stride;
            let dst_row_off = row * bw;
            let src_x0 = (band.x + col_lo as i32) as usize;
            let span_len = col_hi - col_lo;

            let in_lit_y = match lit_bounds {
                Some((s, _, _)) => sy >= s.y && sy < s.y + s.h as i32,
                None => false,
            };

            if !in_lit_y {
                dim_span(
                    &mut scratch[dst_row_off + col_lo..dst_row_off + col_hi],
                    &bg.pixels[src_row_off + src_x0..src_row_off + src_x0 + span_len],
                );
            } else if let Some((s, lit_c0, lit_c1)) = lit_bounds {
                // Left dimmed span
                if lit_c0 > col_lo {
                    let n = lit_c0 - col_lo;
                    dim_span(
                        &mut scratch[dst_row_off + col_lo..dst_row_off + lit_c0],
                        &bg.pixels[src_row_off + src_x0..src_row_off + src_x0 + n],
                    );
                }
                // Middle un-dimmed (or background-removed) span
                if lit_c1 > lit_c0 {
                    let mid_src_x = (band.x + lit_c0 as i32) as usize;
                    let mid_len = lit_c1 - lit_c0;
                    let dst_mid = &mut scratch[dst_row_off + lit_c0..dst_row_off + lit_c1];
                    if use_bg_remove_global {
                        let ly_in_sel = (sy - s.y) as usize;
                        let lx0 = (band.x + lit_c0 as i32 - s.x) as usize;
                        let is_trans = state.bg_remove_mode == BgRemoveMode::Transparent;
                        for (i, d) in dst_mid.iter_mut().enumerate() {
                            let sx = band.x + (lit_c0 + i) as i32;
                            let out = apply_bg_remove_at(
                                bg,
                                s,
                                &state.bg_remove_mask,
                                lx0 + i,
                                ly_in_sel,
                                state.bg_remove_mode,
                            );
                            *d = if is_trans {
                                composite_over_checkerboard(out, sx, sy)
                            } else {
                                out
                            };
                        }
                    } else {
                        let src_mid = &bg.pixels[src_row_off + mid_src_x..src_row_off + mid_src_x + mid_len];
                        for (d, &p) in dst_mid.iter_mut().zip(src_mid.iter()) {
                            *d = p | 0xFF00_0000;
                        }
                    }
                }
                // Right dimmed span
                if col_hi > lit_c1 {
                    let r_src_x = (band.x + lit_c1 as i32) as usize;
                    let n = col_hi - lit_c1;
                    dim_span(
                        &mut scratch[dst_row_off + lit_c1..dst_row_off + col_hi],
                        &bg.pixels[src_row_off + r_src_x..src_row_off + r_src_x + n],
                    );
                }
            }
        }
    }

    // 2. Render active vector annotations & filters clipped to `band`.
    if !state.store.is_empty() {
        render_annotations_band_with_bg(scratch, band, &state.store, Some(bg));
    }

    // 2a. Oriented selection outline + grab handles + rotation knob for an actively selected annotation.
    if let Some(sel_idx) = state.selected_ann {
        if let Some(ann) = state.store.get(sel_idx) {
            if state.store.selection_visual_bounds(ann).intersect(band).is_some() {
                let obb = state.store.oriented_box(ann);
                let is_box_shape = matches!(
                    ann.kind,
                    ToolKind::Pencil
                        | ToolKind::Marker
                        | ToolKind::RectOutline
                        | ToolKind::RectFilled
                        | ToolKind::Circle
                        | ToolKind::CircleFilled
                        | ToolKind::Pixelate
                        | ToolKind::Blur
                );
                crate::raster::draw_oriented_selection_box(
                    scratch,
                    band,
                    &obb,
                    is_box_shape,
                    ann.kind.is_rotatable(),
                );
                if !is_box_shape && ann.kind != ToolKind::Text && ann.kind != ToolKind::Counter {
                    for pt in [ann.p1, ann.p2] {
                        crate::raster::draw_circle_fill_aa(
                            scratch,
                            band,
                            pt.0 as f32,
                            pt.1 as f32,
                            5.0,
                            theme::WHITE,
                        );
                        crate::raster::draw_circle_ring_aa(
                            scratch,
                            band,
                            pt.0 as f32,
                            pt.1 as f32,
                            5.0,
                            1.1,
                            theme::ACCENT_ORANGE,
                        );
                    }
                }
            }
        }
    }

    // 2b. Render active text-input caret & subtle edit box while typing (never baked into PNG).
    if let Some(tid) = state.editing_text_id {
        draw_text_edit_caret(scratch, band, state, tid);
    }

    // 3. Selection hairline + 4 orange L-brackets + 4 white edge circles + badge + toolbar.
    if let Some(s) = sel {
        if !s.is_empty() {
            draw_selection_hairline(scratch, band, s);
            draw_corner_brackets(scratch, band, s);
            draw_edge_handles(scratch, band, s);
            draw_dimension_badge(scratch, band, s, bg.width, bg.height);
            if !state.is_creating() {
                toolbar::render_toolbar_band_full(
                    scratch,
                    band,
                    s,
                    bg.width,
                    bg.height,
                    state.active_tool,
                    state.active_color,
                    &state.tool_styles,
                    state.hovered_button,
                    state.store.can_undo(),
                    state.store.can_redo(),
                    state.config.hidden_buttons_mask,
                    state.bg_remove_mode,
                );
                if let Some(btn) = state.hovered_button {
                    toolbar::render_tooltip_band(
                        scratch,
                        band,
                        s,
                        bg.width,
                        bg.height,
                        btn,
                        state.config.language,
                    );
                }
            }
        }
    } else if let Some(hw) = state.hovered_window {
        if !hw.is_empty() {
            // Highlight hovered window with crisp 2px Rust Orange frame + dimension pill.
            let t = 2u32;
            fill_solid(scratch, band, Rect::new(hw.x, hw.y, hw.w, t), theme::ACCENT_ORANGE);
            fill_solid(
                scratch,
                band,
                Rect::new(hw.x, hw.y + hw.h as i32 - t as i32, hw.w, t),
                theme::ACCENT_ORANGE,
            );
            fill_solid(scratch, band, Rect::new(hw.x, hw.y, t, hw.h), theme::ACCENT_ORANGE);
            fill_solid(
                scratch,
                band,
                Rect::new(hw.x + hw.w as i32 - t as i32, hw.y, t, hw.h),
                theme::ACCENT_ORANGE,
            );
            draw_dimension_badge(scratch, band, hw, bg.width, bg.height);
        }
    }

    // 4. Interactive per-tool Color & Style Picker popup (if open).
    if let Some((cx, cy)) = state.color_wheel_pos {
        let popup_tool = state.color_wheel_tool;
        let style = state.tool_styles.get(popup_tool);
        toolbar::render_color_popup_band(
            scratch,
            band,
            cx,
            cy,
            popup_tool,
            style,
            state.color_hue,
            state.color_sat,
            state.color_val,
        );
    }

    // 5. Live brush/area size preview ring around the pointer (never baked into exported PNG).
    draw_brush_preview(scratch, band, state);
}

/// Draws compact SDF cursor segments relative to `(cx, cy)` with a dark halo for high contrast.
fn draw_cursor_segs(
    scratch: &mut [u32],
    band: Rect,
    cx: f32,
    cy: f32,
    segs: &[[i8; 4]],
    color: u32,
) {
    for &[x0, y0, x1, y1] in segs {
        crate::raster::draw_capsule_aa(
            scratch,
            band,
            cx + x0 as f32,
            cy + y0 as f32,
            cx + x1 as f32,
            cy + y1 as f32,
            1.6,
            0xDD11_1318,
        );
    }
    for &[x0, y0, x1, y1] in segs {
        crate::raster::draw_capsule_aa(
            scratch,
            band,
            cx + x0 as f32,
            cy + y0 as f32,
            cx + x1 as f32,
            cy + y1 as f32,
            0.75,
            color,
        );
    }
}

/// Draws a compact floating stroke-width badge (`[icon 3PX]`) near the cursor.
fn draw_stroke_badge(
    scratch: &mut [u32],
    band: Rect,
    x: i32,
    y: i32,
    tool: crate::ToolKind,
    px_val: u32,
    col: u32,
) {
    let badge = Rect::new(x + 12, y + 12, 50, 18);
    if badge.intersect(band).is_none() {
        return;
    }
    fill_rounded_rect_clipped(scratch, band, badge, 5, theme::SURFACE_BG);
    stroke_rounded_rect_clipped(scratch, band, badge, 5, theme::SURFACE_BORDER);

    let stroke_hw = ((px_val as f32) * 0.2).clamp(0.65, 2.0);
    let bx = badge.x as f32;
    let by = badge.y as f32;
    match tool {
        crate::ToolKind::Circle => {
            crate::raster::draw_circle_ring_aa(scratch, band, bx + 10.0, by + 9.0, 4.5, stroke_hw, col);
        }
        crate::ToolKind::RectOutline | crate::ToolKind::RectFilled => {
            crate::raster::draw_rounded_rect_stroke_aa(
                scratch, band, bx + 5.5, by + 5.0, 9.0, 8.0, 1.2, stroke_hw, col,
            );
        }
        crate::ToolKind::Arrow => {
            crate::raster::draw_capsule_aa(scratch, band, bx + 6.0, by + 13.0, bx + 13.5, by + 5.5, stroke_hw.min(1.4), col);
            crate::raster::draw_capsule_aa(scratch, band, bx + 9.0, by + 5.5, bx + 13.5, by + 5.5, 0.7, col);
            crate::raster::draw_capsule_aa(scratch, band, bx + 13.5, by + 5.5, bx + 13.5, by + 10.0, 0.7, col);
        }
        crate::ToolKind::Line => {
            crate::raster::draw_capsule_aa(scratch, band, bx + 6.0, by + 13.0, bx + 14.0, by + 5.0, stroke_hw.min(1.6), col);
        }
        crate::ToolKind::Marker => {
            let tint = (col & 0x00FF_FFFF) | 0x9900_0000;
            crate::raster::draw_capsule_aa(scratch, band, bx + 6.0, by + 9.0, bx + 14.0, by + 9.0, 2.4, tint);
        }
        crate::ToolKind::Blur => {
            crate::raster::draw_circle_fill_aa(scratch, band, bx + 10.0, by + 9.0, 3.6, 0x66FF_FFFF);
            crate::raster::draw_circle_ring_aa(scratch, band, bx + 10.0, by + 9.0, 3.6, 0.7, theme::WHITE);
        }
        _ => {
            // Pencil dot scaled to stroke size.
            crate::raster::draw_circle_fill_aa(scratch, band, bx + 10.0, by + 9.0, (stroke_hw + 1.4).min(4.0), col);
        }
    }

    let mut nb = [0u8; 20];
    let num = format_u64(px_val as u64, &mut nb);
    let mut lbl = [b' '; 6];
    let mut n = 0usize;
    for &b in num {
        if n < 3 {
            lbl[n] = b;
            n += 1;
        }
    }
    lbl[n] = b'P';
    lbl[n + 1] = b'X';
    n += 2;
    toolbar::draw_ascii_5x7(scratch, band, badge.x + 19, badge.y + 6, &lbl[..n], theme::WHITE);
}

/// Renders an anti-aliased size-preview ring/square and custom pen cursor around the pointer.
fn draw_brush_preview(scratch: &mut [u32], band: Rect, state: &AppState) {
    let Some(preview_rect) = state.brush_preview_rect() else {
        return;
    };
    if preview_rect.intersect(band).is_none() {
        return;
    }
    let Some((x, y)) = state.cursor_pos else {
        return;
    };
    let Some(r) = state.brush_preview_radius() else {
        return;
    };
    let cx = x as f32 + 0.5;
    let cy = y as f32 + 0.5;
    let col = state.active_color | 0xFF00_0000;

    if state.color_picker_active {
        crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r + 1.0, 0.7, 0xAA00_0000);
        crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r, 0.8, theme::WHITE);
        return;
    }

    match state.active_tool {
        crate::ToolKind::Pencil => {
            // Brush size ring + 45° tilted Pencil cursor + live thickness badge.
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r + 0.9, 0.6, 0x9900_0000);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r, 0.75, col);

            const PENCIL_BODY: [[i8; 4]; 5] = [
                [2, -6, 12, -16],   // top barrel edge
                [6, -2, 16, -12],   // bottom barrel edge
                [12, -16, 16, -12], // eraser top
                [10, -14, 14, -10], // eraser band
                [2, -6, 6, -2],     // nib collar
            ];
            const PENCIL_NIB: [[i8; 4]; 2] = [
                [0, 0, 2, -6],
                [0, 0, 6, -2],
            ];
            draw_cursor_segs(scratch, band, cx, cy, &PENCIL_BODY, theme::WHITE);
            draw_cursor_segs(scratch, band, cx, cy, &PENCIL_NIB, col);
            draw_stroke_badge(scratch, band, x, y, state.active_tool, state.thickness as u32, col);
        }
        crate::ToolKind::Marker => {
            // Translucent highlight footprint ring + 45° wide Highlighter cursor + live width badge.
            let tint = (col & 0x00FF_FFFF) | 0x3300_0000;
            crate::raster::draw_circle_fill_aa(scratch, band, cx, cy, r, tint);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r + 0.9, 0.6, 0x8800_0000);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r, 0.75, col);

            const MARKER_BODY: [[i8; 4]; 4] = [
                [3, -8, 12, -17],   // top wide barrel
                [8, -3, 17, -12],   // bottom wide barrel
                [12, -17, 17, -12], // cap
                [3, -8, 8, -3],     // shoulder
            ];
            const MARKER_TIP: [[i8; 4]; 3] = [
                [3, -8, 0, -2], // chisel left
                [0, -2, 4, 0],  // chisel edge at pointer
                [4, 0, 8, -3],  // chisel right
            ];
            draw_cursor_segs(scratch, band, cx, cy, &MARKER_BODY, theme::WHITE);
            draw_cursor_segs(scratch, band, cx, cy, &MARKER_TIP, col);
            let width_px = (state.thickness.saturating_mul(3)).max(12) as u32;
            draw_stroke_badge(scratch, band, x, y, state.active_tool, width_px, col);
        }
        crate::ToolKind::Pixelate => {
            let side = r * 2.0;
            crate::raster::draw_rounded_rect_stroke_aa(
                scratch,
                band,
                cx - r - 0.8,
                cy - r - 0.8,
                side + 1.6,
                side + 1.6,
                1.5,
                0.6,
                0x9900_0000,
            );
            crate::raster::draw_rounded_rect_stroke_aa(
                scratch,
                band,
                cx - r,
                cy - r,
                side,
                side,
                1.0,
                0.7,
                theme::WHITE,
            );
        }
        crate::ToolKind::Line
        | crate::ToolKind::Arrow
        | crate::ToolKind::RectOutline
        | crate::ToolKind::RectFilled
        | crate::ToolKind::Circle => {
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r + 0.9, 0.6, 0x9900_0000);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r, 0.75, col);
            draw_stroke_badge(scratch, band, x, y, state.active_tool, state.thickness as u32, col);
        }
        crate::ToolKind::Eraser => {
            // Subtle coral-red target ring + 45° tilted rubber eraser cursor.
            let tint = 0x26EF_4444u32;
            crate::raster::draw_circle_fill_aa(scratch, band, cx, cy, r, tint);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r + 0.9, 0.6, 0x9900_0000);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r, 0.8, 0xFFEF_4444);

            const ERASER_SLEEVE: [[i8; 4]; 3] = [
                [5, -10, 10, -15], // upper-left sleeve
                [10, -15, 16, -9], // top cap
                [16, -9, 11, -4],  // lower-right sleeve
            ];
            const ERASER_TIP: [[i8; 4]; 4] = [
                [1, -6, 5, -10],  // rubber upper edge
                [11, -4, 7, 0],   // rubber lower edge
                [1, -6, 7, 0],    // rubber wiping tip
                [5, -10, 11, -4], // sleeve divider
            ];
            draw_cursor_segs(scratch, band, cx, cy, &ERASER_SLEEVE, theme::WHITE);
            draw_cursor_segs(scratch, band, cx, cy, &ERASER_TIP, 0xFFF4_72B6);
        }
        crate::ToolKind::Blur => {
            // Frosted blur footprint ring + tilted brush cursor + live width badge (matches Marker).
            crate::raster::draw_circle_fill_aa(scratch, band, cx, cy, r, 0x33FF_FFFF);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r + 0.9, 0.6, 0x8800_0000);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r, 0.75, theme::WHITE);

            const BLUR_BODY: [[i8; 4]; 4] = [
                [3, -8, 12, -17],
                [8, -3, 17, -12],
                [12, -17, 17, -12],
                [3, -8, 8, -3],
            ];
            const BLUR_TIP: [[i8; 4]; 3] = [
                [3, -8, 0, -2],
                [0, -2, 4, 0],
                [4, 0, 8, -3],
            ];
            draw_cursor_segs(scratch, band, cx, cy, &BLUR_BODY, theme::WHITE);
            draw_cursor_segs(scratch, band, cx, cy, &BLUR_TIP, 0xFF38_BDF8);
            let width_px = (state.thickness.saturating_mul(3)).max(12) as u32;
            draw_stroke_badge(scratch, band, x, y, state.active_tool, width_px, 0xFF38_BDF8);
        }
        _ => {
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r + 0.9, 0.6, 0x9900_0000);
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, r, 0.75, col);
        }
    }
}

fn draw_selection_hairline(scratch: &mut [u32], band: Rect, s: Rect) {
    let x1 = s.x - 1;
    let y1 = s.y - 1;
    let x2 = s.x + s.w as i32;
    let y2 = s.y + s.h as i32;

    let clip_x1 = x1.max(band.x);
    let clip_x2 = x2.min(band.x + band.w as i32 - 1);
    if clip_x1 <= clip_x2 {
        for x in clip_x1..=clip_x2 {
            put_blend(scratch, band, x, y1, theme::FRAME_HAIRLINE);
            put_blend(scratch, band, x, y2, theme::FRAME_HAIRLINE);
        }
    }

    let clip_y1 = y1.max(band.y);
    let clip_y2 = y2.min(band.y + band.h as i32 - 1);
    if clip_y1 <= clip_y2 {
        for y in clip_y1..=clip_y2 {
            put_blend(scratch, band, x1, y, theme::FRAME_HAIRLINE);
            put_blend(scratch, band, x2, y, theme::FRAME_HAIRLINE);
        }
    }
}

fn fill_solid(scratch: &mut [u32], band: Rect, r: Rect, color: u32) {
    let Some(vis) = r.intersect(band) else {
        return;
    };
    let stride = band.w as usize;
    for y in vis.y..vis.y + vis.h as i32 {
        let row_off = ((y - band.y) as usize) * stride;
        for x in vis.x..vis.x + vis.w as i32 {
            scratch[row_off + (x - band.x) as usize] = color;
        }
    }
}

/// Draws 4 Rust Orange L-shaped corner brackets (`14px` arm length, `3px` thickness).
fn draw_corner_brackets(scratch: &mut [u32], band: Rect, s: Rect) {
    let len = BRACKET_LEN.min((s.w as i32 / 2).max(4)).min((s.h as i32 / 2).max(4)) as u32;
    let t = BRACKET_THICK as u32;
    let ox1 = s.x - BRACKET_THICK;
    let oy1 = s.y - BRACKET_THICK;
    let ox2 = s.x + s.w as i32;
    let oy2 = s.y + s.h as i32;

    // Top-Left
    fill_solid(scratch, band, Rect::new(ox1, oy1, len + t, t), theme::ACCENT_ORANGE);
    fill_solid(scratch, band, Rect::new(ox1, oy1, t, len + t), theme::ACCENT_ORANGE);

    // Top-Right
    fill_solid(
        scratch,
        band,
        Rect::new(ox2 - len as i32, oy1, len + t, t),
        theme::ACCENT_ORANGE,
    );
    fill_solid(scratch, band, Rect::new(ox2, oy1, t, len + t), theme::ACCENT_ORANGE);

    // Bottom-Left
    fill_solid(scratch, band, Rect::new(ox1, oy2, len + t, t), theme::ACCENT_ORANGE);
    fill_solid(
        scratch,
        band,
        Rect::new(ox1, oy2 - len as i32, t, len + t),
        theme::ACCENT_ORANGE,
    );

    // Bottom-Right
    fill_solid(
        scratch,
        band,
        Rect::new(ox2 - len as i32, oy2, len + t, t),
        theme::ACCENT_ORANGE,
    );
    fill_solid(
        scratch,
        band,
        Rect::new(ox2, oy2 - len as i32, t, len + t),
        theme::ACCENT_ORANGE,
    );
}

/// Draws 4 circular white edge handles (`r=3px`) with `1px` subtle dark outline.
fn draw_edge_handles(scratch: &mut [u32], band: Rect, s: Rect) {
    for handle in [
        ResizeHandle::Top,
        ResizeHandle::Bottom,
        ResizeHandle::Left,
        ResizeHandle::Right,
    ] {
        let (hx, hy) = handle.anchor_point(s);
        let hr = Rect::new(hx - 4, hy - 4, 9, 9);
        if hr.intersect(band).is_none() {
            continue;
        }
        fill_circle_clipped(scratch, band, hx, hy, 4, theme::HANDLE_BORDER);
        fill_circle_clipped(scratch, band, hx, hy, 3, theme::HANDLE_WHITE);
    }
}

/// Computes the screen-space edit box rect of an active Text annotation (used for drag-to-move).
#[must_use]
pub fn text_edit_box_rect(state: &AppState, tid: u16) -> Option<Rect> {
    let ann = state
        .store
        .active()
        .iter()
        .rev()
        .find(|a| a.kind == crate::ToolKind::Text && a.extra_id == tid)?;
    let (tw, th, centered) = state
        .store
        .text_entry(tid)
        .map(|e| (e.width, e.height.max(e.font_size as u32 + 4), e.centered))
        .unwrap_or((0, 22, false));
    let x0 = if centered {
        ann.p1.0 as i32 - (tw.max(24) as i32) / 2
    } else {
        ann.p1.0 as i32
    };
    let y0 = if centered {
        ann.p1.1 as i32 - (th as i32) / 2
    } else {
        ann.p1.1 as i32
    };
    Some(Rect::new(x0 - 4, y0 - 4, tw.max(24) + 12, th + 8))
}

/// Computes the screen-space rect of the live Font/Size/Pos/B/I/Color pill above an active Text box.
#[must_use]
pub fn text_font_pill_rect(state: &AppState, tid: u16) -> Option<Rect> {
    let ann = state
        .store
        .active()
        .iter()
        .rev()
        .find(|a| a.kind == crate::ToolKind::Text && a.extra_id == tid)?;
    let (centered, th) = state
        .store
        .text_entry(tid)
        .map_or((false, 24i32), |e| (e.centered, e.height.max(e.font_size as u32) as i32));
    let pill_w: i32 = if state.caption_source_ann.is_some() { 200 } else { 168 };
    let x0 = if centered {
        (ann.p1.0 as i32 - pill_w / 2).max(4)
    } else {
        (ann.p1.0 as i32 - 4).max(4)
    };
    let y0 = if centered {
        (ann.p1.1 as i32 - th / 2 - 28).max(4)
    } else {
        (ann.p1.1 as i32 - 26).max(4)
    };
    Some(Rect::new(x0, y0, pill_w as u32, 20))
}

#[inline]
#[must_use]
pub const fn text_pos_btn_rect(pill: Rect) -> Rect {
    Rect::new(pill.x + pill.w as i32 - 96, pill.y + 2, 28, 16)
}

#[inline]
#[must_use]
pub const fn text_bold_btn_rect(pill: Rect) -> Rect {
    Rect::new(pill.x + pill.w as i32 - 64, pill.y + 2, 18, 16)
}

#[inline]
#[must_use]
pub const fn text_italic_btn_rect(pill: Rect) -> Rect {
    Rect::new(pill.x + pill.w as i32 - 42, pill.y + 2, 18, 16)
}

#[inline]
#[must_use]
pub const fn text_color_btn_rect(pill: Rect) -> Rect {
    Rect::new(pill.x + pill.w as i32 - 20, pill.y + 2, 16, 16)
}

/// Draws a clear high-contrast text-editing frame, I-beam caret, and clickable Font/Size/B/I pill.
fn draw_text_edit_caret(scratch: &mut [u32], band: Rect, state: &AppState, tid: u16) {
    let Some(ann) = state
        .store
        .active()
        .iter()
        .rev()
        .find(|a| a.kind == crate::ToolKind::Text && a.extra_id == tid)
    else {
        return;
    };
    let (tw, th, font_size, font_family, bold, italic, centered, angle_mdeg) = state
        .store
        .text_entry(tid)
        .map(|e| {
            (
                e.width,
                e.height.max(e.font_size as u32 + 4),
                e.font_size,
                e.font_family,
                e.bold,
                e.italic,
                e.centered,
                e.angle_mdeg,
            )
        })
        .unwrap_or((
            0,
            22,
            state.text_font_size,
            state.text_font_family,
            state.text_bold,
            state.text_italic,
            false,
            0,
        ));

    let x0 = if centered {
        ann.p1.0 as i32 - (tw.max(24) as i32) / 2
    } else {
        ann.p1.0 as i32
    };
    let y0 = if centered {
        ann.p1.1 as i32 - (th as i32) / 2
    } else {
        ann.p1.1 as i32
    };
    let box_w = tw.max(24) + 12;
    let box_h = th + 8;
    let edit_box = Rect::new(x0 - 4, y0 - 4, box_w, box_h);

    if angle_mdeg == 0 && edit_box.intersect(band).is_some() {
        fill_rounded_rect_clipped(scratch, band, edit_box, 4, 0x8818_1A1F);
        stroke_rounded_rect_clipped(scratch, band, edit_box, 4, 0xCCEA_580C);
    }

    // Live clickable Font/Size/B/I pill above the edit box: "SANS 24PX | B | I"
    if let Some(pill) = text_font_pill_rect(state, tid) {
        if pill.intersect(band).is_some() {
            fill_rounded_rect_clipped(scratch, band, pill, 5, theme::SURFACE_BG);
            stroke_rounded_rect_clipped(scratch, band, pill, 5, theme::SURFACE_BORDER);
            let mut label = [b' '; 20];
            let fam = font_family.as_ascii();
            let mut n = 0usize;
            for &b in fam {
                label[n] = b;
                n += 1;
            }
            label[n] = b' ';
            n += 1;
            let mut sb = [0u8; 20];
            for &b in format_u64(font_size as u64, &mut sb) {
                label[n] = b;
                n += 1;
            }
            label[n] = b'P';
            label[n + 1] = b'X';
            n += 2;
            toolbar::draw_ascii_5x7(
                scratch,
                band,
                pill.x + 7,
                pill.y + 6,
                &label[..n],
                theme::WHITE,
            );

            if let Some(src_ann) = state.caption_source_ann {
                let p_rect = text_pos_btn_rect(pill);
                let pos = state.tool_styles.get(src_ann.kind).text_pos;
                let lbl = pos.short_label(src_ann.kind.is_linear_caption());
                fill_rounded_rect_clipped(scratch, band, p_rect, 4, theme::ACTIVE_TINT);
                toolbar::draw_ascii_5x7(
                    scratch,
                    band,
                    p_rect.x + 5,
                    p_rect.y + 4,
                    lbl,
                    theme::ACCENT_ORANGE,
                );
            }

            let b_rect = text_bold_btn_rect(pill);
            if bold {
                fill_rounded_rect_clipped(scratch, band, b_rect, 4, theme::ACTIVE_TINT);
            }
            toolbar::draw_ascii_5x7(
                scratch,
                band,
                b_rect.x + 6,
                b_rect.y + 4,
                b"B",
                if bold { theme::ACCENT_ORANGE } else { theme::ICON_DEFAULT },
            );

            let i_rect = text_italic_btn_rect(pill);
            if italic {
                fill_rounded_rect_clipped(scratch, band, i_rect, 4, theme::ACTIVE_TINT);
            }
            toolbar::draw_ascii_5x7(
                scratch,
                band,
                i_rect.x + 6,
                i_rect.y + 4,
                b"I",
                if italic { theme::ACCENT_ORANGE } else { theme::ICON_DEFAULT },
            );

            let c_rect = text_color_btn_rect(pill);
            let cx = c_rect.x as f32 + (c_rect.w as f32) * 0.5;
            let cy = c_rect.y as f32 + (c_rect.h as f32) * 0.5;
            crate::raster::draw_circle_fill_aa(
                scratch,
                band,
                cx,
                cy,
                5.0,
                ann.color | 0xFF00_0000,
            );
            crate::raster::draw_circle_ring_aa(scratch, band, cx, cy, 5.8, 0.7, theme::WHITE);
        }
    }

    // High-contrast 2px vertical I-beam caret with 6px top/bottom serifs.
    let caret_x = x0 + (tw as i32) + if tw > 0 { 2 } else { 1 };
    let caret_y0 = y0;
    let caret_y1 = y0 + (th as i32) - 1;

    for y in caret_y0..=caret_y1 {
        put_blend(scratch, band, caret_x, y, theme::ACCENT_ORANGE);
        put_blend(scratch, band, caret_x + 1, y, theme::WHITE);
    }
    for dx in -2..=3 {
        put_blend(scratch, band, caret_x + dx, caret_y0, theme::ACCENT_ORANGE);
        put_blend(scratch, band, caret_x + dx, caret_y1, theme::ACCENT_ORANGE);
    }
}

/// Draws the real-time Dimension Pill Badge (`w × h`) at top-left of `selection`.
fn draw_dimension_badge(
    scratch: &mut [u32],
    band: Rect,
    s: Rect,
    screen_w: u32,
    screen_h: u32,
) {
    let badge = dimension_badge_rect(s, screen_w, screen_h);
    if badge.intersect(band).is_none() {
        return;
    }
    fill_rounded_rect_clipped(scratch, band, badge, 6, theme::SURFACE_BG);
    stroke_rounded_rect_clipped(scratch, band, badge, 6, theme::SURFACE_BORDER);

    let mut label = [0u8; 32];
    let len = format_dim_label(s.w, s.h, &mut label);
    let tx = badge.x + BADGE_PAD_X as i32;
    let ty = badge.y + (badge.h as i32 - 7) / 2;
    toolbar::draw_ascii_5x7(scratch, band, tx, ty, &label[..len], theme::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn dim_pixel_halves_each_rgb_channel() {
        assert_eq!(dim_pixel(0xFF80_4020), 0xFF40_2010);
        assert_eq!(dim_pixel(0x00FF_FE02), 0xFF7F_7F01);
    }

    #[test]
    fn compositor_renders_orange_brackets_hairline_and_badge() {
        let bg = RawImage::new(800, 500, vec![0xFF80_6040u32; 800 * 500].into_boxed_slice());
        let mut state = AppState::default();
        state.selection = Some(Rect::new(150, 120, 300, 200));

        let band = Rect::new(0, 0, 800, 500);
        let mut scratch = vec![0u32; 800 * 500];
        composite_band(&bg, &state, band, &mut scratch);

        // Outside selection -> dimmed.
        assert_eq!(scratch[0], 0xFF40_3020);
        // Interior of selection -> undimmed.
        assert_eq!(scratch[220 * 800 + 300], 0xFF80_6040);
        // Top-left L-bracket outer corner (147, 117) -> Rust Orange.
        assert_eq!(scratch[117 * 800 + 147], theme::ACCENT_ORANGE);

        // Dimension badge auto-flips inside when selection is at top edge.
        let top_badge = dimension_badge_rect(Rect::new(100, 4, 200, 100), 800, 500);
        assert!(top_badge.y >= 12);

        // Active text tool with empty string draws visible Rust Orange caret & edit frame.
        state.active_tool = crate::ToolKind::Text;
        state.handle_mouse_down(250, 200, 800, 500);
        assert!(state.is_editing_text());
        composite_band(&bg, &state, band, &mut scratch);
        assert_eq!(scratch[200 * 800 + 251], theme::ACCENT_ORANGE);
        assert_eq!(scratch[200 * 800 + 252], theme::ACCENT_ORANGE);
    }

    #[test]
    fn dirty_rect_updates_leave_zero_ghost_pixels_across_draw_move_rotate_and_endpoint_drag() {
        let (w, h) = (600u32, 420u32);
        let bg = RawImage::new(w, h, vec![0xFF20_3040u32; (w * h) as usize].into_boxed_slice());
        let mut state = AppState::with_config(
            crate::OverlayConfig {
                last_region: Some(Rect::new(40, 40, 520, 340)),
                ..crate::OverlayConfig::default()
            },
            w,
            h,
        );
        let mut screen = vec![0u32; (w * h) as usize];
        let mut scratch = vec![0u32; crate::SCRATCH_BUF_PIXELS];

        let flush = |st: &mut AppState, screen: &mut [u32], scratch: &mut [u32]| {
            if let Some(dirty) = st.dirty.take_clamped(w, h) {
                crate::DirtyRegion::for_each_band(dirty, crate::SCRATCH_BUF_PIXELS, |band| {
                    composite_band(&bg, st, band, scratch);
                    for row in 0..band.h as usize {
                        let dst = ((band.y as usize) + row) * (w as usize) + (band.x as usize);
                        let src = row * (band.w as usize);
                        screen[dst..dst + band.w as usize]
                            .copy_from_slice(&scratch[src..src + band.w as usize]);
                    }
                });
            }
        };

        let assert_zero_ghosts = |label: &str, st: &AppState, screen: &[u32]| {
            let mut full = vec![0u32; (w * h) as usize];
            composite_band(&bg, st, Rect::new(0, 0, w, h), &mut full);
            if let Some(idx) = screen.iter().zip(full.iter()).position(|(a, b)| a != b) {
                let gx = idx % (w as usize);
                let gy = idx / (w as usize);
                panic!(
                    "ghost pixel detected after `{label}` at ({gx}, {gy}): screen={:#010X}, expected={:#010X}",
                    screen[idx], full[idx]
                );
            }
        };

        // Initial full paint.
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("initial", &state, &screen);

        // 1. Draw a thick Dimension arrow across multiple intermediate drags.
        state.handle_key_down(crate::KeyCode::Digit4, crate::Modifiers::default(), w, h);
        assert_eq!(state.active_tool, ToolKind::Dimension);
        state.thickness = 10;
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("switch to dimension", &state, &screen);

        state.handle_mouse_down(120, 140, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        for &(mx, my) in &[(240, 140), (260, 220), (320, 180)] {
            state.handle_mouse_move(mx, my, w, h);
            flush(&mut state, &mut screen, &mut scratch);
            assert_zero_ghosts("draw dimension", &state, &screen);
        }
        state.handle_mouse_up(320, 180, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("finish dimension", &state, &screen);

        // 2. Select Dimension, drag endpoint p2 (tests rotation knob + OBB invalidation!).
        state.handle_key_down(crate::KeyCode::Escape, crate::Modifiers::default(), w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_eq!(state.active_tool, ToolKind::Select);
        assert_zero_ghosts("switch to select", &state, &screen);

        state.handle_mouse_down(220, 160, w, h);
        state.handle_mouse_up(220, 160, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_eq!(state.selected_ann, Some(0));
        assert_zero_ghosts("select dimension", &state, &screen);

        // Drag p2 endpoint around.
        state.handle_mouse_down(320, 180, w, h);
        for &(mx, my) in &[(380, 120), (280, 260), (420, 200)] {
            state.handle_mouse_move(mx, my, w, h);
            flush(&mut state, &mut screen, &mut scratch);
            assert_zero_ghosts("drag dimension endpoint", &state, &screen);
        }
        state.handle_mouse_up(420, 200, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("finish endpoint drag", &state, &screen);

        // 3. Mouse-wheel thickness change on selected Dimension.
        state.handle_mouse_wheel(120);
        state.handle_mouse_wheel(120);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("wheel thickness", &state, &screen);

        // 4. Drag rotation knob through several angles, then move the whole object.
        let (kx, ky) = state
            .store
            .oriented_box(state.store.get(0).unwrap())
            .rotate_handle();
        state.handle_mouse_down(kx, ky, w, h);
        for &(mx, my) in &[(kx + 60, ky + 30), (kx + 90, ky + 110), (kx - 40, ky + 80)] {
            state.handle_mouse_move(mx, my, w, h);
            flush(&mut state, &mut screen, &mut scratch);
            assert_zero_ghosts("mouse rotate dimension", &state, &screen);
        }
        state.handle_mouse_up(kx - 40, ky + 80, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("finish rotate dimension", &state, &screen);

        // 5. Switch to RectOutline while Dimension is selected -> must cleanly erase Dimension's OBB + knob!
        state.handle_key_down(crate::KeyCode::KeyR, crate::Modifiers { ctrl: false, shift: false }, w, h);
        // Note: R rotates when selected; deselect first, then draw RectOutline via Key6.
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("key R rotate dimension", &state, &screen);

        state.handle_key_down(crate::KeyCode::Digit6, crate::Modifiers::default(), w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_eq!(state.selected_ann, None);
        assert_zero_ghosts("switch to rect clears selection", &state, &screen);

        state.handle_mouse_move(140, 140, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("rect brush hover", &state, &screen);
        state.handle_mouse_down(140, 140, w, h);
        for &(mx, my) in &[(200, 170), (260, 200)] {
            state.handle_mouse_move(mx, my, w, h);
            flush(&mut state, &mut screen, &mut scratch);
            assert_zero_ghosts("draw rect", &state, &screen);
        }
        state.handle_mouse_up(260, 200, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("finish rect", &state, &screen);

        state.handle_key_down(crate::KeyCode::Escape, crate::Modifiers::default(), w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("escape to select from rect", &state, &screen);

        state.handle_mouse_down(200, 170, w, h);
        for &(mx, my) in &[(260, 210), (340, 150), (220, 250)] {
            state.handle_mouse_move(mx, my, w, h);
            flush(&mut state, &mut screen, &mut scratch);
            assert_zero_ghosts("move rect", &state, &screen);
        }
        state.handle_mouse_up(220, 250, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("finish move rect", &state, &screen);

        // 6. Rotate rect via mouse knob, resize via rotated handle, then delete & undo.
        let obb = state.store.oriented_box(state.store.get(1).unwrap());
        let (rkx, rky) = obb.rotate_handle();
        state.handle_mouse_down(rkx, rky, w, h);
        state.handle_mouse_move(rkx + 50, rky + 40, w, h);
        state.handle_mouse_up(rkx + 50, rky + 40, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("rotate rect", &state, &screen);

        let obb2 = state.store.oriented_box(state.store.get(1).unwrap());
        let (hx, hy) = obb2.handles()[3];
        state.handle_mouse_down(hx, hy, w, h);
        state.handle_mouse_move(hx + 35, hy + 25, w, h);
        state.handle_mouse_up(hx + 35, hy + 25, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("resize rotated rect", &state, &screen);

        state.handle_key_down(crate::KeyCode::Delete, crate::Modifiers::default(), w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("delete rotated rect", &state, &screen);

        // 7. Draw a Marker (freehand highlighter), select, move, rotate, resize, and undo.
        state.handle_key_down(crate::KeyCode::Digit5, crate::Modifiers::default(), w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("switch to marker", &state, &screen);
        state.handle_mouse_move(100, 120, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("marker cursor hover", &state, &screen);
        state.handle_mouse_down(100, 120, w, h);
        for &(mx, my) in &[(160, 125), (210, 145), (250, 140)] {
            state.handle_mouse_move(mx, my, w, h);
            flush(&mut state, &mut screen, &mut scratch);
            assert_zero_ghosts("draw marker", &state, &screen);
        }
        state.handle_mouse_up(250, 140, w, h);
        state.handle_key_down(crate::KeyCode::Escape, crate::Modifiers::default(), w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("finish marker", &state, &screen);

        state.handle_mouse_down(160, 125, w, h);
        for &(mx, my) in &[(200, 160), (260, 130)] {
            state.handle_mouse_move(mx, my, w, h);
            flush(&mut state, &mut screen, &mut scratch);
            assert_zero_ghosts("move marker", &state, &screen);
        }
        state.handle_mouse_up(260, 130, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("finish move marker", &state, &screen);

        let mobb = state.store.oriented_box(state.store.get(1).unwrap());
        let (mkx, mky) = mobb.rotate_handle();
        state.handle_mouse_down(mkx, mky, w, h);
        state.handle_mouse_move(mkx + 40, mky + 50, w, h);
        state.handle_mouse_up(mkx + 40, mky + 50, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("rotate marker", &state, &screen);

        // 8. Switch to Eraser (`E`): delete Dimension (rigid) + split Marker in half with 0 ghosts!
        state.handle_key_down(crate::KeyCode::KeyE, crate::Modifiers::default(), w, h);
        assert_eq!(state.active_tool, ToolKind::Eraser);
        assert_eq!(state.desired_cursor(), crate::CursorKind::Eraser);
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("switch to eraser", &state, &screen);

        assert_eq!(state.store.len(), 2);
        let p_dim = state.store.get(0).unwrap().p1;
        state.handle_mouse_move(p_dim.0 as i32, p_dim.1 as i32, w, h);
        state.handle_mouse_wheel(120); // widen eraser ring cleanly
        flush(&mut state, &mut screen, &mut scratch);
        assert_zero_ghosts("eraser cursor hover & wheel resize", &state, &screen);

        state.handle_mouse_down(p_dim.0 as i32, p_dim.1 as i32, w, h);
        state.handle_mouse_up(p_dim.0 as i32, p_dim.1 as i32, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_eq!(state.store.len(), 1);
        assert_zero_ghosts("eraser click deletes dimension", &state, &screen);

        // Cut right through the middle of the remaining Marker stroke -> splits into 2 strokes!
        let m_pts = state.store.pencil_points(state.store.get(0).unwrap().extra_id);
        let mid_pt = m_pts[m_pts.len() / 2];
        state.handle_mouse_down(mid_pt.0 as i32, mid_pt.1 as i32, w, h);
        state.handle_mouse_up(mid_pt.0 as i32, mid_pt.1 as i32, w, h);
        flush(&mut state, &mut screen, &mut scratch);
        assert_eq!(state.store.len(), 2);
        assert_zero_ghosts("eraser splits marker cleanly", &state, &screen);
    }
}
