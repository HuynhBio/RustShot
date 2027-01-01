//! Recording state machine, frame-pacing timer, and Floating Mini Control Bar (`record.md` 1A).
//!
//! Pure `#![no_std]` + `alloc`, zero OS dependencies.

use crate::raster::{
    draw_capsule_aa, draw_circle_fill_aa, draw_rounded_rect_fill_aa, draw_rounded_rect_stroke_aa,
};
use crate::toolbar::draw_ascii_5x7;
use crate::{theme, Rect};

/// Mini control bar logical dimensions at `dpi_scale = 1.0`.
pub const REC_BAR_W: u32 = 212;
pub const REC_BAR_H: u32 = 34;

const COL_REC_RED: u32 = 0xFFEF_4444;
const COL_REC_RED_DIM: u32 = 0x66EF_4444;
const COL_PILL_BG: u32 = 0xFF23_262F;
const COL_PILL_HOVER: u32 = 0xFF2E_323D;

/// Output container format (Milestone 1A writes GIF; MP4 hardware encoding arrives in 1B).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecordFormat {
    #[default]
    Gif,
    Mp4,
}

impl RecordFormat {
    #[inline]
    #[must_use]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Gif => Self::Mp4,
            Self::Mp4 => Self::Gif,
        }
    }

    #[inline]
    #[must_use]
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Gif => b"GIF",
            Self::Mp4 => b"MP4",
        }
    }

    #[inline]
    #[must_use]
    pub const fn default_fps(self) -> u32 {
        match self {
            Self::Gif => 15,
            Self::Mp4 => 30,
        }
    }
}

/// Lifecycle phase of a screen recording session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordPhase {
    Idle,
    Countdown { remaining_ms: u32 },
    Recording,
    Paused,
    Finalizing,
}

/// Hit target inside the Floating Mini Control Bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecBarHit {
    Drag,
    ToggleFormat,
    PauseResume,
    Stop,
}

/// Recording session state machine with monotonic microsecond frame pacing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordSessionState {
    pub phase: RecordPhase,
    pub format: RecordFormat,
    pub target_fps: u32,
    pub elapsed_us: u64,
    pub last_tick_us: u64,
    pub next_frame_us: u64,
    pub frames_captured: u32,
    pub hovered: Option<RecBarHit>,
}

impl RecordSessionState {
    /// Creates a new recording session (starts immediately in `Recording` when `countdown_ms == 0`).
    #[must_use]
    pub const fn new(format: RecordFormat, fps: u32, now_us: u64, countdown_ms: u32) -> Self {
        let safe_fps = if fps == 0 { 15 } else if fps > 60 { 60 } else { fps };
        let phase = if countdown_ms > 0 {
            RecordPhase::Countdown {
                remaining_ms: countdown_ms,
            }
        } else {
            RecordPhase::Recording
        };
        Self {
            phase,
            format,
            target_fps: safe_fps,
            elapsed_us: 0,
            last_tick_us: now_us,
            next_frame_us: now_us,
            frames_captured: 0,
            hovered: None,
        }
    }

    /// Frame interval in microseconds (`1_000_000 / target_fps`).
    #[inline]
    #[must_use]
    pub const fn frame_interval_us(&self) -> u64 {
        1_000_000u64 / (self.target_fps as u64)
    }

    /// Frame interval in milliseconds (for OS timers like Win32 `SetTimer` / Linux `poll`).
    #[inline]
    #[must_use]
    pub const fn frame_interval_ms(&self) -> u32 {
        let ms = 1000u32 / self.target_fps;
        if ms < 16 { 16 } else { ms }
    }

    /// Frame delay in GIF centiseconds (1/100 s).
    #[inline]
    #[must_use]
    pub const fn gif_delay_cs(&self) -> u16 {
        let cs = (100 + self.target_fps / 2) / self.target_fps;
        if cs < 2 { 2 } else { cs as u16 }
    }

    /// Advances session clock to `now_us` and returns `true` when a new frame should be captured.
    pub fn tick(&mut self, now_us: u64) -> bool {
        let dt = now_us.saturating_sub(self.last_tick_us);
        self.last_tick_us = now_us;

        match self.phase {
            RecordPhase::Countdown { remaining_ms } => {
                let dec_ms = (dt / 1000) as u32;
                if dec_ms >= remaining_ms {
                    self.phase = RecordPhase::Recording;
                    self.next_frame_us = now_us;
                } else {
                    self.phase = RecordPhase::Countdown {
                        remaining_ms: remaining_ms - dec_ms,
                    };
                }
                false
            }
            RecordPhase::Recording => {
                self.elapsed_us = self.elapsed_us.saturating_add(dt);
                if now_us >= self.next_frame_us {
                    let step = self.frame_interval_us();
                    self.next_frame_us = now_us.saturating_add(step);
                    self.frames_captured = self.frames_captured.saturating_add(1);
                    true
                } else {
                    false
                }
            }
            RecordPhase::Idle | RecordPhase::Paused | RecordPhase::Finalizing => false,
        }
    }

