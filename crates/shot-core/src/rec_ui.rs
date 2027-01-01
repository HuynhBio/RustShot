//! Recording state machine, frame-pacing timer, and Floating Mini Control Bar (`record.md` 1A).
//!
//! Pure `#![no_std]` + `alloc`, zero OS dependencies.

use crate::annotation::{Annotation, AnnotationStore, ToolKind};
use crate::mouse_fx::{CursorShape, MouseFxConfig, LARGE_CURSOR_COLORS};
use crate::raster::{
    draw_capsule_aa, draw_circle_fill_aa, draw_circle_ring_aa, draw_rounded_rect_fill_aa,
    draw_rounded_rect_stroke_aa, render_annotations_band,
};
use crate::toolbar::draw_ascii_5x7;
use crate::{theme, Rect};

/// Mini control bar logical dimensions at `dpi_scale = 1.0`.
pub const REC_BAR_W: u32 = 328;
pub const REC_BAR_H: u32 = 34;
pub const REC_BAR_H_FX: u32 = 68;
pub const REC_BAR_H_FX_COLOR: u32 = 94;
pub const REC_BAR_DRAW_H: u32 = 54;
pub const REC_BAR_MAX_H: u32 = REC_BAR_H_FX_COLOR + REC_BAR_DRAW_H;

/// Six high-contrast colors for live on-screen drawing during recording.
pub const LIVE_DRAW_COLORS: [u32; 6] = [
    0xFFEA_580C, // Brand Orange
    0xFFEF_4444, // Red
    0xFFFA_CC15, // Yellow
    0xFF22_C55E, // Green
    0xFF38_BDF8, // Sky Blue
    0xFFFF_FFFF, // White
];

/// Full 11-tool live drawing palette matching the screenshot annotation toolbar.
pub const LIVE_DRAW_TOOLS: [ToolKind; 11] = [
    ToolKind::Pencil,
    ToolKind::Line,
    ToolKind::Arrow,
    ToolKind::Dimension,
    ToolKind::Marker,
    ToolKind::RectOutline,
    ToolKind::RectFilled,
    ToolKind::Circle,
    ToolKind::CircleFilled,
    ToolKind::Counter,
    ToolKind::Pixelate,
];

/// Live on-screen annotation state active during screen recording (zero external crates).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveDrawState {
    pub enabled: bool,
    pub tool: ToolKind,
    pub color_idx: u8,
    pub counter_next: u16,
    pub drawing: bool,
    active_pencil_id: Option<u16>,
    pub store: AnnotationStore,
}

