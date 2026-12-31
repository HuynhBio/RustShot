//! Windows borderless event-driven overlay window (Phase 2).
//!
//! Architecture:
//! - 100% Event-Driven (`GetMessageW`, 0.0% idle CPU, zero polling/render loop).
//! - Single-Buffer + Banded Dirty-Rect compositing into one fixed 512 KB scratch strip
//!   blitted via `SetDIBitsToDevice`.
//! - Covers negative/positive multi-monitor virtual desktop coordinates.

use alloc::boxed::Box;
use alloc::vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::compositor::composite_band;
use shot_core::{
    err, AppState, DirtyRegion, KeyCode, Modifiers, OverlayAction, RawImage, Rect,
    SCRATCH_BUF_PIXELS,
};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, UnregisterClassW, CREATESTRUCTW,
    GWLP_USERDATA, IDC_CROSS, MSG, SW_SHOW, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_PAINT, WM_RBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const CLASS_NAME_W: &[u16] = &[
    b'R' as u16,
    b'u' as u16,
    b's' as u16,
    b't' as u16,
    b'S' as u16,
    b'h' as u16,
    b'o' as u16,
    b't' as u16,
    b'O' as u16,
    b'v' as u16,
    b'l' as u16,
    0,
];

struct OverlayCtx<'a> {
    bg: &'a RawImage,
    state: &'a mut AppState,
    scratch: Box<[u32]>,
    result: Option<OverlayAction>,
}

struct WindowClassGuard {
    hinstance: HINSTANCE,
    hwnd: HWND,
}

impl Drop for WindowClassGuard {
    fn drop(&mut self) {
        // SAFETY: Releases the HWND and unregisters the window class created in `run_overlay`.
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            UnregisterClassW(CLASS_NAME_W.as_ptr(), self.hinstance);
        }
    }
}

/// Runs the borderless full-virtual-screen overlay and blocks in `GetMessageW` until completed.
pub fn run_overlay(bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32> {
    if bg.width == 0 || bg.height == 0 {
        return Err(err::ERR_INVALID_ARG);
    }

    state.dirty.mark_full(bg.width, bg.height);

    let mut ctx = OverlayCtx {
        bg,
        state,
        scratch: vec![0u32; SCRATCH_BUF_PIXELS].into_boxed_slice(),
        result: None,
    };

    // SAFETY: Standard Win32 window registration, creation, and synchronous `GetMessageW` loop.
    // `ctx` lives on the stack for the entire duration of the window before `guard` destroys it.
    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(overlay_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_CROSS),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: CLASS_NAME_W.as_ptr(),
        };

        let atom = RegisterClassW(&wc);
        if atom == 0 {
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS_NAME_W.as_ptr(),
            CLASS_NAME_W.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            bg.origin_x,
            bg.origin_y,
            bg.width as i32,
            bg.height as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut OverlayCtx<'_>).cast::<c_void>(),
        );

        let _guard = WindowClassGuard { hinstance, hwnd };
        if hwnd.is_null() {
            return Err(err::ERR_CAPTURE_FAILED);
        }

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        InvalidateRect(hwnd, ptr::null(), 0);

        let mut msg: MSG = core::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    Ok(ctx.result.unwrap_or(OverlayAction::Cancel))
}

unsafe fn invalidate_dirty(hwnd: HWND, ctx: &mut OverlayCtx<'_>) {
    if let Some(r) = ctx.state.dirty.take_clamped(ctx.bg.width, ctx.bg.height) {
        let rc = RECT {
            left: r.x,
            top: r.y,
            right: r.x + r.w as i32,
            bottom: r.y + r.h as i32,
        };
        InvalidateRect(hwnd, &rc, 0);
    }
}

fn map_vk(vk: u16) -> Option<KeyCode> {
    match vk {
        x if x == VK_ESCAPE => Some(KeyCode::Escape),
        x if x == VK_RETURN => Some(KeyCode::Enter),
        x if x == VK_LEFT => Some(KeyCode::Left),
        x if x == VK_RIGHT => Some(KeyCode::Right),
        x if x == VK_UP => Some(KeyCode::Up),
        x if x == VK_DOWN => Some(KeyCode::Down),
        0x43 => Some(KeyCode::KeyC), // 'C'
        0x53 => Some(KeyCode::KeyS), // 'S'
        0x50 => Some(KeyCode::KeyP), // 'P'
        _ => None,
    }
}

unsafe extern "system" fn overlay_wnd_proc(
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
    let ctx = &mut *(ptr_val as *mut OverlayCtx<'_>);

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let paint_w = (ps.rcPaint.right - ps.rcPaint.left).max(0) as u32;
                let paint_h = (ps.rcPaint.bottom - ps.rcPaint.top).max(0) as u32;
                if paint_w > 0 && paint_h > 0 {
                    ctx.state.dirty.mark(Rect::new(
                        ps.rcPaint.left,
                        ps.rcPaint.top,
                        paint_w,
                        paint_h,
                    ));
                }
                if let Some(dirty) = ctx.state.dirty.take_clamped(ctx.bg.width, ctx.bg.height) {
                    let bg = ctx.bg;
                    let state = &*ctx.state;
                    let scratch = &mut ctx.scratch;
                    DirtyRegion::for_each_band(dirty, SCRATCH_BUF_PIXELS, |band| {
                        composite_band(bg, state, band, scratch);
                        let mut bmi: BITMAPINFO = core::mem::zeroed();
                        bmi.bmiHeader = BITMAPINFOHEADER {
                            biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: band.w as i32,
                            biHeight: -(band.h as i32),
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
                            band.x,
                            band.y,
                            band.w,
                            band.h,
                            0,
                            0,
                            0,
                            band.h,
                            scratch.as_ptr().cast::<c_void>(),
                            &bmi,
                            DIB_RGB_COLORS,
                        );
                    });
                }
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if let Some(action) = ctx
                .state
                .handle_mouse_down(x, y, ctx.bg.width, ctx.bg.height)
            {
                ReleaseCapture();
                ctx.result = Some(action);
                PostQuitMessage(0);
                return 0;
            }
            invalidate_dirty(hwnd, ctx);
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            ctx.state
                .handle_mouse_move(x, y, ctx.bg.width, ctx.bg.height);
            invalidate_dirty(hwnd, ctx);
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if let Some(action) = ctx
                .state
                .handle_mouse_up(x, y, ctx.bg.width, ctx.bg.height)
            {
                ctx.result = Some(action);
                PostQuitMessage(0);
                return 0;
            }
            invalidate_dirty(hwnd, ctx);
            0
        }
        WM_RBUTTONDOWN => {
            ctx.result = Some(OverlayAction::Cancel);
            PostQuitMessage(0);
            0
        }
        WM_KEYDOWN => {
            let mods = Modifiers {
                shift: GetKeyState(VK_SHIFT as i32) < 0,
                ctrl: GetKeyState(VK_CONTROL as i32) < 0,
            };
            if let Some(key) = map_vk(wparam as u16) {
                if let Some(action) =
                    ctx.state
                        .handle_key_down(key, mods, ctx.bg.width, ctx.bg.height)
                {
                    ctx.result = Some(action);
                    PostQuitMessage(0);
                    return 0;
                }
                invalidate_dirty(hwnd, ctx);
            }
            0
        }
        WM_CLOSE => {
            ctx.result = Some(OverlayAction::Cancel);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

