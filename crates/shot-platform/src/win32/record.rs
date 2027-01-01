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
use shot_core::mouse_fx::{
    cursor_hotspot, render_large_cursor_rgba, render_magnifier_standalone,
    render_mouse_effects_on_frame, synthesize_click_wav_48k, CursorShape, MouseFxRuntime,
    MOUSE_BTN_LEFT, MOUSE_BTN_MIDDLE, MOUSE_BTN_RIGHT,
};
use shot_core::rec_ui::{
    align_even_rect, rec_bar_position, render_rec_bar, RecBarHit, RecordFormat, RecordPhase,
    RecordSessionState, REC_BAR_H, REC_BAR_MAX_H, REC_BAR_W,
};
use shot_core::{err, Rect};
use windows_sys::Win32::Foundation::{
    FreeLibrary, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateBitmap, CreateDIBSection, CreateEllipticRgn, CreateRoundRectRgn,
    CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, SetDIBitsToDevice,
    SetWindowRgn, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryA};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON,
    VK_RBUTTON, VK_RETURN, VK_SPACE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW, SetCursor,
    SetLayeredWindowAttributes, SetSystemCursor, SetTimer, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    UnregisterClassW, CREATESTRUCTW, GWL_EXSTYLE, GWLP_USERDATA, ICONINFO, IDC_ARROW,
    IDC_CROSS, IDC_HAND, LWA_COLORKEY, MSG, OCR_HAND, OCR_NORMAL, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_SETCURSORS, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE,
    WDA_EXCLUDEFROMCAPTURE, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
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

const MAG_CLASS_W: &[u16] = &[
    b'R' as u16, b'S' as u16, b'R' as u16, b'e' as u16, b'c' as u16, b'M' as u16, b'a' as u16,
    b'g' as u16, 0,
];
const DRAW_CLASS_W: &[u16] = &[
    b'R' as u16, b'S' as u16, b'R' as u16, b'e' as u16, b'c' as u16, b'D' as u16, b'r' as u16,
    b'w' as u16, 0,
];

const BORDER_PX: i32 = 2;
const MAG_SIZE: u32 = 144;
const KEY_MAGENTA: u32 = 0x00FF_00FF;
const COL_ORANGE_REF: u32 = 0x000C_58EA; // #EA580C in COLORREF (0x00BBGGRR)
const TIMER_ID: usize = 1;
const HTCLIENT: LRESULT = 1;
const HTCAPTION: LRESULT = 2;

type PlaySoundAFn = unsafe extern "system" fn(*const u8, *mut c_void, u32) -> i32;
const SND_ASYNC: u32 = 0x0001;
const SND_NODEFAULT: u32 = 0x0002;
const SND_MEMORY: u32 = 0x0004;

/// RAII Windows system-cursor replacer: applies the 48×48 Large Cursor when enabled and
/// ALWAYS restores the user's Windows cursor scheme via `SPI_SETCURSORS` on disable or drop.
struct SystemCursorGuard {
    active: bool,
    applied_shape: CursorShape,
    applied_color: u32,
}

impl SystemCursorGuard {
    const fn new() -> Self {
        Self {
            active: false,
            applied_shape: CursorShape::Arrow,
            applied_color: 0,
        }
    }

