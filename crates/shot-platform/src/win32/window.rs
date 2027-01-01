//! Windows borderless event-driven overlay window (Phase 2 + Phase 3 IME & drawing).
//!
//! Architecture:
//! - 100% Event-Driven (`GetMessageW`, 0.0% idle CPU, zero polling/render loop).
//! - Single-Buffer + Banded Dirty-Rect compositing into one fixed 512 KB scratch strip
//!   blitted via `SetDIBitsToDevice`.
//! - Vietnamese IME support via `WM_IME_COMPOSITION` (`imm32.dll` dynamically loaded) + `WM_CHAR`.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::compositor::composite_band;
use shot_core::{
    err, AppState, CursorKind, DirtyRegion, KeyCode, Modifiers, OverlayAction, RawImage, Rect,
    SCRATCH_BUF_PIXELS,
};
use windows_sys::Win32::Foundation::{FreeLibrary, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryA};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE,
    VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, PostQuitMessage, RegisterClassW, SetCursor,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, UnregisterClassW,
    CREATESTRUCTW, GWLP_USERDATA, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL,
    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, MSG, SW_SHOW, WM_CHAR, WM_CLOSE,
    WM_ERASEBKGND, WM_IME_COMPOSITION, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCCREATE, WM_PAINT, WM_RBUTTONDOWN, WM_SETCURSOR, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use super::text::rasterize_text_entry;

const GCS_RESULTSTR: u32 = 0x0800;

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

type ImmGetContextFn = unsafe extern "system" fn(HWND) -> *mut c_void;
type ImmGetCompositionStringWFn =
    unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> i32;
type ImmReleaseContextFn = unsafe extern "system" fn(HWND, *mut c_void) -> i32;

struct Imm32Lib {
    module: windows_sys::Win32::Foundation::HMODULE,
    get_ctx: ImmGetContextFn,
    get_str: ImmGetCompositionStringWFn,
    rel_ctx: ImmReleaseContextFn,
}

impl Imm32Lib {
    unsafe fn load() -> Option<Self> {
        let module = LoadLibraryA(b"imm32.dll\0".as_ptr());
        if module.is_null() {
            return None;
        }
        let (Some(g), Some(s), Some(r)) = (
            GetProcAddress(module, b"ImmGetContext\0".as_ptr()),
            GetProcAddress(module, b"ImmGetCompositionStringW\0".as_ptr()),
            GetProcAddress(module, b"ImmReleaseContext\0".as_ptr()),
        ) else {
            FreeLibrary(module);
            return None;
        };
        Some(Self {
            module,
            get_ctx: core::mem::transmute(g),
            get_str: core::mem::transmute(s),
            rel_ctx: core::mem::transmute(r),
        })
    }

    unsafe fn read_result_string(&self, hwnd: HWND) -> Option<String> {
        let himc = (self.get_ctx)(hwnd);
        if himc.is_null() {
            return None;
        }
        let byte_len = (self.get_str)(himc, GCS_RESULTSTR, ptr::null_mut(), 0);
        let out = if byte_len > 0 {
            let u16_len = (byte_len as usize) / 2;
            let mut buf = vec![0u16; u16_len];
            let copied = (self.get_str)(
                himc,
                GCS_RESULTSTR,
                buf.as_mut_ptr().cast::<c_void>(),
                byte_len as u32,
            );
            if copied > 0 {
                String::from_utf16(&buf[..(copied as usize) / 2]).ok()
            } else {
                None
            }
        } else {
            None
        };
        let _ = (self.rel_ctx)(hwnd, himc);
        out
    }
}

impl Drop for Imm32Lib {
    fn drop(&mut self) {
        if !self.module.is_null() {
            // SAFETY: Releases `imm32.dll` loaded once in `Imm32Lib::load`.
            unsafe {
                FreeLibrary(self.module);
            }
        }
    }
}

struct OverlayCtx<'a> {
    bg: &'a RawImage,
    state: &'a mut AppState,
    scratch: Box<[u32]>,
    result: Option<OverlayAction>,
    pending_high_surrogate: Option<u16>,
    imm32: Option<Imm32Lib>,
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
        pending_high_surrogate: None,
        // SAFETY: Loads `imm32.dll` once for the lifetime of the overlay window.
        imm32: unsafe { Imm32Lib::load() },
    };

    // SAFETY: Standard Win32 window registration, creation, and synchronous `GetMessageW` loop.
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

unsafe fn apply_cursor(kind: CursorKind) {
    if matches!(kind, CursorKind::Pencil | CursorKind::Highlighter) {
        // Hide the OS cursor so the custom anti-aliased Pencil/Highlighter icon drawn by
        // `shot-core` at `(x, y)` acts as the sole crisp pointer.
        SetCursor(ptr::null_mut());
        return;
    }
    let idc = match kind {
        CursorKind::Arrow => IDC_ARROW,
        CursorKind::Crosshair => IDC_CROSS,
        CursorKind::IBeam => IDC_IBEAM,
        CursorKind::Hand => IDC_HAND,
        CursorKind::Move => IDC_SIZEALL,
        CursorKind::SizeNwSe => IDC_SIZENWSE,
        CursorKind::SizeNeSw => IDC_SIZENESW,
        CursorKind::SizeNs => IDC_SIZENS,
        CursorKind::SizeEw => IDC_SIZEWE,
        CursorKind::Pencil | CursorKind::Highlighter => IDC_CROSS,
    };
    let hcur = LoadCursorW(ptr::null_mut(), idc);
    if !hcur.is_null() {
        SetCursor(hcur);
    }
}

