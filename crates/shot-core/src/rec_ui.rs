//! Recording state machine, frame-pacing timer, and Floating Mini Control Bar (`record.md` 1A).
//!
//! Pure `#![no_std]` + `alloc`, zero OS dependencies.

use crate::raster::{
    draw_capsule_aa, draw_circle_fill_aa, draw_rounded_rect_fill_aa, draw_rounded_rect_stroke_aa,
};
use crate::toolbar::draw_ascii_5x7;
use crate::{theme, Rect};

/// Mini control bar logical dimensions at `dpi_scale = 1.0`.
pub const REC_BAR_W: u32 = 268;
pub const REC_BAR_H: u32 = 34;

const COL_REC_RED: u32 = 0xFFEF_4444;
const COL_REC_RED_DIM: u32 = 0x66EF_4444;
const COL_PILL_BG: u32 = 0xFF23_262F;
const COL_PILL_HOVER: u32 = 0xFF2E_323D;

/// Rounds `rect` dimensions down to even numbers (`w & !1`, `h & !1`) required by H.264 / NV12.
/// Returns `None` if either aligned dimension is `< 2`.
#[inline]
#[must_use]
pub const fn align_even_rect(r: Rect) -> Option<Rect> {
    let w = r.w & !1;
    let h = r.h & !1;
    if w < 2 || h < 2 {
        None
    } else {
        Some(Rect::new(r.x, r.y, w, h))
    }
}

/// Pure `#![no_std]` integer BT.601 conversion from BGRA8888 (`w × h`) to NV12 (`w * h * 3 / 2`).
/// Caller must ensure `w` and `h` are even (`>= 2`), `bgra.len() >= w * h`, and `nv12.len() >= w * h * 3 / 2`.
pub fn bgra_to_nv12(bgra: &[u32], w: usize, h: usize, nv12: &mut [u8]) {
    let y_plane_len = w * h;
    let uv_plane_len = y_plane_len / 2;
    if w < 2 || h < 2 || (w & 1) != 0 || (h & 1) != 0 {
        return;
    }
    if bgra.len() < y_plane_len || nv12.len() < y_plane_len + uv_plane_len {
        return;
    }

    let (y_plane, uv_plane) = nv12.split_at_mut(y_plane_len);

    // 1. Luma (Y) plane: Y = ((66*R + 129*G + 25*B + 128) >> 8) + 16
    for i in 0..y_plane_len {
        let px = bgra[i];
        let b = (px & 0xFF) as i32;
        let g = ((px >> 8) & 0xFF) as i32;
        let r = ((px >> 16) & 0xFF) as i32;
        let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
        y_plane[i] = y.clamp(16, 235) as u8;
    }

    // 2. Chroma (interleaved UV) plane subsampled 2×2.
    let half_h = h / 2;
    let half_w = w / 2;
    for cy in 0..half_h {
        let r0 = (cy * 2) * w;
        let r1 = r0 + w;
        let uv_row = cy * w;
        for cx in 0..half_w {
            let x0 = cx * 2;
            let p0 = bgra[r0 + x0];
            let p1 = bgra[r0 + x0 + 1];
            let p2 = bgra[r1 + x0];
            let p3 = bgra[r1 + x0 + 1];

            let b = (((p0 & 0xFF) + (p1 & 0xFF) + (p2 & 0xFF) + (p3 & 0xFF)) >> 2) as i32;
            let g = ((((p0 >> 8) & 0xFF)
                + ((p1 >> 8) & 0xFF)
                + ((p2 >> 8) & 0xFF)
                + ((p3 >> 8) & 0xFF))
                >> 2) as i32;
            let r = ((((p0 >> 16) & 0xFF)
                + ((p1 >> 16) & 0xFF)
                + ((p2 >> 16) & 0xFF)
                + ((p3 >> 16) & 0xFF))
                >> 2) as i32;

            let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            uv_plane[uv_row + x0] = u.clamp(16, 240) as u8;
            uv_plane[uv_row + x0 + 1] = v.clamp(16, 240) as u8;
        }
    }
}

