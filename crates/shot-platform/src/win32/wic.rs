//! Windows Imaging Component (`windowscodecs.dll`) PNG encoder.
//!
//! Encodes cropped `RawImage` regions directly without cloning the full framebuffer.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::{err, RawImage, Rect};
use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, GetHGlobalFromStream,
};
use windows_sys::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

use super::com::{ComGuard, ComPtr, IUnknownVtbl};

const CLSID_WIC_IMAGING_FACTORY: GUID =
    GUID::from_u128(0xcacaf262_9370_4615_a13b_9f5539da4c0a);
const IID_IWIC_IMAGING_FACTORY: GUID =
    GUID::from_u128(0xec5ec8a9_c395_4314_9c77_54d7a935ff70);
const GUID_CONTAINER_FORMAT_PNG: GUID =
    GUID::from_u128(0x1b7cfaf4_713f_473c_bbcd_6137425faeaf);
/// `GUID_WICPixelFormat32bppBGRA`: 4 bytes/pixel BGRA layout natively supported by WIC PNG encoder.
const GUID_WIC_PIXEL_FORMAT_32BPP_BGRA: GUID =
    GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90f);
/// `GUID_WICPixelFormat24bppBGR`: 3 bytes/pixel fallback if WIC negotiates 24bpp.
const GUID_WIC_PIXEL_FORMAT_24BPP_BGR: GUID =
    GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc90c);

#[inline]
fn guid_eq(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

const WIC_BITMAP_ENCODER_NO_CACHE: u32 = 2;
const VT_UI1: u16 = 17;
const WIC_PNG_FILTER_SUB: u8 = 2;

const FILTER_OPTION_W: [u16; 13] = [
    b'F' as u16,
    b'i' as u16,
    b'l' as u16,
    b't' as u16,
    b'e' as u16,
    b'r' as u16,
    b'O' as u16,
    b'p' as u16,
    b't' as u16,
    b'i' as u16,
    b'o' as u16,
    b'n' as u16,
    0,
];

#[repr(C)]
struct PropBag2 {
    dw_type: u32,
    vt: u16,
    cf_type: u16,
    dw_hint: u32,
    pstr_name: *mut u16,
    clsid: GUID,
}

#[repr(C)]
struct VariantUi1 {
    vt: u16,
    reserved: [u16; 3],
    val: u64,
    pad: u64,
}

#[repr(C)]
struct IPropertyBag2Vtbl {
    unknown: IUnknownVtbl,
    _read: usize,
    write: unsafe extern "system" fn(*mut c_void, u32, *mut PropBag2, *mut VariantUi1) -> i32,
}

#[repr(C)]
struct IWICImagingFactoryVtbl {
    unknown: IUnknownVtbl,
    _create_decoder_from_filename: usize,
    create_decoder_from_stream: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const GUID,
        u32,
        *mut *mut c_void,
    ) -> i32,
    _slots_5_to_7: [usize; 3],
    create_encoder: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        *const GUID,
        *mut *mut c_void,
    ) -> i32,
    _create_palette: usize,
    create_format_converter:
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct IWICBitmapDecoderVtbl {
    unknown: IUnknownVtbl,
    _slots_3_to_12: [usize; 10],
    get_frame: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct IWICBitmapSourceVtbl {
    unknown: IUnknownVtbl,
    get_size: unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32,
    _get_pixel_format: usize,
    _get_resolution: usize,
    _copy_palette: usize,
    copy_pixels:
        unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> i32,
}

#[repr(C)]
struct IWICFormatConverterVtbl {
    source: IWICBitmapSourceVtbl,
    initialize: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const GUID,
        u32,
        *mut c_void,
        f64,
        u32,
    ) -> i32,
}

#[repr(C)]
struct IWICBitmapEncoderVtbl {
    unknown: IUnknownVtbl,
    initialize: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) -> i32,
    _slots_4_to_9: [usize; 6],
    create_new_frame:
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut *mut c_void) -> i32,
    commit: unsafe extern "system" fn(*mut c_void) -> i32,
}

#[repr(C)]
struct IWICBitmapFrameEncodeVtbl {
    unknown: IUnknownVtbl,
    initialize: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    set_size: unsafe extern "system" fn(*mut c_void, u32, u32) -> i32,
    _set_resolution: usize,
    set_pixel_format: unsafe extern "system" fn(*mut c_void, *mut GUID) -> i32,
    _slots_7_to_9: [usize; 3],
    write_pixels: unsafe extern "system" fn(*mut c_void, u32, u32, u32, *const u8) -> i32,
    _write_source: usize,
    commit: unsafe extern "system" fn(*mut c_void) -> i32,
}

