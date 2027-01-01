//! Linux Imgur upload via dynamically loaded `libcurl.so.4` (`dlopen`).

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_void};
use core::ptr;

use shot_core::err;
use shot_core::ini::extract_imgur_link;

use super::dl::DynLib;

const CURLOPT_URL: c_int = 10002;
const CURLOPT_POSTFIELDS: c_int = 10015;
const CURLOPT_HTTPHEADER: c_int = 10023;
const CURLOPT_WRITEDATA: c_int = 10001;
const CURLOPT_WRITEFUNCTION: c_int = 20011;
const CURLOPT_POSTFIELDSIZE_LARGE: c_int = 30120;

type CurlEasyInitFn = unsafe extern "C" fn() -> *mut c_void;
type CurlEasyCleanupFn = unsafe extern "C" fn(*mut c_void);
type CurlEasyPerformFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type CurlEasySetoptFn = unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int;
type CurlSlistAppendFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
type CurlSlistFreeAllFn = unsafe extern "C" fn(*mut c_void);

unsafe extern "C" fn curl_write_cb(
    ptr: *const c_char,
    size: usize,
    nmemb: usize,
    userdata: *mut c_void,
) -> usize {
    let total = size.saturating_mul(nmemb);
    if ptr.is_null() || userdata.is_null() || total == 0 {
        return 0;
    }
    let out = &mut *(userdata.cast::<Vec<u8>>());
    if out.len() + total <= 65_536 {
        let slice = core::slice::from_raw_parts(ptr.cast::<u8>(), total);
        out.extend_from_slice(slice);
    }
    total
}

/// Uploads `png_bytes` to Imgur (`https://api.imgur.com/3/image`) using `libcurl.so.4`.
pub fn upload_imgur(png_bytes: &[u8], client_id: &str) -> Result<String, i32> {
    if png_bytes.is_empty() || client_id.is_empty() {
        return Err(err::ERR_INVALID_ARG);
    }

    let curl_lib = DynLib::open_any(&[b"libcurl.so.4\0", b"libcurl.so\0"])?;

    // SAFETY: Standard libcurl easy interface C ABI symbols; all handles freed before return.
    unsafe {
        let init: CurlEasyInitFn = curl_lib.symbol(b"curl_easy_init\0")?;
        let cleanup: CurlEasyCleanupFn = curl_lib.symbol(b"curl_easy_cleanup\0")?;
        let perform: CurlEasyPerformFn = curl_lib.symbol(b"curl_easy_perform\0")?;
        let setopt: CurlEasySetoptFn = curl_lib.symbol(b"curl_easy_setopt\0")?;
        let slist_append: CurlSlistAppendFn = curl_lib.symbol(b"curl_slist_append\0")?;
        let slist_free: CurlSlistFreeAllFn = curl_lib.symbol(b"curl_slist_free_all\0")?;

        let curl = init();
        if curl.is_null() {
            return Err(err::ERR_IO_FAILED);
        }

        let mut auth = Vec::with_capacity(32 + client_id.len());
        auth.extend_from_slice(b"Authorization: Client-ID ");
        auth.extend_from_slice(client_id.as_bytes());
        auth.push(0);

        let mut hdrs = slist_append(ptr::null_mut(), auth.as_ptr().cast::<c_char>());
        hdrs = slist_append(hdrs, b"Content-Type: image/png\0".as_ptr().cast::<c_char>());

        let mut body: Vec<u8> = Vec::new();
        let url = b"https://api.imgur.com/3/image\0";
        let _ = setopt(curl, CURLOPT_URL, url.as_ptr().cast::<c_void>());
        let _ = setopt(curl, CURLOPT_HTTPHEADER, hdrs);
        let _ = setopt(curl, CURLOPT_POSTFIELDS, png_bytes.as_ptr().cast::<c_void>());
        let _ = setopt(curl, CURLOPT_POSTFIELDSIZE_LARGE, png_bytes.len() as i64);
        let _ = setopt(curl, CURLOPT_WRITEFUNCTION, curl_write_cb as *const c_void);
        let _ = setopt(
            curl,
            CURLOPT_WRITEDATA,
            (&mut body as *mut Vec<u8>).cast::<c_void>(),
        );

        let rc = perform(curl);
        let _ = c_long::from(rc);
        slist_free(hdrs);
        cleanup(curl);

        if rc != 0 {
            return Err(err::ERR_IO_FAILED);
        }
        extract_imgur_link(&body).ok_or(err::ERR_IO_FAILED)
    }
}

struct FileDownloadCtx<'a> {
    file: std::fs::File,
    written: u64,
    on_progress: &'a mut dyn FnMut(u64, u64),
    failed: bool,
}

unsafe extern "C" fn curl_file_write_cb(
    ptr: *const c_char,
    size: usize,
    nmemb: usize,
    userdata: *mut c_void,
) -> usize {
    use std::io::Write;
    let total = size.saturating_mul(nmemb);
    if ptr.is_null() || userdata.is_null() || total == 0 {
        return 0;
    }
    let ctx = &mut *(userdata.cast::<FileDownloadCtx<'_>>());
    let slice = core::slice::from_raw_parts(ptr.cast::<u8>(), total);
    if ctx.file.write_all(slice).is_err() {
        ctx.failed = true;
        return 0;
    }
    ctx.written += total as u64;
    (ctx.on_progress)(ctx.written, 0);
    total
}

/// Streams an HTTPS URL directly to `dest_path` using dynamically loaded `libcurl.so.4`.
pub fn download_url_to_file(
    url: &str,
    dest_path: &str,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<(), i32> {
    const CURLOPT_FOLLOWLOCATION: c_int = 52;
    const CURLOPT_FAILONERROR: c_int = 45;

    let file = std::fs::File::create(dest_path).map_err(|_| err::ERR_IO_FAILED)?;
    let curl_lib = DynLib::open_any(&[b"libcurl.so.4\0", b"libcurl.so\0"])?;

    // SAFETY: Standard libcurl easy streaming download; handle cleaned up before return.
    unsafe {
        let init: CurlEasyInitFn = curl_lib.symbol(b"curl_easy_init\0")?;
        let cleanup: CurlEasyCleanupFn = curl_lib.symbol(b"curl_easy_cleanup\0")?;
        let perform: CurlEasyPerformFn = curl_lib.symbol(b"curl_easy_perform\0")?;
        let setopt: CurlEasySetoptFn = curl_lib.symbol(b"curl_easy_setopt\0")?;

        let curl = init();
        if curl.is_null() {
            return Err(err::ERR_IO_FAILED);
        }

        let mut url_c = Vec::with_capacity(url.len() + 1);
        url_c.extend_from_slice(url.as_bytes());
        url_c.push(0);

        let mut ctx = FileDownloadCtx {
            file,
            written: 0,
            on_progress,
            failed: false,
        };
        let _ = setopt(curl, CURLOPT_URL, url_c.as_ptr().cast::<c_void>());
        let _ = setopt(curl, CURLOPT_FOLLOWLOCATION, 1 as c_long);
        let _ = setopt(curl, CURLOPT_FAILONERROR, 1 as c_long);
        let _ = setopt(curl, CURLOPT_WRITEFUNCTION, curl_file_write_cb as *const c_void);
        let _ = setopt(
            curl,
            CURLOPT_WRITEDATA,
            (&mut ctx as *mut FileDownloadCtx<'_>).cast::<c_void>(),
        );

        let rc = perform(curl);
        cleanup(curl);
        if rc != 0 || ctx.failed {
            Err(err::ERR_IO_FAILED)
        } else {
            Ok(())
        }
    }
}

