//! Native Win32 Dark-Themed Settings window (`RustShot --setting`).
//!
//! Styled to match RustShot Theme v2 (`#181A1F` surface, `#32363F` borders, `#EA580C` Rust Orange CTA).
//! 100% Event-Driven (`GetMessageW`), zero external GUI crates, live EN/VI switching.

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::{err, AppConfig, DefaultCaptureMode, Language};
use windows_sys::Win32::Foundation::{FreeLibrary, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, InvalidateRect, LineTo, MoveToEx, RoundRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, HPEN, PAINTSTRUCT,
    PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryA};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowTextW, LoadCursorW, PostQuitMessage,
    RegisterClassW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW,
    ShowWindow, TranslateMessage, UnregisterClassW, CREATESTRUCTW, GWLP_USERDATA, IDC_ARROW, MSG,
    SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_KEYDOWN, WM_NCCREATE, WM_PAINT,
    WNDCLASSW, WS_CAPTION, WS_CHILD, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

const SETTINGS_CLASS_W: &[u16] = &[
    b'R' as u16,
    b'u' as u16,
    b's' as u16,
    b't' as u16,
    b'S' as u16,
    b'h' as u16,
    b'o' as u16,
    b't' as u16,
    b'S' as u16,
    b'e' as u16,
    b't' as u16,
    0,
];

const WIN_W: i32 = 446;
const WIN_H: i32 = 368;

// Win32 COLORREF (0x00BBGGRR) matching RustShot Theme v2 (`theme.rs`).
const COL_BG: u32 = 0x001F_1A18;          // #181A1F
const COL_INPUT_BG: u32 = 0x002C_2522;    // #22252C
const COL_BTN_BG: u32 = 0x0034_2C28;      // #282C34
const COL_BORDER: u32 = 0x003F_3632;      // #32363F
const COL_DIVIDER: u32 = 0x003A_312D;     // #2D313A
const COL_ORANGE: u32 = 0x000C_58EA;      // #EA580C
const COL_ORANGE_DARK: u32 = 0x000C_41C2; // #C2410C
const COL_TEXT: u32 = 0x00EB_E7E5;        // #E5E7EB
const COL_TEXT_MUTED: u32 = 0x00AF_A39C;  // #9CA3AF
const COL_WHITE: u32 = 0x00FF_FFFF;       // #FFFFFF

const WM_SETFONT: u32 = 0x0030;
const WM_DRAWITEM: u32 = 0x002B;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORLISTBOX: u32 = 0x0134;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_CTLCOLORSTATIC: u32 = 0x0138;

const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_SETCURSEL: u32 = 0x014E;
const CBN_SELCHANGE: u16 = 1;

const CBS_DROPDOWNLIST: u32 = 0x0003;
const ES_AUTOHSCROLL: u32 = 0x0080;
const BS_OWNERDRAW: u32 = 0x000B;
const ODS_SELECTED: u32 = 0x0001;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_CAPTION_COLOR: u32 = 35;

const ID_CB_MODE: isize = 101;
const ID_CB_LANG: isize = 102;
const ID_ED_HK_REGION: isize = 103;
const ID_ED_HK_FULL: isize = 104;
const ID_ED_HK_WINDOW: isize = 105;
const ID_BTN_SAVE: isize = 201;
const ID_BTN_CANCEL: isize = 202;

type DwmSetWindowAttributeFn =
    unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32;

#[repr(C)]
struct DrawItemStruct {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: HWND,
    hdc: HDC,
    rc_item: RECT,
    item_data: usize,
}

