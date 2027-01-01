//! Windows Click-Through Recording Frame + Floating Mini Control Bar + Built-in GIF Recorder.
//!
//! Milestone 1A:
//! - Draws a 2px `#EA580C` border strictly OUTSIDE `region` using `WS_EX_LAYERED | WS_EX_TRANSPARENT`
//!   so clicks pass through normally and the border never appears in the recorded GIF.
//! - Renders the `212×34` Mini Control Bar outside the capture bounds (`MM:SS`, `GIF/MP4`, Pause, Stop).
//! - Event-driven `GetMessageW` + `SetTimer` capture loop feeding `shot_core::gif::GifEncoder`.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::gif::GifEncoder;
use shot_core::rec_ui::{
    align_even_rect, rec_bar_position, render_rec_bar, RecBarHit, RecordFormat, RecordPhase,
    RecordSessionState, REC_BAR_H, REC_BAR_W,
};
use shot_core::{err, Rect};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
    InvalidateRect, SetDIBitsToDevice, SetWindowRgn, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_SPACE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, KillTimer, LoadCursorW, PostQuitMessage,
    RegisterClassW, SetCursor, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, UnregisterClassW, CREATESTRUCTW, GWLP_USERDATA, IDC_ARROW, IDC_HAND,
    LWA_COLORKEY, MSG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_SHOWNOACTIVATE, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_NCCREATE, WM_NCHITTEST, WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

use super::audio::{WasapiAudioCapture, AUDIO_SAMPLE_RATE};
use super::capture::capture_bitblt;
use super::io::{monotonic_micros, write_file_bytes};
use super::mp4::MfMp4Writer;

const BORDER_CLASS_W: &[u16] = &[
    b'R' as u16,
    b'S' as u16,
    b'R' as u16,
    b'e' as u16,
    b'c' as u16,
    b'F' as u16,
    b'r' as u16,
    b'm' as u16,
    0,
];
const BAR_CLASS_W: &[u16] = &[
    b'R' as u16,
    b'S' as u16,
    b'R' as u16,
    b'e' as u16,
    b'c' as u16,
    b'B' as u16,
    b'a' as u16,
    b'r' as u16,
    0,
];

const BORDER_PX: i32 = 2;
const KEY_MAGENTA: u32 = 0x00FF_00FF;
const COL_ORANGE_REF: u32 = 0x000C_58EA; // #EA580C in COLORREF (0x00BBGGRR)
const TIMER_ID: usize = 1;
const HTCLIENT: LRESULT = 1;
const HTCAPTION: LRESULT = 2;

enum ActiveEncoder {
    Mp4 { writer: MfMp4Writer, path: String },
    Gif { writer: GifEncoder, path: String },
}

impl ActiveEncoder {
    fn open(
        base_no_ext: &str,
        region: Rect,
        format: RecordFormat,
        fps: u32,
        enable_audio: bool,
    ) -> Self {
        if format == RecordFormat::Mp4 {
            let mut mp4_path = String::with_capacity(base_no_ext.len() + 4);
            mp4_path.push_str(base_no_ext);
            mp4_path.push_str(".mp4");
            if let Ok(writer) = MfMp4Writer::new(&mp4_path, region, fps, enable_audio) {
                return Self::Mp4 {
                    writer,
                    path: mp4_path,
                };
            }
        }
        let mut gif_path = String::with_capacity(base_no_ext.len() + 4);
        gif_path.push_str(base_no_ext);
        gif_path.push_str(".gif");
        Self::Gif {
            writer: GifEncoder::new(region.w as u16, region.h as u16),
            path: gif_path,
        }
    }

    fn has_audio_stream(&self) -> bool {
        match self {
            Self::Mp4 { writer, .. } => writer.has_audio_stream(),
            Self::Gif { .. } => false,
        }
    }

    fn push_audio(&mut self, samples: &[i16], pts_100ns: i64) {
        if let Self::Mp4 { writer, .. } = self {
            let _ = writer.push_audio_pcm_i16(samples, pts_100ns);
        }
    }

    fn actual_format(&self) -> RecordFormat {
        match self {
            Self::Mp4 { .. } => RecordFormat::Mp4,
            Self::Gif { .. } => RecordFormat::Gif,
        }
    }

