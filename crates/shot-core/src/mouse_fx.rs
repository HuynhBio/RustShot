//! Recording Mouse Effects Engine (`#![no_std]` + `alloc`, `#![forbid(unsafe_code)]`).
//!
//! Six toggleable mouse effects (all disabled by default):
//! 1. Cursor Spotlight (soft highlight halo around cursor)
//! 2. Large Visible Cursor (Arrow or Pointing Hand, 6 selectable colors)
//! 3. Click Ripple Highlight (expanding ring on left/right/middle click)
//! 4. Mouse Button HUD (compact mouse graphic showing which button is pressed)
//! 5. Click Sound (pure integer synthesized 48 kHz PCM WAV click)
//! 6. Magnifier (hold `Ctrl` to 2× zoom around cursor, release `Ctrl` to aim & click)

use alloc::vec::Vec;

use crate::raster::{
    blend_pixel, draw_capsule_aa, draw_circle_fill_aa, draw_circle_ring_aa,
    draw_rounded_rect_fill_aa, draw_rounded_rect_stroke_aa,
};
use crate::Rect;

/// Six high-contrast colors for the Large Visible Cursor (ARGB8888).
pub const LARGE_CURSOR_COLORS: [u32; 6] = [
    0xFFEA_580C, // 0: Brand Orange
    0xFFEF_4444, // 1: Crimson Red
    0xFFFA_CC15, // 2: Vivid Yellow
    0xFF22_C55E, // 3: Emerald Green
    0xFF3B_82F6, // 4: Royal Blue
    0xFFEC_4899, // 5: Magenta Pink
];

/// Large visible cursor shape.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Arrow,
    Hand,
}

impl CursorShape {
    #[inline]
    #[must_use]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Arrow => Self::Hand,
            Self::Hand => Self::Arrow,
        }
    }
}

/// Mouse button bitmask flags.
pub const MOUSE_BTN_LEFT: u8 = 1 << 0;
pub const MOUSE_BTN_RIGHT: u8 = 1 << 1;
pub const MOUSE_BTN_MIDDLE: u8 = 1 << 2;

/// User configuration for the 6 recording mouse effects (all OFF by default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseFxConfig {
    /// Whether the 6-effect tray under the Cursor button is currently expanded.
    pub drawer_open: bool,
    /// 1. Highlight halo around the cursor.
    pub spotlight: bool,
    /// 2. Large high-visibility cursor (Arrow / Pointing Hand, 6 colors).
    pub large_cursor: bool,
    pub cursor_shape: CursorShape,
    pub cursor_color_idx: u8,
    /// 3. Expanding click highlight ring.
    pub click_ripple: bool,
    /// 4. On-screen mouse graphic indicating active buttons.
    pub mouse_hud: bool,
    /// 5. Synthesized click sound effect.
    pub click_sound: bool,
    /// 6. Hold-Ctrl 2× magnifier lens around cursor.
    pub magnifier: bool,
}

impl Default for MouseFxConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl MouseFxConfig {
    /// All 6 effects disabled by default; drawer starts collapsed until recording begins.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            drawer_open: false,
            spotlight: false,
            large_cursor: false,
            cursor_shape: CursorShape::Arrow,
            cursor_color_idx: 0,
            click_ripple: false,
            mouse_hud: false,
            click_sound: false,
            magnifier: false,
        }
    }

    /// Returns `true` if any of the 6 mouse effects is enabled.
    #[inline]
    #[must_use]
    pub const fn any_enabled(&self) -> bool {
        self.spotlight
            || self.large_cursor
            || self.click_ripple
            || self.mouse_hud
            || self.click_sound
            || self.magnifier
    }

    /// Returns the currently selected ARGB color for the Large Cursor.
    #[inline]
    #[must_use]
    pub const fn cursor_color(&self) -> u32 {
        LARGE_CURSOR_COLORS[(self.cursor_color_idx as usize) % LARGE_CURSOR_COLORS.len()]
    }

    /// Selects one of the 6 cursor colors (`0..6`).
    pub fn set_color_idx(&mut self, idx: u8) {
        self.cursor_color_idx = idx % (LARGE_CURSOR_COLORS.len() as u8);
    }
}

/// Active click ripple animation entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickRipple {
    pub x: i32,
    pub y: i32,
    pub start_us: u64,
    pub button: u8,
}

const MAX_RIPPLES: usize = 6;
const RIPPLE_DURATION_US: u64 = 380_000;

