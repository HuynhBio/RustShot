//! Zero-bloat Windows 10/11 Native OCR fallback via `Windows.Media.Ocr` WinRT COM (`combase.dll`).
//!
//! Used automatically on Windows when ONNX OCR models are not installed or when `ocr_engine = os_native`.

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::{err, RawImage, Rect};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
use windows_sys::Win32::System::Threading::Sleep;

type HString = *mut c_void;

type FnRoInitialize = unsafe extern "system" fn(u32) -> i32;
type FnRoUninitialize = unsafe extern "system" fn();
type FnRoGetActivationFactory =
    unsafe extern "system" fn(HString, *const GUID, *mut *mut c_void) -> i32;
type FnWindowsCreateString = unsafe extern "system" fn(*const u16, u32, *mut HString) -> i32;
type FnWindowsDeleteString = unsafe extern "system" fn(HString) -> i32;
type FnWindowsGetStringRawBuffer = unsafe extern "system" fn(HString, *mut u32) -> *const u16;

// Frozen Windows 10+ WinRT IIDs.
const IID_IOCR_ENGINE_STATICS: GUID = GUID::from_u128(0x5bffa85a_3384_3540_9940_699120d428a8);
const IID_ISOFTWARE_BITMAP_STATICS: GUID = GUID::from_u128(0xdf0385db_672f_4a9d_806e_c2442f343e86);
const IID_IBUFFER_FACTORY: GUID = GUID::from_u128(0x71af914d_c10f_484b_bc50_14bc623b3a27);
const IID_IBUFFER_BYTE_ACCESS: GUID = GUID::from_u128(0x905a0fef_bc53_11df_8c49_001e4fc686da);
const IID_IASYNC_INFO: GUID = GUID::from_u128(0x00000036_0000_0000_c000_000000000046);

const BITMAP_PIXEL_FORMAT_BGRA8: i32 = 87;
const RO_INIT_MULTITHREADED: u32 = 1;

#[inline]
unsafe fn vtbl_fn<T: Copy>(obj: *mut c_void, slot: usize) -> T {
    let vtbl = *(obj as *const *const *const c_void);
    let p = *vtbl.add(slot);
    core::mem::transmute_copy(&p)
}

#[inline]
unsafe fn release_com(obj: *mut c_void) {
    if !obj.is_null() {
        let rel: unsafe extern "system" fn(*mut c_void) -> u32 = vtbl_fn(obj, 2);
        rel(obj);
    }
}

#[inline]
unsafe fn qi_com(obj: *mut c_void, iid: &GUID) -> *mut c_void {
    let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
        vtbl_fn(obj, 0);
    let mut out = ptr::null_mut();
    if qi(obj, iid, &mut out) >= 0 {
        out
    } else {
        ptr::null_mut()
    }
}

struct WinRtApi {
    module: windows_sys::Win32::Foundation::HMODULE,
    ro_init: FnRoInitialize,
    ro_uninit: FnRoUninitialize,
    ro_get_factory: FnRoGetActivationFactory,
    win_create_str: FnWindowsCreateString,
    win_delete_str: FnWindowsDeleteString,
    win_get_raw: FnWindowsGetStringRawBuffer,
}

impl Drop for WinRtApi {
    fn drop(&mut self) {
        if !self.module.is_null() {
            // SAFETY: `self.module` was returned by `LoadLibraryA` and is freed once on drop.
            unsafe {
                FreeLibrary(self.module);
            }
        }
    }
}