    /// Toggles `Recording ↔ Paused` and resets frame pacing on resume.
    pub fn toggle_pause(&mut self, now_us: u64) {
        self.last_tick_us = now_us;
        match self.phase {
            RecordPhase::Recording => self.phase = RecordPhase::Paused,
            RecordPhase::Paused => {
                self.phase = RecordPhase::Recording;
                self.next_frame_us = now_us;
            }
            _ => {}
        }
    }

    /// Transitions to `Finalizing` so the host loop stops capturing and flushes the file.
    pub fn request_stop(&mut self) {
        self.phase = RecordPhase::Finalizing;
    }

    /// Toggles format between `GIF` and `MP4` (allowed before finalizing).
    pub fn toggle_format(&mut self) {
        if self.phase != RecordPhase::Finalizing {
            self.format = self.format.toggle();
        }
    }

    /// Formats `elapsed_us` as ASCII `MM:SS` (`[u8; 5]`) without `core::fmt`.
    #[must_use]
    pub const fn format_mm_ss(&self) -> [u8; 5] {
        let total_secs = self.elapsed_us / 1_000_000;
        let mins = (total_secs / 60) % 100;
        let secs = total_secs % 60;
        [
            b'0' + (mins / 10) as u8,
            b'0' + (mins % 10) as u8,
            b':',
            b'0' + (secs / 10) as u8,
            b'0' + (secs % 10) as u8,
        ]
    }

    /// Hit-tests local coordinates `(x, y)` inside the `212×34` Mini Control Bar.
    #[must_use]
    pub const fn hit_test(x: i32, y: i32) -> RecBarHit {
        if y < 4 || y >= 30 {
            return RecBarHit::Drag;
        }
        if x >= 88 && x < 128 {
            RecBarHit::ToggleFormat
        } else if x >= 136 && x < 166 {
            RecBarHit::PauseResume
        } else if x >= 172 && x < 204 {
            RecBarHit::Stop
        } else {
            RecBarHit::Drag
        }
    }

    /// Updates hover state; returns `true` if a repaint is needed.
    pub fn handle_mouse_move(&mut self, x: i32, y: i32) -> bool {
        let hit = Self::hit_test(x, y);
        let next = if hit == RecBarHit::Drag {
            None
        } else {
            Some(hit)
        };
        if next != self.hovered {
            self.hovered = next;
            true
        } else {
            false
        }
    }
}

/// Computes the ideal screen position of the Mini Control Bar strictly OUTSIDE `region`
/// (below `region` with an 8px gap, or above if near the bottom of `desktop`).
#[must_use]
pub fn rec_bar_position(region: Rect, desktop: Rect) -> (i32, i32) {
    let bw = REC_BAR_W as i32;
    let bh = REC_BAR_H as i32;
    let cx = region.x + (region.w as i32) / 2;
    let min_x = desktop.x + 8;
    let max_x = (desktop.x + desktop.w as i32 - bw - 8).max(min_x);
    let x = (cx - bw / 2).clamp(min_x, max_x);

    let below_y = region.y + region.h as i32 + 10;
    let above_y = region.y - bh - 10;
    let y = if below_y + bh <= desktop.y + desktop.h as i32 - 8 {
        below_y
    } else if above_y >= desktop.y + 8 {
        above_y
    } else {
        (desktop.y + desktop.h as i32 - bh - 8).max(desktop.y + 8)
    };
    (x, y)
}

