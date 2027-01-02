//! Linux PNG encoder using dynamically loaded `libpng16.so`.
//!
//! Converts cropped BGRA8888 rows on-the-fly through a single reusable RGB row buffer
//! and installs a `setjmp`/`png_set_longjmp_fn` guard so libpng errors return `Err` cleanly.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::ptr;

use shot_core::{err, RawImage, Rect};

use super::dl::DynLib;

const PNG_LIBPNG_VER_STRING: &[u8] = b"1.6.0\0";
const PNG_COLOR_TYPE_RGB: c_int = 2;
const PNG_COLOR_TYPE_RGBA: c_int = 6;
const PNG_INTERLACE_NONE: c_int = 0;
const PNG_COMPRESSION_TYPE_DEFAULT: c_int = 0;
const PNG_FILTER_TYPE_DEFAULT: c_int = 0;

/// Conservative `jmp_buf` size on Linux x86_64 glibc (200 bytes; 256 bytes gives safe headroom).
const JMP_BUF_SIZE: usize = 256;

extern "C" {
    fn setjmp(env: *mut c_void) -> c_int;
    fn longjmp(env: *mut c_void, val: c_int) -> !;
}

type PngLongjmpFn = unsafe extern "C" fn(*mut c_void, c_int) -> !;
type PngErrorFn = unsafe extern "C" fn(*mut c_void, *const c_char);
type PngRwFn = unsafe extern "C" fn(*mut c_void, *mut u8, usize);
type PngFlushFn = unsafe extern "C" fn(*mut c_void);

type PngCreateWriteStruct = unsafe extern "C" fn(
    *const c_char,
    *mut c_void,
    Option<PngErrorFn>,
    Option<PngErrorFn>,
) -> *mut c_void;
type PngCreateInfoStruct = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type PngDestroyWriteStruct = unsafe extern "C" fn(*mut *mut c_void, *mut *mut c_void);
type PngSetLongjmpFn = unsafe extern "C" fn(*mut c_void, PngLongjmpFn, usize) -> *mut c_void;
type PngSetWriteFn = unsafe extern "C" fn(*mut c_void, *mut c_void, PngRwFn, Option<PngFlushFn>);
type PngGetIoPtr = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type PngSetIhdr = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    u32,
    u32,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
);
type PngWriteInfo = unsafe extern "C" fn(*mut c_void, *mut c_void);
type PngWriteRow = unsafe extern "C" fn(*mut c_void, *const u8);
type PngWriteEnd = unsafe extern "C" fn(*mut c_void, *mut c_void);

struct WriteCtx {
    out: Vec<u8>,
}

static GET_IO_PTR: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

unsafe extern "C" fn silent_warn_cb(_png_ptr: *mut c_void, _msg: *const c_char) {}

unsafe extern "C" fn write_callback(png_ptr: *mut c_void, data: *mut u8, length: usize) {
    let get_fn = GET_IO_PTR.load(core::sync::atomic::Ordering::Relaxed);
    if get_fn == 0 || data.is_null() || length == 0 {
        return;
    }
    let get_io_ptr: PngGetIoPtr = core::mem::transmute(get_fn);
    let ctx_ptr = get_io_ptr(png_ptr).cast::<WriteCtx>();
    if ctx_ptr.is_null() {
        return;
    }
    let slice = core::slice::from_raw_parts(data, length);
    (*ctx_ptr).out.extend_from_slice(slice);
}

