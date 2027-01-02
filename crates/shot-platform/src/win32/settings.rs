//! Borderless Floating Minimal Settings Bar on Windows (`theme-setting.md`).
//!
//! - Pure `WS_POPUP | WS_VISIBLE` (`WS_EX_TOPMOST | WS_EX_TOOLWINDOW`), rounded corners (`r = 12px`).
//! - Renders background, borders, dividers, RustShot logo, and all SDF icons via `shot-core::settings_bar`.
//! - Renders crisp text labels via GDI `Segoe UI` onto an offscreen backbuffer (zero flicker).
//! - 100% Event-Driven (`GetMessageW`, 0.0% idle CPU) with native `WM_NCHITTEST -> HTCAPTION` dragging.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::settings_bar::{
    render_settings_bar, BarVariant, SettingsBarState, SettingsHit, SettingsOutcome,
};
use shot_core::shortcuts::{
    collect_shortcut_labels, render_shortcuts_window, ShortcutDialogState, ShortcutHit,
    ShortcutOutcome,
};
use shot_core::{err, AppConfig, DefaultCaptureMode, Language};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateRoundRectRgn,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, InvalidateRect, SelectObject, SetBkMode,
    SetDIBitsToDevice, SetTextColor, SetWindowRgn, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS,
    DT_LEFT, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F12,
    VK_HOME, VK_INSERT, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_SNAPSHOT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, LoadCursorW, PostQuitMessage,
    RegisterClassW, SetCursor, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, UnregisterClassW, CREATESTRUCTW, GWLP_USERDATA, IDC_ARROW, IDC_HAND, MSG,
    SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_NCCREATE, WM_NCHITTEST, WM_PAINT, WM_SETCURSOR, WM_SYSKEYDOWN,
    WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use super::capture::enumerate_monitors;
use super::dialog::pick_folder_path;

const SETTINGS_CLASS_W: &[u16] = &[
    b'R' as u16,
    b'u' as u16,
    b's' as u16,
    b't' as u16,
    b'S' as u16,
    b'h' as u16,
    b'o' as u16,
    b't' as u16,
    b'B' as u16,
    b'a' as u16,
    b'r' as u16,
    0,
];

const HTCLIENT: LRESULT = 1;
const HTCAPTION: LRESULT = 2;
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Reusable offscreen GDI backbuffer (`HDC` + `HBITMAP`) cached across `WM_PAINT` repaints.
struct GdiBackbuffer {
    mem_dc: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
}

impl GdiBackbuffer {
    const fn empty() -> Self {
        Self {
            mem_dc: ptr::null_mut(),
            bmp: ptr::null_mut(),
            old_bmp: ptr::null_mut(),
        }
    }

    /// Lazily allocates the compatible DC + bitmap on first paint and returns the ready `HDC`.
    unsafe fn ensure(&mut self, hdc: HDC, w: u32, h: u32) -> HDC {
        if self.mem_dc.is_null() {
            let mem_dc = CreateCompatibleDC(hdc);
            if mem_dc.is_null() {
                return ptr::null_mut();
            }
            let bmp = CreateCompatibleBitmap(hdc, w as i32, h as i32);
            if bmp.is_null() {
                DeleteDC(mem_dc);
                return ptr::null_mut();
            }
            let old_bmp = SelectObject(mem_dc, bmp);
            self.mem_dc = mem_dc;
            self.bmp = bmp;
            self.old_bmp = old_bmp;
        }
        self.mem_dc
    }
}

impl Drop for GdiBackbuffer {
    fn drop(&mut self) {
        // SAFETY: `mem_dc`/`bmp` were created together in `ensure` and are released once here.
        unsafe {
            if !self.mem_dc.is_null() {
                if !self.old_bmp.is_null() {
                    SelectObject(self.mem_dc, self.old_bmp);
                }
                if !self.bmp.is_null() {
                    DeleteObject(self.bmp);
                }
                DeleteDC(self.mem_dc);
            }
        }
    }
}

struct BarCtx<'a> {
    cfg: &'a mut AppConfig,
    bar: SettingsBarState,
    saved: bool,
    dpi_scale: f32,
    w: u32,
    h: u32,
    buf: Vec<u32>,
    font_reg: HFONT,
    font_bold: HFONT,
    backbuf: GdiBackbuffer,
}

#[inline]
const fn argb_to_colorref(argb: u32) -> u32 {
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    (b << 16) | (g << 8) | r
}