    unsafe fn sync(&mut self, enabled: bool, shape: CursorShape, color: u32) {
        if !enabled {
            self.restore();
            return;
        }
        if self.active && self.applied_shape == shape && self.applied_color == color {
            return;
        }
        const CUR_SZ: u32 = 48;
        let mut pixels = vec![0u32; (CUR_SZ * CUR_SZ) as usize];
        render_large_cursor_rgba(&mut pixels, CUR_SZ, shape, color);

        let mut bmi: BITMAPINFO = core::mem::zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: CUR_SZ as i32,
            biHeight: -(CUR_SZ as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let mut bits: *mut c_void = ptr::null_mut();
        let hbm_color = CreateDIBSection(
            ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            ptr::null_mut(),
            0,
        );
        if hbm_color.is_null() || bits.is_null() {
            if !hbm_color.is_null() {
                DeleteObject(hbm_color);
            }
            return;
        }
        ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());

        let mask_zeros = [0u8; (CUR_SZ as usize / 8) * (CUR_SZ as usize)];
        let hbm_mask = CreateBitmap(
            CUR_SZ as i32,
            CUR_SZ as i32,
            1,
            1,
            mask_zeros.as_ptr().cast::<c_void>(),
        );
        if hbm_mask.is_null() {
            DeleteObject(hbm_color);
            return;
        }

        let (hx, hy) = cursor_hotspot(shape, CUR_SZ);
        let ii = ICONINFO {
            fIcon: 0,
            xHotspot: hx,
            yHotspot: hy,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hcur = CreateIconIndirect(&ii);
        DeleteObject(hbm_mask);
        DeleteObject(hbm_color);
        if hcur.is_null() {
            return;
        }

        // `SetSystemCursor` consumes the passed handle, so pass copies and destroy our original.
        let c1 = CopyIcon(hcur);
        if !c1.is_null() && SetSystemCursor(c1, OCR_NORMAL) == 0 {
            DestroyIcon(c1);
        }
        let c2 = CopyIcon(hcur);
        if !c2.is_null() && SetSystemCursor(c2, OCR_HAND) == 0 {
            DestroyIcon(c2);
        }
        DestroyIcon(hcur);

        self.active = true;
        self.applied_shape = shape;
        self.applied_color = color;
    }

    unsafe fn restore(&mut self) {
        if self.active {
            let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, ptr::null_mut(), 0);
            self.active = false;
        }
    }
}

impl Drop for SystemCursorGuard {
    fn drop(&mut self) {
        // SAFETY: Always restores the Windows system cursor scheme on normal stop, Esc, or error.
        unsafe {
            self.restore();
        }
    }
}

/// Zero-bloat synthesized click sound player backed by `winmm.dll` `PlaySoundA`.
struct ClickSoundPlayer {
    winmm: *mut c_void,
    play_sound: Option<PlaySoundAFn>,
    left_wav: Vec<u8>,
    right_wav: Vec<u8>,
}

impl ClickSoundPlayer {
    unsafe fn new() -> Self {
        let winmm = LoadLibraryA(b"winmm.dll\0".as_ptr());
        let play_sound = if !winmm.is_null() {
            GetProcAddress(winmm, b"PlaySoundA\0".as_ptr())
                .map(|f| core::mem::transmute::<_, PlaySoundAFn>(f))
        } else {
            None
        };
        Self {
            winmm,
            play_sound,
            left_wav: synthesize_click_wav_48k(false),
            right_wav: synthesize_click_wav_48k(true),
        }
    }

    unsafe fn play(&self, is_right: bool) {
        if let Some(f) = self.play_sound {
            let wav = if is_right { &self.right_wav } else { &self.left_wav };
            let _ = f(wav.as_ptr(), ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        }
    }
}

impl Drop for ClickSoundPlayer {
    fn drop(&mut self) {
        if !self.winmm.is_null() {
            // SAFETY: Valid HMODULE loaded via `LoadLibraryA`.
            unsafe {
                FreeLibrary(self.winmm);
            }
            self.winmm = ptr::null_mut();
        }
    }
}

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
    fx_rt: MouseFxRuntime,
    cursor_guard: SystemCursorGuard,
    click_sound: ClickSoundPlayer,
    encoder: Option<ActiveEncoder>,
    audio: Option<WasapiAudioCapture>,
    audio_mix_buf: Vec<i16>,
    bar_buf: Vec<u32>,
    bar_h: u32,
    hwnd_mag: HWND,
    mag_buf: Vec<u32>,
    mag_visible: bool,
    hwnd_draw: HWND,
    draw_buf: Vec<u32>,
}

