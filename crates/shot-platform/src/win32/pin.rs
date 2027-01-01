//! Windows borderless Always-on-Top Pin Window (Phase 4 + Reference Mode).
//!
//! - 100% Event-Driven (`GetMessageW`, 0.0% idle CPU).
//! - Left-drag to move, mouse wheel to zoom (25%–400%), `Ctrl + Wheel` to adjust opacity
//!   (25%–100% for side-by-side / overlay comparison), double-click or `0`/`R` to reset,
//!   `Esc` or right-click to close.

use core::ffi::c_void;
use core::ptr;

use shot_core::{err, RawImage};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FrameRect, InvalidateRect,
    SetBrushOrgEx, SetStretchBltMode, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HALFTONE, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, LoadCursorW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, UnregisterClassW, CREATESTRUCTW, CS_DBLCLKS, GWLP_USERDATA, HWND_TOPMOST,
    IDC_SIZEALL, LWA_ALPHA, MSG, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, WM_CLOSE,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCCREATE, WM_PAINT, WM_RBUTTONDOWN, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const MK_CONTROL: usize = 0x0008;
const COL_BORDER_ORANGE: u32 = 0x000C_58EA; // #EA580C in COLORREF

const PIN_CLASS_W: &[u16] = &[
    b'R' as u16,
    b'u' as u16,
    b's' as u16,
    b't' as u16,
    b'S' as u16,
    b'h' as u16,
    b'o' as u16,
    b't' as u16,
    b'P' as u16,
    b'i' as u16,
    b'n' as u16,
    0,
];

struct PinCtx {
    img: RawImage,
    zoom_pct: u32,
    opacity_pct: u32,
    dragging: bool,
    drag_off_x: i32,
    drag_off_y: i32,
}

struct PinGuard {
    hinstance: HINSTANCE,
    hwnd: HWND,
}

impl Drop for PinGuard {
    fn drop(&mut self) {
        // SAFETY: Releases pin HWND and unregisters class created in `open_pin_window`.
        unsafe {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            UnregisterClassW(PIN_CLASS_W.as_ptr(), self.hinstance);
        }
    }
}

/// Opens a borderless Always-on-Top window displaying `img` at `pos`.
pub fn open_pin_window(img: RawImage, pos: (i32, i32)) -> Result<(), i32> {
    if img.width == 0 || img.height == 0 {
        return Err(err::ERR_INVALID_ARG);
    }

    let w = img.width as i32;
    let h = img.height as i32;
    let mut ctx = PinCtx {
        img,
        zoom_pct: 100,
        opacity_pct: 100,
        dragging: false,
        drag_off_x: 0,
        drag_off_y: 0,
    };

    // SAFETY: Standard Win32 topmost window and `GetMessageW` event loop; `ctx` outlives HWND.
    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(pin_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_SIZEALL),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: PIN_CLASS_W.as_ptr(),
        };

        if RegisterClassW(&wc) == 0 {
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            PIN_CLASS_W.as_ptr(),
            PIN_CLASS_W.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            pos.0,
            pos.1,
            w,
            h,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut PinCtx).cast::<c_void>(),
        );

        let _guard = PinGuard { hinstance, hwnd };
        if hwnd.is_null() {
            return Err(err::ERR_CAPTURE_FAILED);
        }
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);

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

    Ok(())
}

unsafe extern "system" fn pin_wnd_proc(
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
    let ctx = &mut *(ptr_val as *mut PinCtx);

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let mut rc: RECT = core::mem::zeroed();
                GetWindowRect(hwnd, &mut rc);
                let dst_w = (rc.right - rc.left).max(1);
                let dst_h = (rc.bottom - rc.top).max(1);

                let mut bmi: BITMAPINFO = core::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: ctx.img.width as i32,
                    biHeight: -(ctx.img.height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                };
                SetStretchBltMode(hdc, HALFTONE as i32);
                SetBrushOrgEx(hdc, 0, 0, ptr::null_mut());
                StretchDIBits(
                    hdc,
                    0,
                    0,
                    dst_w,
                    dst_h,
                    0,
                    0,
                    ctx.img.width as i32,
                    ctx.img.height as i32,
                    ctx.img.pixels.as_ptr().cast::<c_void>(),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                let br = CreateSolidBrush(COL_BORDER_ORANGE);
                if !br.is_null() {
                    let frame_rc = RECT {
                        left: 0,
                        top: 0,
                        right: dst_w,
                        bottom: dst_h,
                    };
                    FrameRect(hdc, &frame_rc, br);
                    DeleteObject(br);
                }
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            let mut pt = POINT { x: 0, y: 0 };
            let mut rc: RECT = core::mem::zeroed();
            GetCursorPos(&mut pt);
            GetWindowRect(hwnd, &mut rc);
            ctx.dragging = true;
            ctx.drag_off_x = pt.x - rc.left;
            ctx.drag_off_y = pt.y - rc.top;
            0
        }
        WM_MOUSEMOVE => {
            if ctx.dragging {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    pt.x - ctx.drag_off_x,
                    pt.y - ctx.drag_off_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            0
        }
        WM_LBUTTONUP => {
            if ctx.dragging {
                ctx.dragging = false;
                ReleaseCapture();
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            ctx.zoom_pct = 100;
            ctx.opacity_pct = 100;
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            let mut rc: RECT = core::mem::zeroed();
            GetWindowRect(hwnd, &mut rc);
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                rc.left,
                rc.top,
                ctx.img.width as i32,
                ctx.img.height as i32,
                SWP_NOZORDER,
            );
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            let keys = wparam & 0xFFFF;
            if (keys & MK_CONTROL) != 0 {
                // `Ctrl + Wheel` adjusts opacity (25%–100%) for transparent overlay comparison.
                let next_op = if delta > 0 {
                    (ctx.opacity_pct + 10).min(100)
                } else {
                    ctx.opacity_pct.saturating_sub(10).max(25)
                };
                if next_op != ctx.opacity_pct {
                    ctx.opacity_pct = next_op;
                    let alpha = ((next_op * 255) / 100).clamp(64, 255) as u8;
                    SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
                }
            } else {
                let next_zoom = if delta > 0 {
                    (ctx.zoom_pct + 10).min(400)
                } else {
                    ctx.zoom_pct.saturating_sub(10).max(25)
                };
                if next_zoom != ctx.zoom_pct {
                    ctx.zoom_pct = next_zoom;
                    let nw = ((ctx.img.width as u64 * next_zoom as u64) / 100).max(16) as i32;
                    let nh = ((ctx.img.height as u64 * next_zoom as u64) / 100).max(16) as i32;
                    let mut rc: RECT = core::mem::zeroed();
                    GetWindowRect(hwnd, &mut rc);
                    SetWindowPos(hwnd, ptr::null_mut(), rc.left, rc.top, nw, nh, SWP_NOZORDER);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_RBUTTONDOWN | WM_CLOSE => {
            PostQuitMessage(0);
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if vk == VK_ESCAPE {
                PostQuitMessage(0);
            } else if vk == b'0' as u16 || vk == b'R' as u16 {
                ctx.zoom_pct = 100;
                ctx.opacity_pct = 100;
                SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                let mut rc: RECT = core::mem::zeroed();
                GetWindowRect(hwnd, &mut rc);
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    rc.left,
                    rc.top,
                    ctx.img.width as i32,
                    ctx.img.height as i32,
                    SWP_NOZORDER,
                );
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