fn vk_to_key_name(vk: u16) -> Option<&'static str> {
    match vk {
        x if x == VK_SNAPSHOT => Some("PrintScreen"),
        x if x == VK_SPACE => Some("Space"),
        x if x == VK_TAB => Some("Tab"),
        x if x == VK_INSERT => Some("Insert"),
        x if x == VK_DELETE => Some("Delete"),
        x if x == VK_HOME => Some("Home"),
        x if x == VK_END => Some("End"),
        x if x == VK_PRIOR => Some("PgUp"),
        x if x == VK_NEXT => Some("PgDn"),
        x if x == VK_UP => Some("Up"),
        x if x == VK_DOWN => Some("Down"),
        x if x == VK_LEFT => Some("Left"),
        x if x == VK_RIGHT => Some("Right"),
        x if (VK_F1..=VK_F12).contains(&x) => {
            const FKEYS: [&str; 12] = [
                "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
            ];
            Some(FKEYS[(x - VK_F1) as usize])
        }
        0x30..=0x39 => {
            const DIGS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
            Some(DIGS[(vk - 0x30) as usize])
        }
        0x41..=0x5A => {
            const CHARS: [&str; 26] = [
                "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
                "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
            ];
            Some(CHARS[(vk - 0x41) as usize])
        }
        _ => None,
    }
}

