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
    render_mouse_effects_on_frame, render_mouse_effects_overlay_premul, synthesize_click_wav_48k,
    CursorShape, MouseFxRuntime, MOUSE_BTN_LEFT, MOUSE_BTN_MIDDLE, MOUSE_BTN_RIGHT,
};
use shot_core::rec_ui::{
    align_even_rect, rec_bar_position, render_rec_bar, RecBarHit, RecordFormat, RecordInitOptions,
    RecordPhase, RecordSessionState, REC_BAR_H, REC_BAR_MAX_H, REC_BAR_W,
};
use shot_core::{err, CursorKind, KeyCode, Modifiers, Rect, ToolKind};
use windows_sys::Win32::Foundation::{
    FreeLibrary, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateEllipticRgn,
    CreateRoundRectRgn, CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, FillRect, GetDC,
    InvalidateRect, ReleaseDC, SelectObject, SetDIBitsToDevice, SetWindowRgn, AC_SRC_ALPHA,
    AC_SRC_OVER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryA};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, SetFocus, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_ESCAPE, VK_LBUTTON, VK_LEFT, VK_MBUTTON, VK_RBUTTON, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW, SetCursor,
    SetLayeredWindowAttributes, SetSystemCursor, SetTimer, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    UnregisterClassW, UpdateLayeredWindow, CREATESTRUCTW, GWLP_USERDATA, HWND_TOPMOST, ICONINFO,
    IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE,
    IDC_SIZEWE, LWA_ALPHA, LWA_COLORKEY, MSG, OCR_HAND, OCR_NORMAL,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_SETCURSORS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WM_CHAR, WM_CLOSE, WM_ERASEBKGND,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE,
    WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

use super::audio::{WasapiAudioCapture, AUDIO_SAMPLE_RATE};
use super::capture::{capture_bitblt_with_cursor, GdiRegionCapturer};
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
const CATCHER_CLASS_W: &[u16] = &[
    b'R' as u16, b'S' as u16, b'R' as u16, b'e' as u16, b'c' as u16, b'C' as u16, b't' as u16,
    b'c' as u16, 0,
];

use super::{border_wnd_proc, BORDER_PX, KEY_MAGENTA};
const MAG_SIZE: u32 = 144;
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
        let mut pixels = [0u32; (CUR_SZ * CUR_SZ) as usize];
        render_large_cursor_rgba(&mut pixels, CUR_SZ, shape, color);

        let bmi = super::top_down_bmi(CUR_SZ, CUR_SZ);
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

/// RAII cache for custom 32×32 SDF drawing-tool `HCURSOR`s on `hwnd_catcher` (Pencil, Marker,
/// Blur Brush, Eraser), matching Screenshot mode's visual cursors and overriding Large Cursor FX.
struct ToolCursorCache {
    hcur: windows_sys::Win32::UI::WindowsAndMessaging::HCURSOR,
    tool: ToolKind,
    color: u32,
}

impl ToolCursorCache {
    const fn new() -> Self {
        Self {
            hcur: ptr::null_mut(),
            tool: ToolKind::Select,
            color: 0,
        }
    }