/// Encodes `crop` from `img` into PNG bytes using `libpng16.so`.
pub fn encode_png(img: &RawImage, crop: Rect) -> Result<Vec<u8>, i32> {
    let crop = img.clamp_crop(crop).ok_or(err::ERR_INVALID_ARG)?;
    let lib = DynLib::open_any(&[b"libpng16.so\0", b"libpng16.so.16\0"])?;

    // SAFETY: Symbol signatures match libpng 1.6 C ABI; `setjmp` guards all libpng calls.
    unsafe {
        let create_write: PngCreateWriteStruct = lib.symbol(b"png_create_write_struct\0")?;
        let create_info: PngCreateInfoStruct = lib.symbol(b"png_create_info_struct\0")?;
        let destroy_write: PngDestroyWriteStruct = lib.symbol(b"png_destroy_write_struct\0")?;
        let set_longjmp: Option<PngSetLongjmpFn> = lib.symbol(b"png_set_longjmp_fn\0").ok();
        let set_write_fn: PngSetWriteFn = lib.symbol(b"png_set_write_fn\0")?;
        let get_io_ptr: PngGetIoPtr = lib.symbol(b"png_get_io_ptr\0")?;
        let set_ihdr: PngSetIhdr = lib.symbol(b"png_set_IHDR\0")?;
        let write_info: PngWriteInfo = lib.symbol(b"png_write_info\0")?;
        let write_row: PngWriteRow = lib.symbol(b"png_write_row\0")?;
        let write_end: PngWriteEnd = lib.symbol(b"png_write_end\0")?;

        GET_IO_PTR.store(get_io_ptr as usize, core::sync::atomic::Ordering::Relaxed);

        let mut png_ptr = create_write(
            PNG_LIBPNG_VER_STRING.as_ptr().cast::<c_char>(),
            ptr::null_mut(),
            None,
            Some(silent_warn_cb),
        );
        if png_ptr.is_null() {
            return Err(err::ERR_ENCODE_FAILED);
        }

        let mut info_ptr = create_info(png_ptr);
        if info_ptr.is_null() {
            destroy_write(&mut png_ptr, ptr::null_mut());
            return Err(err::ERR_ENCODE_FAILED);
        }

        let mut ctx = WriteCtx {
            out: Vec::with_capacity((crop.w as usize) * (crop.h as usize) / 2),
        };
        let stride = img.width as usize;
        let mut has_alpha = false;
        'alpha_scan: for y in 0..crop.h {
            let src_row_start = ((crop.y as usize) + (y as usize)) * stride + (crop.x as usize);
            for &px in &img.pixels[src_row_start..src_row_start + (crop.w as usize)] {
                if (px >> 24) < 0xFF {
                    has_alpha = true;
                    break 'alpha_scan;
                }
            }
        }
        let channels = if has_alpha { 4usize } else { 3usize };
        let mut row_buf = vec![0u8; (crop.w as usize) * channels];

        // Install libpng longjmp error recovery so internal errors return `Err` instead of aborting.
        if let Some(set_lj) = set_longjmp {
            let jmp_buf = set_lj(png_ptr, longjmp, JMP_BUF_SIZE);
            if !jmp_buf.is_null() && setjmp(jmp_buf) != 0 {
                destroy_write(&mut png_ptr, &mut info_ptr);
                return Err(err::ERR_ENCODE_FAILED);
            }
        }

        set_write_fn(
            png_ptr,
            (&mut ctx as *mut WriteCtx).cast::<c_void>(),
            write_callback,
            None,
        );

        set_ihdr(
            png_ptr,
            info_ptr,
            crop.w,
            crop.h,
            8,
            if has_alpha {
                PNG_COLOR_TYPE_RGBA
            } else {
                PNG_COLOR_TYPE_RGB
            },
            PNG_INTERLACE_NONE,
            PNG_COMPRESSION_TYPE_DEFAULT,
            PNG_FILTER_TYPE_DEFAULT,
        );

        write_info(png_ptr, info_ptr);

        for y in 0..crop.h {
            let src_row_start = ((crop.y as usize) + (y as usize)) * stride + (crop.x as usize);
            let src_slice = &img.pixels[src_row_start..src_row_start + (crop.w as usize)];
            if has_alpha {
                for (x, &px) in src_slice.iter().enumerate() {
                    let b = (px & 0xFF) as u8;
                    let g = ((px >> 8) & 0xFF) as u8;
                    let r = ((px >> 16) & 0xFF) as u8;
                    let a = ((px >> 24) & 0xFF) as u8;
                    let o = x * 4;
                    row_buf[o] = r;
                    row_buf[o + 1] = g;
                    row_buf[o + 2] = b;
                    row_buf[o + 3] = a;
                }
            } else {
                for (x, &px) in src_slice.iter().enumerate() {
                    let b = (px & 0xFF) as u8;
                    let g = ((px >> 8) & 0xFF) as u8;
                    let r = ((px >> 16) & 0xFF) as u8;
                    let o = x * 3;
                    row_buf[o] = r;
                    row_buf[o + 1] = g;
                    row_buf[o + 2] = b;
                }
            }
            write_row(png_ptr, row_buf.as_ptr());
        }

        write_end(png_ptr, info_ptr);
        destroy_write(&mut png_ptr, &mut info_ptr);

        Ok(ctx.out)
    }
}