/// Real-time pointer, button, Ctrl, and click-ripple state updated during recording.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MouseFxRuntime {
    pub cursor_x: i32,
    pub cursor_y: i32,
    pub cursor_valid: bool,
    pub buttons_down: u8,
    pub ctrl_held: bool,
    pub ripples: [Option<ClickRipple>; MAX_RIPPLES],
    /// Cached 44×44 large-cursor bitmap `(shape, color)` so SDF rasterization runs once on change.
    cursor_cache_key: Option<(CursorShape, u32)>,
    cursor_cache: Vec<u32>,
    /// Reusable 136×136 magnifier lens scratch buffer (0 heap allocations per frame).
    lens_scratch: Vec<u32>,
}

impl MouseFxRuntime {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            cursor_x: 0,
            cursor_y: 0,
            cursor_valid: false,
            buttons_down: 0,
            ctrl_held: false,
            ripples: [None; MAX_RIPPLES],
            cursor_cache_key: None,
            cursor_cache: Vec::new(),
            lens_scratch: Vec::new(),
        }
    }

    /// Updates pointer position (virtual desktop coords), button mask, and Ctrl state.
    /// Returns the bitmask of buttons that were **newly pressed** on this update (for click sound).
    pub fn update(
        &mut self,
        x: i32,
        y: i32,
        buttons: u8,
        ctrl_held: bool,
        now_us: u64,
    ) -> u8 {
        let newly_pressed = buttons & !self.buttons_down;
        self.cursor_x = x;
        self.cursor_y = y;
        self.cursor_valid = true;
        self.buttons_down = buttons;
        self.ctrl_held = ctrl_held;

        if newly_pressed != 0 {
            let btn = if (newly_pressed & MOUSE_BTN_LEFT) != 0 {
                MOUSE_BTN_LEFT
            } else if (newly_pressed & MOUSE_BTN_RIGHT) != 0 {
                MOUSE_BTN_RIGHT
            } else {
                MOUSE_BTN_MIDDLE
            };
            self.push_ripple(x, y, btn, now_us);
        }

        // Expire old ripples.
        for slot in &mut self.ripples {
            if let Some(r) = *slot {
                if now_us.saturating_sub(r.start_us) >= RIPPLE_DURATION_US {
                    *slot = None;
                }
            }
        }
        newly_pressed
    }

    fn push_ripple(&mut self, x: i32, y: i32, button: u8, start_us: u64) {
        let mut oldest_idx = 0usize;
        let mut oldest_ts = u64::MAX;
        for (i, slot) in self.ripples.iter().enumerate() {
            match slot {
                None => {
                    self.ripples[i] = Some(ClickRipple {
                        x,
                        y,
                        start_us,
                        button,
                    });
                    return;
                }
                Some(r) if r.start_us < oldest_ts => {
                    oldest_ts = r.start_us;
                    oldest_idx = i;
                }
                _ => {}
            }
        }
        self.ripples[oldest_idx] = Some(ClickRipple {
            x,
            y,
            start_us,
            button,
        });
    }
}

/// Returns the `(hotspot_x, hotspot_y)` pixel coordinates for a rendered large cursor of `size × size`.
#[inline]
#[must_use]
pub const fn cursor_hotspot(shape: CursorShape, size: u32) -> (u32, u32) {
    match shape {
        CursorShape::Arrow => (size / 12, size / 12),
        CursorShape::Hand => ((size * 34) / 100, size / 12),
    }
}