impl WinRtApi {
    unsafe fn load() -> Result<Self, i32> {
        let module = LoadLibraryA(c"combase.dll".as_ptr().cast());
        if module.is_null() {
            return Err(err::ERR_UNSUPPORTED);
        }
        let get = |name: &[u8]| -> Result<*const c_void, i32> {
            GetProcAddress(module, name.as_ptr())
                .map(|f| f as *const c_void)
                .ok_or(err::ERR_UNSUPPORTED)
        };
        let Ok(p_init) = get(b"RoInitialize\0") else {
            FreeLibrary(module);
            return Err(err::ERR_UNSUPPORTED);
        };
        let Ok(p_uninit) = get(b"RoUninitialize\0") else {
            FreeLibrary(module);
            return Err(err::ERR_UNSUPPORTED);
        };
        let Ok(p_fact) = get(b"RoGetActivationFactory\0") else {
            FreeLibrary(module);
            return Err(err::ERR_UNSUPPORTED);
        };
        let Ok(p_cstr) = get(b"WindowsCreateString\0") else {
            FreeLibrary(module);
            return Err(err::ERR_UNSUPPORTED);
        };
        let Ok(p_dstr) = get(b"WindowsDeleteString\0") else {
            FreeLibrary(module);
            return Err(err::ERR_UNSUPPORTED);
        };
        let Ok(p_raw) = get(b"WindowsGetStringRawBuffer\0") else {
            FreeLibrary(module);
            return Err(err::ERR_UNSUPPORTED);
        };
        Ok(Self {
            module,
            ro_init: core::mem::transmute::<*const c_void, FnRoInitialize>(p_init),
            ro_uninit: core::mem::transmute::<*const c_void, FnRoUninitialize>(p_uninit),
            ro_get_factory: core::mem::transmute::<*const c_void, FnRoGetActivationFactory>(p_fact),
            win_create_str: core::mem::transmute::<*const c_void, FnWindowsCreateString>(p_cstr),
            win_delete_str: core::mem::transmute::<*const c_void, FnWindowsDeleteString>(p_dstr),
            win_get_raw: core::mem::transmute::<*const c_void, FnWindowsGetStringRawBuffer>(p_raw),
        })
    }

    unsafe fn factory(&self, class_name: &str, iid: &GUID) -> Result<*mut c_void, i32> {
        let wide: Vec<u16> = class_name.encode_utf16().collect();
        let mut hs: HString = ptr::null_mut();
        if (self.win_create_str)(wide.as_ptr(), wide.len() as u32, &mut hs) < 0 {
            return Err(err::ERR_UNSUPPORTED);
        }
        let mut out = ptr::null_mut();
        let hr = (self.ro_get_factory)(hs, iid, &mut out);
        (self.win_delete_str)(hs);
        if hr < 0 || out.is_null() {
            Err(err::ERR_UNSUPPORTED)
        } else {
            Ok(out)
        }
    }
}