/// Output container format (`Mp4` hardware-accelerated in 1B; `Gif` built-in LZW in 1A).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecordFormat {
    #[default]
    Mp4,
    Gif,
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

/// Mixes `src` stereo 16-bit PCM samples into `dst` with saturating arithmetic (no clipping wrap).
pub fn mix_pcm_i16_stereo(dst: &mut [i16], src: &[i16]) {
    let n = dst.len().min(src.len());
    for i in 0..n {
        let sum = (dst[i] as i32) + (src[i] as i32);
        dst[i] = sum.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    }
}

/// Hit target inside the Floating Mini Control Bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecBarHit {
    Drag,
    ToggleFormat,
    ToggleSystemAudio,
    ToggleMic,
    PauseResume,
    Stop,
}

/// Recording session state machine with monotonic microsecond frame pacing & A/V sync clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordSessionState {
    pub phase: RecordPhase,
    pub format: RecordFormat,
    pub capture_system_audio: bool,
    pub capture_mic: bool,
    pub target_fps: u32,
    pub elapsed_us: u64,
    pub last_tick_us: u64,
    pub next_frame_us: u64,
    pub frames_captured: u32,
    pub audio_samples_written: u64,
    pub last_audio_end_100ns: i64,
    pub hovered: Option<RecBarHit>,
}

impl RecordSessionState {
    /// Creates a pre-record (`Idle`) session so the user can pick `MP4`/`GIF` and audio before starting.
    #[must_use]
    pub const fn idle(format: RecordFormat) -> Self {
        Self {
            phase: RecordPhase::Idle,
            format,
            capture_system_audio: false,
            capture_mic: false,
            target_fps: format.default_fps(),
            elapsed_us: 0,
            last_tick_us: 0,
            next_frame_us: 0,
            frames_captured: 0,
            audio_samples_written: 0,
            last_audio_end_100ns: 0,
            hovered: None,
        }
    }