/// Renders a crisp `size × size` transparent ARGB8888 bitmap of the Large Visible Cursor
/// (Arrow or Pointing Hand) with a high-contrast white outer outline and `fill_color` body.
///
/// Used both for Windows `CreateIconIndirect` (48×48 system cursor replacement) and
/// Linux video-frame compositing.
pub fn render_large_cursor_rgba(buf: &mut [u32], size: u32, shape: CursorShape, fill_color: u32) {
    let n = (size as usize) * (size as usize);
    if size < 16 || buf.len() < n {
        return;
    }
    buf[..n].fill(0x0000_0000);

    let s = size as f32 / 48.0;
    let rgb_fill = fill_color & 0x00FF_FFFF;

    // Helper: signed distance to a segment AB.
    let seg_dist = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let abx = bx - ax;
        let aby = by - ay;
        let apx = px - ax;
        let apy = py - ay;
        let denom = abx * abx + aby * aby;
        let t = if denom > 1e-6 {
            ((apx * abx + apy * aby) / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dx = apx - abx * t;
        let dy = apy - aby * t;
        approx_sqrt(dx * dx + dy * dy)
    };

    // Helper: point-in-convex/simple polygon (even-odd ray test) + min edge distance.
    let poly_sdf = |px: f32, py: f32, pts: &[(f32, f32)]| -> f32 {
        let mut inside = false;
        let mut min_d = 1e9f32;
        let len = pts.len();
        let mut j = len - 1;
        for i in 0..len {
            let (xi, yi) = (pts[i].0 * s, pts[i].1 * s);
            let (xj, yj) = (pts[j].0 * s, pts[j].1 * s);
            let d = seg_dist(px, py, xi, yi, xj, yj);
            if d < min_d {
                min_d = d;
            }
            if ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / (yj - yi) + xi) {
                inside = !inside;
            }
            j = i;
        }
        if inside { -min_d } else { min_d }
    };

    // Arrow polygon in 48×48 design space (hotspot at (4, 4)).
    const ARROW_PTS: [(f32, f32); 7] = [
        (4.0, 4.0),
        (4.0, 39.0),
        (13.5, 30.5),
        (20.5, 43.0),
        (26.5, 40.0),
        (19.5, 27.5),
        (32.5, 27.5),
    ];

    let outline_w = 2.6 * s;

    for y in 0..size {
        let py = y as f32 + 0.5;
        let row = (y as usize) * (size as usize);
        for x in 0..size {
            let px = x as f32 + 0.5;
            let sdf = match shape {
                CursorShape::Arrow => poly_sdf(px, py, &ARROW_PTS),
                CursorShape::Hand => {
                    // Pointing Hand built from smooth SDF capsules + palm round-box (hotspot (16, 4)).
                    let d_idx = seg_dist(px, py, 16.5 * s, 6.5 * s, 16.5 * s, 23.0 * s) - 3.6 * s;
                    let d_mid = seg_dist(px, py, 23.5 * s, 15.5 * s, 23.5 * s, 23.5 * s) - 3.3 * s;
                    let d_rng = seg_dist(px, py, 30.0 * s, 17.5 * s, 30.0 * s, 24.5 * s) - 3.1 * s;
                    let d_pnk = seg_dist(px, py, 36.0 * s, 20.5 * s, 36.0 * s, 27.0 * s) - 2.9 * s;
                    let d_thm = seg_dist(px, py, 9.5 * s, 22.0 * s, 14.5 * s, 30.5 * s) - 3.5 * s;
                    // Palm rounded box centered at (24.5, 31.0), half-extents (11.0, 9.5), r=5.0
                    let qx = (px - 24.5 * s).abs() - 6.0 * s;
                    let qy = (py - 31.0 * s).abs() - 4.5 * s;
                    let d_palm = approx_sqrt(qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0))
                        + qx.max(qy).min(0.0)
                        - 5.5 * s;
                    d_idx.min(d_mid).min(d_rng).min(d_pnk).min(d_thm).min(d_palm)
                }
            };

            if sdf <= outline_w + 1.0 {
                // Dark 1px shadow rim outside white outline for visibility on white backgrounds.
                let fill_cov = (0.5 - sdf).clamp(0.0, 1.0);
                let white_cov = (outline_w - sdf).clamp(0.0, 1.0);
                let rim_cov = (outline_w + 1.0 - sdf).clamp(0.0, 1.0);
                if rim_cov > 0.0 {
                    let a = (rim_cov * 255.0 + 0.5) as u32;
                    let (r, g, b) = if fill_cov >= 0.99 {
                        ((rgb_fill >> 16) & 0xFF, (rgb_fill >> 8) & 0xFF, rgb_fill & 0xFF)
                    } else if fill_cov > 0.0 {
                        let fr = ((rgb_fill >> 16) & 0xFF) as f32;
                        let fg = ((rgb_fill >> 8) & 0xFF) as f32;
                        let fb = (rgb_fill & 0xFF) as f32;
                        let inv = 1.0 - fill_cov;
                        (
                            (fr * fill_cov + 255.0 * inv) as u32,
                            (fg * fill_cov + 255.0 * inv) as u32,
                            (fb * fill_cov + 255.0 * inv) as u32,
                        )
                    } else {
                        // White outline blending into subtle dark outer rim.
                        let w_mix = white_cov.clamp(0.0, 1.0);
                        let v = (32.0 + 223.0 * w_mix) as u32;
                        (v, v, v)
                    };
                    buf[row + x as usize] = (a << 24) | (r << 16) | (g << 8) | b;
                }
            }
        }
    }
}