impl Default for LiveDrawState {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveDrawState {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            enabled: false,
            tool: ToolKind::Pencil,
            color_idx: 0,
            counter_next: 1,
            drawing: false,
            active_pencil_id: None,
            store: AnnotationStore::new(),
        }
    }

    #[inline]
    #[must_use]
    pub const fn color(&self) -> u32 {
        LIVE_DRAW_COLORS[(self.color_idx as usize) % LIVE_DRAW_COLORS.len()]
    }

    pub fn set_tool(&mut self, tool: ToolKind) {
        self.tool = tool;
    }

    pub fn cycle_tool(&mut self) {
        let pos = LIVE_DRAW_TOOLS
            .iter()
            .position(|&t| t == self.tool)
            .unwrap_or(0);
        self.tool = LIVE_DRAW_TOOLS[(pos + 1) % LIVE_DRAW_TOOLS.len()];
    }

    pub fn set_color_idx(&mut self, idx: u8) {
        self.color_idx = idx % (LIVE_DRAW_COLORS.len() as u8);
    }

    /// Starts a live stroke at coordinates `(lx, ly)` relative to the recording region top-left.
    pub fn begin_stroke(&mut self, lx: i32, ly: i32) {
        let p = (
            lx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            ly.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        );
        match self.tool {
            ToolKind::Pencil => {
                self.drawing = true;
                let pid = self.store.begin_pencil_stroke(p);
                self.active_pencil_id = Some(pid);
                self.store.push(Annotation {
                    kind: ToolKind::Pencil,
                    color: self.color(),
                    thickness: 4,
                    p1: p,
                    p2: p,
                    extra_id: pid,
                });
            }
            ToolKind::Counter => {
                self.drawing = false;
                self.active_pencil_id = None;
                let val = self.counter_next;
                self.counter_next = (val + 1).min(99);
                self.store.push(Annotation {
                    kind: ToolKind::Counter,
                    color: self.color(),
                    thickness: 3,
                    p1: p,
                    p2: p,
                    extra_id: val,
                });
            }
            tool => {
                self.drawing = true;
                self.active_pencil_id = None;
                self.store.push(Annotation {
                    kind: tool,
                    color: self.color(),
                    thickness: 3,
                    p1: p,
                    p2: p,
                    extra_id: 0,
                });
            }
        }
    }

    /// Updates the in-progress live stroke to `(lx, ly)` relative to the recording region.
    pub fn update_stroke(&mut self, lx: i32, ly: i32) {
        if !self.drawing {
            return;
        }
        let p = (
            lx.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            ly.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        );
        if let Some(pid) = self.active_pencil_id {
            self.store.append_pencil_point(pid, p);
        } else if let Some(last) = self.store.last_active_mut() {
            last.p2 = p;
        }
    }

    /// Finishes the active stroke.
    pub fn end_stroke(&mut self) {
        self.drawing = false;
        self.active_pencil_id = None;
    }

    /// Undoes the most recent live stroke.
    pub fn undo(&mut self) {
        self.end_stroke();
        let _ = self.store.undo();
    }

    /// Redoes the most recently undone live stroke.
    pub fn redo(&mut self) {
        self.end_stroke();
        let _ = self.store.redo();
    }

    /// Clears all live strokes from the screen and video.
    pub fn clear(&mut self) {
        self.end_stroke();
        self.counter_next = 1;
        self.store = AnnotationStore::new();
    }

    /// Composites all active live strokes & blur/pixelate redaction regions onto a `(w × h)`
    /// captured video frame (region-local coords).
    pub fn render_on_frame(&self, pixels: &mut [u32], w: u32, h: u32) {
        if self.store.is_empty() || w == 0 || h == 0 || pixels.len() < (w as usize) * (h as usize) {
            return;
        }
        render_annotations_band(pixels, Rect::new(0, 0, w, h), &self.store);
    }

    /// Renders live preview onto a color-keyed transparent overlay (`hwnd_draw` on Windows):
    /// normal strokes render directly, while `ToolKind::Pixelate` redaction zones draw a crisp
    /// dark mosaic indicator frame so the user sees which areas are censored on screen.
    pub fn render_preview_on_overlay(&self, pixels: &mut [u32], w: u32, h: u32) {
        if self.store.is_empty() || w == 0 || h == 0 || pixels.len() < (w as usize) * (h as usize) {
            return;
        }
        let band = Rect::new(0, 0, w, h);
        render_annotations_band(pixels, band, &self.store);
        for ann in self.store.active() {
            if ann.kind == ToolKind::Pixelate {
                let x1 = (ann.p1.0 as i32).min(ann.p2.0 as i32);
                let y1 = (ann.p1.1 as i32).min(ann.p2.1 as i32);
                let x2 = (ann.p1.0 as i32).max(ann.p2.0 as i32);
                let y2 = (ann.p1.1 as i32).max(ann.p2.1 as i32);
                let rw = (x2 - x1).max(2) as f32;
                let rh = (y2 - y1).max(2) as f32;
                draw_rounded_rect_fill_aa(pixels, band, x1 as f32, y1 as f32, rw, rh, 2.0, 0xFF20_242C);
                draw_rounded_rect_stroke_aa(
                    pixels,
                    band,
                    x1 as f32,
                    y1 as f32,
                    rw,
                    rh,
                    2.0,
                    1.0,
                    theme::ACCENT_ORANGE,
                );
            }
        }
    }
}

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
    ToggleFxDrawer,
    ToggleLiveDraw,
    PauseResume,
    Stop,
    ToggleFxSpotlight,
    ToggleFxLargeCursor,
    ToggleFxClickRipple,
    ToggleFxMouseHud,
    ToggleFxClickSound,
    ToggleFxMagnifier,
    ToggleFxCursorShape,
    SelectFxColor(u8),
    SelectDrawTool(u8),
    CycleDrawTool,
    SelectDrawColor(u8),
    DrawUndo,
    DrawRedo,
    DrawClear,
}