unsafe fn sync_draw_overlay(ctx: &RecCtx) {
    if ctx.hwnd_draw.is_null() {
        return;
    }
    let ex = GetWindowLongPtrW(ctx.hwnd_draw, GWL_EXSTYLE);
    let next_ex = if ctx.session.live_draw.enabled {
        ex & !(WS_EX_TRANSPARENT as isize)
    } else {
        ex | (WS_EX_TRANSPARENT as isize)
    };
    if next_ex != ex {
        SetWindowLongPtrW(ctx.hwnd_draw, GWL_EXSTYLE, next_ex);
    }
    InvalidateRect(ctx.hwnd_draw, ptr::null(), 0);
}

unsafe fn sync_bar_window_height(hwnd: HWND, ctx: &mut RecCtx) {
    let want_h = ctx.session.bar_height();
    if want_h != ctx.bar_h {
        ctx.bar_h = want_h;
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            0,
            0,
            REC_BAR_W as i32,
            want_h as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let rgn = CreateRoundRectRgn(0, 0, REC_BAR_W as i32 + 1, want_h as i32 + 1, 16, 16);
        if !rgn.is_null() && SetWindowRgn(hwnd, rgn, 1) == 0 {
            DeleteObject(rgn);
        }
    }
}

unsafe fn poll_mouse_state(ctx: &mut RecCtx, now_us: u64) {
    let mut pt: POINT = core::mem::zeroed();
    if GetCursorPos(&mut pt) != 0 {
        let mut btns = 0u8;
        if (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0 {
            btns |= MOUSE_BTN_LEFT;
        }
        if (GetAsyncKeyState(VK_RBUTTON as i32) as u16 & 0x8000) != 0 {
            btns |= MOUSE_BTN_RIGHT;
        }
        if (GetAsyncKeyState(VK_MBUTTON as i32) as u16 & 0x8000) != 0 {
            btns |= MOUSE_BTN_MIDDLE;
        }
        let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
        let newly = ctx.fx_rt.update(pt.x, pt.y, btns, ctrl, now_us);
        if newly != 0 && ctx.session.mouse_fx.click_sound {
            ctx.click_sound.play((newly & MOUSE_BTN_RIGHT) != 0);
        }
    }
}

unsafe fn update_live_magnifier(ctx: &mut RecCtx, frame_pixels: &[u32], fw: u32, fh: u32) {
    if ctx.hwnd_mag.is_null() {
        return;
    }
    let show = ctx.session.mouse_fx.magnifier
        && ctx.fx_rt.ctrl_held
        && ctx.fx_rt.cursor_valid
        && ctx.session.phase == RecordPhase::Recording;
    if show {
        let lx = ctx.fx_rt.cursor_x - ctx.region.x;
        let ly = ctx.fx_rt.cursor_y - ctx.region.y;
        if lx >= 0 && ly >= 0 && lx < fw as i32 && ly < fh as i32 {
            render_magnifier_standalone(frame_pixels, fw, fh, lx, ly, &mut ctx.mag_buf, MAG_SIZE);
            let half = (MAG_SIZE / 2) as i32;
            SetWindowPos(
                ctx.hwnd_mag,
                ptr::null_mut(),
                ctx.fx_rt.cursor_x - half,
                ctx.fx_rt.cursor_y - half,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            InvalidateRect(ctx.hwnd_mag, ptr::null(), 0);
            ctx.mag_visible = true;
            return;
        }
    }
    if ctx.mag_visible {
        ShowWindow(ctx.hwnd_mag, SW_HIDE);
        ctx.mag_visible = false;
    }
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
    // Always attach the AAC audio stream for MP4 so System Audio / Mic can be toggled ON/OFF
    // seamlessly at any point during recording without restarting the video.
    let enable_audio = want_fmt == RecordFormat::Mp4;
    let mut enc = ActiveEncoder::open(&ctx.base_no_ext, ctx.region, want_fmt, fps, enable_audio);
    let actual_fmt = enc.actual_format();
    ctx.session.format = actual_fmt;
    let now = monotonic_micros();
    ctx.session.start_recording(now, if actual_fmt == want_fmt { fps } else { 0 });
    sync_bar_window_height(hwnd, ctx);
    ctx.cursor_guard.sync(
        ctx.session.mouse_fx.large_cursor,
        ctx.session.mouse_fx.cursor_shape,
        ctx.session.mouse_fx.cursor_color(),
    );
    poll_mouse_state(ctx, now);
    if let Ok(mut first) = capture_bitblt(ctx.region) {
        render_mouse_effects_on_frame(
            &mut first.pixels,
            first.width,
            first.height,
            ctx.region.x,
            ctx.region.y,
            &ctx.session.mouse_fx,
            &ctx.fx_rt,
            now,
            true,
        );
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
    hwnd_mag: HWND,
    hwnd_draw: HWND,
}

impl Drop for RecWindowGuard {
    fn drop(&mut self) {
        // SAFETY: Always cleans up timers, all HWNDs, and registered window classes.
        unsafe {
            if !self.hwnd_bar.is_null() {
                KillTimer(self.hwnd_bar, TIMER_ID);
                DestroyWindow(self.hwnd_bar);
            }
            if !self.hwnd_draw.is_null() {
                DestroyWindow(self.hwnd_draw);
            }
            if !self.hwnd_mag.is_null() {
                DestroyWindow(self.hwnd_mag);
            }
            if !self.hwnd_border.is_null() {
                DestroyWindow(self.hwnd_border);
            }
            UnregisterClassW(BAR_CLASS_W.as_ptr(), self.hinstance);
            UnregisterClassW(DRAW_CLASS_W.as_ptr(), self.hinstance);
            UnregisterClassW(MAG_CLASS_W.as_ptr(), self.hinstance);
            UnregisterClassW(BORDER_CLASS_W.as_ptr(), self.hinstance);
        }
    }
}

unsafe extern "system" fn draw_wnd_proc(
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
            let w = ctx.region.w;
            let h = ctx.region.h;
            let need = (w as usize) * (h as usize);
            if ctx.draw_buf.len() >= need {
                // `0xFFFF_00FF` matches `KEY_MAGENTA` (`0x00FF_00FF` in COLORREF) -> transparent!
                ctx.draw_buf[..need].fill(0xFFFF_00FF);
                ctx.session
                    .live_draw
                    .render_preview_on_overlay(&mut ctx.draw_buf[..need], w, h);
            }
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() && ctx.draw_buf.len() >= need {
                let mut bmi: BITMAPINFO = core::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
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
                    w,
                    h,
                    0,
                    0,
                    0,
                    h,
                    ctx.draw_buf.as_ptr().cast::<c_void>(),
                    &bmi,
                    DIB_RGB_COLORS,
                );
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_SETCURSOR => {
            let hcur = LoadCursorW(ptr::null_mut(), IDC_CROSS);
            if !hcur.is_null() {
                SetCursor(hcur);
            }
            1
        }
        WM_LBUTTONDOWN => {
            if ctx.session.live_draw.enabled {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                SetCapture(hwnd);
                ctx.session.live_draw.begin_stroke(x, y);
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_MOUSEMOVE => {
            if ctx.session.live_draw.drawing {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                ctx.session.live_draw.update_stroke(x, y);
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            if ctx.session.live_draw.drawing {
                ctx.session.live_draw.end_stroke();
                ReleaseCapture();
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            if vk == b'Z' as u16 && ctrl {
                ctx.session.live_draw.undo();
                InvalidateRect(hwnd, ptr::null(), 0);
            } else if vk == b'C' as u16 {
                ctx.session.live_draw.clear();
                InvalidateRect(hwnd, ptr::null(), 0);
            } else if vk == VK_ESCAPE {
                ctx.session.live_draw.enabled = false;
                ctx.session.live_draw.end_stroke();
                sync_draw_overlay(ctx);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn mag_wnd_proc(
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
    let ctx = &*(ptr_val as *const RecCtx);
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let mut bmi: BITMAPINFO = core::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: MAG_SIZE as i32,
                    biHeight: -(MAG_SIZE as i32),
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
                    MAG_SIZE,
                    MAG_SIZE,
                    0,
                    0,
                    0,
                    MAG_SIZE,
                    ctx.mag_buf.as_ptr().cast::<c_void>(),
                    &bmi,
                    DIB_RGB_COLORS,
                );
                EndPaint(hwnd, &ps);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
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
            let cur_h = ctx.session.bar_height();
            render_rec_bar(&mut ctx.bar_buf, &ctx.session);
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let mut bmi: BITMAPINFO = core::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: REC_BAR_W as i32,
                    biHeight: -(cur_h as i32),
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
                    cur_h,
                    0,
                    0,
                    0,
                    cur_h,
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
            if ctx.session.hit_test_for(sx - wr.left, sy - wr.top) == RecBarHit::Drag {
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
            let hit = ctx.session.hit_test_for(x, y);
            if ctx.session.apply_fx_click(hit) {
                sync_bar_window_height(hwnd, ctx);
                sync_draw_overlay(ctx);
                if ctx.session.phase == RecordPhase::Recording
                    || ctx.session.phase == RecordPhase::Paused
                {
                    ctx.cursor_guard.sync(
                        ctx.session.mouse_fx.large_cursor,
                        ctx.session.mouse_fx.cursor_shape,
                        ctx.session.mouse_fx.cursor_color(),
                    );
                }
                if !ctx.session.mouse_fx.magnifier && ctx.mag_visible {
                    ShowWindow(ctx.hwnd_mag, SW_HIDE);
                    ctx.mag_visible = false;
                }
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            match hit {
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
                    ctx.session.toggle_system_audio();
                    if ctx.session.phase != RecordPhase::Idle
                        && ctx.encoder.as_ref().is_some_and(ActiveEncoder::has_audio_stream)
                    {
                        ctx.audio = if ctx.session.has_audio() {
                            WasapiAudioCapture::open(
                                ctx.session.capture_system_audio,
                                ctx.session.capture_mic,
                            )
                        } else {
                            None
                        };
                    }
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                RecBarHit::ToggleMic => {
                    ctx.session.toggle_mic();
                    if ctx.session.phase != RecordPhase::Idle
                        && ctx.encoder.as_ref().is_some_and(ActiveEncoder::has_audio_stream)
                    {
                        ctx.audio = if ctx.session.has_audio() {
                            WasapiAudioCapture::open(
                                ctx.session.capture_system_audio,
                                ctx.session.capture_mic,
                            )
                        } else {
                            None
                        };
                    }
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                RecBarHit::PauseResume => {
                    if ctx.session.phase == RecordPhase::Idle {
                        begin_recording(hwnd, ctx);
                    } else {
                        ctx.session.toggle_pause(monotonic_micros());
                        if let Some(ref mut a) = ctx.audio {
                            a.discard_all();
                        }
                        if ctx.session.phase == RecordPhase::Paused && ctx.mag_visible {
                            ShowWindow(ctx.hwnd_mag, SW_HIDE);
                            ctx.mag_visible = false;
                        }
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                RecBarHit::Stop => {
                    ctx.session.request_stop();
                    PostQuitMessage(0);
                }
                _ => {}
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
            poll_mouse_state(ctx, now);
            if ctx.session.tick(now) {
                if let Ok(mut frame) = capture_bitblt(ctx.region) {
                    update_live_magnifier(ctx, &frame.pixels, frame.width, frame.height);
                    ctx.session
                        .live_draw
                        .render_on_frame(&mut frame.pixels, frame.width, frame.height);
                    render_mouse_effects_on_frame(
                        &mut frame.pixels,
                        frame.width,
                        frame.height,
                        ctx.region.x,
                        ctx.region.y,
                        &ctx.session.mouse_fx,
                        &ctx.fx_rt,
                        now,
                        true,
                    );
                    let delay_cs = ctx.session.gif_delay_cs();
                    let elapsed_us = ctx.session.elapsed_us;
                    if let Some(ref mut enc) = ctx.encoder {
                        enc.push_frame(&frame.pixels, elapsed_us, delay_cs);
                    }
                }
                // Drain & mix WASAPI loopback + mic audio on the exact same monotonic timeline,
                // or emit matching silence frames while muted so the AAC track stays gapless.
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
                } else if ctx.encoder.as_ref().is_some_and(ActiveEncoder::has_audio_stream) {
                    let fps_div = ctx.session.target_fps.max(1);
                    let stereo_frames = (AUDIO_SAMPLE_RATE / fps_div).max(1) as usize;
                    ctx.audio_mix_buf.clear();
                    ctx.audio_mix_buf.resize(stereo_frames * 2, 0i16);
                    let pts = ctx
                        .session
                        .next_audio_pts_100ns(stereo_frames as u64, AUDIO_SAMPLE_RATE);
                    if let Some(ref mut enc) = ctx.encoder {
                        enc.push_audio(&ctx.audio_mix_buf, pts);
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
    // SAFETY: `ClickSoundPlayer::new` dynamically loads optional `winmm.dll`.
    let click_sound = unsafe { ClickSoundPlayer::new() };
    let mut ctx = RecCtx {
        region,
        base_no_ext: String::from(output_base_no_ext),
        req_fps: fps,
        session: RecordSessionState::idle(initial_format),
        fx_rt: MouseFxRuntime::new(),
        cursor_guard: SystemCursorGuard::new(),
        click_sound,
        encoder: None,
        audio: None,
        audio_mix_buf: Vec::with_capacity(9600),
        bar_buf: vec![0xFF18_1A1Fu32; (REC_BAR_W as usize) * (REC_BAR_MAX_H as usize)],
        bar_h: REC_BAR_H,
        hwnd_mag: ptr::null_mut(),
        mag_buf: vec![0xFF18_1A1Fu32; (MAG_SIZE as usize) * (MAG_SIZE as usize)],
        mag_visible: false,
        hwnd_draw: ptr::null_mut(),
        draw_buf: vec![0xFFFF_00FFu32; (region.w as usize) * (region.h as usize)],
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
        let wc_mag = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(mag_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: MAG_CLASS_W.as_ptr(),
        };
        let wc_draw = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(draw_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_CROSS),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: DRAW_CLASS_W.as_ptr(),
        };
        RegisterClassW(&wc_border);
        RegisterClassW(&wc_bar);
        RegisterClassW(&wc_mag);
        RegisterClassW(&wc_draw);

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

        let hwnd_mag = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            MAG_CLASS_W.as_ptr(),
            empty.as_ptr(),
            WS_POPUP,
            0,
            0,
            MAG_SIZE as i32,
            MAG_SIZE as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut RecCtx).cast::<c_void>(),
        );
        if !hwnd_mag.is_null() {
            let er = CreateEllipticRgn(0, 0, MAG_SIZE as i32 + 1, MAG_SIZE as i32 + 1);
            if !er.is_null() && SetWindowRgn(hwnd_mag, er, 0) == 0 {
                DeleteObject(er);
            }
            let _ = SetWindowDisplayAffinity(hwnd_mag, WDA_EXCLUDEFROMCAPTURE);
            ctx.hwnd_mag = hwnd_mag;
        }

        let hwnd_draw = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            DRAW_CLASS_W.as_ptr(),
            empty.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            region.x,
            region.y,
            region.w as i32,
            region.h as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut RecCtx).cast::<c_void>(),
        );
        if !hwnd_draw.is_null() {
            SetLayeredWindowAttributes(hwnd_draw, KEY_MAGENTA, 0, LWA_COLORKEY);
            let _ = SetWindowDisplayAffinity(hwnd_draw, WDA_EXCLUDEFROMCAPTURE);
            ShowWindow(hwnd_draw, SW_SHOWNOACTIVATE);
            ctx.hwnd_draw = hwnd_draw;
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
            hwnd_mag,
            hwnd_draw,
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

