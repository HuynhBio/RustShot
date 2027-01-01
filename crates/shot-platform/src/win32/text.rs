//! Windows GDI UTF-8 / Vietnamese text rasterizer (zero external font crates).
//!
//! Renders Unicode text onto a temporary black top-down DIB using `Segoe UI` with
//! `ANTIALIASED_QUALITY` and extracts an 8-bit coverage alpha mask for `shot-core`.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::{FontFamily, TextGlyphEntry};
use windows_sys::Win32::Foundation::SIZE;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject,
    GetTextExtentPoint32W, SelectObject, SetBkColor, SetBkMode, SetTextColor, TextOutW,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, FF_DONTCARE, FW_BOLD, FW_NORMAL,
    OUT_DEFAULT_PRECIS, TRANSPARENT,
};

const FONT_SANS_W: &[u16] = &[
    b'S' as u16, b'e' as u16, b'g' as u16, b'o' as u16, b'e' as u16, b' ' as u16, b'U' as u16,
    b'I' as u16, 0,
];
const FONT_SERIF_W: &[u16] = &[
    b'G' as u16, b'e' as u16, b'o' as u16, b'r' as u16, b'g' as u16, b'i' as u16, b'a' as u16, 0,
];
const FONT_MONO_W: &[u16] = &[
    b'C' as u16, b'o' as u16, b'n' as u16, b's' as u16, b'o' as u16, b'l' as u16, b'a' as u16,
    b's' as u16, 0,
];

fn font_face_w(family: FontFamily) -> *const u16 {
    match family {
        FontFamily::Sans => FONT_SANS_W.as_ptr(),
        FontFamily::Serif => FONT_SERIF_W.as_ptr(),
        FontFamily::Mono => FONT_MONO_W.as_ptr(),
    }
}

/// Rasterizes `entry.text` into `entry.width`, `entry.height`, and `entry.alpha` via GDI.
pub fn rasterize_text_entry(entry: &mut TextGlyphEntry) {
    if entry.text.is_empty() {
        entry.width = 0;
        entry.height = 0;
        entry.alpha = Box::new([]);
        return;
    }

    let wide: Vec<u16> = entry.text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }

    // SAFETY: Standard Win32 GDI offscreen text measurement and DIB rasterization.
    // All GDI objects (DC, HFONT, HBITMAP) are selected out and deleted before return.
    unsafe {
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return;
        }

        let weight = if entry.bold { FW_BOLD } else { FW_NORMAL } as i32;
        let italic = u32::from(entry.italic);
        let font = CreateFontW(
            -(entry.font_size as i32),
            0,
            0,
            0,
            weight,
            italic,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            font_face_w(entry.font_family),
        );
        if font.is_null() {
            DeleteDC(dc);
            return;
        }

        let old_font = SelectObject(dc, font);
        let mut sz = SIZE { cx: 0, cy: 0 };
        let ok = GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32, &mut sz);
        if ok == 0 || sz.cx <= 0 || sz.cy <= 0 {
            SelectObject(dc, old_font);
            DeleteObject(font);
            DeleteDC(dc);
            return;
        }

        let w = (sz.cx as u32).saturating_add(4).min(4096);
        let h = (sz.cy as u32).saturating_add(4).min(1024);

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

        let mut bits: *mut c_void = ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            SelectObject(dc, old_font);
            DeleteObject(font);
            DeleteDC(dc);
            return;
        }

        let old_bmp = SelectObject(dc, bmp);
        let px_count = (w as usize) * (h as usize);
        ptr::write_bytes(bits.cast::<u8>(), 0, px_count * 4);

        SetBkMode(dc, TRANSPARENT as i32);
        SetBkColor(dc, 0x0000_0000);
        SetTextColor(dc, 0x00FF_FFFF);
        let _ = TextOutW(dc, 2, 2, wide.as_ptr(), wide.len() as i32);

        let src = core::slice::from_raw_parts(bits.cast::<u32>(), px_count);
        let mut alpha = vec![0u8; px_count].into_boxed_slice();
        for (dst, &px) in alpha.iter_mut().zip(src.iter()) {
            let b = px & 0xFF;
            let g = (px >> 8) & 0xFF;
            let r = (px >> 16) & 0xFF;
            *dst = r.max(g).max(b) as u8;
        }

        SelectObject(dc, old_bmp);
        DeleteObject(bmp);
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteDC(dc);

        entry.width = w;
        entry.height = h;
        entry.alpha = alpha;
    }
}

