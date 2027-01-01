//! Windows Scrolling Screenshot Capture (Auto-Scroll via `SendInput` + Manual Scroll).
//!
//! Draws a 2px `#EA580C` click-through border outside `region` + a compact `248×34` Floating
//! Scroll Control Bar (`PX` height, `AUTO/MAN`, `SAVE`, `×`), captures frames via `capture_bitblt`,
//! and stitches them cleanly with `shot_core::scroll::ScrollStitcher`.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::scroll::{
    render_scroll_bar, scroll_bar_position, ScrollBarHit, ScrollBarState, ScrollStitcher,
    StitchOutcome, SCROLL_BAR_H, SCROLL_BAR_W,
};
use shot_core::{err, RawImage, Rect};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
    InvalidateRect, SetDIBitsToDevice, SetWindowRgn, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT, VK_ESCAPE, VK_RETURN,
    VK_SPACE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, KillTimer, LoadCursorW, PostQuitMessage,
    RegisterClassW, SetCursor, SetCursorPos, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, UnregisterClassW, CREATESTRUCTW,
    GWLP_USERDATA, IDC_ARROW, IDC_HAND, LWA_COLORKEY, MSG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNOACTIVATE, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCCREATE, WM_NCHITTEST, WM_PAINT, WM_SETCURSOR, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    WS_VISIBLE,
};

use super::capture::capture_bitblt;

const BORDER_CLASS_W: &[u16] = &[
    b'R' as u16, b'S' as u16, b'S' as u16, b'c' as u16, b'r' as u16, b'F' as u16, b'r' as u16,
    b'm' as u16, 0,
];
const BAR_CLASS_W: &[u16] = &[
    b'R' as u16, b'S' as u16, b'S' as u16, b'c' as u16, b'r' as u16, b'B' as u16, b'a' as u16,
    b'r' as u16, 0,
];

const BORDER_PX: i32 = 2;
const KEY_MAGENTA: u32 = 0x00FF_00FF;
const COL_ORANGE_REF: u32 = 0x000C_58EA;
const TIMER_ID: usize = 2;
const SCROLL_STEP_MS: u32 = 150;
const HTCLIENT: LRESULT = 1;
const HTCAPTION: LRESULT = 2;

struct ScrollCtx {
    region: Rect,
    stitcher: Option<ScrollStitcher>,
    bar: ScrollBarState,
    bar_buf: Vec<u32>,
    stale_ticks: u32,
    auto_tick_div: u8,
    save_requested: bool,
    cancelled: bool,
}

unsafe fn send_wheel_down(region: Rect) {
    let cx = region.x + (region.w as i32) / 2;
    let cy = region.y + (region.h as i32) / 2;
    let _ = SetCursorPos(cx, cy);
    let inp = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: (-360i32) as u32, // 3 wheel notches down
                dwFlags: MOUSEEVENTF_WHEEL,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let _ = SendInput(1, &inp, core::mem::size_of::<INPUT>() as i32);
}

struct ScrollWindowGuard {
    hinstance: HINSTANCE,
    hwnd_border: HWND,
    hwnd_bar: HWND,
}