/// Renders a standalone `out_size × out_size` circular 2× Magnifier lens (transparent outside
/// circle, opaque inside, with dark/orange bezel and subtle crosshair) centered on `(cx, cy)`
/// in `src_pixels` (`sw × sh`). Used for the live Windows click-through magnifier overlay.
pub fn render_magnifier_standalone(
    src_pixels: &[u32],
    sw: u32,
    sh: u32,
    cx: i32,
    cy: i32,
    out_buf: &mut [u32],
    out_size: u32,
) {
    let n = (out_size as usize) * (out_size as usize);
    if sw == 0 || sh == 0 || out_size < 32 || src_pixels.len() < (sw as usize) * (sh as usize) || out_buf.len() < n {
        return;
    }
    out_buf[..n].fill(0x0000_0000);
    let half = (out_size as f32) * 0.5;
    let radius = half - 2.5;
    let swi = sw as i32;
    let shi = sh as i32;

    for y in 0..out_size {
        let dy = y as f32 + 0.5 - half;
        let row = (y as usize) * (out_size as usize);
        for x in 0..out_size {
            let dx = x as f32 + 0.5 - half;
            let dist = approx_sqrt(dx * dx + dy * dy);
            if dist <= radius {
                // 2× nearest-neighbor zoom centered on `(cx, cy)`.
                let sx = (cx + floor_i32(dx * 0.5)).clamp(0, swi - 1) as usize;
                let sy = (cy + floor_i32(dy * 0.5)).clamp(0, shi - 1) as usize;
                let mut px = src_pixels[sy * (sw as usize) + sx] | 0xFF00_0000;
                // Subtle center crosshair (`1px` orange ticks around center).
                let adx = dx.abs();
                let ady = dy.abs();
                if (adx <= 0.7 && (3.0..=10.0).contains(&ady))
                    || (ady <= 0.7 && (3.0..=10.0).contains(&adx))
                {
                    px = blend_pixel(px, 0xCCEA_580C);
                }
                out_buf[row + x as usize] = px;
            } else if dist <= radius + 2.2 {
                let border_col = if dist <= radius + 1.2 {
                    0xFFEA_580C
                } else {
                    0xFF18_1A1F
                };
                out_buf[row + x as usize] = border_col;
            }
        }
    }
}