unsafe fn paint_bar(hwnd: HWND, ctx: &mut BarCtx<'_>) {
    render_settings_bar(&mut ctx.buf, ctx.w, ctx.h, ctx.cfg, &ctx.bar, ctx.dpi_scale);

    let mut ps: PAINTSTRUCT = core::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }

    let mem_dc = ctx.backbuf.ensure(hdc, ctx.w, ctx.h);
    if !mem_dc.is_null() {
        let bmi = super::top_down_bmi(ctx.w, ctx.h);
        SetDIBitsToDevice(
            mem_dc,
            0,
            0,
            ctx.w,
            ctx.h,
            0,
            0,
            0,
            ctx.h,
            ctx.buf.as_ptr().cast::<c_void>(),
            &bmi,
            DIB_RGB_COLORS,
        );

        SetBkMode(mem_dc, TRANSPARENT as i32);
        let labels = ctx.bar.text_labels(ctx.cfg, ctx.dpi_scale);
        let mut wide: Vec<u16> = Vec::with_capacity(64);
        for lbl in labels {
            if lbl.text.is_empty() {
                continue;
            }
            let font = if lbl.bold {
                ctx.font_bold
            } else {
                ctx.font_reg
            };
            let old_font = SelectObject(mem_dc, font);
            SetTextColor(mem_dc, argb_to_colorref(lbl.color));
            wide.clear();
            wide.extend(lbl.text.encode_utf16());
            let mut rc = RECT {
                left: lbl.rect.x,
                top: lbl.rect.y,
                right: lbl.rect.x + lbl.rect.w as i32,
                bottom: lbl.rect.y + lbl.rect.h as i32,
            };
            let flags = DT_SINGLELINE
                | DT_VCENTER
                | DT_END_ELLIPSIS
                | if lbl.centered { DT_CENTER } else { DT_LEFT };
            DrawTextW(mem_dc, wide.as_ptr(), wide.len() as i32, &mut rc, flags);
            SelectObject(mem_dc, old_font);
        }

        BitBlt(
            hdc,
            0,
            0,
            ctx.w as i32,
            ctx.h as i32,
            mem_dc,
            0,
            0,
            SRCCOPY,
        );
    }

    EndPaint(hwnd, &ps);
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
    let ctx = &mut *(ptr_val as *mut BarCtx<'_>);

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_bar(hwnd, ctx);
            0
        }
        WM_NCHITTEST => {
            let sx = (lparam & 0xFFFF) as i16 as i32;
            let sy = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let mut wr: RECT = core::mem::zeroed();
            GetWindowRect(hwnd, &mut wr);
            let hit =
                SettingsBarState::hit_test_for(ctx.bar.variant, sx - wr.left, sy - wr.top, ctx.dpi_scale);
            if hit == SettingsHit::Drag {
                if ctx.bar.handle_mouse_leave() {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                HTCAPTION
            } else {
                HTCLIENT
            }
        }
        WM_SETCURSOR => {
            let idc = if ctx.bar.hovered.is_some() {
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
            if ctx.bar.handle_mouse_move(x, y, ctx.dpi_scale) {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            if ctx.bar.handle_mouse_leave() {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            match ctx.bar.handle_click(ctx.cfg, x, y, ctx.dpi_scale) {
                Some(SettingsOutcome::Save) => {
                    ctx.saved = true;
                    PostQuitMessage(0);
                }
                Some(SettingsOutcome::Cancel) => {
                    ctx.saved = false;
                    PostQuitMessage(0);
                }
                Some(SettingsOutcome::PickSaveDir) => {
                    let title = match ctx.cfg.language {
                        Language::Vi => "Chọn thư mục lưu ảnh mặc định",
                        Language::En => "Select Default Save Folder",
                    };
                    if let Some(dir) = pick_folder_path(hwnd, title) {
                        ctx.cfg.save_dir = dir;
                    }
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                Some(SettingsOutcome::OpenShortcuts) => {
                    ShowWindow(hwnd, SW_HIDE);
                    let _ = run_shortcuts_dialog(ctx.cfg);
                    ShowWindow(hwnd, SW_SHOW);
                    SetForegroundWindow(hwnd);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                None => {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam as u16;
            if vk == VK_ESCAPE {
                if ctx.bar.handle_escape() == Some(SettingsOutcome::Cancel) {
                    ctx.saved = false;
                    PostQuitMessage(0);
                } else {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                return 0;
            }
            if ctx.bar.listening.is_some() {
                if let Some(key_name) = vk_to_key_name(vk) {
                    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                    let alt = GetKeyState(VK_MENU as i32) < 0;
                    let shift = GetKeyState(VK_SHIFT as i32) < 0;
                    let combo = SettingsBarState::format_hotkey(ctrl, alt, shift, key_name);
                    if ctx.bar.record_hotkey(ctx.cfg, &combo) {
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                return 0;
            }
            if vk == VK_RETURN {
                if ctx.bar.handle_enter() == Some(SettingsOutcome::Save) {
                    ctx.saved = true;
                    PostQuitMessage(0);
                }
                return 0;
            }
            if vk == VK_LEFT {
                ctx.bar.step_mode(ctx.cfg, -1);
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            if vk == VK_RIGHT {
                ctx.bar.step_mode(ctx.cfg, 1);
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            if (0x31..=0x33).contains(&vk) && ctx.bar.select_mode_digit(ctx.cfg, (vk - 0x30) as u8) {
                InvalidateRect(hwnd, ptr::null(), 0);
                return 0;
            }
            0
        }
        WM_CLOSE => {
            ctx.saved = false;
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Opens the borderless Floating Minimal Settings Bar; returns `Ok(true)` if saved.
pub fn run_settings_dialog(cfg: &mut AppConfig) -> Result<bool, i32> {
    run_bar_dialog(cfg, BarVariant::FullSettings)
}

/// Opens the ultra-compact 3-group Mode Picker Bar (`theme-gui.md`); returns `Ok(Some(mode))` on OK.
pub fn run_mode_picker(cfg: &mut AppConfig) -> Result<Option<DefaultCaptureMode>, i32> {
    let ok = run_bar_dialog(cfg, BarVariant::CompactMode)?;
    Ok(if ok { Some(cfg.default_mode) } else { None })
}

fn run_bar_dialog(cfg: &mut AppConfig, variant: BarVariant) -> Result<bool, i32> {
    let monitors = enumerate_monitors();
    let dpi_scale = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .map(|m| (m.scale_milli as f32) / 1000.0)
        .unwrap_or(1.0)
        .clamp(1.0, 4.0);

    let (w, h) = SettingsBarState::physical_size_for(variant, dpi_scale);

    // SAFETY: Standard Win32 borderless window lifecycle; fonts, window, and class are freed on exit.
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(bar_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: SETTINGS_CLASS_W.as_ptr(),
        };
        RegisterClassW(&wc);

        let font_name: [u16; 9] = [
            b'S' as u16,
            b'e' as u16,
            b'g' as u16,
            b'o' as u16,
            b'e' as u16,
            b' ' as u16,
            b'U' as u16,
            b'I' as u16,
            0,
        ];
        let font_h = -((13.0 * dpi_scale + 0.5) as i32);
        let font_reg = CreateFontW(font_h, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, font_name.as_ptr());
        let font_bold =
            CreateFontW(font_h, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, font_name.as_ptr());

        let mut ctx = BarCtx {
            cfg,
            bar: SettingsBarState::for_variant(variant),
            saved: false,
            dpi_scale,
            w,
            h,
            buf: vec![0xFF18_1A1Fu32; (w as usize) * (h as usize)],
            font_reg,
            font_bold,
            backbuf: GdiBackbuffer::empty(),
        };

        let sx = (GetSystemMetrics(SM_CXSCREEN) - w as i32).max(0) / 2;
        let sy = (GetSystemMetrics(SM_CYSCREEN) - h as i32).max(0) / 2;
        let empty = [0u16; 1];

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            SETTINGS_CLASS_W.as_ptr(),
            empty.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            sx,
            sy,
            w as i32,
            h as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut BarCtx<'_>).cast::<c_void>(),
        );
        if hwnd.is_null() {
            if !font_reg.is_null() {
                DeleteObject(font_reg);
            }
            if !font_bold.is_null() {
                DeleteObject(font_bold);
            }
            UnregisterClassW(SETTINGS_CLASS_W.as_ptr(), hinstance);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        // Apply crisp rounded window region (`radius = 12px * dpi_scale`).
        let corner = (24.0 * dpi_scale + 0.5) as i32;
        let rgn = CreateRoundRectRgn(0, 0, w as i32 + 1, h as i32 + 1, corner, corner);
        if !rgn.is_null() {
            // Ownership of `rgn` transfers to Windows upon success.
            if SetWindowRgn(hwnd, rgn, 1) == 0 {
                DeleteObject(rgn);
            }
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

        DestroyWindow(hwnd);
        UnregisterClassW(SETTINGS_CLASS_W.as_ptr(), hinstance);
        if !font_reg.is_null() {
            DeleteObject(font_reg);
        }
        if !font_bold.is_null() {
            DeleteObject(font_bold);
        }

        Ok(ctx.saved)
    }
}

const SHORTCUTS_CLASS_W: &[u16] = &[
    b'R' as u16,
    b'S' as u16,
    b'S' as u16,
    b'h' as u16,
    b'o' as u16,
    b'r' as u16,
    b't' as u16,
    b'c' as u16,
    b'u' as u16,
    b't' as u16,
    0,
];

struct ShortcutCtx<'a> {
    cfg: &'a mut AppConfig,
    st: ShortcutDialogState,
    saved: bool,
    dpi_scale: f32,
    w: u32,
    h: u32,
    buf: Vec<u32>,
    font_reg: HFONT,
    font_bold: HFONT,
    backbuf: GdiBackbuffer,
}

unsafe fn paint_shortcuts(hwnd: HWND, ctx: &mut ShortcutCtx<'_>) {
    render_shortcuts_window(&mut ctx.buf, ctx.w, ctx.h, &ctx.st, ctx.dpi_scale);

    let mut ps: PAINTSTRUCT = core::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }

    let mem_dc = ctx.backbuf.ensure(hdc, ctx.w, ctx.h);
    if !mem_dc.is_null() {
        let bmi = super::top_down_bmi(ctx.w, ctx.h);
        SetDIBitsToDevice(
            mem_dc,
            0,
            0,
            ctx.w,
            ctx.h,
            0,
            0,
            0,
            ctx.h,
            ctx.buf.as_ptr().cast::<c_void>(),
            &bmi,
            DIB_RGB_COLORS,
        );

        SetBkMode(mem_dc, TRANSPARENT as i32);
        let labels = collect_shortcut_labels(ctx.cfg, &ctx.st, ctx.dpi_scale);
        let mut wide: Vec<u16> = Vec::with_capacity(64);
        for lbl in labels {
            let font = if lbl.bold { ctx.font_bold } else { ctx.font_reg };
            let old_font = if !font.is_null() {
                SelectObject(mem_dc, font)
            } else {
                ptr::null_mut()
            };
            SetTextColor(mem_dc, argb_to_colorref(lbl.color));
            wide.clear();
            wide.extend(lbl.text.encode_utf16());
            let mut rc = RECT {
                left: lbl.rect.x,
                top: lbl.rect.y,
                right: lbl.rect.x + lbl.rect.w as i32,
                bottom: lbl.rect.y + lbl.rect.h as i32,
            };
            let align = if lbl.centered { DT_CENTER } else { DT_LEFT };
            DrawTextW(
                mem_dc,
                wide.as_ptr(),
                wide.len() as i32,
                &mut rc,
                align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            if !old_font.is_null() {
                SelectObject(mem_dc, old_font);
            }
        }

        BitBlt(hdc, 0, 0, ctx.w as i32, ctx.h as i32, mem_dc, 0, 0, SRCCOPY);
    }

    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn shortcuts_wnd_proc(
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
    let ctx = &mut *(ptr_val as *mut ShortcutCtx<'_>);

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_shortcuts(hwnd, ctx);
            0
        }
        WM_NCHITTEST => {
            let sx = (lparam & 0xFFFF) as i16 as i32;
            let sy = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let mut wr: RECT = core::mem::zeroed();
            GetWindowRect(hwnd, &mut wr);
            if ShortcutDialogState::hit_test(sx - wr.left, sy - wr.top, ctx.dpi_scale)
                == ShortcutHit::Drag
            {
                HTCAPTION
            } else {
                HTCLIENT
            }
        }
        WM_SETCURSOR => {
            let idc = if ctx.st.hovered.is_some() {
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
            if ctx.st.handle_mouse_move(x, y, ctx.dpi_scale) {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            if ctx.st.hovered.take().is_some() {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            match ctx.st.handle_click(x, y, ctx.dpi_scale, ctx.cfg) {
                Some(ShortcutOutcome::Save) => {
                    ctx.saved = true;
                    PostQuitMessage(0);
                }
                Some(ShortcutOutcome::Cancel) => {
                    ctx.saved = false;
                    PostQuitMessage(0);
                }
                None => {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam as u16;
            if vk == VK_ESCAPE {
                if ctx.st.listening.take().is_some() {
                    InvalidateRect(hwnd, ptr::null(), 0);
                } else {
                    ctx.saved = false;
                    PostQuitMessage(0);
                }
                return 0;
            }
            if ctx.st.listening.is_some() {
                if let Some(name) = vk_to_key_name(vk) {
                    let ctrl = (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
                    let alt = (GetKeyState(VK_MENU as i32) as u16 & 0x8000) != 0;
                    let shift = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
                    if ctx.st.assign_key(ctx.cfg, ctrl, alt, shift, name) {
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                return 0;
            }
            if vk == VK_RETURN {
                ctx.cfg.sync_hotkeys_from_shortcuts();
                ctx.saved = true;
                PostQuitMessage(0);
            }
            0
        }
        WM_CLOSE => {
            ctx.saved = false;
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Opens the native Keyboard Shortcuts configuration window (`RustShot shortcut`) on Windows.
pub fn run_shortcuts_dialog(cfg: &mut AppConfig) -> Result<bool, i32> {
    cfg.sync_shortcuts_from_hotkeys();
    let monitors = enumerate_monitors();
    let dpi_scale = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .map_or(1.0f32, |m| (m.scale_milli as f32 / 1000.0).clamp(1.0, 4.0));
    let (w, h) = ShortcutDialogState::physical_size(dpi_scale);

    // SAFETY: Standard Win32 window + GDI lifecycle; all handles freed before return.
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(shortcuts_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: SHORTCUTS_CLASS_W.as_ptr(),
        };
        RegisterClassW(&wc);

        let font_h = -((13.0 * dpi_scale + 0.5) as i32);
        let face: [u16; 9] = [
            b'S' as u16, b'e' as u16, b'g' as u16, b'o' as u16, b'e' as u16, b' ' as u16,
            b'U' as u16, b'I' as u16, 0,
        ];
        let font_reg = CreateFontW(font_h, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
        let font_bold = CreateFontW(font_h, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());

        let mut ctx = ShortcutCtx {
            cfg,
            st: ShortcutDialogState::new(),
            saved: false,
            dpi_scale,
            w,
            h,
            buf: vec![0xFF18_1A1Fu32; (w as usize) * (h as usize)],
            font_reg,
            font_bold,
            backbuf: GdiBackbuffer::empty(),
        };

        let sx = (GetSystemMetrics(SM_CXSCREEN) - w as i32).max(0) / 2;
        let sy = (GetSystemMetrics(SM_CYSCREEN) - h as i32).max(0) / 2;
        let empty = [0u16; 1];

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            SHORTCUTS_CLASS_W.as_ptr(),
            empty.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            sx,
            sy,
            w as i32,
            h as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut ShortcutCtx<'_>).cast::<c_void>(),
        );
        if hwnd.is_null() {
            if !font_reg.is_null() { DeleteObject(font_reg); }
            if !font_bold.is_null() { DeleteObject(font_bold); }
            UnregisterClassW(SHORTCUTS_CLASS_W.as_ptr(), hinstance);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let corner = (24.0 * dpi_scale + 0.5) as i32;
        let rgn = CreateRoundRectRgn(0, 0, w as i32 + 1, h as i32 + 1, corner, corner);
        if !rgn.is_null() && SetWindowRgn(hwnd, rgn, 1) == 0 {
            DeleteObject(rgn);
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

        DestroyWindow(hwnd);
        UnregisterClassW(SHORTCUTS_CLASS_W.as_ptr(), hinstance);
        if !font_reg.is_null() { DeleteObject(font_reg); }
        if !font_bold.is_null() { DeleteObject(font_bold); }
        Ok(ctx.saved)
    }
}