const PNG_IMAGE_VERSION: u32 = 1;
// PNG_FORMAT_FLAG_ALPHA (0x01) | PNG_FORMAT_FLAG_COLOR (0x02) | PNG_FORMAT_FLAG_BGR (0x10)
// (0x08 is PNG_FORMAT_FLAG_COLORMAP, which requires a non-null colormap pointer!)
const PNG_FORMAT_BGRA: u32 = 0x13;

#[repr(C)]
struct PngImage {
    opaque: *mut c_void,
    version: u32,
    width: u32,
    height: u32,
    format: u32,
    flags: u32,
    colormap_entries: u32,
    warning_or_error: u32,
    message: [u8; 64],
}

type PngImageBeginReadFromMemoryFn =
    unsafe extern "C" fn(*mut PngImage, *const c_void, usize) -> c_int;
type PngImageFinishReadFn =
    unsafe extern "C" fn(*mut PngImage, *const c_void, *mut c_void, i32, *mut c_void) -> c_int;
type PngImageFreeFn = unsafe extern "C" fn(*mut PngImage);

/// Decodes PNG bytes directly into a `RawImage` (BGRA8888) via `libpng16.so` Simplified API.
pub fn decode_png(bytes: &[u8]) -> Result<RawImage, i32> {
    if bytes.len() < 8 {
        return Err(err::ERR_INVALID_ARG);
    }
    let lib = DynLib::open_any(&[b"libpng16.so\0", b"libpng16.so.16\0"])?;

    // SAFETY: Standard libpng 1.6 simplified read API; `png_image_free` called on any error.
    unsafe {
        let begin_read: PngImageBeginReadFromMemoryFn =
            lib.symbol(b"png_image_begin_read_from_memory\0")?;
        let finish_read: PngImageFinishReadFn = lib.symbol(b"png_image_finish_read\0")?;
        let free_img: PngImageFreeFn = lib.symbol(b"png_image_free\0")?;

        let mut img: PngImage = core::mem::zeroed();
        img.version = PNG_IMAGE_VERSION;
        if begin_read(&mut img, bytes.as_ptr().cast::<c_void>(), bytes.len()) == 0 {
            free_img(&mut img);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let w = img.width;
        let h = img.height;
        if w == 0 || h == 0 {
            free_img(&mut img);
            return Err(err::ERR_CAPTURE_FAILED);
        }
        let total = (w as usize)
            .checked_mul(h as usize)
            .ok_or_else(|| {
                free_img(&mut img);
                err::ERR_ALLOC_FAILED
            })?;
        // Allocate uninitialized capacity so we avoid pre-filling multi-MB pixels before
        // `png_image_finish_read` overwrites every row.
        let mut pixels_vec: Vec<u32> = Vec::with_capacity(total);
        img.format = PNG_FORMAT_BGRA;

        let ok = finish_read(
            &mut img,
            ptr::null(),
            pixels_vec.as_mut_ptr().cast::<c_void>(),
            (w * 4) as i32,
            ptr::null_mut(),
        );
        if ok == 0 {
            free_img(&mut img);
            return Err(err::ERR_CAPTURE_FAILED);
        }
        // SAFETY: `png_image_finish_read` succeeded, guaranteeing all `total` BGRA pixels were written.
        pixels_vec.set_len(total);
        let mut pixels = pixels_vec.into_boxed_slice();
        // Force opaque alpha channel (`0xFF`) so compositor blending never sees transparent pixels.
        for px in pixels.iter_mut() {
            *px |= 0xFF00_0000;
        }
        Ok(RawImage::new(w, h, pixels))
    }
}
