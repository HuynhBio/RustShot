//! RustShot Overlay Theme Palette & Integer SDF Rounded-Rect Primitives (`theme.md` Spec).
//!
//! Pure `#![no_std]` integer math, zero external dependencies.

use crate::raster::blend_pixel;
use crate::Rect;

/// Primary Rust Orange accent (`#EA580C`).
pub const ACCENT_ORANGE: u32 = 0xFFEA_580C;
/// Darker Rust Orange for Save CTA hover/active (`#C2410C`).
pub const ACCENT_HOVER: u32 = 0xFFC2_410C;
/// Tinted orange background for active tool (`#EA580C` at 20% alpha).
pub const ACTIVE_TINT: u32 = 0x33EA_580C;
/// 1px selection hairline border (`#D1D5DB` at 80% alpha).
pub const FRAME_HAIRLINE: u32 = 0xCCD1_D5DB;
/// Solid white edge handle fill (`#FFFFFF`).
pub const HANDLE_WHITE: u32 = 0xFFFF_FFFF;
/// Subtle dark outline for edge handles (`#000000` at 60% alpha).
pub const HANDLE_BORDER: u32 = 0x9900_0000;
/// Dark translucent surface for toolbar, badge, and tooltip (`#181A1F` at 94% alpha).
pub const SURFACE_BG: u32 = 0xF018_1A1F;
/// Crisp 1px surface border (`#32363F`).
pub const SURFACE_BORDER: u32 = 0xFF32_363F;
/// Vertical 1px group divider (`#2D313A`).
pub const DIVIDER: u32 = 0xFF2D_313A;
/// Default crisp icon stroke color (`#E5E7EB`).
pub const ICON_DEFAULT: u32 = 0xFFE5_E7EB;
/// Hovered icon color (`#FFFFFF`).
pub const ICON_HOVER: u32 = 0xFFFF_FFFF;
/// Disabled icon color (`#E5E7EB` at 35% alpha).
pub const ICON_DISABLED: u32 = 0x59E5_E7EB;
/// Hover background for standard icon buttons (`#282C34`).
pub const BTN_HOVER_BG: u32 = 0xFF28_2C34;
/// Soft red hover background for Close button (`#EF4444` at 20% alpha).
pub const CLOSE_HOVER_BG: u32 = 0x33EF_4444;
/// Soft red icon color for hovered Close button (`#F87171`).
pub const CLOSE_HOVER_ICON: u32 = 0xFFF8_7171;
/// Soft simulated drop shadow under toolbar (`#000000` at 25% alpha).
pub const SHADOW_COLOR: u32 = 0x4000_0000;
/// Pure opaque white text (`#FFFFFF`).
pub const WHITE: u32 = 0xFFFF_FFFF;

/// Alpha-blends a single pixel inside `scratch` clipped strictly to `band`.
#[inline]
pub fn put_blend(scratch: &mut [u32], band: Rect, x: i32, y: i32, color: u32) {
    if x < band.x || y < band.y {
        return;
    }
    let lx = (x - band.x) as u32;
    let ly = (y - band.y) as u32;
    if lx < band.w && ly < band.h {
        let idx = (ly as usize) * (band.w as usize) + (lx as usize);
        scratch[idx] = blend_pixel(scratch[idx], color);
    }
}

/// Fills a rounded rectangle using integer corner-circle SDF, clipped strictly to `band`.
pub fn fill_rounded_rect_clipped(
    scratch: &mut [u32],
    band: Rect,
    rect: Rect,
    radius: i32,
    color: u32,
) {
    let Some(vis) = rect.intersect(band) else {
        return;
    };
    let r = radius.max(0).min((rect.w as i32) / 2).min((rect.h as i32) / 2);
    let r2 = r * r;
    let x_min = rect.x + r;
    let x_max = rect.x + rect.w as i32 - 1 - r;
    let y_min = rect.y + r;
    let y_max = rect.y + rect.h as i32 - 1 - r;

    let stride = band.w as usize;
    let vy0 = vis.y;
    let vy1 = vis.y + vis.h as i32;
    let vx0 = vis.x;
    let vx1 = vis.x + vis.w as i32;

    for y in vy0..vy1 {
        let dy = if y < y_min {
            y_min - y
        } else if y > y_max {
            y - y_max
        } else {
            0
        };
        let dy2 = dy * dy;
        let row_off = ((y - band.y) as usize) * stride;
        for x in vx0..vx1 {
            let dx = if x < x_min {
                x_min - x
            } else if x > x_max {
                x - x_max
            } else {
                0
            };
            if dx == 0 || dy == 0 || dx * dx + dy2 <= r2 {
                let idx = row_off + (x - band.x) as usize;
                scratch[idx] = blend_pixel(scratch[idx], color);
            }
        }
    }
}

/// Strokes a 1px rounded rectangle border using integer SDF, clipped strictly to `band`.
pub fn stroke_rounded_rect_clipped(
    scratch: &mut [u32],
    band: Rect,
    rect: Rect,
    radius: i32,
    color: u32,
) {
    let Some(vis) = rect.intersect(band) else {
        return;
    };
    let r = radius.max(0).min((rect.w as i32) / 2).min((rect.h as i32) / 2);
    let r_out2 = r * r;
    let r_in = (r - 1).max(0);
    let r_in2 = r_in * r_in;

    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.w as i32 - 1;
    let y1 = rect.y + rect.h as i32 - 1;
    let x_min = x0 + r;
    let x_max = x1 - r;
    let y_min = y0 + r;
    let y_max = y1 - r;

    let vy0 = vis.y;
    let vy1 = vis.y + vis.h as i32;
    let vx0 = vis.x;
    let vx1 = vis.x + vis.w as i32;

    for y in vy0..vy1 {
        let dy = if y < y_min {
            y_min - y
        } else if y > y_max {
            y - y_max
        } else {
            0
        };
        let dy2 = dy * dy;
        for x in vx0..vx1 {
            let dx = if x < x_min {
                x_min - x
            } else if x > x_max {
                x - x_max
            } else {
                0
            };
            let is_border = if dx == 0 && dy == 0 {
                false
            } else if dx == 0 {
                y == y0 || y == y1
            } else if dy == 0 {
                x == x0 || x == x1
            } else {
                let d2 = dx * dx + dy2;
                d2 <= r_out2 && d2 > r_in2
            };
            if is_border {
                put_blend(scratch, band, x, y, color);
            }
        }
    }
}

/// Fills a solid circle clipped strictly to `band`.
pub fn fill_circle_clipped(
    scratch: &mut [u32],
    band: Rect,
    cx: i32,
    cy: i32,
    r: i32,
    color: u32,
) {
    let r2 = r * r;
    let y0 = (cy - r).max(band.y);
    let y1 = (cy + r).min(band.y + band.h as i32 - 1);
    let x0 = (cx - r).max(band.x);
    let x1 = (cx + r).min(band.x + band.w as i32 - 1);
    for y in y0..=y1 {
        let dy = y - cy;
        for x in x0..=x1 {
            let dx = x - cx;
            if dx * dx + dy * dy <= r2 {
                put_blend(scratch, band, x, y, color);
            }
        }
    }
}