unsafe fn sync_text_and_invalidate(hwnd: HWND, ctx: &mut OverlayCtx<'_>) {
    if ctx.state.bg_remove_needs_ai {
        if let Some(sel) = ctx.state.selection {
            let wait = LoadCursorW(ptr::null_mut(), windows_sys::Win32::UI::WindowsAndMessaging::IDC_WAIT);
            if !wait.is_null() {
                SetCursor(wait);
            }
            let mask = crate::ai_exec::run_ai_remove_bg(ctx.bg, sel, &ctx.state.ai_config)
                .ok()
                .flatten();
            ctx.state.apply_ai_bg_remove_mask(sel, mask, ctx.bg);
        } else {
            ctx.state.bg_remove_needs_ai = false;
        }
    }
    if let Some(tid) = ctx.state.text_needs_raster.take() {
        ctx.state.mark_text_dirty(tid);
        if let Some(entry) = ctx.state.store.text_entry_mut(tid) {
            rasterize_text_entry(entry);
        }
        ctx.state.mark_text_dirty(tid);
    }
    apply_cursor(ctx.state.desired_cursor());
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
        x if x == VK_BACK => Some(KeyCode::Backspace),
        0x2E => Some(KeyCode::Delete), // VK_DELETE
        x if x == VK_TAB => Some(KeyCode::Tab),
        x if x == VK_LEFT => Some(KeyCode::Left),
        x if x == VK_RIGHT => Some(KeyCode::Right),
        x if x == VK_UP => Some(KeyCode::Up),
        x if x == VK_DOWN => Some(KeyCode::Down),
        0x30..=0x39 | 0x41..=0x5A => KeyCode::from_ascii(vk as u8),
        _ => None,
    }
}

unsafe fn current_modifiers() -> Modifiers {
    Modifiers {
        shift: GetKeyState(VK_SHIFT as i32) < 0,
        ctrl: GetKeyState(VK_CONTROL as i32) < 0,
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
        WM_SETCURSOR => {
            apply_cursor(ctx.state.desired_cursor());
            1
        }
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
                    ctx.state.sync_bg_remove_cache(ctx.bg);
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
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if ctx.state.pick_color_at(ctx.bg, x, y) {
                sync_text_and_invalidate(hwnd, ctx);
                return 0;
            }
            SetCapture(hwnd);
            let mods = current_modifiers();
            if let Some(action) = ctx
                .state
                .handle_mouse_down_with_mods(x, y, mods, ctx.bg.width, ctx.bg.height)
            {
                ReleaseCapture();
                ctx.result = Some(action);
                PostQuitMessage(0);
                return 0;
            }
            sync_text_and_invalidate(hwnd, ctx);
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let mods = current_modifiers();
            ctx.state
                .handle_mouse_move_with_mods(x, y, mods, ctx.bg.width, ctx.bg.height);
            sync_text_and_invalidate(hwnd, ctx);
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
            sync_text_and_invalidate(hwnd, ctx);
            0
        }
        WM_RBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            if let Some(action) =
                ctx.state
                    .handle_right_click(x, y, ctx.bg.width, ctx.bg.height)
            {
                ctx.result = Some(action);
                PostQuitMessage(0);
                return 0;
            }
            sync_text_and_invalidate(hwnd, ctx);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            ctx.state.handle_mouse_wheel(delta);
            sync_text_and_invalidate(hwnd, ctx);
            0
        }
        WM_IME_COMPOSITION => {
            if ctx.state.can_accept_text_input() && ((lparam as u32) & GCS_RESULTSTR) != 0 {
                if let Some(ref imm) = ctx.imm32 {
                    if let Some(s) = imm.read_result_string(hwnd) {
                        ctx.state.handle_text_input(&s);
                        sync_text_and_invalidate(hwnd, ctx);
                        return 0;
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CHAR => {
            if ctx.state.can_accept_text_input() {
                let code = wparam as u16;
                if (0xD800..=0xDBFF).contains(&code) {
                    ctx.pending_high_surrogate = Some(code);
                    return 0;
                }
                let ch_opt = if (0xDC00..=0xDFFF).contains(&code) {
                    ctx.pending_high_surrogate
                        .take()
                        .and_then(|hi| {
                            let cp = 0x10000
                                + (((hi as u32 - 0xD800) << 10) | (code as u32 - 0xDC00));
                            char::from_u32(cp)
                        })
                } else {
                    ctx.pending_high_surrogate = None;
                    if code >= 0x20 {
                        char::from_u32(code as u32)
                    } else {
                        None
                    }
                };
                if let Some(ch) = ch_opt {
                    let mut utf8 = [0u8; 4];
                    let s = ch.encode_utf8(&mut utf8);
                    ctx.state.handle_text_input(s);
                    sync_text_and_invalidate(hwnd, ctx);
                }
            }
            0
        }
        WM_KEYDOWN => {
            let mods = current_modifiers();
            if let Some(key) = map_vk(wparam as u16) {
                if let Some(action) =
                    ctx.state
                        .handle_key_down(key, mods, ctx.bg.width, ctx.bg.height)
                {
                    ctx.result = Some(action);
                    PostQuitMessage(0);
                    return 0;
                }
                sync_text_and_invalidate(hwnd, ctx);
                apply_cursor(ctx.state.desired_cursor());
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