/// Composites all enabled mouse effects onto a captured BGRA8888 recording frame (`w × h`)
/// whose top-left desktop coordinate is `(origin_x, origin_y)`.
///
/// - Set `draw_large_cursor_in_video = true` on **Linux** (so the large cursor only appears
///   in the recorded video) and `false` on **Windows** (where the OS system cursor is replaced
///   directly via `SetSystemCursor` and already captured in the frame).
#[allow(clippy::too_many_arguments)]
pub fn render_mouse_effects_on_frame(
    pixels: &mut [u32],
    w: u32,
    h: u32,
    origin_x: i32,
    origin_y: i32,
    cfg: &MouseFxConfig,
    rt: &mut MouseFxRuntime,
    now_us: u64,
    draw_large_cursor_in_video: bool,
) {
    if w == 0 || h == 0 || pixels.len() < (w as usize) * (h as usize) || !cfg.any_enabled() {
        return;
    }
    let band = Rect::new(0, 0, w, h);
    let lx = rt.cursor_x - origin_x;
    let ly = rt.cursor_y - origin_y;
    let in_bounds = rt.cursor_valid && lx >= -48 && ly >= -48 && lx < (w as i32) + 48 && ly < (h as i32) + 48;

    // 1. Magnifier (when enabled and `Ctrl` is held): 2× circular lens centered on cursor.
    if cfg.magnifier && rt.ctrl_held && rt.cursor_valid && lx >= 0 && ly >= 0 && lx < w as i32 && ly < h as i32 {
        let lens_d: u32 = 136;
        let lens_r = (lens_d / 2) as i32;
        let need = (lens_d as usize) * (lens_d as usize);
        if rt.lens_scratch.len() < need {
            rt.lens_scratch.resize(need, 0);
        }
        render_magnifier_standalone(pixels, w, h, lx, ly, &mut rt.lens_scratch[..need], lens_d);
        let dst_x0 = lx - lens_r;
        let dst_y0 = ly - lens_r;
        for gy in 0..lens_d as i32 {
            let py = dst_y0 + gy;
            if py < 0 || py >= h as i32 {
                continue;
            }
            let dst_row = (py as usize) * (w as usize);
            let src_row = (gy as usize) * (lens_d as usize);
            for gx in 0..lens_d as i32 {
                let px_i = dst_x0 + gx;
                if px_i < 0 || px_i >= w as i32 {
                    continue;
                }
                let src = rt.lens_scratch[src_row + gx as usize];
                if (src >> 24) != 0 {
                    pixels[dst_row + px_i as usize] = blend_pixel(pixels[dst_row + px_i as usize], src);
                }
            }
        }
    }

    // 2. Cursor Spotlight (soft translucent golden halo around cursor).
    if cfg.spotlight && in_bounds {
        let r_max = 26i32;
        let y0 = (ly - r_max).max(0);
        let y1 = (ly + r_max).min(h as i32 - 1);
        let x0 = (lx - r_max).max(0);
        let x1 = (lx + r_max).min(w as i32 - 1);
        let r2_max = (r_max * r_max) as f32;
        for py in y0..=y1 {
            let dy = (py - ly) as f32;
            let row = (py as usize) * (w as usize);
            for px_i in x0..=x1 {
                let dx = (px_i - lx) as f32;
                let d2 = dx * dx + dy * dy;
                if d2 < r2_max {
                    // Smooth radial falloff: ~38% alpha at center fading to 0 at edge.
                    let t = 1.0 - (d2 / r2_max);
                    let a = ((t * t) * 105.0) as u32;
                    if a > 0 {
                        let glow = (a << 24) | 0x00FA_CC15;
                        pixels[row + px_i as usize] = blend_pixel(pixels[row + px_i as usize], glow);
                    }
                }
            }
        }
    }

    // 3. Click Ripples (expanding rings on mouse clicks).
    if cfg.click_ripple {
        for slot in &rt.ripples {
            let Some(rip) = *slot else { continue };
            let age = now_us.saturating_sub(rip.start_us);
            if age >= RIPPLE_DURATION_US {
                continue;
            }
            let t = (age as f32) / (RIPPLE_DURATION_US as f32);
            let rad = 6.0 + t * 28.0;
            let alpha = ((1.0 - t) * 235.0) as u32;
            let rgb = if (rip.button & MOUSE_BTN_RIGHT) != 0 {
                0x0038_BDF8 // Sky blue for right-click
            } else if (rip.button & MOUSE_BTN_MIDDLE) != 0 {
                0x0022_C55E // Green for middle-click
            } else {
                0x00F5_9E0B // Amber/Orange for left-click
            };
            let rx = (rip.x - origin_x) as f32;
            let ry = (rip.y - origin_y) as f32;
            draw_circle_ring_aa(pixels, band, rx, ry, rad, 1.8, (alpha << 24) | rgb);
            if t < 0.55 {
                let inner_a = (((0.55 - t) / 0.55) * 90.0) as u32;
                draw_circle_fill_aa(pixels, band, rx, ry, rad * 0.65, (inner_a << 24) | rgb);
            }
        }
    }

    // 4. Large Visible Cursor (cached 44×44 bitmap composited into video without per-frame SDF re-raster).
    if cfg.large_cursor && draw_large_cursor_in_video && in_bounds {
        let cur_sz = 44u32;
        let key = (cfg.cursor_shape, cfg.cursor_color());
        let need = (cur_sz as usize) * (cur_sz as usize);
        if rt.cursor_cache_key != Some(key) || rt.cursor_cache.len() != need {
            rt.cursor_cache.resize(need, 0);
            render_large_cursor_rgba(&mut rt.cursor_cache, cur_sz, key.0, key.1);
            rt.cursor_cache_key = Some(key);
        }
        let (hx, hy) = cursor_hotspot(cfg.cursor_shape, cur_sz);
        let x0 = lx - hx as i32;
        let y0 = ly - hy as i32;
        for gy in 0..cur_sz as i32 {
            let py = y0 + gy;
            if py < 0 || py >= h as i32 {
                continue;
            }
            let dst_row = (py as usize) * (w as usize);
            let src_row = (gy as usize) * (cur_sz as usize);
            for gx in 0..cur_sz as i32 {
                let px_i = x0 + gx;
                if px_i < 0 || px_i >= w as i32 {
                    continue;
                }
                let src = rt.cursor_cache[src_row + gx as usize];
                if (src >> 24) != 0 {
                    pixels[dst_row + px_i as usize] = blend_pixel(pixels[dst_row + px_i as usize], src);
                }
            }
        }
    }

    // 5. Mouse Button HUD (compact mouse graphic in bottom-right corner showing pressed buttons).
    if cfg.mouse_hud && w >= 64 && h >= 80 {
        let mw = 40.0f32;
        let mh = 56.0f32;
        let mx = (w as f32) - mw - 14.0;
        let my = (h as f32) - mh - 14.0;

        // Outer translucent dark pill body.
        draw_rounded_rect_fill_aa(pixels, band, mx, my, mw, mh, 18.0, 0xD818_1A1F);
        // Active button highlights inside the top half of the mouse.
        if (rt.buttons_down & MOUSE_BTN_LEFT) != 0 {
            draw_rounded_rect_fill_aa(pixels, band, mx + 3.0, my + 3.0, 15.5, 21.0, 8.0, 0xF0EA_580C);
        }
        if (rt.buttons_down & MOUSE_BTN_RIGHT) != 0 {
            draw_rounded_rect_fill_aa(pixels, band, mx + 21.5, my + 3.0, 15.5, 21.0, 8.0, 0xF038_BDF8);
        }
        // Center scroll wheel / middle button pill.
        let mid_col = if (rt.buttons_down & MOUSE_BTN_MIDDLE) != 0 {
            0xFF22_C55E
        } else {
            0xCC9C_A3AF
        };
        draw_rounded_rect_fill_aa(pixels, band, mx + 17.5, my + 8.0, 5.0, 11.0, 2.5, mid_col);
        // Horizontal separator below buttons & crisp outline.
        draw_capsule_aa(pixels, band, mx + 3.0, my + 25.5, mx + mw - 3.0, my + 25.5, 0.7, 0x999C_A3AF);
        draw_rounded_rect_stroke_aa(pixels, band, mx, my, mw, mh, 18.0, 1.1, 0xE6E5_E7EB);
    }
}