    fn push_frame(&mut self, pixels: &[u32], elapsed_us: u64, delay_cs: u16) {
        match self {
            Self::Mp4 { writer, .. } => {
                let ts_100ns = (elapsed_us as i64).saturating_mul(10);
                let _ = writer.push_frame_bgra(pixels, ts_100ns);
            }
            Self::Gif { writer, .. } => {
                writer.push_frame_bgra(pixels, delay_cs);
            }
        }
    }

    fn finish(self) -> Result<Option<String>, i32> {
        match self {
            Self::Mp4 { writer, path } => {
                if writer.frame_count() == 0 {
                    return Ok(None);
                }
                writer.finish()?;
                Ok(Some(path))
            }
            Self::Gif { writer, path } => {
                if writer.frame_count() == 0 {
                    return Ok(None);
                }
                let bytes = writer.finish();
                write_file_bytes(&path, &bytes)?;
                Ok(Some(path))
            }
        }
    }
}

struct RecCtx {
    region: Rect,
    base_no_ext: String,
    req_fps: u32,
    session: RecordSessionState,
    encoder: Option<ActiveEncoder>,
    audio: Option<WasapiAudioCapture>,
    audio_mix_buf: Vec<i16>,
    bar_buf: Vec<u32>,
}

unsafe fn begin_recording(hwnd: HWND, ctx: &mut RecCtx) {
    let want_fmt = ctx.session.format;
    let fps = if ctx.req_fps > 0 && want_fmt == RecordFormat::Mp4 {
        ctx.req_fps
    } else {
        want_fmt.default_fps()
    };
    let audio = if want_fmt == RecordFormat::Mp4 && ctx.session.has_audio() {
        WasapiAudioCapture::open(ctx.session.capture_system_audio, ctx.session.capture_mic)
    } else {
        None
    };
    let enable_audio = audio.is_some();
    let mut enc = ActiveEncoder::open(&ctx.base_no_ext, ctx.region, want_fmt, fps, enable_audio);
    let actual_fmt = enc.actual_format();
    ctx.session.format = actual_fmt;
    ctx.session.start_recording(monotonic_micros(), if actual_fmt == want_fmt { fps } else { 0 });
    if let Ok(first) = capture_bitblt(ctx.region) {
        enc.push_frame(&first.pixels, 0, ctx.session.gif_delay_cs());
    }
    ctx.audio = if actual_fmt == RecordFormat::Mp4 { audio } else { None };
    ctx.encoder = Some(enc);
    SetTimer(hwnd, TIMER_ID, ctx.session.frame_interval_ms(), None);
    InvalidateRect(hwnd, ptr::null(), 0);
}

struct RecWindowGuard {
    hinstance: HINSTANCE,
    hwnd_border: HWND,
    hwnd_bar: HWND,
}

impl Drop for RecWindowGuard {
    fn drop(&mut self) {
        // SAFETY: Always cleans up timers, both HWNDs, and registered window classes.
        unsafe {
            if !self.hwnd_bar.is_null() {
                KillTimer(self.hwnd_bar, TIMER_ID);
                DestroyWindow(self.hwnd_bar);
            }
            if !self.hwnd_border.is_null() {
                DestroyWindow(self.hwnd_border);
            }
            UnregisterClassW(BAR_CLASS_W.as_ptr(), self.hinstance);
            UnregisterClassW(BORDER_CLASS_W.as_ptr(), self.hinstance);
        }
    }
}

unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let mut rc: RECT = core::mem::zeroed();
                GetWindowRect(hwnd, &mut rc);
                let w = (rc.right - rc.left).max(0);
                let h = (rc.bottom - rc.top).max(0);
                let br_orange = CreateSolidBrush(COL_ORANGE_REF);
                let br_key = CreateSolidBrush(KEY_MAGENTA);
                let outer = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                let inner = RECT {
                    left: BORDER_PX,
                    top: BORDER_PX,
                    right: (w - BORDER_PX).max(BORDER_PX),
                    bottom: (h - BORDER_PX).max(BORDER_PX),
                };
                FillRect(hdc, &outer, br_orange);
                FillRect(hdc, &inner, br_key);
                DeleteObject(br_orange);
                DeleteObject(br_key);
                EndPaint(hwnd, &ps);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ptr_val = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if ptr_val == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ctx = &mut *(ptr_val as *mut RecCtx);

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            render_rec_bar(&mut ctx.bar_buf, &ctx.session);
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let mut bmi: BITMAPINFO = core::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: REC_BAR_W as i32,
                    biHeight: -(REC_BAR_H as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                };
                SetDIBitsToDevice(
                    hdc,
                    0,
                    0,
                    REC_BAR_W,
                    REC_BAR_H,
                    0,
                    0,
                    0,
                    REC_BAR_H,
                    ctx.bar_buf.as_ptr().cast::<c_void>(),
                    &bmi,
                    DIB_RGB_COLORS,
                );
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_NCHITTEST => {
            let sx = (lparam & 0xFFFF) as i16 as i32;
            let sy = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let mut wr: RECT = core::mem::zeroed();
            GetWindowRect(hwnd, &mut wr);
            if RecordSessionState::hit_test(sx - wr.left, sy - wr.top) == RecBarHit::Drag {
                HTCAPTION
            } else {
                HTCLIENT
            }
        }
        WM_SETCURSOR => {
            let idc = if ctx.session.hovered.is_some() {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            let hcur = LoadCursorW(ptr::null_mut(), idc);
            if !hcur.is_null() {
                SetCursor(hcur);
            }
            1
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if ctx.session.handle_mouse_move(x, y) {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            match RecordSessionState::hit_test(x, y) {
                RecBarHit::ToggleFormat => {
                    ctx.session.toggle_format();
                    if ctx.session.phase == RecordPhase::Idle {
                        InvalidateRect(hwnd, ptr::null(), 0);
                    } else {
                        ctx.audio = None;
                        ctx.encoder = None;
                        begin_recording(hwnd, ctx);
                    }
                }
                RecBarHit::ToggleSystemAudio => {
                    if ctx.session.phase == RecordPhase::Idle {
                        ctx.session.toggle_system_audio();
                        InvalidateRect(hwnd, ptr::null(), 0);
                    } else if ctx.encoder.as_ref().is_some_and(ActiveEncoder::has_audio_stream) {
                        ctx.session.toggle_system_audio();
                        ctx.audio = WasapiAudioCapture::open(
                            ctx.session.capture_system_audio,
                            ctx.session.capture_mic,
                        );
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                RecBarHit::ToggleMic => {
                    if ctx.session.phase == RecordPhase::Idle {
                        ctx.session.toggle_mic();
                        InvalidateRect(hwnd, ptr::null(), 0);
                    } else if ctx.encoder.as_ref().is_some_and(ActiveEncoder::has_audio_stream) {
                        ctx.session.toggle_mic();
                        ctx.audio = WasapiAudioCapture::open(
                            ctx.session.capture_system_audio,
                            ctx.session.capture_mic,
                        );
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                RecBarHit::PauseResume => {
                    if ctx.session.phase == RecordPhase::Idle {
                        begin_recording(hwnd, ctx);
                    } else {
                        ctx.session.toggle_pause(monotonic_micros());
                        if let Some(ref mut a) = ctx.audio {
                            a.discard_all();
                        }
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                RecBarHit::Stop => {
                    ctx.session.request_stop();
                    PostQuitMessage(0);
                }
                RecBarHit::Drag => {}
            }
            0
        }
        WM_TIMER => {
            let now = monotonic_micros();
            if ctx.session.phase == RecordPhase::Paused {
                if let Some(ref mut a) = ctx.audio {
                    a.discard_all();
                }
                return 0;
            }
            if ctx.session.tick(now) {
                if let Ok(frame) = capture_bitblt(ctx.region) {
                    let delay_cs = ctx.session.gif_delay_cs();
                    let elapsed_us = ctx.session.elapsed_us;
                    if let Some(ref mut enc) = ctx.encoder {
                        enc.push_frame(&frame.pixels, elapsed_us, delay_cs);
                    }
                }
                // Drain & mix WASAPI loopback + mic audio on the exact same monotonic timeline.
                if let Some(ref mut audio) = ctx.audio {
                    let stereo_frames = audio.drain_mixed(&mut ctx.audio_mix_buf);
                    if stereo_frames > 0 {
                        let pts = ctx
                            .session
                            .next_audio_pts_100ns(stereo_frames as u64, AUDIO_SAMPLE_RATE);
                        if let Some(ref mut enc) = ctx.encoder {
                            enc.push_audio(&ctx.audio_mix_buf, pts);
                        }
                    }
                }
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if vk == VK_ESCAPE {
                ctx.session.request_stop();
                PostQuitMessage(0);
            } else if ctx.session.phase == RecordPhase::Idle && (vk == VK_RETURN || vk == VK_SPACE) {
                begin_recording(hwnd, ctx);
            }
            0
        }
        WM_CLOSE => {
            ctx.session.request_stop();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Runs the click-through recording border + Mini Control Bar and writes `.mp4` or `.gif`.
pub fn run_recording_session(
    region: Rect,
    output_base_no_ext: &str,
    initial_format: RecordFormat,
    fps: u32,
) -> Result<Option<String>, i32> {
    // Enforce even width & height (`w & !1`, `h & !1`) for H.264 / NV12 compatibility.
    let region = align_even_rect(region).ok_or(err::ERR_INVALID_ARG)?;
    if region.w > u16::MAX as u32 || region.h > u16::MAX as u32 {
        return Err(err::ERR_INVALID_ARG);
    }

    // Start in `Idle` (Ready) so the user can choose `MP4`/`GIF` and audio before starting capture.
    let mut ctx = RecCtx {
        region,
        base_no_ext: String::from(output_base_no_ext),
        req_fps: fps,
        session: RecordSessionState::idle(initial_format),
        encoder: None,
        audio: None,
        audio_mix_buf: Vec::with_capacity(9600),
        bar_buf: vec![0xFF18_1A1Fu32; (REC_BAR_W as usize) * (REC_BAR_H as usize)],
    };

    // SAFETY: Standard Win32 window + timer lifecycle with guaranteed RAII `RecWindowGuard`.
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(ptr::null());
        let wc_border = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(border_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: BORDER_CLASS_W.as_ptr(),
        };
        let wc_bar = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(bar_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: BAR_CLASS_W.as_ptr(),
        };
        RegisterClassW(&wc_border);
        RegisterClassW(&wc_bar);

        let empty = [0u16; 1];
        let hwnd_border = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            BORDER_CLASS_W.as_ptr(),
            empty.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            region.x - BORDER_PX,
            region.y - BORDER_PX,
            region.w as i32 + BORDER_PX * 2,
            region.h as i32 + BORDER_PX * 2,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if !hwnd_border.is_null() {
            SetLayeredWindowAttributes(hwnd_border, KEY_MAGENTA, 0, LWA_COLORKEY);
            ShowWindow(hwnd_border, SW_SHOWNOACTIVATE);
            InvalidateRect(hwnd_border, ptr::null(), 0);
        }

        let desktop = Rect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32,
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32,
        );
        let (bx, by) = rec_bar_position(region, desktop);

        let hwnd_bar = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            BAR_CLASS_W.as_ptr(),
            empty.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            bx,
            by,
            REC_BAR_W as i32,
            REC_BAR_H as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut RecCtx).cast::<c_void>(),
        );

        let _guard = RecWindowGuard {
            hinstance,
            hwnd_border,
            hwnd_bar,
        };
        if hwnd_bar.is_null() {
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let rgn = CreateRoundRectRgn(0, 0, REC_BAR_W as i32 + 1, REC_BAR_H as i32 + 1, 16, 16);
        if !rgn.is_null() && SetWindowRgn(hwnd_bar, rgn, 1) == 0 {
            DeleteObject(rgn);
        }

        ShowWindow(hwnd_bar, SW_SHOWNOACTIVATE);
        InvalidateRect(hwnd_bar, ptr::null(), 0);

        let mut msg: MSG = core::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if ctx.session.phase == RecordPhase::Finalizing {
                break;
            }
        }
    }

    // Stop and release WASAPI audio endpoints BEFORE finalizing the MP4 container.
    ctx.audio = None;
    match ctx.encoder.take() {
        Some(enc) => enc.finish(),
        None => Ok(None),
    }
}

