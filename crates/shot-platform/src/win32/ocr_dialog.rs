//! Native Windows UTF-16 OCR Result Preview & Edit Window (`Shift + Click` on OCR button).
//!
//! Uses standard Win32 `EDIT` + `BUTTON` controls (0 external crates, < 2 KB binary cost).

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::{err, Language};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetStockObject, DEFAULT_GUI_FONT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, LoadCursorW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, UnregisterClassW, CREATESTRUCTW, GWLP_USERDATA, IDC_ARROW, MSG,
    SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_KEYDOWN, WM_NCCREATE, WM_SETFONT,
    WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use super::clipboard::copy_text;
use super::io::write_file_bytes;

const CLASS_W: &[u16] = &[
    b'R' as u16, b'S' as u16, b'O' as u16, b'c' as u16, b'r' as u16, b'D' as u16, b'l' as u16,
    b'g' as u16, 0,
];
const EDIT_CLASS_W: &[u16] = &[b'E' as u16, b'D' as u16, b'I' as u16, b'T' as u16, 0];
const BTN_CLASS_W: &[u16] = &[
    b'B' as u16, b'U' as u16, b'T' as u16, b'T' as u16, b'O' as u16, b'N' as u16, 0,
];

const ID_EDIT: usize = 100;
const ID_COPY: usize = 101;
const ID_SAVE: usize = 102;
const ID_CLOSE: usize = 103;
const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_WANTRETURN: u32 = 0x1000;

struct OcrDlgCtx<'a> {
    hwnd_edit: HWND,
    default_dir: &'a str,
}

fn to_wide_z(s: &str) -> Vec<u16> {
    let mut w: Vec<u16> = s.encode_utf16().collect();
    w.push(0);
    w
}

unsafe fn read_edit_utf8(hwnd_edit: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd_edit);
    if len <= 0 {
        return String::new();
    }
    let mut buf = alloc::vec![0u16; (len as usize) + 1];
    let got = GetWindowTextW(hwnd_edit, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..got.max(0) as usize])
}

unsafe extern "system" fn ocr_dlg_proc(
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
    let ctx = &mut *(ptr_val as *mut OcrDlgCtx<'_>);
    match msg {
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            if id == ID_COPY {
                let text = read_edit_utf8(ctx.hwnd_edit);
                let _ = copy_text(&text);
                PostQuitMessage(0);
            } else if id == ID_SAVE {
                let text = read_edit_utf8(ctx.hwnd_edit);
                let mut path = String::from(ctx.default_dir);
                if !path.is_empty() && !path.ends_with('\\') && !path.ends_with('/') {
                    path.push('\\');
                }
                path.push_str("rustshot_ocr.txt");
                let _ = write_file_bytes(&path, text.as_bytes());
                let _ = copy_text(&text);
                PostQuitMessage(0);
            } else if id == ID_CLOSE {
                PostQuitMessage(0);
            }
            0
        }
        WM_KEYDOWN => {
            if (wparam as u16) == VK_ESCAPE {
                PostQuitMessage(0);
            }
            0
        }
        WM_CLOSE => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Opens the compact native OCR Preview & Edit dialog (`Copy`, `Save .txt`, `Close`).
pub fn run_ocr_preview_dialog(
    initial_text: &str,
    default_dir: &str,
    lang: Language,
) -> Result<(), i32> {
    // Normalize `\n` to `\r\n` for Win32 multiline EDIT control.
    let mut crlf = String::with_capacity(initial_text.len() + 32);
    for ch in initial_text.chars() {
        if ch == '\n' {
            crlf.push_str("\r\n");
        } else if ch != '\r' {
            crlf.push(ch);
        }
    }

    let mut ctx = OcrDlgCtx {
        hwnd_edit: ptr::null_mut(),
        default_dir,
    };

    // SAFETY: Standard Win32 dialog lifecycle; window and class cleaned up before return.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(ocr_dlg_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: CLASS_W.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = 560i32;
        let h = 360i32;
        let sx = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
        let sy = (GetSystemMetrics(SM_CYSCREEN) - h) / 2;
        let title = to_wide_z(match lang {
            Language::Vi => "RustShot — Kết quả quét chữ OCR",
            Language::En => "RustShot — OCR Text Result",
        });

        let ctx_ptr = &mut ctx as *mut OcrDlgCtx<'_>;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            CLASS_W.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            sx.max(0),
            sy.max(0),
            w,
            h,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ctx_ptr.cast::<c_void>(),
        );
        if hwnd.is_null() {
            UnregisterClassW(CLASS_W.as_ptr(), hinst);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let font = GetStockObject(DEFAULT_GUI_FONT);
        let init_w = to_wide_z(&crlf);
        let hwnd_edit = CreateWindowExW(
            0,
            EDIT_CLASS_W.as_ptr(),
            init_w.as_ptr(),
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_VSCROLL
                | WS_TABSTOP
                | ES_MULTILINE
                | ES_AUTOVSCROLL
                | ES_WANTRETURN,
            12,
            12,
            520,
            262,
            hwnd,
            ID_EDIT as _,
            hinst,
            ptr::null(),
        );
        (*ctx_ptr).hwnd_edit = hwnd_edit;
        if !hwnd_edit.is_null() && !font.is_null() {
            SendMessageW(hwnd_edit, WM_SETFONT, font as WPARAM, 1);
        }

        let lbl_copy = to_wide_z(match lang {
            Language::Vi => "Sao chép",
            Language::En => "Copy",
        });
        let lbl_save = to_wide_z(match lang {
            Language::Vi => "Lưu .txt",
            Language::En => "Save .txt",
        });
        let lbl_close = to_wide_z(match lang {
            Language::Vi => "Đóng",
            Language::En => "Close",
        });
        let btns = [
            (ID_COPY, &lbl_copy, 224, 284, 96),
            (ID_SAVE, &lbl_save, 330, 284, 96),
            (ID_CLOSE, &lbl_close, 436, 284, 96),
        ];
        for (id, lbl, bx, by, bw) in btns {
            let b = CreateWindowExW(
                0,
                BTN_CLASS_W.as_ptr(),
                lbl.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                bx,
                by,
                bw,
                28,
                hwnd,
                id as _,
                hinst,
                ptr::null(),
            );
            if !b.is_null() && !font.is_null() {
                SendMessageW(b, WM_SETFONT, font as WPARAM, 1);
            }
        }

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        if !hwnd_edit.is_null() {
            SetFocus(hwnd_edit);
        }

        let mut msg: MSG = core::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        DestroyWindow(hwnd);
        UnregisterClassW(CLASS_W.as_ptr(), hinst);
    }
    Ok(())
}