/// Renders the `212×34` Floating Mini Control Bar into BGRA8888 `buf` using SDF primitives.
pub fn render_rec_bar(buf: &mut [u32], state: &RecordSessionState) {
    let w = REC_BAR_W;
    let h = REC_BAR_H;
    let band = Rect::new(0, 0, w, h);
    if buf.len() < (w as usize) * (h as usize) {
        return;
    }

    for px in buf.iter_mut() {
        *px = 0xFF18_1A1F;
    }

    // Outer pill surface + 1px border (`radius = 8px`).
    draw_rounded_rect_fill_aa(buf, band, 0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0, 8.0, theme::SURFACE_BG);
    draw_rounded_rect_stroke_aa(
        buf,
        band,
        0.5,
        0.5,
        w as f32 - 1.0,
        h as f32 - 1.0,
        8.0,
        0.6,
        theme::SURFACE_BORDER,
    );

    // 1. Blinking red indicator dot (`x = 17, y = 17, r = 4.2`).
    let blink_on = (state.elapsed_us / 500_000) % 2 == 0;
    let dot_col = match state.phase {
        RecordPhase::Recording if blink_on => COL_REC_RED,
        RecordPhase::Recording => COL_REC_RED_DIM,
        RecordPhase::Paused => 0xFFFF_CC00, // Amber when paused
        _ => COL_REC_RED_DIM,
    };
    draw_circle_fill_aa(buf, band, 17.0, 17.0, 4.2, dot_col);

    // 2. Crisp `MM:SS` timer (`x = 29..59, y = 13..20`).
    let mmss = state.format_mm_ss();
    draw_ascii_5x7(buf, band, 30, 13, &mmss, theme::WHITE);

    // 3. Format toggle pill (`GIF` / `MP4`, `x = 88..128, y = 5..29`).
    let fmt_bg = if state.hovered == Some(RecBarHit::ToggleFormat) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 88.0, 5.0, 40.0, 24.0, 6.0, fmt_bg);
    draw_rounded_rect_stroke_aa(buf, band, 88.0, 5.0, 40.0, 24.0, 6.0, 0.5, theme::SURFACE_BORDER);
    draw_ascii_5x7(buf, band, 99, 13, state.format.as_bytes(), theme::ICON_DEFAULT);

    // 4. Pause / Resume button (`x = 136..166, y = 5..29`).
    let pause_bg = if state.hovered == Some(RecBarHit::PauseResume) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 136.0, 5.0, 30.0, 24.0, 6.0, pause_bg);
    let pcol = if state.hovered == Some(RecBarHit::PauseResume) {
        theme::WHITE
    } else {
        theme::ICON_DEFAULT
    };
    if state.phase == RecordPhase::Paused {
        // Play triangle
        draw_capsule_aa(buf, band, 147.0, 11.5, 147.0, 22.5, 0.9, pcol);
        draw_capsule_aa(buf, band, 147.0, 11.5, 156.5, 17.0, 0.9, pcol);
        draw_capsule_aa(buf, band, 147.0, 22.5, 156.5, 17.0, 0.9, pcol);
    } else {
        // Two vertical pause bars
        draw_capsule_aa(buf, band, 147.5, 11.5, 147.5, 22.5, 1.1, pcol);
        draw_capsule_aa(buf, band, 154.5, 11.5, 154.5, 22.5, 1.1, pcol);
    }

    // 5. Stop button (`x = 172..204, y = 5..29`, soft red hover + solid red square).
    let stop_bg = if state.hovered == Some(RecBarHit::Stop) {
        theme::CLOSE_HOVER_BG
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 172.0, 5.0, 32.0, 24.0, 6.0, stop_bg);
    draw_rounded_rect_fill_aa(buf, band, 182.5, 11.5, 11.0, 11.0, 2.0, COL_REC_RED);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn recording_state_machine_pacing_pause_and_mm_ss() {
        let mut st = RecordSessionState::new(RecordFormat::Gif, 15, 1_000_000, 0);
        assert_eq!(st.phase, RecordPhase::Recording);
        assert_eq!(st.gif_delay_cs(), 7);
        assert!(st.tick(1_000_000)); // first frame immediately
        assert!(!st.tick(1_020_000)); // too early (< 66.6 ms)
        assert!(st.tick(1_070_000)); // second frame
        assert_eq!(st.frames_captured, 2);

        // Advance to 65 seconds elapsed -> "01:05"
        st.elapsed_us = 65_000_000;
        assert_eq!(&st.format_mm_ss(), b"01:05");

        // Pause halts frame capture; resume restarts it
        st.toggle_pause(2_000_000);
        assert_eq!(st.phase, RecordPhase::Paused);
        assert!(!st.tick(3_000_000));
        st.toggle_pause(3_000_000);
        assert_eq!(st.phase, RecordPhase::Recording);
        assert!(st.tick(3_000_000));

        // Format toggle & Stop
        st.toggle_format();
        assert_eq!(st.format, RecordFormat::Mp4);
        st.request_stop();
        assert_eq!(st.phase, RecordPhase::Finalizing);
    }

    #[test]
    fn rec_bar_hit_test_positioning_and_render() {
        assert_eq!(RecordSessionState::hit_test(105, 17), RecBarHit::ToggleFormat);
        assert_eq!(RecordSessionState::hit_test(150, 17), RecBarHit::PauseResume);
        assert_eq!(RecordSessionState::hit_test(188, 17), RecBarHit::Stop);
        assert_eq!(RecordSessionState::hit_test(40, 17), RecBarHit::Drag);

        let region = Rect::new(200, 200, 400, 300);
        let desktop = Rect::new(0, 0, 1920, 1080);
        let (_, by) = rec_bar_position(region, desktop);
        assert!(by >= region.y + region.h as i32);

        let st = RecordSessionState::new(RecordFormat::Gif, 15, 0, 0);
        let mut buf = vec![0u32; (REC_BAR_W as usize) * (REC_BAR_H as usize)];
        render_rec_bar(&mut buf, &st);
        assert!(buf.iter().any(|&p| p == COL_REC_RED));
    }
}