impl Drop for ScrollWindowGuard {
    fn drop(&mut self) {
        // SAFETY: Always cleans up timer, HWNDs, and window classes.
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
                let outer = RECT { left: 0, top: 0, right: w, bottom: h };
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
    let ctx = &mut *(ptr_val as *mut ScrollCtx);

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            render_scroll_bar(&mut ctx.bar_buf, &ctx.bar);
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let mut bmi: BITMAPINFO = core::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: SCROLL_BAR_W as i32,
                    biHeight: -(SCROLL_BAR_H as i32),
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
                    SCROLL_BAR_W,
                    SCROLL_BAR_H,
                    0,
                    0,
                    0,
                    SCROLL_BAR_H,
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
            if ScrollBarState::hit_test(sx - wr.left, sy - wr.top) == ScrollBarHit::Drag {
                HTCAPTION
            } else {
                HTCLIENT
            }
        }
        WM_SETCURSOR => {
            let idc = if ctx.bar.hovered.is_some() { IDC_HAND } else { IDC_ARROW };
            let hcur = LoadCursorW(ptr::null_mut(), idc);
            if !hcur.is_null() {
                SetCursor(hcur);
            }
            1
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if ctx.bar.handle_mouse_move(x, y) {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            match ScrollBarState::hit_test(x, y) {
                ScrollBarHit::SetAuto => {
                    if !ctx.bar.auto_scroll {
                        ctx.bar.auto_scroll = true;
                        ctx.stale_ticks = 0;
                        ctx.auto_tick_div = 0;
                        send_wheel_down(ctx.region);
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                ScrollBarHit::SetManual => {
                    if ctx.bar.auto_scroll {
                        ctx.bar.auto_scroll = false;
                        ctx.stale_ticks = 0;
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                ScrollBarHit::Save => {
                    ctx.save_requested = true;
                    PostQuitMessage(0);
                }
                ScrollBarHit::Cancel => {
                    ctx.cancelled = true;
                    PostQuitMessage(0);
                }
                ScrollBarHit::Drag => {}
            }
            0
        }
        WM_TIMER => {
            if let (Ok(frame), Some(ref mut st)) = (capture_bitblt(ctx.region), &mut ctx.stitcher) {
                match st.push_frame(&frame.pixels) {
                    StitchOutcome::Initial
                    | StitchOutcome::Appended(_)
                    | StitchOutcome::AppendedFallback(_) => {
                        ctx.stale_ticks = 0;
                        ctx.bar.total_height = st.total_height();
                        ctx.bar.frames = st.frame_count();
                    }
                    StitchOutcome::EndOfScroll => {
                        if ctx.bar.auto_scroll {
                            ctx.stale_ticks += 1;
                            if ctx.stale_ticks >= 4 {
                                ctx.save_requested = true;
                                PostQuitMessage(0);
                                return 0;
                            }
                        }
                    }
                    StitchOutcome::MaxHeightReached => {
                        ctx.save_requested = true;
                        PostQuitMessage(0);
                        return 0;
                    }
                }
            }
            if ctx.bar.auto_scroll {
                ctx.auto_tick_div = ctx.auto_tick_div.wrapping_add(1);
                if (ctx.auto_tick_div & 1) == 0 {
                    send_wheel_down(ctx.region);
                }
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if vk == VK_ESCAPE {
                ctx.cancelled = true;
                PostQuitMessage(0);
            } else if vk == VK_RETURN {
                ctx.save_requested = true;
                PostQuitMessage(0);
            } else if vk == VK_SPACE {
                ctx.bar.auto_scroll = !ctx.bar.auto_scroll;
                ctx.stale_ticks = 0;
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_CLOSE => {
            ctx.cancelled = true;
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Runs an interactive scrolling capture session on Windows and returns the stitched `RawImage`.
pub fn run_scroll_capture(region: Rect) -> Result<Option<RawImage>, i32> {
    if region.w < 32 || region.h < 48 {
        return Err(err::ERR_INVALID_ARG);
    }

    let mut stitcher = ScrollStitcher::new(region.w, region.h);
    if let Ok(first) = capture_bitblt(region) {
        let _ = stitcher.push_frame(&first.pixels);
    }

    let mut ctx = ScrollCtx {
        region,
        // Start in Manual mode so the user can immediately scroll by hand OR click AUTO.
        bar: ScrollBarState::new(false, stitcher.total_height().max(region.h)),
        stitcher: Some(stitcher),
        bar_buf: vec![0xFF18_1A1Fu32; (SCROLL_BAR_W as usize) * (SCROLL_BAR_H as usize)],
        stale_ticks: 0,
        auto_tick_div: 0,
        save_requested: false,
        cancelled: false,
    };

    // SAFETY: Standard Win32 window + timer lifecycle with guaranteed RAII cleanup.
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
        let (bx, by) = scroll_bar_position(region, desktop);

        let hwnd_bar = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            BAR_CLASS_W.as_ptr(),
            empty.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            bx,
            by,
            SCROLL_BAR_W as i32,
            SCROLL_BAR_H as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut ScrollCtx).cast::<c_void>(),
        );
        let _guard = ScrollWindowGuard {
            hinstance,
            hwnd_border,
            hwnd_bar,
        };
        if hwnd_bar.is_null() {
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let rgn = CreateRoundRectRgn(0, 0, SCROLL_BAR_W as i32 + 1, SCROLL_BAR_H as i32 + 1, 16, 16);
        if !rgn.is_null() && SetWindowRgn(hwnd_bar, rgn, 1) == 0 {
            DeleteObject(rgn);
        }
        ShowWindow(hwnd_bar, SW_SHOWNOACTIVATE);
        InvalidateRect(hwnd_bar, ptr::null(), 0);

        // Start responsive capture timer (Manual scroll listens immediately; AUTO button starts auto-scroll).
        SetTimer(hwnd_bar, TIMER_ID, SCROLL_STEP_MS, None);

        let mut msg: MSG = core::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if ctx.save_requested || ctx.cancelled {
                break;
            }
        }
    }

    if ctx.cancelled {
        return Ok(None);
    }
    Ok(ctx.stitcher.take().map(ScrollStitcher::finish))
}