/// Premultiplied Porter-Duff `src-over` blend (`src` is straight ARGB8888, `dst` is premultiplied).
#[inline]
const fn blend_premul(dst: u32, src: u32) -> u32 {
    let sa = (src >> 24) & 0xFF;
    if sa == 0 {
        return dst;
    }
    let sr = (((src >> 16) & 0xFF) * sa + 127) / 255;
    let sg = (((src >> 8) & 0xFF) * sa + 127) / 255;
    let sb = ((src & 0xFF) * sa + 127) / 255;
    if sa == 255 {
        return (255 << 24) | (sr << 16) | (sg << 8) | sb;
    }
    let inv = 255 - sa;
    let da = (dst >> 24) & 0xFF;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let oa = sa + (da * inv + 127) / 255;
    let or = sr + (dr * inv + 127) / 255;
    let og = sg + (dg * inv + 127) / 255;
    let ob = sb + (db * inv + 127) / 255;
    let oa = if oa > 255 { 255 } else { oa };
    let or = if or > 255 { 255 } else { or };
    let og = if og > 255 { 255 } else { og };
    let ob = if ob > 255 { 255 } else { ob };
    (oa << 24) | (or << 16) | (og << 8) | ob
}

/// Renders live on-screen mouse effects (Spotlight halo, Click Ripples, Mouse Button HUD)
/// onto a **transparent premultiplied BGRA8888** overlay buffer (e.g. Win32 `UpdateLayeredWindow`).
#[allow(clippy::too_many_arguments)]
pub fn render_mouse_effects_overlay_premul(
    pixels: &mut [u32],
    w: u32,
    h: u32,
    origin_x: i32,
    origin_y: i32,
    cfg: &MouseFxConfig,
    rt: &MouseFxRuntime,
    now_us: u64,
) {
    if w == 0
        || h == 0
        || pixels.len() < (w as usize) * (h as usize)
        || !(cfg.spotlight || cfg.click_ripple || cfg.mouse_hud)
    {
        return;
    }
    let wi = w as usize;
    let lx = rt.cursor_x - origin_x;
    let ly = rt.cursor_y - origin_y;
    let in_bounds = rt.cursor_valid && lx >= -48 && ly >= -48 && lx < (w as i32) + 48 && ly < (h as i32) + 48;

    // 1. Live Cursor Spotlight (translucent golden radial glow).
    if cfg.spotlight && in_bounds {
        let r_max = 26i32;
        let y0 = (ly - r_max).max(0);
        let y1 = (ly + r_max).min(h as i32 - 1);
        let x0 = (lx - r_max).max(0);
        let x1 = (lx + r_max).min(w as i32 - 1);
        let r2_max = (r_max * r_max) as f32;
        for py in y0..=y1 {
            let dy = (py - ly) as f32;
            let row = (py as usize) * wi;
            for px_i in x0..=x1 {
                let dx = (px_i - lx) as f32;
                let d2 = dx * dx + dy * dy;
                if d2 < r2_max {
                    let t = 1.0 - (d2 / r2_max);
                    let a = ((t * t) * 115.0) as u32;
                    if a > 0 {
                        let idx = row + px_i as usize;
                        pixels[idx] = blend_premul(pixels[idx], (a << 24) | 0x00FA_CC15);
                    }
                }
            }
        }
    }

    // 2. Live Click Ripples (smooth expanding ring + soft center pulse).
    if cfg.click_ripple {
        for slot in &rt.ripples {
            let Some(rip) = *slot else { continue };
            let age = now_us.saturating_sub(rip.start_us);
            if age >= RIPPLE_DURATION_US {
                continue;
            }
            let t = (age as f32) / (RIPPLE_DURATION_US as f32);
            let rad = 6.0 + t * 28.0;
            let alpha = ((1.0 - t) * 235.0) as u32;
            let rgb = if (rip.button & MOUSE_BTN_RIGHT) != 0 {
                0x0038_BDF8
            } else if (rip.button & MOUSE_BTN_MIDDLE) != 0 {
                0x0022_C55E
            } else {
                0x00F5_9E0B
            };
            let cx = (rip.x - origin_x) as f32;
            let cy = (rip.y - origin_y) as f32;
            let r_outer = rad + 2.8;
            let y0 = (floor_i32(cy - r_outer)).max(0);
            let y1 = (floor_i32(cy + r_outer) + 1).min(h as i32 - 1);
            let x0 = (floor_i32(cx - r_outer)).max(0);
            let x1 = (floor_i32(cx + r_outer) + 1).min(w as i32 - 1);
            for py in y0..=y1 {
                let dy = (py as f32 + 0.5) - cy;
                let row = (py as usize) * wi;
                for px_i in x0..=x1 {
                    let dx = (px_i as f32 + 0.5) - cx;
                    let d = approx_sqrt(dx * dx + dy * dy);
                    let ring_cov = (2.1 - (d - rad).abs()).clamp(0.0, 1.0);
                    let mut a = ((ring_cov * (alpha as f32)) + 0.5) as u32;
                    if t < 0.55 && d < rad * 0.65 {
                        let inner_a = (((0.55 - t) / 0.55) * 90.0) as u32;
                        if inner_a > a {
                            a = inner_a;
                        }
                    }
                    if a > 0 {
                        let idx = row + px_i as usize;
                        pixels[idx] = blend_premul(pixels[idx], (a << 24) | rgb);
                    }
                }
            }
        }
    }

    // 3. Live Mouse Button HUD (compact translucent pill in bottom-right corner).
    if cfg.mouse_hud && w >= 64 && h >= 80 {
        const HUD_W: u32 = 44;
        const HUD_H: u32 = 60;
        let mut hud = [0u32; (HUD_W * HUD_H) as usize];
        let hband = Rect::new(0, 0, HUD_W, HUD_H);
        // Render opaque HUD contents onto a small scratch tile, then premultiply at 85% alpha.
        draw_rounded_rect_fill_aa(&mut hud, hband, 2.0, 2.0, 40.0, 56.0, 18.0, 0xFF18_1A1F);
        if (rt.buttons_down & MOUSE_BTN_LEFT) != 0 {
            draw_rounded_rect_fill_aa(&mut hud, hband, 5.0, 5.0, 15.5, 21.0, 8.0, 0xFFEA_580C);
        }
        if (rt.buttons_down & MOUSE_BTN_RIGHT) != 0 {
            draw_rounded_rect_fill_aa(&mut hud, hband, 23.5, 5.0, 15.5, 21.0, 8.0, 0xFF38_BDF8);
        }
        let mid_col = if (rt.buttons_down & MOUSE_BTN_MIDDLE) != 0 {
            0xFF22_C55E
        } else {
            0xFF9C_A3AF
        };
        draw_rounded_rect_fill_aa(&mut hud, hband, 19.5, 10.0, 5.0, 11.0, 2.5, mid_col);
        draw_capsule_aa(&mut hud, hband, 5.0, 27.5, 39.0, 27.5, 0.7, 0xFF6B_7280);
        draw_rounded_rect_stroke_aa(&mut hud, hband, 2.0, 2.0, 40.0, 56.0, 18.0, 1.1, 0xFFE5_E7EB);

        let ox = (w as i32) - (HUD_W as i32) - 12;
        let oy = (h as i32) - (HUD_H as i32) - 12;
        for hy in 0..HUD_H as i32 {
            let py = oy + hy;
            if py < 0 || py >= h as i32 {
                continue;
            }
            let drow = (py as usize) * wi;
            let srow = (hy as usize) * (HUD_W as usize);
            for hx in 0..HUD_W as i32 {
                let px_i = ox + hx;
                if px_i < 0 || px_i >= w as i32 {
                    continue;
                }
                let c = hud[srow + hx as usize];
                if c != 0 {
                    // Apply 86% translucency to the pill so desktop content shows faintly behind it.
                    let idx = drow + px_i as usize;
                    pixels[idx] = blend_premul(pixels[idx], (220u32 << 24) | (c & 0x00FF_FFFF));
                }
            }
        }
    }
}