/// Encodes `crop` (in local `RawImage` coordinates) to PNG bytes via WIC.
pub fn encode_png(img: &RawImage, crop: Rect) -> Result<Vec<u8>, i32> {
    let crop = img.clamp_crop(crop).ok_or(err::ERR_INVALID_ARG)?;
    let _com = ComGuard::init_sta()?;

    // SAFETY: Standard WIC COM pipeline; all interfaces are RAII-managed by `ComPtr`.
    unsafe {
        let mut factory_raw: *mut c_void = ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_WIC_IMAGING_FACTORY,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IWIC_IMAGING_FACTORY,
            &mut factory_raw,
        );
        if hr < 0 {
            return Err(hr);
        }
        let factory = ComPtr::<IWICImagingFactoryVtbl>::from_raw(factory_raw)
            .ok_or(err::ERR_ENCODE_FAILED)?;

        let mut stream_raw: *mut c_void = ptr::null_mut();
        let hr = CreateStreamOnHGlobal(ptr::null_mut(), 1, &mut stream_raw);
        if hr < 0 {
            return Err(hr);
        }
        let stream =
            ComPtr::<IUnknownVtbl>::from_raw(stream_raw).ok_or(err::ERR_ENCODE_FAILED)?;

        let mut encoder_raw: *mut c_void = ptr::null_mut();
        let hr = (factory.vtbl().create_encoder)(
            factory.as_raw(),
            &GUID_CONTAINER_FORMAT_PNG,
            ptr::null(),
            &mut encoder_raw,
        );
        if hr < 0 {
            return Err(hr);
        }
        let encoder = ComPtr::<IWICBitmapEncoderVtbl>::from_raw(encoder_raw)
            .ok_or(err::ERR_ENCODE_FAILED)?;

        let hr = (encoder.vtbl().initialize)(
            encoder.as_raw(),
            stream.as_raw(),
            WIC_BITMAP_ENCODER_NO_CACHE,
        );
        if hr < 0 {
            return Err(hr);
        }

        let mut frame_raw: *mut c_void = ptr::null_mut();
        let mut props_raw: *mut c_void = ptr::null_mut();
        let hr = (encoder.vtbl().create_new_frame)(
            encoder.as_raw(),
            &mut frame_raw,
            &mut props_raw,
        );
        if hr < 0 {
            return Err(hr);
        }
        let frame = ComPtr::<IWICBitmapFrameEncodeVtbl>::from_raw(frame_raw)
            .ok_or(err::ERR_ENCODE_FAILED)?;
        let props = ComPtr::<IPropertyBag2Vtbl>::from_raw(props_raw);

        if let Some(ref bag) = props {
            let mut opt_name = FILTER_OPTION_W;
            let mut pb = PropBag2 {
                dw_type: 0,
                vt: 0,
                cf_type: 0,
                dw_hint: 0,
                pstr_name: opt_name.as_mut_ptr(),
                clsid: GUID::from_u128(0),
            };
            let mut var = VariantUi1 {
                vt: VT_UI1,
                reserved: [0; 3],
                val: WIC_PNG_FILTER_SUB as u64,
                pad: 0,
            };
            let _ = (bag.vtbl().write)(bag.as_raw(), 1, &mut pb, &mut var);
        }

        let props_ptr = props.as_ref().map_or(ptr::null_mut(), |p| p.as_raw());
        let hr = (frame.vtbl().initialize)(frame.as_raw(), props_ptr);
        if hr < 0 {
            return Err(hr);
        }
        let hr = (frame.vtbl().set_size)(frame.as_raw(), crop.w, crop.h);
        if hr < 0 {
            return Err(hr);
        }

        let mut pixel_fmt = GUID_WIC_PIXEL_FORMAT_32BPP_BGRA;
        let hr = (frame.vtbl().set_pixel_format)(frame.as_raw(), &mut pixel_fmt);
        if hr < 0 {
            return Err(hr);
        }

        let img_stride_px = img.width as usize;

        if guid_eq(&pixel_fmt, &GUID_WIC_PIXEL_FORMAT_32BPP_BGRA) {
            let row_bytes = crop.w.checked_mul(4).ok_or(err::ERR_ENCODE_FAILED)?;
            if crop.x == 0 && crop.w == img.width {
                // Fast path: contiguous slice directly from `RawImage` (zero copy).
                let start_px = (crop.y as usize) * img_stride_px;
                let buf_bytes = row_bytes
                    .checked_mul(crop.h)
                    .ok_or(err::ERR_ENCODE_FAILED)?;
                let ptr_bytes = img.pixels[start_px..].as_ptr().cast::<u8>();
                let hr = (frame.vtbl().write_pixels)(
                    frame.as_raw(),
                    crop.h,
                    row_bytes,
                    buf_bytes,
                    ptr_bytes,
                );
                if hr < 0 {
                    return Err(hr);
                }
            } else {
                // Sub-region crop: stream scanline by scanline with zero extra image buffer.
                for row in 0..crop.h {
                    let start_px =
                        ((crop.y as usize) + (row as usize)) * img_stride_px + (crop.x as usize);
                    let ptr_bytes = img.pixels[start_px..].as_ptr().cast::<u8>();
                    let hr = (frame.vtbl().write_pixels)(
                        frame.as_raw(),
                        1,
                        row_bytes,
                        row_bytes,
                        ptr_bytes,
                    );
                    if hr < 0 {
                        return Err(hr);
                    }
                }
            }
        } else if guid_eq(&pixel_fmt, &GUID_WIC_PIXEL_FORMAT_24BPP_BGR) {
            // Safe fallback if WIC negotiates 24bpp BGR: pack each scanline to 3 bytes/pixel.
            let row_bytes = crop.w.checked_mul(3).ok_or(err::ERR_ENCODE_FAILED)?;
            let mut row_bgr = vec![0u8; row_bytes as usize];
            for row in 0..crop.h {
                let start_px =
                    ((crop.y as usize) + (row as usize)) * img_stride_px + (crop.x as usize);
                let src = &img.pixels[start_px..start_px + (crop.w as usize)];
                for (i, &px) in src.iter().enumerate() {
                    let o = i * 3;
                    row_bgr[o] = (px & 0xFF) as u8;
                    row_bgr[o + 1] = ((px >> 8) & 0xFF) as u8;
                    row_bgr[o + 2] = ((px >> 16) & 0xFF) as u8;
                }
                let hr = (frame.vtbl().write_pixels)(
                    frame.as_raw(),
                    1,
                    row_bytes,
                    row_bytes,
                    row_bgr.as_ptr(),
                );
                if hr < 0 {
                    return Err(hr);
                }
            }
        } else {
            return Err(err::ERR_ENCODE_FAILED);
        }

        let hr = (frame.vtbl().commit)(frame.as_raw());
        if hr < 0 {
            return Err(hr);
        }
        let hr = (encoder.vtbl().commit)(encoder.as_raw());
        if hr < 0 {
            return Err(hr);
        }

        let mut hglobal = ptr::null_mut();
        let hr = GetHGlobalFromStream(stream.as_raw(), &mut hglobal);
        if hr < 0 || hglobal.is_null() {
            return Err(err::ERR_ENCODE_FAILED);
        }

        let size = GlobalSize(hglobal);
        if size == 0 {
            return Err(err::ERR_ENCODE_FAILED);
        }
        let locked = GlobalLock(hglobal);
        if locked.is_null() {
            return Err(err::ERR_ENCODE_FAILED);
        }

        let mut out = Vec::with_capacity(size);
        ptr::copy_nonoverlapping(locked.cast::<u8>(), out.as_mut_ptr(), size);
        // SAFETY: `copy_nonoverlapping` initialized all `size` bytes from the locked HGLOBAL.
        out.set_len(size);
        GlobalUnlock(hglobal);

        Ok(out)
    }
}