struct SettingsCtx<'a> {
    cfg: &'a mut AppConfig,
    saved: bool,
    lang: Language,
    br_bg: HBRUSH,
    br_input: HBRUSH,
    br_btn: HBRUSH,
    br_orange: HBRUSH,
    br_orange_dark: HBRUSH,
    pen_border: HPEN,
    pen_divider: HPEN,
    pen_orange: HPEN,
    font_body: HFONT,
    font_bold: HFONT,
    font_title: HFONT,
    lbl_subtitle: HWND,
    lbl_mode: HWND,
    lbl_lang: HWND,
    lbl_hk_title: HWND,
    lbl_hk_region: HWND,
    lbl_hk_full: HWND,
    lbl_hk_window: HWND,
    cb_mode: HWND,
    cb_lang: HWND,
    ed_hk_region: HWND,
    ed_hk_full: HWND,
    ed_hk_window: HWND,
    btn_save: HWND,
    btn_cancel: HWND,
}

fn to_wide(s: &str) -> Vec<u16> {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    v
}

unsafe fn set_text(hwnd: HWND, s: &str) {
    let w = to_wide(s);
    SetWindowTextW(hwnd, w.as_ptr());
}

unsafe fn read_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

unsafe fn add_cb_item(cb: HWND, s: &str) {
    let w = to_wide(s);
    SendMessageW(cb, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
}

unsafe fn enable_dark_titlebar(hwnd: HWND) {
    let dll = LoadLibraryA(b"dwmapi.dll\0".as_ptr());
    if dll.is_null() {
        return;
    }
    if let Some(sym) = GetProcAddress(dll, b"DwmSetWindowAttribute\0".as_ptr()) {
        let set_attr: DwmSetWindowAttributeFn = core::mem::transmute(sym);
        let dark: u32 = 1;
        let _ = set_attr(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const u32).cast::<c_void>(),
            4,
        );
        let cap_col: u32 = COL_BG;
        let _ = set_attr(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&cap_col as *const u32).cast::<c_void>(),
            4,
        );
    }
    FreeLibrary(dll);
}

unsafe fn apply_language_labels(hwnd: HWND, ctx: &mut SettingsCtx<'_>, lang: Language) {
    ctx.lang = lang;
    let mode_sel = SendMessageW(ctx.cb_mode, CB_GETCURSEL, 0, 0).max(0);
    SendMessageW(ctx.cb_mode, CB_RESETCONTENT, 0, 0);
    match lang {
        Language::En => {
            set_text(hwnd, "RustShot Settings");
            set_text(ctx.lbl_subtitle, "Preferences & Capture Hotkeys");
            set_text(ctx.lbl_mode, "Default capture mode");
            set_text(ctx.lbl_lang, "Interface language");
            set_text(ctx.lbl_hk_title, "CAPTURE HOTKEYS");
            set_text(ctx.lbl_hk_region, "Region / GUI");
            set_text(ctx.lbl_hk_full, "Fullscreen");
            set_text(ctx.lbl_hk_window, "Active Window");
            set_text(ctx.btn_save, "Save");
            set_text(ctx.btn_cancel, "Cancel");
            add_cb_item(ctx.cb_mode, "Region (Interactive GUI)");
            add_cb_item(ctx.cb_mode, "Fullscreen (All monitors)");
            add_cb_item(ctx.cb_mode, "Active Window");
        }
        Language::Vi => {
            set_text(hwnd, "Cài đặt RustShot");
            set_text(ctx.lbl_subtitle, "Tùy chỉnh chế độ chụp & phím tắt");
            set_text(ctx.lbl_mode, "Chế độ chụp mặc định");
            set_text(ctx.lbl_lang, "Ngôn ngữ giao diện");
            set_text(ctx.lbl_hk_title, "PHÍM TẮT CÁC CHẾ ĐỘ CHỤP");
            set_text(ctx.lbl_hk_region, "Chụp vùng (GUI)");
            set_text(ctx.lbl_hk_full, "Toàn màn hình");
            set_text(ctx.lbl_hk_window, "Chụp riêng 1 cửa sổ");
            set_text(ctx.btn_save, "Lưu");
            set_text(ctx.btn_cancel, "Hủy");
            add_cb_item(ctx.cb_mode, "Chọn vùng (Giao diện tương tác)");
            add_cb_item(ctx.cb_mode, "Toàn màn hình");
            add_cb_item(ctx.cb_mode, "Chụp riêng 1 cửa sổ");
        }
    }
    SendMessageW(ctx.cb_mode, CB_SETCURSEL, mode_sel as WPARAM, 0);
    InvalidateRect(ctx.btn_save, ptr::null(), 1);
    InvalidateRect(ctx.btn_cancel, ptr::null(), 1);
}