/// Recording session state machine with monotonic microsecond frame pacing & A/V sync clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordSessionState {
    pub phase: RecordPhase,
    pub format: RecordFormat,
    pub capture_system_audio: bool,
    pub capture_mic: bool,
    pub mouse_fx: MouseFxConfig,
    pub live_draw: LiveDrawState,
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
            mouse_fx: MouseFxConfig::new(),
            live_draw: LiveDrawState::new(),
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
    /// Automatically expands the 6 mouse effects tray beneath the Cursor button on record start.
    pub fn start_recording(&mut self, now_us: u64, fps_override: u32) {
        let fps = if fps_override == 0 {
            self.format.default_fps()
        } else {
            fps_override
        };
        self.target_fps = if fps > 60 { 60 } else { fps };
        self.phase = RecordPhase::Recording;
        self.mouse_fx.drawer_open = true;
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
            mouse_fx: MouseFxConfig::new(),
            live_draw: LiveDrawState::new(),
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

    /// Top Y coordinate of the Live Draw sub-row when `live_draw.enabled` is true.
    #[inline]
    #[must_use]
    pub const fn draw_row_y(&self) -> u32 {
        if !self.mouse_fx.drawer_open {
            REC_BAR_H
        } else if self.mouse_fx.large_cursor {
            REC_BAR_H_FX_COLOR
        } else {
            REC_BAR_H_FX
        }
    }

    /// Current dynamic logical height of the Mini Control Bar (`34`..=`REC_BAR_MAX_H`).
    #[inline]
    #[must_use]
    pub const fn bar_height(&self) -> u32 {
        let base = self.draw_row_y();
        if self.live_draw.enabled {
            base + REC_BAR_DRAW_H
        } else {
            base
        }
    }

    /// Applies any mouse-effect or live-draw button click; returns `true` if `hit` was handled.
    pub fn apply_fx_click(&mut self, hit: RecBarHit) -> bool {
        match hit {
            RecBarHit::ToggleFxDrawer => {
                self.mouse_fx.drawer_open = !self.mouse_fx.drawer_open;
                true
            }
            RecBarHit::ToggleLiveDraw => {
                self.live_draw.enabled = !self.live_draw.enabled;
                if !self.live_draw.enabled {
                    self.live_draw.end_stroke();
                }
                true
            }
            RecBarHit::ToggleFxSpotlight => {
                self.mouse_fx.spotlight = !self.mouse_fx.spotlight;
                true
            }
            RecBarHit::ToggleFxLargeCursor => {
                self.mouse_fx.large_cursor = !self.mouse_fx.large_cursor;
                true
            }
            RecBarHit::ToggleFxClickRipple => {
                self.mouse_fx.click_ripple = !self.mouse_fx.click_ripple;
                true
            }
            RecBarHit::ToggleFxMouseHud => {
                self.mouse_fx.mouse_hud = !self.mouse_fx.mouse_hud;
                true
            }
            RecBarHit::ToggleFxClickSound => {
                self.mouse_fx.click_sound = !self.mouse_fx.click_sound;
                true
            }
            RecBarHit::ToggleFxMagnifier => {
                self.mouse_fx.magnifier = !self.mouse_fx.magnifier;
                true
            }
            RecBarHit::ToggleFxCursorShape => {
                self.mouse_fx.cursor_shape = self.mouse_fx.cursor_shape.toggle();
                true
            }
            RecBarHit::SelectFxColor(idx) => {
                self.mouse_fx.set_color_idx(idx);
                true
            }
            RecBarHit::SelectDrawTool(idx) => {
                if let Some(&t) = LIVE_DRAW_TOOLS.get(idx as usize) {
                    self.live_draw.set_tool(t);
                }
                true
            }
            RecBarHit::CycleDrawTool => {
                self.live_draw.cycle_tool();
                true
            }
            RecBarHit::SelectDrawColor(idx) => {
                self.live_draw.set_color_idx(idx);
                true
            }
            RecBarHit::DrawUndo => {
                self.live_draw.undo();
                true
            }
            RecBarHit::DrawRedo => {
                self.live_draw.redo();
                true
            }
            RecBarHit::DrawClear => {
                self.live_draw.clear();
                true
            }
            _ => false,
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

    /// Hit-tests local coordinates `(x, y)` inside the Floating Mini Control Bar (including
    /// the expandable 6-effect tray and Large Cursor shape/color sub-row).
    #[must_use]
    pub const fn hit_test_for(&self, x: i32, y: i32) -> RecBarHit {
        if y >= 4 && y < 30 {
            if x >= 88 && x < 128 {
                return RecBarHit::ToggleFormat;
            } else if x >= 134 && x < 160 {
                return RecBarHit::ToggleSystemAudio;
            } else if x >= 164 && x < 190 {
                return RecBarHit::ToggleMic;
            } else if x >= 194 && x < 220 {
                return RecBarHit::ToggleFxDrawer;
            } else if x >= 224 && x < 250 {
                return RecBarHit::ToggleLiveDraw;
            } else if x >= 256 && x < 286 {
                return RecBarHit::PauseResume;
            } else if x >= 292 && x < 322 {
                return RecBarHit::Stop;
            }
            return RecBarHit::Drag;
        }
        if self.mouse_fx.drawer_open && y >= 37 && y < 63 {
            // 6 effect pills across row 1: x = 13 + i * 51, width = 46.
            let rel = x - 13;
            if rel >= 0 {
                let idx = rel / 51;
                let off = rel % 51;
                if off < 46 {
                    return match idx {
                        0 => RecBarHit::ToggleFxSpotlight,
                        1 => RecBarHit::ToggleFxLargeCursor,
                        2 => RecBarHit::ToggleFxClickRipple,
                        3 => RecBarHit::ToggleFxMouseHud,
                        4 => RecBarHit::ToggleFxClickSound,
                        5 => RecBarHit::ToggleFxMagnifier,
                        _ => RecBarHit::Drag,
                    };
                }
            }
        }
        if self.mouse_fx.drawer_open && self.mouse_fx.large_cursor && y >= 66 && y < 89 {
            if x >= 13 && x < 86 {
                return RecBarHit::ToggleFxCursorShape;
            }
            let rel = x - 104;
            if rel >= 0 {
                let idx = rel / 36;
                if idx < 6 {
                    return RecBarHit::SelectFxColor(idx as u8);
                }
            }
        }
        if self.live_draw.enabled {
            let dy = self.draw_row_y() as i32;
            // Row A (`dy + 2..dy + 24`): 11 drawing tool icons (`x = 11 + i * 28`, width `26`).
            if y >= dy + 1 && y < dy + 25 {
                let rel = x - 11;
                if rel >= 0 {
                    let idx = rel / 28;
                    let off = rel % 28;
                    if idx < 11 && off < 26 {
                        return RecBarHit::SelectDrawTool(idx as u8);
                    }
                }
            }
            // Row B (`dy + 28..dy + 50`): 6 color dots + UNDO / REDO / CLR.
            if y >= dy + 26 && y < dy + 52 {
                if x >= 11 && x < 179 {
                    let idx = (x - 11) / 28;
                    if idx < 6 {
                        return RecBarHit::SelectDrawColor(idx as u8);
                    }
                }
                if x >= 186 && x < 228 {
                    return RecBarHit::DrawUndo;
                }
                if x >= 232 && x < 274 {
                    return RecBarHit::DrawRedo;
                }
                if x >= 278 && x < 317 {
                    return RecBarHit::DrawClear;
                }
            }
        }
        RecBarHit::Drag
    }

    /// Static hit-test for the collapsed top row (backwards-compatible helper).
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
        } else if x >= 194 && x < 220 {
            RecBarHit::ToggleFxDrawer
        } else if x >= 224 && x < 250 {
            RecBarHit::ToggleLiveDraw
        } else if x >= 256 && x < 286 {
            RecBarHit::PauseResume
        } else if x >= 292 && x < 322 {
            RecBarHit::Stop
        } else {
            RecBarHit::Drag
        }
    }

    /// Updates hover state; returns `true` if a repaint is needed.
    pub fn handle_mouse_move(&mut self, x: i32, y: i32) -> bool {
        let hit = self.hit_test_for(x, y);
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

/// Renders the Floating Mini Control Bar (`REC_BAR_W × state.bar_height()`) into BGRA8888 `buf`.
pub fn render_rec_bar(buf: &mut [u32], state: &RecordSessionState) {
    let w = REC_BAR_W;
    let h = state.bar_height();
    let band = Rect::new(0, 0, w, h);
    let need = (w as usize) * (h as usize);
    if buf.len() < need {
        return;
    }

    for px in buf[..need].iter_mut() {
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

    // 4c. Cursor Effects drawer button (`x = 194..220, y = 5..29`).
    let fx_active = state.mouse_fx.drawer_open || state.mouse_fx.any_enabled();
    let fx_bg = if fx_active {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(RecBarHit::ToggleFxDrawer) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let fx_col = if fx_active {
        theme::ACCENT_ORANGE
    } else if state.hovered == Some(RecBarHit::ToggleFxDrawer) {
        theme::WHITE
    } else {
        0xFF9C_A3AF
    };
    draw_rounded_rect_fill_aa(buf, band, 194.0, 5.0, 26.0, 24.0, 6.0, fx_bg);
    // Compact pointer arrow icon at (207, 17).
    draw_capsule_aa(buf, band, 203.0, 10.5, 203.0, 22.0, 0.85, fx_col);
    draw_capsule_aa(buf, band, 203.0, 10.5, 212.5, 18.0, 0.85, fx_col);
    draw_capsule_aa(buf, band, 203.0, 22.0, 206.5, 18.5, 0.85, fx_col);
    draw_capsule_aa(buf, band, 206.5, 18.5, 212.5, 18.0, 0.85, fx_col);
    draw_capsule_aa(buf, band, 207.5, 19.0, 210.5, 23.5, 0.85, fx_col);

    // 4d. Live Draw toggle button (`x = 224..250, y = 5..29`, Pencil icon).
    let draw_active = state.live_draw.enabled;
    let draw_bg = if draw_active {
        theme::ACTIVE_TINT
    } else if state.hovered == Some(RecBarHit::ToggleLiveDraw) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    let draw_col = if draw_active {
        theme::ACCENT_ORANGE
    } else if state.hovered == Some(RecBarHit::ToggleLiveDraw) {
        theme::WHITE
    } else {
        0xFF9C_A3AF
    };
    draw_rounded_rect_fill_aa(buf, band, 224.0, 5.0, 26.0, 24.0, 6.0, draw_bg);
    // Crisp diagonal pencil icon at (237, 17).
    draw_capsule_aa(buf, band, 232.0, 21.5, 241.5, 12.0, 1.1, draw_col);
    draw_capsule_aa(buf, band, 231.0, 22.5, 233.5, 22.0, 0.75, draw_col);
    draw_capsule_aa(buf, band, 239.5, 11.0, 242.5, 14.0, 0.85, draw_col);

    // 5. Start (when Idle) or Pause/Resume button (`x = 256..286, y = 5..29`).
    let pause_bg = if state.hovered == Some(RecBarHit::PauseResume) {
        if is_idle { theme::CLOSE_HOVER_BG } else { COL_PILL_HOVER }
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 256.0, 5.0, 30.0, 24.0, 6.0, pause_bg);
    if is_idle {
        draw_circle_fill_aa(buf, band, 271.0, 17.0, 5.2, COL_REC_RED);
    } else {
        let pcol = if state.hovered == Some(RecBarHit::PauseResume) {
            theme::WHITE
        } else {
            theme::ICON_DEFAULT
        };
        if state.phase == RecordPhase::Paused {
            draw_capsule_aa(buf, band, 267.0, 11.5, 267.0, 22.5, 0.9, pcol);
            draw_capsule_aa(buf, band, 267.0, 11.5, 276.5, 17.0, 0.9, pcol);
            draw_capsule_aa(buf, band, 267.0, 22.5, 276.5, 17.0, 0.9, pcol);
        } else {
            draw_capsule_aa(buf, band, 267.5, 11.5, 267.5, 22.5, 1.1, pcol);
            draw_capsule_aa(buf, band, 274.5, 11.5, 274.5, 22.5, 1.1, pcol);
        }
    }

    // 6. Cancel (`×` when Idle) or Stop (`■` when Recording) button (`x = 292..322, y = 5..29`).
    let stop_bg = if state.hovered == Some(RecBarHit::Stop) {
        theme::CLOSE_HOVER_BG
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 292.0, 5.0, 30.0, 24.0, 6.0, stop_bg);
    if is_idle {
        let xcol = if state.hovered == Some(RecBarHit::Stop) {
            theme::CLOSE_HOVER_ICON
        } else {
            theme::ICON_DEFAULT
        };
        draw_capsule_aa(buf, band, 303.0, 13.0, 311.0, 21.0, 0.85, xcol);
        draw_capsule_aa(buf, band, 311.0, 13.0, 303.0, 21.0, 0.85, xcol);
    } else {
        draw_rounded_rect_fill_aa(buf, band, 301.5, 11.5, 11.0, 11.0, 2.0, COL_REC_RED);
    }

    // 7. Expandable 6-effect tray beneath the Cursor button (`y = 37..63`).
    if state.mouse_fx.drawer_open {
        draw_capsule_aa(buf, band, 10.0, 34.5, (w as f32) - 10.0, 34.5, 0.5, theme::SURFACE_BORDER);

        let fx_items: [(RecBarHit, bool); 6] = [
            (RecBarHit::ToggleFxSpotlight, state.mouse_fx.spotlight),
            (RecBarHit::ToggleFxLargeCursor, state.mouse_fx.large_cursor),
            (RecBarHit::ToggleFxClickRipple, state.mouse_fx.click_ripple),
            (RecBarHit::ToggleFxMouseHud, state.mouse_fx.mouse_hud),
            (RecBarHit::ToggleFxClickSound, state.mouse_fx.click_sound),
            (RecBarHit::ToggleFxMagnifier, state.mouse_fx.magnifier),
        ];

        for (i, &(hit, on)) in fx_items.iter().enumerate() {
            let bx = 13.0 + (i as f32) * 51.0;
            let by = 38.0;
            let cx = bx + 23.0;
            let cy = by + 12.0;
            let bg = if on {
                theme::ACTIVE_TINT
            } else if state.hovered == Some(hit) {
                COL_PILL_HOVER
            } else {
                COL_PILL_BG
            };
            let fg = if on {
                theme::ACCENT_ORANGE
            } else if state.hovered == Some(hit) {
                theme::WHITE
            } else {
                0xFF9C_A3AF
            };
            draw_rounded_rect_fill_aa(buf, band, bx, by, 46.0, 24.0, 6.0, bg);
            if on {
                draw_rounded_rect_stroke_aa(buf, band, bx, by, 46.0, 24.0, 6.0, 0.6, theme::ACCENT_ORANGE);
            }

            match i {
                0 => {
                    draw_circle_fill_aa(buf, band, cx, cy, 6.5, if on { 0x55FA_CC15 } else { 0x339C_A3AF });
                    draw_circle_ring_aa(buf, band, cx, cy, 6.5, 0.9, fg);
                    draw_circle_fill_aa(buf, band, cx, cy, 2.2, fg);
                }
                1 => {
                    let ccol = if on { state.mouse_fx.cursor_color() } else { fg };
                    draw_capsule_aa(buf, band, cx - 4.5, cy - 6.0, cx - 4.5, cy + 5.5, 1.15, ccol);
                    draw_capsule_aa(buf, band, cx - 4.5, cy - 6.0, cx + 5.5, cy + 1.5, 1.15, ccol);
                    draw_capsule_aa(buf, band, cx - 4.5, cy + 5.5, cx - 0.5, cy + 2.0, 1.15, ccol);
                    draw_capsule_aa(buf, band, cx - 0.5, cy + 2.0, cx + 5.5, cy + 1.5, 1.15, ccol);
                    draw_capsule_aa(buf, band, cx + 0.5, cy + 2.5, cx + 3.5, cy + 7.0, 1.15, ccol);
                }
                2 => {
                    draw_circle_ring_aa(buf, band, cx, cy, 7.2, 0.8, fg);
                    draw_circle_ring_aa(buf, band, cx, cy, 3.8, 0.9, fg);
                    draw_circle_fill_aa(buf, band, cx, cy, 1.5, fg);
                }
                3 => {
                    draw_rounded_rect_stroke_aa(buf, band, cx - 5.5, cy - 7.5, 11.0, 15.0, 5.0, 0.95, fg);
                    draw_capsule_aa(buf, band, cx - 5.0, cy - 1.0, cx + 5.0, cy - 1.0, 0.65, fg);
                    draw_capsule_aa(buf, band, cx, cy - 7.0, cx, cy - 1.0, 0.65, fg);
                }
                4 => {
                    draw_capsule_aa(buf, band, cx - 6.0, cy - 2.0, cx - 3.0, cy - 2.0, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 6.0, cy + 2.0, cx - 3.0, cy + 2.0, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 6.0, cy - 2.0, cx - 6.0, cy + 2.0, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 3.0, cy - 2.0, cx + 1.0, cy - 5.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 3.0, cy + 2.0, cx + 1.0, cy + 5.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx + 1.0, cy - 5.5, cx + 1.0, cy + 5.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx + 4.5, cy - 2.8, cx + 4.5, cy + 2.8, 0.8, fg);
                    draw_capsule_aa(buf, band, cx + 7.2, cy - 4.5, cx + 7.2, cy + 4.5, 0.8, fg);
                }
                _ => {
                    draw_circle_ring_aa(buf, band, cx - 1.8, cy - 1.8, 5.2, 1.05, fg);
                    draw_capsule_aa(buf, band, cx + 2.2, cy + 2.2, cx + 6.8, cy + 6.8, 1.15, fg);
                }
            }
        }

        // 8. Large Cursor sub-row (`y = 66..88`): Arrow/Hand toggle + 6 color dots.
        if state.mouse_fx.large_cursor {
            let sh_bg = if state.hovered == Some(RecBarHit::ToggleFxCursorShape) {
                COL_PILL_HOVER
            } else {
                COL_PILL_BG
            };
            draw_rounded_rect_fill_aa(buf, band, 13.0, 66.0, 73.0, 22.0, 6.0, sh_bg);
            draw_rounded_rect_stroke_aa(buf, band, 13.0, 66.0, 73.0, 22.0, 6.0, 0.55, theme::SURFACE_BORDER);
            let shape_lbl: &[u8] = match state.mouse_fx.cursor_shape {
                CursorShape::Arrow => b"ARROW",
                CursorShape::Hand => b"HAND",
            };
            draw_ascii_5x7(buf, band, 28, 74, shape_lbl, theme::WHITE);

            for (ci, &col) in LARGE_CURSOR_COLORS.iter().enumerate() {
                let dcx = 122.0 + (ci as f32) * 36.0;
                let dcy = 77.0;
                let selected = state.mouse_fx.cursor_color_idx as usize == ci;
                draw_circle_fill_aa(buf, band, dcx, dcy, 7.0, col);
                if selected {
                    draw_circle_ring_aa(buf, band, dcx, dcy, 9.2, 1.1, theme::WHITE);
                } else if state.hovered == Some(RecBarHit::SelectFxColor(ci as u8)) {
                    draw_circle_ring_aa(buf, band, dcx, dcy, 8.8, 0.8, 0xAAFF_FFFF);
                }
            }
        }
    }

    // 9. Live Draw 2-row palette (`y = draw_row_y..+54`):
    //    Row A: Full 11 drawing tools matching screenshot mode (PEN, LIN, ARR, DIM, MRK, BOX, FIL, CIR, DSC, NUM, BLR).
    //    Row B: 6 quick colors + UNDO / REDO / CLR.
    if state.live_draw.enabled {
        let dy = state.draw_row_y() as f32;
        draw_capsule_aa(buf, band, 10.0, dy - 0.5, (w as f32) - 10.0, dy - 0.5, 0.5, theme::SURFACE_BORDER);

        for (i, &tool) in LIVE_DRAW_TOOLS.iter().enumerate() {
            let bx = 11.0 + (i as f32) * 28.0;
            let by = dy + 2.0;
            let cx = bx + 13.0;
            let cy = by + 11.0;
            let active = state.live_draw.tool == tool;
            let hit = RecBarHit::SelectDrawTool(i as u8);
            let bg = if active {
                theme::ACTIVE_TINT
            } else if state.hovered == Some(hit) {
                COL_PILL_HOVER
            } else {
                COL_PILL_BG
            };
            let fg = if active {
                theme::ACCENT_ORANGE
            } else if state.hovered == Some(hit) {
                theme::WHITE
            } else {
                0xFF9C_A3AF
            };
            draw_rounded_rect_fill_aa(buf, band, bx, by, 26.0, 22.0, 5.0, bg);
            if active {
                draw_rounded_rect_stroke_aa(buf, band, bx, by, 26.0, 22.0, 5.0, 0.6, theme::ACCENT_ORANGE);
            }
            match tool {
                ToolKind::Pencil => {
                    draw_capsule_aa(buf, band, cx - 4.5, cy + 4.5, cx + 4.5, cy - 4.5, 1.0, fg);
                    draw_capsule_aa(buf, band, cx - 5.5, cy + 5.5, cx - 3.2, cy + 5.0, 0.7, fg);
                }
                ToolKind::Line => {
                    draw_capsule_aa(buf, band, cx - 5.0, cy + 4.5, cx + 5.0, cy - 4.5, 0.9, fg);
                    draw_circle_fill_aa(buf, band, cx - 5.0, cy + 4.5, 1.5, fg);
                    draw_circle_fill_aa(buf, band, cx + 5.0, cy - 4.5, 1.5, fg);
                }
                ToolKind::Arrow => {
                    draw_capsule_aa(buf, band, cx - 5.0, cy + 4.5, cx + 5.0, cy - 4.5, 0.9, fg);
                    draw_capsule_aa(buf, band, cx + 0.5, cy - 4.5, cx + 5.0, cy - 4.5, 0.9, fg);
                    draw_capsule_aa(buf, band, cx + 5.0, cy - 4.5, cx + 5.0, cy + 0.0, 0.9, fg);
                }
                ToolKind::Dimension => {
                    draw_capsule_aa(buf, band, cx - 6.5, cy - 3.5, cx - 6.5, cy + 3.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx + 6.5, cy - 3.5, cx + 6.5, cy + 3.5, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 5.5, cy, cx + 5.5, cy, 0.85, fg);
                    draw_capsule_aa(buf, band, cx - 3.0, cy - 2.2, cx - 5.5, cy, 0.75, fg);
                    draw_capsule_aa(buf, band, cx - 3.0, cy + 2.2, cx - 5.5, cy, 0.75, fg);
                    draw_capsule_aa(buf, band, cx + 3.0, cy - 2.2, cx + 5.5, cy, 0.75, fg);
                    draw_capsule_aa(buf, band, cx + 3.0, cy + 2.2, cx + 5.5, cy, 0.75, fg);
                }
                ToolKind::Marker => {
                    draw_capsule_aa(buf, band, cx - 4.0, cy + 3.0, cx + 4.0, cy - 4.5, 2.0, fg);
                    draw_capsule_aa(buf, band, cx - 5.5, cy + 5.5, cx + 4.5, cy + 5.5, 0.85, fg);
                }
                ToolKind::RectOutline => {
                    draw_rounded_rect_stroke_aa(buf, band, cx - 6.0, cy - 4.5, 12.0, 9.0, 1.5, 0.95, fg);
                }
                ToolKind::RectFilled => {
                    draw_rounded_rect_fill_aa(buf, band, cx - 6.0, cy - 4.5, 12.0, 9.0, 1.5, fg);
                }
                ToolKind::Circle => {
                    draw_circle_ring_aa(buf, band, cx, cy, 5.2, 0.95, fg);
                }
                ToolKind::CircleFilled => {
                    draw_circle_fill_aa(buf, band, cx, cy, 5.4, fg);
                }
                ToolKind::Counter => {
                    draw_circle_ring_aa(buf, band, cx, cy, 5.4, 0.85, fg);
                    draw_capsule_aa(buf, band, cx, cy - 2.8, cx, cy + 2.8, 0.8, fg);
                    draw_capsule_aa(buf, band, cx - 1.6, cy - 1.6, cx, cy - 2.8, 0.75, fg);
                }
                _ => {
                    // Pixelate / Blur 2×2 mosaic badge
                    draw_rounded_rect_fill_aa(buf, band, cx - 5.0, cy - 5.0, 4.5, 4.5, 0.8, fg);
                    draw_rounded_rect_fill_aa(buf, band, cx + 0.5, cy + 0.5, 4.5, 4.5, 0.8, fg);
                    draw_rounded_rect_fill_aa(buf, band, cx + 0.5, cy - 5.0, 4.5, 4.5, 0.8, 0x669C_A3AF);
                    draw_rounded_rect_fill_aa(buf, band, cx - 5.0, cy + 0.5, 4.5, 4.5, 0.8, 0x669C_A3AF);
                }
            }
        }

        // Row B: 6 quick colors + UNDO / REDO / CLR
        let row_b = dy + 28.0;
        for (ci, &col) in LIVE_DRAW_COLORS.iter().enumerate() {
            let dcx = 24.0 + (ci as f32) * 28.0;
            let dcy = row_b + 10.0;
            let selected = state.live_draw.color_idx as usize == ci;
            draw_circle_fill_aa(buf, band, dcx, dcy, 6.2, col);
            if selected {
                draw_circle_ring_aa(buf, band, dcx, dcy, 8.2, 1.1, theme::WHITE);
            } else if state.hovered == Some(RecBarHit::SelectDrawColor(ci as u8)) {
                draw_circle_ring_aa(buf, band, dcx, dcy, 8.0, 0.8, 0xAAFF_FFFF);
            }
        }

        let u_bg = if state.hovered == Some(RecBarHit::DrawUndo) { COL_PILL_HOVER } else { COL_PILL_BG };
        draw_rounded_rect_fill_aa(buf, band, 186.0, row_b, 42.0, 20.0, 5.0, u_bg);
        draw_ascii_5x7(buf, band, 195, (row_b as i32) + 7, b"UNDO", theme::ICON_DEFAULT);

        let r_bg = if state.hovered == Some(RecBarHit::DrawRedo) { COL_PILL_HOVER } else { COL_PILL_BG };
        draw_rounded_rect_fill_aa(buf, band, 232.0, row_b, 42.0, 20.0, 5.0, r_bg);
        draw_ascii_5x7(buf, band, 241, (row_b as i32) + 7, b"REDO", theme::ICON_DEFAULT);

        let c_bg = if state.hovered == Some(RecBarHit::DrawClear) { theme::CLOSE_HOVER_BG } else { COL_PILL_BG };
        draw_rounded_rect_fill_aa(buf, band, 278.0, row_b, 39.0, 20.0, 5.0, c_bg);
        draw_ascii_5x7(buf, band, 289, (row_b as i32) + 7, b"CLR", theme::ICON_DEFAULT);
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
        assert_eq!(RecordSessionState::hit_test(207, 17), RecBarHit::ToggleFxDrawer);
        assert_eq!(RecordSessionState::hit_test(237, 17), RecBarHit::ToggleLiveDraw);
        assert_eq!(RecordSessionState::hit_test(271, 17), RecBarHit::PauseResume);
        assert_eq!(RecordSessionState::hit_test(307, 17), RecBarHit::Stop);
        assert_eq!(RecordSessionState::hit_test(40, 17), RecBarHit::Drag);

        // Verify expandable 6-effect tray, Large Cursor sub-row, and Live Draw sub-row.
        let mut fx_st = RecordSessionState::idle(RecordFormat::Mp4);
        assert_eq!(fx_st.bar_height(), REC_BAR_H);
        fx_st.start_recording(1_000, 30);
        assert!(fx_st.mouse_fx.drawer_open);
        assert_eq!(fx_st.bar_height(), REC_BAR_H_FX);
        assert_eq!(fx_st.hit_test_for(30, 50), RecBarHit::ToggleFxSpotlight);
        assert_eq!(fx_st.hit_test_for(76, 50), RecBarHit::ToggleFxLargeCursor);
        assert_eq!(fx_st.hit_test_for(280, 50), RecBarHit::ToggleFxMagnifier);
        assert!(fx_st.apply_fx_click(RecBarHit::ToggleFxLargeCursor));
        assert_eq!(fx_st.bar_height(), REC_BAR_H_FX_COLOR);
        assert_eq!(fx_st.hit_test_for(40, 76), RecBarHit::ToggleFxCursorShape);
        assert_eq!(fx_st.hit_test_for(122, 76), RecBarHit::SelectFxColor(0));
        assert!(fx_st.apply_fx_click(RecBarHit::SelectFxColor(3)));
        assert_eq!(fx_st.mouse_fx.cursor_color_idx, 3);
        assert!(fx_st.apply_fx_click(RecBarHit::ToggleLiveDraw));
        assert_eq!(fx_st.bar_height(), REC_BAR_MAX_H);
        fx_st.live_draw.begin_stroke(10, 10);
        fx_st.live_draw.update_stroke(80, 60);
        fx_st.live_draw.end_stroke();
        assert_eq!(fx_st.live_draw.store.len(), 1);
        let mut frame = vec![0xFF20_242Cu32; 100 * 100];
        fx_st.live_draw.render_on_frame(&mut frame, 100, 100);
        assert!(frame.iter().any(|&p| p != 0xFF20_242C));
        fx_st.live_draw.undo();
        assert!(fx_st.live_draw.store.is_empty());
        // Verify live privacy blur (`BLR` / `ToolKind::Pixelate`) censors video frame pixels.
        fx_st.live_draw.tool = ToolKind::Pixelate;
        fx_st.live_draw.begin_stroke(10, 10);
        fx_st.live_draw.update_stroke(50, 50);
        fx_st.live_draw.end_stroke();
        let mut checkerboard = vec![0xFF10_1010u32; 100 * 100];
        for i in (0..checkerboard.len()).step_by(2) {
            checkerboard[i] = 0xFFF0_F0F0;
        }
        let before = checkerboard.clone();
        fx_st.live_draw.render_on_frame(&mut checkerboard, 100, 100);
        assert_ne!(checkerboard, before);
        let mut fx_buf = vec![0u32; (REC_BAR_W as usize) * (REC_BAR_MAX_H as usize)];
        render_rec_bar(&mut fx_buf, &fx_st);
        assert!(fx_buf.iter().any(|&p| p == COL_REC_RED));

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