/// Decodes PNG (or WIC-supported image) bytes into a BGRA8888 `RawImage`.
pub fn decode_png(bytes: &[u8]) -> Result<RawImage, i32> {
    if bytes.len() < 8 {
        return Err(err::ERR_INVALID_ARG);
    }
    let _com = ComGuard::init_sta()?;

    // SAFETY: Standard WIC COM decode + 32bpp BGRA format converter pipeline; RAII `ComPtr`.
    unsafe {
        let mut factory_raw: *mut c_void = ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_WIC_IMAGING_FACTORY,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IWIC_IMAGING_FACTORY,
            &mut factory_raw,
        );
        if hr < 0 {
            return Err(hr);
        }
        let factory = ComPtr::<IWICImagingFactoryVtbl>::from_raw(factory_raw)
            .ok_or(err::ERR_CAPTURE_FAILED)?;

        let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if hglobal.is_null() {
            return Err(err::ERR_CAPTURE_FAILED);
        }
        let locked = GlobalLock(hglobal);
        if locked.is_null() {
            GlobalFree(hglobal);
            return Err(err::ERR_CAPTURE_FAILED);
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), locked.cast::<u8>(), bytes.len());
        GlobalUnlock(hglobal);

        let mut stream_raw: *mut c_void = ptr::null_mut();
        let hr = CreateStreamOnHGlobal(hglobal, 1, &mut stream_raw);
        if hr < 0 {
            GlobalFree(hglobal);
            return Err(hr);
        }
        let stream =
            ComPtr::<IUnknownVtbl>::from_raw(stream_raw).ok_or(err::ERR_CAPTURE_FAILED)?;

        let mut decoder_raw: *mut c_void = ptr::null_mut();
        // WICDecodeMetadataCacheOnDemand = 0
        let hr = (factory.vtbl().create_decoder_from_stream)(
            factory.as_raw(),
            stream.as_raw(),
            ptr::null(),
            0,
            &mut decoder_raw,
        );
        if hr < 0 {
            return Err(hr);
        }
        let decoder = ComPtr::<IWICBitmapDecoderVtbl>::from_raw(decoder_raw)
            .ok_or(err::ERR_CAPTURE_FAILED)?;

        let mut frame_raw: *mut c_void = ptr::null_mut();
        let hr = (decoder.vtbl().get_frame)(decoder.as_raw(), 0, &mut frame_raw);
        if hr < 0 {
            return Err(hr);
        }
        let frame = ComPtr::<IWICBitmapSourceVtbl>::from_raw(frame_raw)
            .ok_or(err::ERR_CAPTURE_FAILED)?;

        let mut w = 0u32;
        let mut h = 0u32;
        let hr = (frame.vtbl().get_size)(frame.as_raw(), &mut w, &mut h);
        if hr < 0 || w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let mut conv_raw: *mut c_void = ptr::null_mut();
        let hr = (factory.vtbl().create_format_converter)(factory.as_raw(), &mut conv_raw);
        if hr < 0 {
            return Err(hr);
        }
        let conv = ComPtr::<IWICFormatConverterVtbl>::from_raw(conv_raw)
            .ok_or(err::ERR_CAPTURE_FAILED)?;

        // WICBitmapDitherTypeNone = 0, WICBitmapPaletteTypeCustom = 0
        let hr = (conv.vtbl().initialize)(
            conv.as_raw(),
            frame.as_raw(),
            &GUID_WIC_PIXEL_FORMAT_32BPP_BGRA,
            0,
            ptr::null_mut(),
            0.0,
            0,
        );
        if hr < 0 {
            return Err(hr);
        }

        let total = (w as usize)
            .checked_mul(h as usize)
            .ok_or(err::ERR_CAPTURE_FAILED)?;
        let stride = w.checked_mul(4).ok_or(err::ERR_CAPTURE_FAILED)?;
        let buf_bytes = stride.checked_mul(h).ok_or(err::ERR_CAPTURE_FAILED)?;
        let mut pixels = vec![0u32; total];
        let hr = (conv.vtbl().source.copy_pixels)(
            conv.as_raw(),
            ptr::null(),
            stride,
            buf_bytes,
            pixels.as_mut_ptr().cast::<u8>(),
        );
        if hr < 0 {
            return Err(hr);
        }
        Ok(RawImage::new(w, h, pixels.into_boxed_slice()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wic_encodes_valid_rgba_png_without_stride_corruption() {
        let img = RawImage::new(16, 12, vec![0xFFEA_580Cu32; 16 * 12].into_boxed_slice());
        let png = encode_png(&img, Rect::new(2, 2, 8, 6)).expect("WIC PNG encode failed");
        // Verify PNG signature and IHDR width=8, height=6, bit_depth=8, color_type=6 (RGBA) or 2 (RGB).
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
        let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
        assert_eq!((w, h), (8, 6));
        assert!(png[25] == 6 || png[25] == 2);

        let decoded = decode_png(&png).expect("WIC PNG decode failed");
        assert_eq!((decoded.width, decoded.height), (8, 6));
        assert_eq!(decoded.pixels[0], 0xFFEA_580C);
    }
}