unsafe fn commit_and_close(ctx: &mut SettingsCtx<'_>) {
    let mode_idx = SendMessageW(ctx.cb_mode, CB_GETCURSEL, 0, 0);
    ctx.cfg.default_mode = match mode_idx {
        1 => DefaultCaptureMode::Fullscreen,
        2 => DefaultCaptureMode::Window,
        _ => DefaultCaptureMode::Region,
    };
    let lang_idx = SendMessageW(ctx.cb_lang, CB_GETCURSEL, 0, 0);
    ctx.cfg.language = if lang_idx == 1 {
        Language::Vi
    } else {
        Language::En
    };
    let r = read_text(ctx.ed_hk_region);
    if !r.is_empty() {
        ctx.cfg.hotkey_region = r;
    }
    let f = read_text(ctx.ed_hk_full);
    if !f.is_empty() {
        ctx.cfg.hotkey_full = f;
    }
    let w = read_text(ctx.ed_hk_window);
    if !w.is_empty() {
        ctx.cfg.hotkey_window = w;
    }
    ctx.saved = true;
    PostQuitMessage(0);
}

unsafe fn draw_owner_button(dis: &DrawItemStruct, ctx: &SettingsCtx<'_>) {
    let is_save = dis.ctl_id as isize == ID_BTN_SAVE;
    let is_pressed = (dis.item_state & ODS_SELECTED) != 0;

    // Clear corners with window background before drawing rounded pill.
    FillRect(dis.hdc, &dis.rc_item, ctx.br_bg);

    let (fill_br, border_pen, txt_col) = if is_save {
        (
            if is_pressed {
                ctx.br_orange_dark
            } else {
                ctx.br_orange
            },
            ctx.pen_orange,
            COL_WHITE,
        )
    } else {
        (
            if is_pressed { ctx.br_input } else { ctx.br_btn },
            ctx.pen_border,
            COL_TEXT,
        )
    };

    let old_br = SelectObject(dis.hdc, fill_br);
    let old_pen = SelectObject(dis.hdc, border_pen);
    RoundRect(
        dis.hdc,
        dis.rc_item.left,
        dis.rc_item.top,
        dis.rc_item.right,
        dis.rc_item.bottom,
        12,
        12,
    );
    SelectObject(dis.hdc, old_br);
    SelectObject(dis.hdc, old_pen);

    let mut buf = [0u16; 32];
    let n = GetWindowTextW(dis.hwnd_item, buf.as_mut_ptr(), buf.len() as i32);
    if n > 0 {
        let old_font = SelectObject(
            dis.hdc,
            if is_save {
                ctx.font_bold
            } else {
                ctx.font_body
            },
        );
        SetBkMode(dis.hdc, TRANSPARENT as i32);
        SetTextColor(dis.hdc, txt_col);
        let mut rc = dis.rc_item;
        DrawTextW(
            dis.hdc,
            buf.as_ptr(),
            n,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(dis.hdc, old_font);
    }
}

unsafe fn draw_input_frame(hdc: HDC, ctx: &SettingsCtx<'_>, x: i32, y: i32, w: i32, h: i32) {
    let old_br = SelectObject(hdc, ctx.br_input);
    let old_pen = SelectObject(hdc, ctx.pen_border);
    RoundRect(hdc, x, y, x + w, y + h, 8, 8);
    SelectObject(hdc, old_br);
    SelectObject(hdc, old_pen);
}

unsafe extern "system" fn settings_wnd_proc(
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
    let ctx = &mut *(ptr_val as *mut SettingsCtx<'_>);

    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = core::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                FillRect(hdc, &ps.rcPaint, ctx.br_bg);

                // Orange accent bar next to header title.
                let accent_rc = RECT {
                    left: 20,
                    top: 16,
                    right: 24,
                    bottom: 42,
                };
                FillRect(hdc, &accent_rc, ctx.br_orange);

                // Crisp "RustShot" title.
                let old_font = SelectObject(hdc, ctx.font_title);
                SetBkMode(hdc, TRANSPARENT as i32);
                SetTextColor(hdc, COL_WHITE);
                let title_w = to_wide("RustShot");
                let mut trc = RECT {
                    left: 34,
                    top: 12,
                    right: 220,
                    bottom: 34,
                };
                DrawTextW(hdc, title_w.as_ptr(), 8, &mut trc, DT_SINGLELINE);
                SelectObject(hdc, old_font);

                // Subtle horizontal dividers matching Theme v2 (`#2D313A`).
                let old_pen = SelectObject(hdc, ctx.pen_divider);
                for y in [56, 146, 272] {
                    MoveToEx(hdc, 20, y, ptr::null_mut());
                    LineTo(hdc, WIN_W - 36, y);
                }
                SelectObject(hdc, old_pen);

                // Flat dark rounded borders around the 3 hotkey EDIT inputs.
                for y in [180, 212, 244] {
                    draw_input_frame(hdc, ctx, 184, y, 224, 24);
                }

                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            let ctrl = lparam as HWND;
            SetBkMode(hdc, TRANSPARENT as i32);
            let col = if ctrl == ctx.lbl_hk_title {
                COL_ORANGE
            } else if ctrl == ctx.lbl_subtitle {
                COL_TEXT_MUTED
            } else {
                COL_TEXT
            };
            SetTextColor(hdc, col);
            ctx.br_bg as LRESULT
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let hdc = wparam as HDC;
            SetTextColor(hdc, COL_WHITE);
            SetBkColor(hdc, COL_INPUT_BG);
            ctx.br_input as LRESULT
        }
        WM_CTLCOLORBTN => ctx.br_bg as LRESULT,
        WM_DRAWITEM => {
            if lparam != 0 {
                let dis = &*(lparam as *const DrawItemStruct);
                draw_owner_button(dis, ctx);
                return 1;
            }
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as isize;
            let notify = ((wparam >> 16) & 0xFFFF) as u16;
            if id == ID_BTN_SAVE {
                commit_and_close(ctx);
                return 0;
            }
            if id == ID_BTN_CANCEL {
                ctx.saved = false;
                PostQuitMessage(0);
                return 0;
            }
            if id == ID_CB_LANG && notify == CBN_SELCHANGE {
                let sel = SendMessageW(ctx.cb_lang, CB_GETCURSEL, 0, 0);
                let lang = if sel == 1 { Language::Vi } else { Language::En };
                apply_language_labels(hwnd, ctx, lang);
                return 0;
            }
            0
        }
        WM_KEYDOWN => {
            let vk = wparam as u16;
            if vk == VK_ESCAPE {
                ctx.saved = false;
                PostQuitMessage(0);
                return 0;
            }
            if vk == VK_RETURN {
                commit_and_close(ctx);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            ctx.saved = false;
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Opens a compact Theme-v2-styled native Win32 Settings window; returns `Ok(true)` if saved.
pub fn run_settings_dialog(cfg: &mut AppConfig) -> Result<bool, i32> {
    // SAFETY: Standard Win32 window + GDI resource lifecycle; every handle is freed before return.
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(ptr::null());
        let br_bg = CreateSolidBrush(COL_BG);
        let br_input = CreateSolidBrush(COL_INPUT_BG);
        let br_btn = CreateSolidBrush(COL_BTN_BG);
        let br_orange = CreateSolidBrush(COL_ORANGE);
        let br_orange_dark = CreateSolidBrush(COL_ORANGE_DARK);
        let pen_border = CreatePen(PS_SOLID, 1, COL_BORDER);
        let pen_divider = CreatePen(PS_SOLID, 1, COL_DIVIDER);
        let pen_orange = CreatePen(PS_SOLID, 1, COL_ORANGE);

        let font_name = to_wide("Segoe UI");
        let font_body = CreateFontW(-14, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, font_name.as_ptr());
        let font_bold = CreateFontW(-13, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, font_name.as_ptr());
        let font_title =
            CreateFontW(-18, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, font_name.as_ptr());

        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(settings_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: br_bg,
            lpszMenuName: ptr::null(),
            lpszClassName: SETTINGS_CLASS_W.as_ptr(),
        };
        RegisterClassW(&wc);

        let init_lang = cfg.language;
        let mut ctx = SettingsCtx {
            cfg,
            saved: false,
            lang: init_lang,
            br_bg,
            br_input,
            br_btn,
            br_orange,
            br_orange_dark,
            pen_border,
            pen_divider,
            pen_orange,
            font_body,
            font_bold,
            font_title,
            lbl_subtitle: ptr::null_mut(),
            lbl_mode: ptr::null_mut(),
            lbl_lang: ptr::null_mut(),
            lbl_hk_title: ptr::null_mut(),
            lbl_hk_region: ptr::null_mut(),
            lbl_hk_full: ptr::null_mut(),
            lbl_hk_window: ptr::null_mut(),
            cb_mode: ptr::null_mut(),
            cb_lang: ptr::null_mut(),
            ed_hk_region: ptr::null_mut(),
            ed_hk_full: ptr::null_mut(),
            ed_hk_window: ptr::null_mut(),
            btn_save: ptr::null_mut(),
            btn_cancel: ptr::null_mut(),
        };

        let sx = (GetSystemMetrics(SM_CXSCREEN) - WIN_W).max(0) / 2;
        let sy = (GetSystemMetrics(SM_CYSCREEN) - WIN_H).max(0) / 2;
        let title = to_wide("RustShot Settings");

        let hwnd = CreateWindowExW(
            0,
            SETTINGS_CLASS_W.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            sx,
            sy,
            WIN_W,
            WIN_H,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            (&mut ctx as *mut SettingsCtx<'_>).cast::<c_void>(),
        );
        if hwnd.is_null() {
            UnregisterClassW(SETTINGS_CLASS_W.as_ptr(), hinstance);
            for obj in [
                br_bg,
                br_input,
                br_btn,
                br_orange,
                br_orange_dark,
                pen_border,
                pen_divider,
                pen_orange,
                font_body,
                font_bold,
                font_title,
            ] {
                if !obj.is_null() {
                    DeleteObject(obj);
                }
            }
            return Err(err::ERR_CAPTURE_FAILED);
        }

        enable_dark_titlebar(hwnd);

        let cls_static = to_wide("STATIC");
        let cls_combo = to_wide("COMBOBOX");
        let cls_edit = to_wide("EDIT");
        let cls_btn = to_wide("BUTTON");
        let empty = [0u16; 1];

        let mk_ctrl = |cls: &[u16],
                       style: u32,
                       x: i32,
                       y: i32,
                       w: i32,
                       h: i32,
                       id: isize,
                       font: HFONT|
         -> HWND {
            let c = CreateWindowExW(
                0,
                cls.as_ptr(),
                empty.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                x,
                y,
                w,
                h,
                hwnd,
                id as *mut c_void,
                hinstance,
                ptr::null(),
            );
            if !c.is_null() && !font.is_null() {
                SendMessageW(c, WM_SETFONT, font as WPARAM, 1);
            }
            c
        };

        ctx.lbl_subtitle = mk_ctrl(&cls_static, 0, 34, 32, 340, 18, 0, font_body);

        ctx.lbl_mode = mk_ctrl(&cls_static, 0, 22, 74, 155, 22, 0, font_body);
        ctx.cb_mode = mk_ctrl(
            &cls_combo,
            CBS_DROPDOWNLIST | WS_TABSTOP,
            184,
            70,
            224,
            140,
            ID_CB_MODE,
            font_body,
        );

        ctx.lbl_lang = mk_ctrl(&cls_static, 0, 22, 110, 155, 22, 0, font_body);
        ctx.cb_lang = mk_ctrl(
            &cls_combo,
            CBS_DROPDOWNLIST | WS_TABSTOP,
            184,
            106,
            224,
            120,
            ID_CB_LANG,
            font_body,
        );

        ctx.lbl_hk_title = mk_ctrl(&cls_static, 0, 22, 156, 360, 18, 0, font_bold);

        ctx.lbl_hk_region = mk_ctrl(&cls_static, 0, 22, 184, 155, 20, 0, font_body);
        ctx.ed_hk_region = mk_ctrl(
            &cls_edit,
            ES_AUTOHSCROLL | WS_TABSTOP,
            190,
            184,
            212,
            18,
            ID_ED_HK_REGION,
            font_body,
        );

        ctx.lbl_hk_full = mk_ctrl(&cls_static, 0, 22, 216, 155, 20, 0, font_body);
        ctx.ed_hk_full = mk_ctrl(
            &cls_edit,
            ES_AUTOHSCROLL | WS_TABSTOP,
            190,
            216,
            212,
            18,
            ID_ED_HK_FULL,
            font_body,
        );

        ctx.lbl_hk_window = mk_ctrl(&cls_static, 0, 22, 248, 155, 20, 0, font_body);
        ctx.ed_hk_window = mk_ctrl(
            &cls_edit,
            ES_AUTOHSCROLL | WS_TABSTOP,
            190,
            248,
            212,
            18,
            ID_ED_HK_WINDOW,
            font_body,
        );

        ctx.btn_cancel = mk_ctrl(
            &cls_btn,
            BS_OWNERDRAW | WS_TABSTOP,
            224,
            286,
            88,
            32,
            ID_BTN_CANCEL,
            font_body,
        );
        ctx.btn_save = mk_ctrl(
            &cls_btn,
            BS_OWNERDRAW | WS_TABSTOP,
            320,
            286,
            88,
            32,
            ID_BTN_SAVE,
            font_bold,
        );

        add_cb_item(ctx.cb_lang, "English");
        add_cb_item(ctx.cb_lang, "Tiếng Việt");
        let lang_idx = match ctx.cfg.language {
            Language::En => 0,
            Language::Vi => 1,
        };
        SendMessageW(ctx.cb_lang, CB_SETCURSEL, lang_idx, 0);

        apply_language_labels(hwnd, &mut ctx, init_lang);
        let mode_idx = match ctx.cfg.default_mode {
            DefaultCaptureMode::Region => 0,
            DefaultCaptureMode::Fullscreen => 1,
            DefaultCaptureMode::Window => 2,
        };
        SendMessageW(ctx.cb_mode, CB_SETCURSEL, mode_idx, 0);

        set_text(ctx.ed_hk_region, &ctx.cfg.hotkey_region);
        set_text(ctx.ed_hk_full, &ctx.cfg.hotkey_full);
        set_text(ctx.ed_hk_window, &ctx.cfg.hotkey_window);

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);

        let mut msg: MSG = core::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        DestroyWindow(hwnd);
        UnregisterClassW(SETTINGS_CLASS_W.as_ptr(), hinstance);
        for obj in [
            br_bg,
            br_input,
            br_btn,
            br_orange,
            br_orange_dark,
            pen_border,
            pen_divider,
            pen_orange,
            font_body,
            font_bold,
            font_title,
        ] {
            if !obj.is_null() {
                DeleteObject(obj);
            }
        }

        Ok(ctx.saved)
    }
}
