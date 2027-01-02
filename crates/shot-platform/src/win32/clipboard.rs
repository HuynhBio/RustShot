//! Windows Clipboard (`CF_DIB` + `PNG` + `CF_UNICODETEXT`).
//!
//! Hands data ownership to the OS clipboard so the process can exit immediately (0 MB idle RAM).

use alloc::vec::Vec;
use core::ptr;

use shot_core::{err, RawImage, Rect};
use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatA, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;

/// Copies both `CF_DIB` (if `img` is provided) and registered `"PNG"` bytes to the clipboard.
pub fn copy_image(img: Option<(&RawImage, Rect)>, png_bytes: &[u8]) -> Result<(), i32> {
    // SAFETY: Standard Win32 clipboard sequence; `CloseClipboard` always runs before return.
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return Err(err::ERR_IO_FAILED);
        }
        let _ = EmptyClipboard();

        let mut ok_any = false;

        if !png_bytes.is_empty() {
            let png_fmt = RegisterClipboardFormatA(c"PNG".as_ptr().cast());
            if png_fmt != 0 && set_clipboard_bytes(png_fmt, png_bytes).is_ok() {
                ok_any = true;
            }
        }

        if let Some((raw, crop)) = img {
            if let Some(vis) = raw.clamp_crop(crop) {
                if set_clipboard_dib(raw, vis).is_ok() {
                    ok_any = true;
                }
            }
        }

        CloseClipboard();
        if ok_any {
            Ok(())
        } else {
            Err(err::ERR_IO_FAILED)
        }
    }
}

/// Copies UTF-8 text as `CF_UNICODETEXT` to the Windows clipboard.
pub fn copy_text(text: &str) -> Result<(), i32> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    // SAFETY: `wide` is a live, initialized `Vec<u16>`; reinterpreting as `len * 2` bytes is valid.
    let bytes = unsafe {
        core::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2)
    };

    // SAFETY: Standard Win32 clipboard sequence with guaranteed `CloseClipboard`.
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return Err(err::ERR_IO_FAILED);
        }
        let _ = EmptyClipboard();
        let res = set_clipboard_bytes(CF_UNICODETEXT, bytes);
        CloseClipboard();
        res
    }
}

unsafe fn set_clipboard_bytes(format: u32, data: &[u8]) -> Result<(), i32> {
    let hmem = GlobalAlloc(GMEM_MOVEABLE, data.len());
    if hmem.is_null() {
        return Err(err::ERR_ALLOC_FAILED);
    }
    let dst = GlobalLock(hmem);
    if dst.is_null() {
        GlobalFree(hmem);
        return Err(err::ERR_ALLOC_FAILED);
    }
    ptr::copy_nonoverlapping(data.as_ptr(), dst.cast::<u8>(), data.len());
    GlobalUnlock(hmem);

    if SetClipboardData(format, hmem).is_null() {
        GlobalFree(hmem);
        return Err(err::ERR_IO_FAILED);
    }
    Ok(())
}

unsafe fn set_clipboard_dib(img: &RawImage, vis: Rect) -> Result<(), i32> {
    let header_size = core::mem::size_of::<BITMAPINFOHEADER>();
    let row_bytes = (vis.w as usize).checked_mul(4).ok_or(err::ERR_ALLOC_FAILED)?;
    let pixel_bytes = row_bytes.checked_mul(vis.h as usize).ok_or(err::ERR_ALLOC_FAILED)?;
    let total = header_size.checked_add(pixel_bytes).ok_or(err::ERR_ALLOC_FAILED)?;

    let hmem = GlobalAlloc(GMEM_MOVEABLE, total);
    if hmem.is_null() {
        return Err(err::ERR_ALLOC_FAILED);
    }
    let dst = GlobalLock(hmem);
    if dst.is_null() {
        GlobalFree(hmem);
        return Err(err::ERR_ALLOC_FAILED);
    }

    let hdr = BITMAPINFOHEADER {
        biSize: header_size as u32,
        biWidth: vis.w as i32,
        // Positive height = standard bottom-up DIB expected by legacy Win32 clipboard apps.
        biHeight: vis.h as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: pixel_bytes as u32,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    ptr::write(dst.cast::<BITMAPINFOHEADER>(), hdr);

    let dst_px = dst.cast::<u8>().add(header_size).cast::<u32>();
    let src_stride = img.width as usize;
    let w = vis.w as usize;
    let h = vis.h as usize;
    for row in 0..h {
        // Flip vertically for bottom-up CF_DIB.
        let src_y = (vis.y as usize) + (h - 1 - row);
        let src_off = src_y * src_stride + (vis.x as usize);
        ptr::copy_nonoverlapping(img.pixels[src_off..].as_ptr(), dst_px.add(row * w), w);
    }
    GlobalUnlock(hmem);

    if SetClipboardData(CF_DIB, hmem).is_null() {
        GlobalFree(hmem);
        return Err(err::ERR_IO_FAILED);
    }
    Ok(())
}
