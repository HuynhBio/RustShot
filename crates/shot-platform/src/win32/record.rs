//! Windows Click-Through Recording Frame + Floating Mini Control Bar + Built-in GIF Recorder.
//!
//! Milestone 1A:
//! - Draws a 2px `#EA580C` border strictly OUTSIDE `region` using `WS_EX_LAYERED | WS_EX_TRANSPARENT`
//!   so clicks pass through normally and the border never appears in the recorded GIF.
//! - Renders the `212×34` Mini Control Bar outside the capture bounds (`MM:SS`, `GIF/MP4`, Pause, Stop).
//! - Event-driven `GetMessageW` + `SetTimer` capture loop feeding `shot_core::gif::GifEncoder`.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::gif::GifEncoder;
use shot_core::rec_ui::{
    rec_bar_position, render_rec_bar, RecBarHit, RecordFormat, RecordPhase, RecordSessionState,
    REC_BAR_H, REC_BAR_W,
};
use shot_core::{err, Rect};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
    InvalidateRect, SetDIBitsToDevice, SetWindowRgn, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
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

use super::capture::capture_bitblt;
use super::io::{monotonic_micros, write_file_bytes};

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

struct RecCtx {
    region: Rect,
    session: RecordSessionState,
    gif: GifEncoder,
    bar_buf: Vec<u32>,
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
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                RecBarHit::PauseResume => {
                    ctx.session.toggle_pause(monotonic_micros());
                    InvalidateRect(hwnd, ptr::null(), 0);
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
            if ctx.session.tick(now) {
                if let Ok(frame) = capture_bitblt(ctx.region) {
                    let delay_cs = ctx.session.gif_delay_cs();
                    ctx.gif.push_frame_bgra(&frame.pixels, delay_cs);
                }
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_KEYDOWN => {
            if (wparam as u16) == VK_ESCAPE {
                ctx.session.request_stop();
                PostQuitMessage(0);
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

/// Runs the click-through recording border + Mini Control Bar and writes a `.gif` file on Stop.
pub fn run_recording_session(region: Rect, output_path: &str, fps: u32) -> Result<bool, i32> {
    if region.is_empty() || region.w > u16::MAX as u32 || region.h > u16::MAX as u32 {
        return Err(err::ERR_INVALID_ARG);
    }

    let now = monotonic_micros();
    let mut ctx = RecCtx {
        region,
        session: RecordSessionState::new(RecordFormat::Gif, fps, now, 0),
        gif: GifEncoder::new(region.w as u16, region.h as u16),
        bar_buf: vec![0xFF18_1A1Fu32; (REC_BAR_W as usize) * (REC_BAR_H as usize)],
    };

    // Capture initial frame immediately so even a very short recording has >= 1 valid frame.
    if let Ok(first) = capture_bitblt(region) {
        let cs = ctx.session.gif_delay_cs();
        ctx.gif.push_frame_bgra(&first.pixels, cs);
    }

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
        SetTimer(hwnd_bar, TIMER_ID, ctx.session.frame_interval_ms(), None);

        let mut msg: MSG = core::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if ctx.session.phase == RecordPhase::Finalizing {
                break;
            }
        }
    }

    if ctx.gif.frame_count() == 0 {
        return Ok(false);
    }
    let bytes = ctx.gif.finish();
    write_file_bytes(output_path, &bytes)?;
    Ok(true)
}