    unsafe fn get_or_build(
        &mut self,
        tool: ToolKind,
        color: u32,
    ) -> windows_sys::Win32::UI::WindowsAndMessaging::HCURSOR {
        let needs_custom = matches!(
            tool,
            ToolKind::Pencil | ToolKind::Marker | ToolKind::Blur | ToolKind::Eraser
        );
        if !needs_custom {
            return ptr::null_mut();
        }
        if !self.hcur.is_null() && self.tool == tool && self.color == color {
            return self.hcur;
        }
        if !self.hcur.is_null() {
            DestroyIcon(self.hcur);
            self.hcur = ptr::null_mut();
        }
        const SZ: u32 = 32;
        let mut pixels = [0u32; (SZ * SZ) as usize];
        let band = Rect::new(0, 0, SZ, SZ);
        let col = color | 0xFF00_0000;
        let (hx, hy) = (4u32, 27u32);
        let cx = hx as f32 + 0.5;
        let cy = hy as f32 + 0.5;
        let segs = |buf: &mut [u32], list: &[[i8; 4]], fg: u32| {
            for &[x0, y0, x1, y1] in list {
                shot_core::raster::draw_capsule_aa(
                    buf,
                    band,
                    cx + x0 as f32,
                    cy + y0 as f32,
                    cx + x1 as f32,
                    cy + y1 as f32,
                    1.35,
                    0xB000_0000,
                );
                shot_core::raster::draw_capsule_aa(
                    buf,
                    band,
                    cx + x0 as f32,
                    cy + y0 as f32,
                    cx + x1 as f32,
                    cy + y1 as f32,
                    0.85,
                    fg,
                );
            }
        };
        match tool {
            ToolKind::Pencil => {
                const BODY: [[i8; 4]; 4] = [
                    [2, -6, 14, -18],
                    [6, -2, 18, -14],
                    [14, -18, 18, -14],
                    [2, -6, 6, -2],
                ];
                const NIB: [[i8; 4]; 2] = [[0, 0, 2, -6], [0, 0, 6, -2]];
                segs(&mut pixels, &BODY, 0xFFFF_FFFF);
                segs(&mut pixels, &NIB, col);
            }
            ToolKind::Marker => {
                shot_core::raster::draw_circle_fill_aa(
                    &mut pixels,
                    band,
                    cx,
                    cy,
                    4.0,
                    (col & 0x00FF_FFFF) | 0x6600_0000,
                );
                const BODY: [[i8; 4]; 4] = [
                    [3, -8, 13, -18],
                    [8, -3, 18, -13],
                    [13, -18, 18, -13],
                    [3, -8, 8, -3],
                ];
                const TIP: [[i8; 4]; 3] = [[3, -8, 0, -2], [0, -2, 4, 0], [4, 0, 8, -3]];
                segs(&mut pixels, &BODY, 0xFFFF_FFFF);
                segs(&mut pixels, &TIP, col);
            }
            ToolKind::Blur => {
                shot_core::raster::draw_circle_fill_aa(&mut pixels, band, cx, cy, 4.2, 0x55FF_FFFF);
                shot_core::raster::draw_circle_ring_aa(&mut pixels, band, cx, cy, 4.2, 0.8, 0xFFFF_FFFF);
                const BODY: [[i8; 4]; 4] = [
                    [3, -8, 13, -18],
                    [8, -3, 18, -13],
                    [13, -18, 18, -13],
                    [3, -8, 8, -3],
                ];
                const TIP: [[i8; 4]; 3] = [[3, -8, 0, -2], [0, -2, 4, 0], [4, 0, 8, -3]];
                segs(&mut pixels, &BODY, 0xFFFF_FFFF);
                segs(&mut pixels, &TIP, 0xFF38_BDF8);
            }
            ToolKind::Eraser => {
                shot_core::raster::draw_circle_ring_aa(&mut pixels, band, cx, cy, 4.2, 0.85, 0xFFEF_4444);
                const SLEEVE: [[i8; 4]; 3] = [[5, -10, 11, -16], [11, -16, 17, -10], [17, -10, 11, -4]];
                const TIP: [[i8; 4]; 4] = [
                    [1, -6, 5, -10],
                    [11, -4, 7, 0],
                    [1, -6, 7, 0],
                    [5, -10, 11, -4],
                ];
                segs(&mut pixels, &SLEEVE, 0xFFFF_FFFF);
                segs(&mut pixels, &TIP, 0xFFF4_72B6);
            }
            _ => return ptr::null_mut(),
        }

        let bmi = super::top_down_bmi(SZ, SZ);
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
            return ptr::null_mut();
        }
        ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());
        let mask_zeros = [0u8; (SZ as usize / 8) * (SZ as usize)];
        let hbm_mask = CreateBitmap(SZ as i32, SZ as i32, 1, 1, mask_zeros.as_ptr().cast::<c_void>());
        if hbm_mask.is_null() {
            DeleteObject(hbm_color);
            return ptr::null_mut();
        }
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
        self.hcur = hcur;
        self.tool = tool;
        self.color = color;
        hcur
    }
}