    /// Transitions from `Idle` to `Recording` using the currently selected `format`'s default FPS.
    pub fn start_recording(&mut self, now_us: u64, fps_override: u32) {
        let fps = if fps_override == 0 {
            self.format.default_fps()
        } else {
            fps_override
        };
        self.target_fps = if fps > 60 { 60 } else { fps };
        self.phase = RecordPhase::Recording;
        self.elapsed_us = 0;
        self.last_tick_us = now_us;
        self.next_frame_us = now_us;
        self.frames_captured = 0;
        self.audio_samples_written = 0;
        self.last_audio_end_100ns = 0;
    }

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
            capture_system_audio: false,
            capture_mic: false,
            target_fps: safe_fps,
            elapsed_us: 0,
            last_tick_us: now_us,
            next_frame_us: now_us,
            frames_captured: 0,
            audio_samples_written: 0,
            last_audio_end_100ns: 0,
            hovered: None,
        }
    }

    /// Returns `true` if either System Audio or Microphone is enabled for MP4 capture.
    #[inline]
    #[must_use]
    pub const fn has_audio(&self) -> bool {
        self.capture_system_audio || self.capture_mic
    }

    /// Toggles System Audio loopback capture (muted by default).
    pub fn toggle_system_audio(&mut self) {
        if self.phase != RecordPhase::Finalizing {
            self.capture_system_audio = !self.capture_system_audio;
        }
    }

    /// Toggles Microphone capture (muted by default).
    pub fn toggle_mic(&mut self) {
        if self.phase != RecordPhase::Finalizing {
            self.capture_mic = !self.capture_mic;
        }
    }

    /// Computes strictly monotonic audio PTS (in 100ns units) anchored to the video `elapsed_us` timeline.
    /// Automatically resyncs forward if silence or pause/resume causes drift `> 40 ms`, preventing A/V drift
    /// while guaranteeing `IMFSinkWriter` never sees a backwards timestamp.
    pub fn next_audio_pts_100ns(&mut self, stereo_frames: u64, sample_rate: u32) -> i64 {
        let rate = sample_rate.max(1) as u128;
        let video_pts_100ns = (self.elapsed_us as i64).saturating_mul(10);
        let stream_pts_100ns =
            ((self.audio_samples_written as u128 * 10_000_000u128) / rate) as i64;
        let drift = (video_pts_100ns - stream_pts_100ns).abs();
        let raw_pts = if drift > 400_000 {
            self.audio_samples_written = ((self.elapsed_us as u128) * rate / 1_000_000u128) as u64;
            video_pts_100ns
        } else {
            stream_pts_100ns
        };
        let pts = raw_pts.max(self.last_audio_end_100ns);
        let dur_100ns = ((stereo_frames as u128 * 10_000_000u128) / rate) as i64;
        self.last_audio_end_100ns = pts.saturating_add(dur_100ns);
        self.audio_samples_written = self.audio_samples_written.saturating_add(stereo_frames);
        pts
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

    /// Hit-tests local coordinates `(x, y)` inside the `268×34` Mini Control Bar.
    #[must_use]
    pub const fn hit_test(x: i32, y: i32) -> RecBarHit {
        if y < 4 || y >= 30 {
            return RecBarHit::Drag;
        }
        if x >= 88 && x < 128 {
            RecBarHit::ToggleFormat
        } else if x >= 134 && x < 160 {
            RecBarHit::ToggleSystemAudio
        } else if x >= 164 && x < 190 {
            RecBarHit::ToggleMic
        } else if x >= 196 && x < 226 {
            RecBarHit::PauseResume
        } else if x >= 232 && x < 262 {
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

    // 1. Status indicator dot (`x = 17, y = 17, r = 4.2`) + `READY` / `MM:SS`.
    let is_idle = state.phase == RecordPhase::Idle;
    let blink_on = (state.elapsed_us / 500_000) % 2 == 0;
    let dot_col = match state.phase {
        RecordPhase::Idle => theme::ACCENT_ORANGE,
        RecordPhase::Recording if blink_on => COL_REC_RED,
        RecordPhase::Recording => COL_REC_RED_DIM,
        RecordPhase::Paused => 0xFFFF_CC00, // Amber when paused
        _ => COL_REC_RED_DIM,
    };
    draw_circle_fill_aa(buf, band, 17.0, 17.0, 4.2, dot_col);

    if is_idle {
        draw_ascii_5x7(buf, band, 30, 13, b"READY", theme::ICON_DEFAULT);
    } else {
        let mmss = state.format_mm_ss();
        draw_ascii_5x7(buf, band, 30, 13, &mmss, theme::WHITE);
    }

    // 3. Format toggle pill (`MP4` / `GIF`, `x = 88..128, y = 5..29`).
    let fmt_bg = if state.hovered == Some(RecBarHit::ToggleFormat) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let fmt_border = if is_idle {
        theme::ACCENT_ORANGE
    } else {
        theme::SURFACE_BORDER
    };
    draw_rounded_rect_fill_aa(buf, band, 88.0, 5.0, 40.0, 24.0, 6.0, fmt_bg);
    draw_rounded_rect_stroke_aa(buf, band, 88.0, 5.0, 40.0, 24.0, 6.0, 0.65, fmt_border);
    draw_ascii_5x7(
        buf,
        band,
        99,
        13,
        state.format.as_bytes(),
        if is_idle { theme::WHITE } else { theme::ICON_DEFAULT },
    );

    // 4a. System Audio Loopback toggle (`x = 134..160, y = 5..29`, muted by default).
    let sys_active = state.capture_system_audio && state.format == RecordFormat::Mp4;
    let sys_bg = if sys_active {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(RecBarHit::ToggleSystemAudio) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let sys_col = if sys_active {
        theme::ACCENT_ORANGE
    } else if state.hovered == Some(RecBarHit::ToggleSystemAudio) {
        theme::WHITE
    } else {
        0xFF9C_A3AF
    };
    draw_rounded_rect_fill_aa(buf, band, 134.0, 5.0, 26.0, 24.0, 6.0, sys_bg);
    // Compact speaker cone icon at (147, 17).
    draw_capsule_aa(buf, band, 141.0, 15.0, 141.0, 19.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 141.0, 15.0, 144.0, 15.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 141.0, 19.0, 144.0, 19.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 144.0, 15.0, 148.0, 12.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 144.0, 19.0, 148.0, 22.0, 0.75, sys_col);
    draw_capsule_aa(buf, band, 148.0, 12.0, 148.0, 22.0, 0.75, sys_col);
    if sys_active {
        draw_capsule_aa(buf, band, 151.5, 14.5, 151.5, 19.5, 0.7, sys_col);
        draw_capsule_aa(buf, band, 154.0, 13.0, 154.0, 21.0, 0.7, sys_col);
    } else {
        // Muted diagonal slash
        draw_capsule_aa(buf, band, 140.0, 22.0, 154.0, 12.0, 0.75, COL_REC_RED_DIM);
    }

    // 4b. Microphone toggle (`x = 164..190, y = 5..29`, muted by default).
    let mic_active = state.capture_mic && state.format == RecordFormat::Mp4;
    let mic_bg = if mic_active {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(RecBarHit::ToggleMic) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let mic_col = if mic_active {
        theme::ACCENT_ORANGE
    } else if state.hovered == Some(RecBarHit::ToggleMic) {
        theme::WHITE
    } else {
        0xFF9C_A3AF
    };
    draw_rounded_rect_fill_aa(buf, band, 164.0, 5.0, 26.0, 24.0, 6.0, mic_bg);
    // Compact mic capsule + stand at (177, 17).
    draw_rounded_rect_stroke_aa(buf, band, 174.5, 10.5, 5.0, 8.0, 2.5, 0.75, mic_col);
    draw_capsule_aa(buf, band, 172.5, 17.0, 174.5, 20.0, 0.7, mic_col);
    draw_capsule_aa(buf, band, 181.5, 17.0, 179.5, 20.0, 0.7, mic_col);
    draw_capsule_aa(buf, band, 174.5, 20.0, 179.5, 20.0, 0.7, mic_col);
    draw_capsule_aa(buf, band, 177.0, 20.0, 177.0, 23.0, 0.75, mic_col);
    draw_capsule_aa(buf, band, 174.5, 23.0, 179.5, 23.0, 0.75, mic_col);
    if !mic_active {
        draw_capsule_aa(buf, band, 170.5, 22.0, 183.5, 12.0, 0.75, COL_REC_RED_DIM);
    }

    // 5. Start (when Idle) or Pause/Resume button (`x = 196..226, y = 5..29`).
    let pause_bg = if state.hovered == Some(RecBarHit::PauseResume) {
        if is_idle { theme::CLOSE_HOVER_BG } else { COL_PILL_HOVER }
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 196.0, 5.0, 30.0, 24.0, 6.0, pause_bg);
    if is_idle {
        // Prominent red Start Record dot.
        draw_circle_fill_aa(buf, band, 211.0, 17.0, 5.2, COL_REC_RED);
    } else {
        let pcol = if state.hovered == Some(RecBarHit::PauseResume) {
            theme::WHITE
        } else {
            theme::ICON_DEFAULT
        };
        if state.phase == RecordPhase::Paused {
            // Play triangle
            draw_capsule_aa(buf, band, 207.0, 11.5, 207.0, 22.5, 0.9, pcol);
            draw_capsule_aa(buf, band, 207.0, 11.5, 216.5, 17.0, 0.9, pcol);
            draw_capsule_aa(buf, band, 207.0, 22.5, 216.5, 17.0, 0.9, pcol);
        } else {
            // Two vertical pause bars
            draw_capsule_aa(buf, band, 207.5, 11.5, 207.5, 22.5, 1.1, pcol);
            draw_capsule_aa(buf, band, 214.5, 11.5, 214.5, 22.5, 1.1, pcol);
        }
    }

    // 6. Cancel (`×` when Idle) or Stop (`■` when Recording) button (`x = 232..262, y = 5..29`).
    let stop_bg = if state.hovered == Some(RecBarHit::Stop) {
        theme::CLOSE_HOVER_BG
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 232.0, 5.0, 30.0, 24.0, 6.0, stop_bg);
    if is_idle {
        let xcol = if state.hovered == Some(RecBarHit::Stop) {
            theme::CLOSE_HOVER_ICON
        } else {
            theme::ICON_DEFAULT
        };
        draw_capsule_aa(buf, band, 243.0, 13.0, 251.0, 21.0, 0.85, xcol);
        draw_capsule_aa(buf, band, 251.0, 13.0, 243.0, 21.0, 0.85, xcol);
    } else {
        draw_rounded_rect_fill_aa(buf, band, 241.5, 11.5, 11.0, 11.0, 2.0, COL_REC_RED);
    }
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
        assert_eq!(RecordSessionState::hit_test(147, 17), RecBarHit::ToggleSystemAudio);
        assert_eq!(RecordSessionState::hit_test(177, 17), RecBarHit::ToggleMic);
        assert_eq!(RecordSessionState::hit_test(210, 17), RecBarHit::PauseResume);
        assert_eq!(RecordSessionState::hit_test(247, 17), RecBarHit::Stop);
        assert_eq!(RecordSessionState::hit_test(40, 17), RecBarHit::Drag);

        // Verify saturating PCM mixer & A/V sync PTS drift resync.
        let mut a = [30_000i16, -30_000];
        mix_pcm_i16_stereo(&mut a, &[10_000, -10_000]);
        assert_eq!(a, [i16::MAX, i16::MIN]);

        let mut st = RecordSessionState::new(RecordFormat::Mp4, 30, 0, 0);
        assert!(!st.has_audio());
        st.toggle_system_audio();
        assert!(st.has_audio());
        st.elapsed_us = 1_000_000; // 1.0s video elapsed -> snaps audio PTS to 10_000_000 (100ns)
        assert_eq!(st.next_audio_pts_100ns(960, 48_000), 10_000_000);
        assert_eq!(st.audio_samples_written, 48_960);

        let region = Rect::new(200, 200, 400, 300);
        let desktop = Rect::new(0, 0, 1920, 1080);
        let (_, by) = rec_bar_position(region, desktop);
        assert!(by >= region.y + region.h as i32);

        let mut buf = vec![0u32; (REC_BAR_W as usize) * (REC_BAR_H as usize)];
        render_rec_bar(&mut buf, &st);
        assert!(buf.iter().any(|&p| p == COL_REC_RED));
    }

    #[test]
    fn align_even_rect_handles_odd_and_tiny_dimensions() {
        assert_eq!(
            align_even_rect(Rect::new(11, -5, 1919, 1079)),
            Some(Rect::new(11, -5, 1918, 1078))
        );
        assert_eq!(
            align_even_rect(Rect::new(0, 0, 1920, 1080)),
            Some(Rect::new(0, 0, 1920, 1080))
        );
        assert_eq!(align_even_rect(Rect::new(0, 0, 1, 100)), None);
        assert_eq!(align_even_rect(Rect::new(0, 0, 100, 1)), None);
    }

    #[test]
    fn bgra_to_nv12_converts_black_white_and_primary_colors() {
        // 4×2 pure white -> Y=235, U=128, V=128
        let white = vec![0xFFFF_FFFFu32; 4 * 2];
        let mut nv12 = vec![0u8; 4 * 2 * 3 / 2];
        bgra_to_nv12(&white, 4, 2, &mut nv12);
        assert!(nv12[..8].iter().all(|&y| y == 235));
        assert!(nv12[8..].iter().all(|&uv| uv == 128));

        // 4×2 pure black -> Y=16, U=128, V=128
        let black = vec![0xFF00_0000u32; 4 * 2];
        bgra_to_nv12(&black, 4, 2, &mut nv12);
        assert!(nv12[..8].iter().all(|&y| y == 16));
        assert!(nv12[8..].iter().all(|&uv| uv == 128));
    }
}