/// Runs Windows 10/11 native `Windows.Media.Ocr.OcrEngine` on `crop` inside `img`.
pub fn recognize_text_winrt(img: &RawImage, crop: Rect) -> Result<String, i32> {
    let Some(vis) = img.clamp_crop(crop) else {
        return Ok(String::new());
    };
    if vis.w < 4 || vis.h < 4 {
        return Ok(String::new());
    }

    // SAFETY: Standard WinRT COM lifecycle with explicit release of every interface pointer.
    unsafe {
        let rt = WinRtApi::load()?;
        let init_hr = (rt.ro_init)(RO_INIT_MULTITHREADED);
        let did_init = init_hr >= 0;

        let res = (|| -> Result<String, i32> {
            // 1. OcrEngine::TryCreateFromUserProfileLanguages
            let ocr_statics = rt.factory("Windows.Media.Ocr.OcrEngine", &IID_IOCR_ENGINE_STATICS)?;
            let try_create: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                vtbl_fn(ocr_statics, 10);
            let mut engine = ptr::null_mut();
            let hr = try_create(ocr_statics, &mut engine);
            release_com(ocr_statics);
            if hr < 0 || engine.is_null() {
                return Err(err::ERR_UNSUPPORTED);
            }

            // 2. Allocate Windows.Storage.Streams.Buffer and copy cropped BGRA8 pixels.
            let byte_len = (vis.w as usize)
                .checked_mul(vis.h as usize)
                .and_then(|n| n.checked_mul(4))
                .ok_or(err::ERR_ALLOC_FAILED)?;
            let buf_factory =
                rt.factory("Windows.Storage.Streams.Buffer", &IID_IBUFFER_FACTORY)?;
            let create_buf: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                vtbl_fn(buf_factory, 6);
            let mut ibuf = ptr::null_mut();
            let hr = create_buf(buf_factory, byte_len as u32, &mut ibuf);
            release_com(buf_factory);
            if hr < 0 || ibuf.is_null() {
                release_com(engine);
                return Err(err::ERR_ALLOC_FAILED);
            }

            let put_len: unsafe extern "system" fn(*mut c_void, u32) -> i32 = vtbl_fn(ibuf, 8);
            let _ = put_len(ibuf, byte_len as u32);
            let byte_acc = qi_com(ibuf, &IID_IBUFFER_BYTE_ACCESS);
            if byte_acc.is_null() {
                release_com(ibuf);
                release_com(engine);
                return Err(err::ERR_UNSUPPORTED);
            }
            let get_buf_ptr: unsafe extern "system" fn(*mut c_void, *mut *mut u8) -> i32 =
                vtbl_fn(byte_acc, 3);
            let mut dst_ptr: *mut u8 = ptr::null_mut();
            let hr = get_buf_ptr(byte_acc, &mut dst_ptr);
            release_com(byte_acc);
            if hr < 0 || dst_ptr.is_null() {
                release_com(ibuf);
                release_com(engine);
                return Err(err::ERR_ALLOC_FAILED);
            }

            let stride = img.width as usize;
            let row_px = vis.w as usize;
            let dst_u32 = dst_ptr.cast::<u32>();
            for y in 0..vis.h as usize {
                let src_off = (vis.y as usize + y) * stride + vis.x as usize;
                ptr::copy_nonoverlapping(
                    img.pixels[src_off..].as_ptr(),
                    dst_u32.add(y * row_px),
                    row_px,
                );
            }

            // 3. SoftwareBitmap::CreateCopyFromBuffer(ibuf, Bgra8, w, h)
            let sb_statics = rt.factory(
                "Windows.Graphics.Imaging.SoftwareBitmap",
                &IID_ISOFTWARE_BITMAP_STATICS,
            )?;
            let create_sb: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                i32,
                i32,
                i32,
                *mut *mut c_void,
            ) -> i32 = vtbl_fn(sb_statics, 9);
            let mut sb = ptr::null_mut();
            let hr = create_sb(
                sb_statics,
                ibuf,
                BITMAP_PIXEL_FORMAT_BGRA8,
                vis.w as i32,
                vis.h as i32,
                &mut sb,
            );
            release_com(sb_statics);
            release_com(ibuf);
            if hr < 0 || sb.is_null() {
                release_com(engine);
                return Err(err::ERR_ENCODE_FAILED);
            }

            // 4. engine.RecognizeAsync(sb) -> poll IAsyncInfo::get_Status (<= 5s) -> GetResults()
            let recognize: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut *mut c_void,
            ) -> i32 = vtbl_fn(engine, 6);
            let mut async_op = ptr::null_mut();
            let hr = recognize(engine, sb, &mut async_op);
            release_com(sb);
            release_com(engine);
            if hr < 0 || async_op.is_null() {
                return Err(err::ERR_ENCODE_FAILED);
            }

            let async_info = qi_com(async_op, &IID_IASYNC_INFO);
            if async_info.is_null() {
                release_com(async_op);
                return Err(err::ERR_UNSUPPORTED);
            }
            let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                vtbl_fn(async_info, 7);
            let mut status = 0i32;
            for _ in 0..500 {
                if get_status(async_info, &mut status) < 0 || status != 0 {
                    break;
                }
                Sleep(10);
            }
            release_com(async_info);
            if status != 1 {
                release_com(async_op);
                return Err(err::ERR_ENCODE_FAILED);
            }

            let get_results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                vtbl_fn(async_op, 8);
            let mut ocr_res = ptr::null_mut();
            let hr = get_results(async_op, &mut ocr_res);
            release_com(async_op);
            if hr < 0 || ocr_res.is_null() {
                return Err(err::ERR_ENCODE_FAILED);
            }

            let get_text: unsafe extern "system" fn(*mut c_void, *mut HString) -> i32 =
                vtbl_fn(ocr_res, 8);
            let mut hs: HString = ptr::null_mut();
            let hr = get_text(ocr_res, &mut hs);
            release_com(ocr_res);
            if hr < 0 {
                return Err(err::ERR_ENCODE_FAILED);
            }
            let mut len = 0u32;
            let raw = (rt.win_get_raw)(hs, &mut len);
            let text = if !raw.is_null() && len > 0 {
                let slice = core::slice::from_raw_parts(raw, len as usize);
                String::from_utf16_lossy(slice)
            } else {
                String::new()
            };
            (rt.win_delete_str)(hs);
            Ok(text)
        })();

        if did_init {
            (rt.ro_uninit)();
        }
        res
    }
}