impl Drop for ToolCursorCache {
    fn drop(&mut self) {
        if !self.hcur.is_null() {
            // SAFETY: Destroys cached custom HCURSOR on recording exit.
            unsafe {
                DestroyIcon(self.hcur);
            }
            self.hcur = ptr::null_mut();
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
        let winmm = LoadLibraryA(c"winmm.dll".as_ptr().cast());
        let play_sound = if !winmm.is_null() {
            GetProcAddress(winmm, c"PlaySoundA".as_ptr().cast())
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
    tool_cursor: ToolCursorCache,
    click_sound: ClickSoundPlayer,
    capturer: Option<GdiRegionCapturer>,
    encoder: Option<ActiveEncoder>,
    audio: Option<WasapiAudioCapture>,
    audio_mix_buf: Vec<i16>,
    bar_buf: Vec<u32>,
    bar_h: u32,
    hwnd_bar: HWND,
    hwnd_mag: HWND,
    mag_buf: Vec<u32>,
    mag_visible: bool,
    hwnd_draw: HWND,
    hwnd_catcher: HWND,
    draw_dc: HDC,
    draw_bmp: HBITMAP,
    draw_old_bmp: HGDIOBJ,
    draw_bits: *mut u32,
    overlay_has_content: bool,
    pending_high_surrogate: Option<u16>,
    last_hover_pos: (i32, i32),
}

/// Rasterizes any pending live-draw Text annotation via Windows GDI (`Segoe UI` / Vietnamese).
fn sync_live_draw_text(ctx: &mut RecCtx) {
    if let Some(tid) = ctx.session.live_draw.text_needs_raster.take() {
        if let Some(entry) = ctx.session.live_draw.store.text_entry_mut(tid) {
            super::text::rasterize_text_entry(entry);
        }
    }
}

/// Presents live per-pixel alpha mouse effects (spotlight, click ripples, mouse HUD) + live
/// annotations onto `hwnd_draw` via `UpdateLayeredWindow` (`ULW_ALPHA`, `WDA_EXCLUDEFROMCAPTURE`).
unsafe fn present_draw_overlay(ctx: &mut RecCtx, now_us: u64) {
    sync_live_draw_text(ctx);
    if ctx.hwnd_draw.is_null() || ctx.draw_dc.is_null() || ctx.draw_bits.is_null() {
        return;
    }
    let has_fx = ctx.session.phase == RecordPhase::Recording
        && (ctx.session.mouse_fx.spotlight
            || ctx.session.mouse_fx.click_ripple
            || ctx.session.mouse_fx.mouse_hud);
    let has_strokes = !ctx.session.live_draw.store.is_empty()
        || ctx.session.live_draw.popup_color_pos.is_some();
    if !has_fx && !has_strokes && !ctx.overlay_has_content {
        return;
    }

    let w = ctx.region.w;
    let h = ctx.region.h;
    let need = (w as usize) * (h as usize);
    let buf = core::slice::from_raw_parts_mut(ctx.draw_bits, need);
    buf.fill(0x0000_0000);

    if has_strokes {
        let bg_fallback;
        let bg_slice: Option<&[u32]> = if ctx.session.live_draw.has_privacy_filters() {
            if let Some(ref mut cap) = ctx.capturer {
                cap.capture_slice(false, false).ok().map(|s| &*s)
            } else {
                bg_fallback = capture_bitblt_with_cursor(ctx.region, false).ok();
                bg_fallback.as_ref().map(|f| &f.pixels[..])
            }
        } else {
            None
        };
        ctx.session
            .live_draw
            .render_preview_on_overlay_with_bg(buf, w, h, bg_slice);
        // Convert straight-ARGB annotations & blur edges to premultiplied ARGB for `ULW_ALPHA`.
        for px in buf.iter_mut() {
            let p = *px;
            let a = p >> 24;
            if a == 0 {
                *px = 0;
            } else if a < 255 {
                let r = (((p >> 16) & 0xFF) * a + 127) / 255;
                let g = (((p >> 8) & 0xFF) * a + 127) / 255;
                let b = ((p & 0xFF) * a + 127) / 255;
                *px = (a << 24) | (r << 16) | (g << 8) | b;
            }
        }
    }
    if has_fx {
        render_mouse_effects_overlay_premul(
            buf,
            w,
            h,
            ctx.region.x,
            ctx.region.y,
            &ctx.session.mouse_fx,
            &ctx.fx_rt,
            now_us,
        );
    }

    let screen_dc = GetDC(ptr::null_mut());
    if !screen_dc.is_null() {
        let pt_dst = POINT {
            x: ctx.region.x,
            y: ctx.region.y,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let sz = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            ctx.hwnd_draw,
            screen_dc,
            &pt_dst,
            &sz,
            ctx.draw_dc,
            &pt_src,
            0,
            &blend,
            ULW_ALPHA,
        );
        ReleaseDC(ptr::null_mut(), screen_dc);
    }
    ctx.overlay_has_content = has_fx || has_strokes;
}

unsafe fn sync_draw_overlay(ctx: &mut RecCtx) {
    // Toggle the invisible `LWA_ALPHA=1` input catcher window over `region` while Live Draw is ON,
    // keeping `hwnd_bar` above it in Z-order, and immediately refresh the per-pixel alpha overlay.
    if !ctx.hwnd_catcher.is_null() {
        if ctx.session.live_draw.enabled {
            ShowWindow(ctx.hwnd_catcher, SW_SHOWNOACTIVATE);
            if !ctx.hwnd_bar.is_null() {
                SetWindowPos(
                    ctx.hwnd_bar,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        } else {
            ShowWindow(ctx.hwnd_catcher, SW_HIDE);
        }
    }
    present_draw_overlay(ctx, monotonic_micros());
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
                HWND_TOPMOST,
                ctx.fx_rt.cursor_x - half,
                ctx.fx_rt.cursor_y - half,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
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
    let eff_large = ctx.session.effective_large_cursor();
    ctx.cursor_guard.sync(
        eff_large,
        ctx.session.mouse_fx.cursor_shape,
        ctx.session.mouse_fx.cursor_color(),
    );
    poll_mouse_state(ctx, now);
    if let Ok(mut first) = capture_bitblt_with_cursor(ctx.region, !eff_large) {
        ctx.session
            .live_draw
            .render_on_frame(&mut first.pixels, first.width, first.height);
        let mut eff_fx = ctx.session.mouse_fx;
        eff_fx.large_cursor = eff_large;
        render_mouse_effects_on_frame(
            &mut first.pixels,
            first.width,
            first.height,
            ctx.region.x,
            ctx.region.y,
            &eff_fx,
            &mut ctx.fx_rt,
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
    hwnd_catcher: HWND,
    draw_dc: HDC,
    draw_bmp: HBITMAP,
    draw_old_bmp: HGDIOBJ,
}

impl Drop for RecWindowGuard {
    fn drop(&mut self) {
        // SAFETY: Always cleans up timers, GDI DIBSection, all HWNDs, and window classes.
        unsafe {
            if !self.hwnd_bar.is_null() {
                KillTimer(self.hwnd_bar, TIMER_ID);
                DestroyWindow(self.hwnd_bar);
            }
            if !self.hwnd_catcher.is_null() {
                DestroyWindow(self.hwnd_catcher);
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
            if !self.draw_dc.is_null() {
                if !self.draw_old_bmp.is_null() {
                    SelectObject(self.draw_dc, self.draw_old_bmp);
                }
                DeleteDC(self.draw_dc);
            }
            if !self.draw_bmp.is_null() {
                DeleteObject(self.draw_bmp);
            }
            UnregisterClassW(BAR_CLASS_W.as_ptr(), self.hinstance);
            UnregisterClassW(CATCHER_CLASS_W.as_ptr(), self.hinstance);
            UnregisterClassW(DRAW_CLASS_W.as_ptr(), self.hinstance);
            UnregisterClassW(MAG_CLASS_W.as_ptr(), self.hinstance);
            UnregisterClassW(BORDER_CLASS_W.as_ptr(), self.hinstance);
        }
    }
}

unsafe extern "system" fn catcher_wnd_proc(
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
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let rc = RECT {
                    left: 0,
                    top: 0,
                    right: ctx.region.w as i32,
                    bottom: ctx.region.h as i32,
                };
                let br = CreateSolidBrush(0);
                FillRect(hdc, &rc, br);
                DeleteObject(br);
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_SETCURSOR => {
            if ctx.session.live_draw.popup_color_pos.is_some() {
                let hcur = LoadCursorW(ptr::null_mut(), IDC_ARROW);
                if !hcur.is_null() {
                    SetCursor(hcur);
                }
            } else {
                let (hx, hy) = ctx.last_hover_pos;
                let kind = ctx.session.live_draw.cursor_kind_at(hx, hy);
                match kind {
                    CursorKind::Pencil | CursorKind::Highlighter | CursorKind::Eraser => {
                        let tool = ctx.session.live_draw.tool;
                        let col = ctx.session.live_draw.tool_styles.color(tool);
                        let custom = ctx.tool_cursor.get_or_build(tool, col);
                        if !custom.is_null() {
                            SetCursor(custom);
                        } else {
                            let hcur = LoadCursorW(ptr::null_mut(), IDC_CROSS);
                            if !hcur.is_null() {
                                SetCursor(hcur);
                            }
                        }
                    }
                    _ => {
                        let idc = match kind {
                            CursorKind::Hand => IDC_HAND,
                            CursorKind::Move => IDC_SIZEALL,
                            CursorKind::SizeNwSe => IDC_SIZENWSE,
                            CursorKind::SizeNeSw => IDC_SIZENESW,
                            CursorKind::SizeNs => IDC_SIZENS,
                            CursorKind::SizeEw => IDC_SIZEWE,
                            CursorKind::IBeam => IDC_IBEAM,
                            CursorKind::Crosshair => IDC_CROSS,
                            _ => IDC_ARROW,
                        };
                        let hcur = LoadCursorW(ptr::null_mut(), idc);
                        if !hcur.is_null() {
                            SetCursor(hcur);
                        }
                    }
                }
            }
            1
        }
        WM_RBUTTONDOWN => {
            if ctx.session.live_draw.enabled {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                SetFocus(hwnd);
                if ctx
                    .session
                    .live_draw
                    .handle_right_click(x, y, ctx.region.w, ctx.region.h)
                {
                    if !ctx.hwnd_bar.is_null() {
                        sync_bar_window_height(ctx.hwnd_bar, ctx);
                        InvalidateRect(ctx.hwnd_bar, ptr::null(), 0);
                    }
                    present_draw_overlay(ctx, monotonic_micros());
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            if ctx.session.live_draw.enabled {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                SetFocus(hwnd);
                if ctx.session.live_draw.handle_popup_color_down(x, y) {
                    if ctx.session.live_draw.color_drag
                        != shot_core::rec_ui::LiveColorDrag::None
                    {
                        SetCapture(hwnd);
                    }
                    if !ctx.hwnd_bar.is_null() {
                        InvalidateRect(ctx.hwnd_bar, ptr::null(), 0);
                    }
                    present_draw_overlay(ctx, monotonic_micros());
                    return 0;
                }
                ctx.session
                    .live_draw
                    .begin_stroke_in(x, y, ctx.region.w, ctx.region.h);
                if ctx.session.live_draw.drawing {
                    SetCapture(hwnd);
                }
                if !ctx.hwnd_bar.is_null() {
                    sync_bar_window_height(ctx.hwnd_bar, ctx);
                    InvalidateRect(ctx.hwnd_bar, ptr::null(), 0);
                }
                present_draw_overlay(ctx, monotonic_micros());
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            ctx.session.live_draw.handle_mouse_wheel(delta);
            present_draw_overlay(ctx, monotonic_micros());
            0
        }
        WM_CHAR => {
            if ctx.session.live_draw.can_accept_text_input() {
                let code = wparam as u16;
                if let Some(ch) = super::decode_utf16_char(code, &mut ctx.pending_high_surrogate) {
                    if ch >= '\u{20}' {
                        let mut utf8 = [0u8; 4];
                        let s = ch.encode_utf8(&mut utf8);
                        ctx.session.live_draw.handle_text_input(s);
                        present_draw_overlay(ctx, monotonic_micros());
                    }
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            ctx.last_hover_pos = (x, y);
            if ctx.session.live_draw.handle_popup_color_drag(x, y) {
                if !ctx.hwnd_bar.is_null() {
                    InvalidateRect(ctx.hwnd_bar, ptr::null(), 0);
                }
                present_draw_overlay(ctx, monotonic_micros());
            } else if ctx.session.live_draw.drawing {
                let shift = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
                let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
                ctx.session.live_draw.update_stroke_with_mods(
                    x,
                    y,
                    Modifiers { shift, ctrl },
                    ctx.region.w,
                    ctx.region.h,
                );
                present_draw_overlay(ctx, monotonic_micros());
            }
            0
        }
        WM_LBUTTONUP => {
            if ctx.session.live_draw.color_drag != shot_core::rec_ui::LiveColorDrag::None {
                ctx.session.end_color_picker_drag();
                ReleaseCapture();
            } else if ctx.session.live_draw.drawing {
                ctx.session.live_draw.end_stroke();
                ReleaseCapture();
                present_draw_overlay(ctx, monotonic_micros());
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            let shift = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            if ctx.session.live_draw.editing_text_id.is_some() {
                if vk == VK_ESCAPE || vk == VK_RETURN {
                    ctx.session.live_draw.finish_text_edit();
                    present_draw_overlay(ctx, monotonic_micros());
                } else if vk == VK_BACK {
                    ctx.session.live_draw.handle_backspace();
                    present_draw_overlay(ctx, monotonic_micros());
                } else if vk == VK_TAB {
                    ctx.session.live_draw.cycle_text_font();
                    present_draw_overlay(ctx, monotonic_micros());
                } else if ctrl && vk == b'B' as u16 {
                    ctx.session.live_draw.toggle_text_bold();
                    present_draw_overlay(ctx, monotonic_micros());
                } else if ctrl && vk == b'I' as u16 {
                    ctx.session.live_draw.toggle_text_italic();
                    present_draw_overlay(ctx, monotonic_micros());
                } else if vk == VK_LEFT || vk == VK_RIGHT || vk == VK_UP || vk == VK_DOWN {
                    let step = if shift { 10 } else { 2 };
                    let (dx, dy) = match vk {
                        VK_LEFT => (-step, 0),
                        VK_RIGHT => (step, 0),
                        VK_UP => (0, -step),
                        _ => (0, step),
                    };
                    ctx.session
                        .live_draw
                        .canvas
                        .nudge_editing_text(dx, dy, ctx.region.w, ctx.region.h);
                    present_draw_overlay(ctx, monotonic_micros());
                }
                return 0;
            }
            if vk == b'Z' as u16 && ctrl && shift {
                ctx.session.live_draw.redo();
                present_draw_overlay(ctx, monotonic_micros());
            } else if vk == b'Z' as u16 && ctrl {
                ctx.session.live_draw.undo();
                present_draw_overlay(ctx, monotonic_micros());
            } else if (vk == VK_DELETE || vk == VK_BACK) && ctx.session.live_draw.selected_ann.is_some() {
                ctx.session.live_draw.delete_selected();
                present_draw_overlay(ctx, monotonic_micros());
            } else if vk == b'R' as u16 && !ctrl && ctx.session.live_draw.selected_ann.is_some() {
                ctx.session.live_draw.rotate_selected(shift);
                present_draw_overlay(ctx, monotonic_micros());
            } else if vk == VK_RETURN && ctx.session.live_draw.selected_ann.is_some() {
                ctx.session.live_draw.edit_selected_text();
                present_draw_overlay(ctx, monotonic_micros());
            } else if !ctrl
                && vk <= 0x7F
                && KeyCode::from_ascii(vk as u8).is_some_and(|kc| {
                    ctx.session
                        .live_draw
                        .apply_tool_shortcut(kc, Modifiers { shift, ctrl })
                })
            {
                if ctx.session.phase == RecordPhase::Recording
                    || ctx.session.phase == RecordPhase::Paused
                {
                    ctx.cursor_guard.sync(
                        ctx.session.effective_large_cursor(),
                        ctx.session.mouse_fx.cursor_shape,
                        ctx.session.mouse_fx.cursor_color(),
                    );
                }
                if !ctx.hwnd_bar.is_null() {
                    InvalidateRect(ctx.hwnd_bar, ptr::null(), 0);
                }
                present_draw_overlay(ctx, monotonic_micros());
            } else if vk == VK_ESCAPE {
                if ctx.session.live_draw.close_popup_color()
                    || ctx.session.live_draw.selected_ann.take().is_some()
                {
                    present_draw_overlay(ctx, monotonic_micros());
                } else if ctx.session.live_draw.tool != ToolKind::Select {
                    ctx.session.live_draw.set_tool(ToolKind::Select);
                    if ctx.session.phase == RecordPhase::Recording
                        || ctx.session.phase == RecordPhase::Paused
                    {
                        ctx.cursor_guard.sync(
                            ctx.session.effective_large_cursor(),
                            ctx.session.mouse_fx.cursor_shape,
                            ctx.session.mouse_fx.cursor_color(),
                        );
                    }
                    if !ctx.hwnd_bar.is_null() {
                        InvalidateRect(ctx.hwnd_bar, ptr::null(), 0);
                    }
                    present_draw_overlay(ctx, monotonic_micros());
                } else {
                    ctx.session.live_draw.enabled = false;
                    ctx.session.live_draw.end_stroke();
                    ctx.session.live_draw.finish_text_edit();
                    sync_draw_overlay(ctx);
                    if !ctx.hwnd_bar.is_null() {
                        sync_bar_window_height(ctx.hwnd_bar, ctx);
                        InvalidateRect(ctx.hwnd_bar, ptr::null(), 0);
                    }
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn draw_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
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
                let bmi = super::top_down_bmi(MAG_SIZE, MAG_SIZE);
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
                let bmi = super::top_down_bmi(REC_BAR_W, cur_h);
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
            if ctx.session.handle_color_picker_drag(x, y) {
                present_draw_overlay(ctx, monotonic_micros());
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            if ctx.session.handle_mouse_move(x, y) {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            if ctx.session.live_draw.color_drag != shot_core::rec_ui::LiveColorDrag::None {
                ctx.session.end_color_picker_drag();
                ReleaseCapture();
            }
            0
        }
        WM_RBUTTONDOWN => {
            if ctx.session.live_draw.enabled {
                ctx.session.live_draw.color_picker_open =
                    !ctx.session.live_draw.color_picker_open;
                ctx.session.live_draw.popup_color_pos = None;
                ctx.session.live_draw.color_drag = shot_core::rec_ui::LiveColorDrag::None;
                sync_bar_window_height(hwnd, ctx);
                present_draw_overlay(ctx, monotonic_micros());
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if ctx.session.handle_color_picker_down(x, y) {
                if ctx.session.live_draw.color_drag != shot_core::rec_ui::LiveColorDrag::None {
                    SetCapture(hwnd);
                }
                sync_bar_window_height(hwnd, ctx);
                present_draw_overlay(ctx, monotonic_micros());
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            let hit = ctx.session.hit_test_for(x, y);
            if ctx.session.apply_fx_click(hit) {
                sync_bar_window_height(hwnd, ctx);
                sync_draw_overlay(ctx);
                if ctx.session.phase == RecordPhase::Recording
                    || ctx.session.phase == RecordPhase::Paused
                {
                    let eff_large = ctx.session.effective_large_cursor();
                    ctx.cursor_guard.sync(
                        eff_large,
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
                        present_draw_overlay(ctx, monotonic_micros());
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
            present_draw_overlay(ctx, now);
            if ctx.session.tick(now) {
                let eff_large = ctx.session.effective_large_cursor();
                let want_cursor = !eff_large;
                let need_alpha = !ctx.session.live_draw.store.is_empty()
                    || ctx.session.mouse_fx.any_enabled();
                let mut cap_opt = ctx.capturer.take();
                let mut fallback_frame;
                let pixels_opt: Option<&mut [u32]> = if let Some(ref mut cap) = cap_opt {
                    cap.capture_slice(want_cursor, need_alpha).ok()
                } else {
                    fallback_frame = capture_bitblt_with_cursor(ctx.region, want_cursor).ok();
                    fallback_frame.as_mut().map(|f| &mut f.pixels[..])
                };
                if let Some(pixels) = pixels_opt {
                    let rw = ctx.region.w;
                    let rh = ctx.region.h;
                    update_live_magnifier(ctx, pixels, rw, rh);
                    ctx.session.live_draw.render_on_frame(pixels, rw, rh);
                    let mut eff_fx = ctx.session.mouse_fx;
                    eff_fx.large_cursor = eff_large;
                    render_mouse_effects_on_frame(
                        pixels,
                        rw,
                        rh,
                        ctx.region.x,
                        ctx.region.y,
                        &eff_fx,
                        &mut ctx.fx_rt,
                        now,
                        true,
                    );
                    let delay_cs = ctx.session.gif_delay_cs();
                    let elapsed_us = ctx.session.elapsed_us;
                    if let Some(ref mut enc) = ctx.encoder {
                        enc.push_frame(pixels, elapsed_us, delay_cs);
                    }
                }
                ctx.capturer = cap_opt;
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
    init: &RecordInitOptions,
) -> Result<Option<String>, i32> {
    // Enforce even width & height (`w & !1`, `h & !1`) for H.264 / NV12 compatibility.
    let region = align_even_rect(region).ok_or(err::ERR_INVALID_ARG)?;
    if region.w > u16::MAX as u32 || region.h > u16::MAX as u32 {
        return Err(err::ERR_INVALID_ARG);
    }

    // Start in `Idle` (Ready) so the user can choose `MP4`/`GIF` and audio before starting capture.
    // SAFETY: `ClickSoundPlayer::new` dynamically loads optional `winmm.dll`.
    let click_sound = unsafe { ClickSoundPlayer::new() };
    let session = RecordSessionState::from_init(init);
    let mut ctx = RecCtx {
        region,
        base_no_ext: String::from(output_base_no_ext),
        req_fps: init.fps.clamp(5, 60),
        session,
        fx_rt: MouseFxRuntime::new(),
        cursor_guard: SystemCursorGuard::new(),
        tool_cursor: ToolCursorCache::new(),
        click_sound,
        capturer: GdiRegionCapturer::new(region).ok(),
        encoder: None,
        audio: None,
        audio_mix_buf: Vec::with_capacity(9600),
        bar_buf: vec![0xFF18_1A1Fu32; (REC_BAR_W as usize) * (REC_BAR_MAX_H as usize)],
        bar_h: REC_BAR_H,
        hwnd_bar: ptr::null_mut(),
        hwnd_mag: ptr::null_mut(),
        mag_buf: vec![0xFF18_1A1Fu32; (MAG_SIZE as usize) * (MAG_SIZE as usize)],
        mag_visible: false,
        hwnd_draw: ptr::null_mut(),
        hwnd_catcher: ptr::null_mut(),
        draw_dc: ptr::null_mut(),
        draw_bmp: ptr::null_mut(),
        draw_old_bmp: ptr::null_mut(),
        draw_bits: ptr::null_mut(),
        overlay_has_content: false,
        pending_high_surrogate: None,
        last_hover_pos: (-1, -1),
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
        let wc_catcher = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(catcher_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_CROSS),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: CATCHER_CLASS_W.as_ptr(),
        };
        RegisterClassW(&wc_border);
        RegisterClassW(&wc_bar);
        RegisterClassW(&wc_mag);
        RegisterClassW(&wc_draw);
        RegisterClassW(&wc_catcher);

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
            SetLayeredWindowAttributes(hwnd_mag, 0, 255, LWA_ALPHA);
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
            let _ = SetWindowDisplayAffinity(hwnd_draw, WDA_EXCLUDEFROMCAPTURE);
            ShowWindow(hwnd_draw, SW_SHOWNOACTIVATE);
            ctx.hwnd_draw = hwnd_draw;
            // Create a reusable 32-bit top-down DIBSection for `UpdateLayeredWindow(ULW_ALPHA)`.
            let screen_dc = GetDC(ptr::null_mut());
            if !screen_dc.is_null() {
                let ddc = CreateCompatibleDC(screen_dc);
                if !ddc.is_null() {
                    let bmi = super::top_down_bmi(region.w, region.h);
                    let mut bits: *mut c_void = ptr::null_mut();
                    let dbmp = CreateDIBSection(
                        ddc,
                        &bmi,
                        DIB_RGB_COLORS,
                        &mut bits,
                        ptr::null_mut(),
                        0,
                    );
                    if !dbmp.is_null() && !bits.is_null() {
                        let old = SelectObject(ddc, dbmp);
                        ctx.draw_dc = ddc;
                        ctx.draw_bmp = dbmp;
                        ctx.draw_old_bmp = old;
                        ctx.draw_bits = bits.cast::<u32>();
                    } else {
                        if !dbmp.is_null() {
                            DeleteObject(dbmp);
                        }
                        DeleteDC(ddc);
                    }
                }
                ReleaseDC(ptr::null_mut(), screen_dc);
            }
        }

        // Invisible `LWA_ALPHA=1` click-catcher shown ONLY while Live Draw is enabled.
        let hwnd_catcher = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            CATCHER_CLASS_W.as_ptr(),
            empty.as_ptr(),
            WS_POPUP,
            region.x,
            region.y,
            region.w as i32,
            region.h as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut RecCtx).cast::<c_void>(),
        );
        if !hwnd_catcher.is_null() {
            SetLayeredWindowAttributes(hwnd_catcher, 0, 1, LWA_ALPHA);
            let _ = SetWindowDisplayAffinity(hwnd_catcher, WDA_EXCLUDEFROMCAPTURE);
            ctx.hwnd_catcher = hwnd_catcher;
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
        ctx.hwnd_bar = hwnd_bar;

        let _guard = RecWindowGuard {
            hinstance,
            hwnd_border,
            hwnd_bar,
            hwnd_mag,
            hwnd_draw,
            hwnd_catcher,
            draw_dc: ctx.draw_dc,
            draw_bmp: ctx.draw_bmp,
            draw_old_bmp: ctx.draw_old_bmp,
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