/// Synthesizes a crisp ~16 ms 48 kHz mono 16-bit PCM WAV click sound in memory (zero files/crates).
#[must_use]
pub fn synthesize_click_wav_48k(is_right: bool) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 48_000;
    const NUM_SAMPLES: usize = 768; // 16 ms
    let data_bytes = (NUM_SAMPLES * 2) as u32;
    let riff_size = 36 + data_bytes;

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes());  // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes());  // Mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // Byte rate
    wav.extend_from_slice(&2u16.to_le_bytes());  // Block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // Bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    // Damped crisp click transient: left-click slightly brighter (~1.8 kHz), right-click (~1.3 kHz).
    let period: i32 = if is_right { 36 } else { 26 };
    for i in 0..NUM_SAMPLES {
        let env = ((NUM_SAMPLES - i) * (NUM_SAMPLES - i)) as i64;
        let denom = (NUM_SAMPLES * NUM_SAMPLES) as i64;
        // Triangle oscillator + crisp initial impulse.
        let phase = (i as i32) % period;
        let half = period / 2;
        let tri = if phase < half {
            (phase * 2 - half) * 16_000 / half
        } else {
            ((period - phase) * 2 - half) * 16_000 / half
        };
        let impulse = if i < 24 { 10_000 } else { 0 };
        let sample = (((tri + impulse) as i64 * env) / denom).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

#[inline]
fn floor_i32(v: f32) -> i32 {
    let i = v as i32;
    if (i as f32) > v { i - 1 } else { i }
}

#[inline]
fn approx_sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut g = if x > 1.0 { x * 0.5 } else { 1.0 };
    for _ in 0..6 {
        g = 0.5 * (g + x / g);
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn mouse_fx_defaults_all_off_and_tracks_ripples() {
        let cfg = MouseFxConfig::new();
        assert!(!cfg.any_enabled());
        assert!(!cfg.drawer_open);
        assert_eq!(cfg.cursor_shape, CursorShape::Arrow);
        assert_eq!(cfg.cursor_color(), LARGE_CURSOR_COLORS[0]);

        let mut rt = MouseFxRuntime::new();
        let pressed = rt.update(100, 120, MOUSE_BTN_LEFT, false, 1_000_000);
        assert_eq!(pressed, MOUSE_BTN_LEFT);
        assert!(rt.ripples[0].is_some());

        // Holding the button does not re-trigger newly_pressed.
        assert_eq!(rt.update(102, 122, MOUSE_BTN_LEFT, true, 1_050_000), 0);
        assert!(rt.ctrl_held);

        // Ripple expires after RIPPLE_DURATION_US.
        let _ = rt.update(102, 122, 0, false, 1_500_000);
        assert!(rt.ripples.iter().all(Option::is_none));
    }

    #[test]
    fn large_cursor_renders_arrow_and_hand_and_click_wav_is_valid() {
        let mut arrow = vec![0u32; 48 * 48];
        let mut hand = vec![0u32; 48 * 48];
        render_large_cursor_rgba(&mut arrow, 48, CursorShape::Arrow, LARGE_CURSOR_COLORS[0]);
        render_large_cursor_rgba(&mut hand, 48, CursorShape::Hand, LARGE_CURSOR_COLORS[3]);
        assert!(arrow.iter().any(|&p| (p >> 24) == 0xFF));
        assert!(hand.iter().any(|&p| (p >> 24) == 0xFF));
        assert_ne!(arrow, hand);

        let wav = synthesize_click_wav_48k(false);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 768 * 2);
    }

    #[test]
    fn render_mouse_effects_modifies_frame_for_all_visual_effects() {
        let (w, h) = (320u32, 240u32);
        let mut frame = vec![0xFF20_242Cu32; (w * h) as usize];
        let baseline = frame.clone();
        let mut cfg = MouseFxConfig::new();
        cfg.spotlight = true;
        cfg.large_cursor = true;
        cfg.click_ripple = true;
        cfg.mouse_hud = true;
        cfg.magnifier = true;

        let mut rt = MouseFxRuntime::new();
        rt.update(160, 120, MOUSE_BTN_LEFT, true, 1_000_000);
        render_mouse_effects_on_frame(&mut frame, w, h, 0, 0, &cfg, &mut rt, 1_050_000, true);
        assert_ne!(frame, baseline);

        // Premultiplied live overlay must preserve valid premul invariant (R,G,B <= A) everywhere.
        let mut ov = vec![0u32; (w * h) as usize];
        render_mouse_effects_overlay_premul(&mut ov, w, h, 0, 0, &cfg, &rt, 1_050_000);
        assert!(ov.iter().any(|&p| (p >> 24) > 0 && (p >> 24) < 255));
        for &px in &ov {
            let a = (px >> 24) & 0xFF;
            let r = (px >> 16) & 0xFF;
            let g = (px >> 8) & 0xFF;
            let b = px & 0xFF;
            assert!(r <= a && g <= a && b <= a);
        }
    }
}
