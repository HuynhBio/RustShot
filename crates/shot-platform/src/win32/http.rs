//! Windows Imgur upload via dynamically loaded `winhttp.dll` (zero external HTTP crates).

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::err;
use shot_core::ini::extract_imgur_link;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;

type WinHttpOpenFn =
    unsafe extern "system" fn(*const u16, u32, *const u16, *const u16, u32) -> *mut c_void;
type WinHttpConnectFn =
    unsafe extern "system" fn(*mut c_void, *const u16, u16, u32) -> *mut c_void;
type WinHttpOpenRequestFn = unsafe extern "system" fn(
    *mut c_void,
    *const u16,
    *const u16,
    *const u16,
    *const u16,
    *const *const u16,
    u32,
) -> *mut c_void;
type WinHttpAddRequestHeadersFn =
    unsafe extern "system" fn(*mut c_void, *const u16, u32, u32) -> i32;
type WinHttpSendRequestFn =
    unsafe extern "system" fn(*mut c_void, *const u16, u32, *const c_void, u32, u32, usize) -> i32;
type WinHttpReceiveResponseFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type WinHttpReadDataFn = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut u32) -> i32;
type WinHttpCloseHandleFn = unsafe extern "system" fn(*mut c_void) -> i32;

use super::to_wide_nul;

/// Uploads `png_bytes` to Imgur (`https://api.imgur.com/3/image`) using `winhttp.dll`.
pub fn upload_imgur(png_bytes: &[u8], client_id: &str) -> Result<String, i32> {
    if png_bytes.is_empty() || client_id.is_empty() {
        return Err(err::ERR_INVALID_ARG);
    }

    // SAFETY: Standard WinHTTP dynamic loading and handle lifecycle cleanup.
    unsafe {
        let dll = LoadLibraryA(c"winhttp.dll".as_ptr().cast());
        if dll.is_null() {
            return Err(err::ERR_LIBRARY_LOAD);
        }

        let res = (|| -> Result<String, i32> {
            let open: WinHttpOpenFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpOpen".as_ptr().cast()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let connect: WinHttpConnectFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpConnect".as_ptr().cast()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let open_req: WinHttpOpenRequestFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpOpenRequest".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let add_hdrs: WinHttpAddRequestHeadersFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpAddRequestHeaders".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let send_req: WinHttpSendRequestFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpSendRequest".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let recv_resp: WinHttpReceiveResponseFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpReceiveResponse".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let read_data: WinHttpReadDataFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpReadData".as_ptr().cast()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let close: WinHttpCloseHandleFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpCloseHandle".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );

            const AGENT_W: [u16; 13] = [
                b'R' as u16, b'u' as u16, b's' as u16, b't' as u16, b'S' as u16, b'h' as u16,
                b'o' as u16, b't' as u16, b'/' as u16, b'0' as u16, b'.' as u16, b'1' as u16, 0,
            ];
            const HOST_W: [u16; 14] = [
                b'a' as u16, b'p' as u16, b'i' as u16, b'.' as u16, b'i' as u16, b'm' as u16,
                b'g' as u16, b'u' as u16, b'r' as u16, b'.' as u16, b'c' as u16, b'o' as u16,
                b'm' as u16, 0,
            ];
            const VERB_W: [u16; 5] = [b'P' as u16, b'O' as u16, b'S' as u16, b'T' as u16, 0];
            const PATH_W: [u16; 9] = [
                b'/' as u16, b'3' as u16, b'/' as u16, b'i' as u16, b'm' as u16, b'a' as u16,
                b'g' as u16, b'e' as u16, 0,
            ];

            let h_sess = open(
                AGENT_W.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            );
            if h_sess.is_null() {
                return Err(err::ERR_IO_FAILED);
            }

            let h_conn = connect(h_sess, HOST_W.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
            if h_conn.is_null() {
                let _ = close(h_sess);
                return Err(err::ERR_IO_FAILED);
            }

            let h_req = open_req(
                h_conn,
                VERB_W.as_ptr(),
                PATH_W.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            if h_req.is_null() {
                let _ = close(h_conn);
                let _ = close(h_sess);
                return Err(err::ERR_IO_FAILED);
            }

            let mut hdr_str = String::from("Authorization: Client-ID ");
            hdr_str.push_str(client_id);
            hdr_str.push_str("\r\nContent-Type: image/png\r\n");
            let hdr_w = to_wide_nul(&hdr_str);
            let _ = add_hdrs(h_req, hdr_w.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD);

            let sent = send_req(
                h_req,
                ptr::null(),
                0,
                png_bytes.as_ptr().cast::<c_void>(),
                png_bytes.len() as u32,
                png_bytes.len() as u32,
                0,
            );

            let mut body = Vec::new();
            if sent != 0 && recv_resp(h_req, ptr::null_mut()) != 0 {
                let mut chunk = [0u8; 2048];
                loop {
                    let mut got = 0u32;
                    if read_data(
                        h_req,
                        chunk.as_mut_ptr().cast::<c_void>(),
                        chunk.len() as u32,
                        &mut got,
                    ) == 0
                        || got == 0
                    {
                        break;
                    }
                    body.extend_from_slice(&chunk[..got as usize]);
                    if body.len() > 65_536 {
                        break;
                    }
                }
            }

            let _ = close(h_req);
            let _ = close(h_conn);
            let _ = close(h_sess);

            extract_imgur_link(&body).ok_or(err::ERR_IO_FAILED)
        })();

        FreeLibrary(dll);
        res
    }
}

/// Streams an HTTPS GET response directly to `dest_path` in 64 KB chunks (zero RAM spike).
pub fn download_url_to_file(
    url: &str,
    dest_path: &str,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<(), i32> {
    let rest = url
        .strip_prefix("https://")
        .ok_or(err::ERR_INVALID_ARG)?;
    let (host_str, path_str) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host_str.is_empty() {
        return Err(err::ERR_INVALID_ARG);
    }

    type WinHttpQueryHeadersFn = unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const u16,
        *mut c_void,
        *mut u32,
        *mut u32,
    ) -> i32;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    // SAFETY: Standard WinHTTP streaming download with guaranteed cleanup.
    unsafe {
        let dll = LoadLibraryA(c"winhttp.dll".as_ptr().cast());
        if dll.is_null() {
            return Err(err::ERR_LIBRARY_LOAD);
        }
        let res = (|| -> Result<(), i32> {
            let open: WinHttpOpenFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpOpen".as_ptr().cast()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let connect: WinHttpConnectFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpConnect".as_ptr().cast()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let open_req: WinHttpOpenRequestFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpOpenRequest".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let send_req: WinHttpSendRequestFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpSendRequest".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let recv_resp: WinHttpReceiveResponseFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpReceiveResponse".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let query_hdrs: WinHttpQueryHeadersFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpQueryHeaders".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let read_data: WinHttpReadDataFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpReadData".as_ptr().cast()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let close: WinHttpCloseHandleFn = core::mem::transmute(
                GetProcAddress(dll, c"WinHttpCloseHandle".as_ptr().cast())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );

            let agent = to_wide_nul("RustShot/0.1");
            let host = to_wide_nul(host_str);
            let verb = to_wide_nul("GET");
            let path = to_wide_nul(path_str);

            let h_sess = open(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            );
            if h_sess.is_null() {
                return Err(err::ERR_IO_FAILED);
            }
            let h_conn = connect(h_sess, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
            if h_conn.is_null() {
                let _ = close(h_sess);
                return Err(err::ERR_IO_FAILED);
            }
            let h_req = open_req(
                h_conn,
                verb.as_ptr(),
                path.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            if h_req.is_null() {
                let _ = close(h_conn);
                let _ = close(h_sess);
                return Err(err::ERR_IO_FAILED);
            }

            let mut ok = false;
            if send_req(h_req, ptr::null(), 0, ptr::null(), 0, 0, 0) != 0
                && recv_resp(h_req, ptr::null_mut()) != 0
            {
                let mut status: u32 = 0;
                let mut slen: u32 = 4;
                let _ = query_hdrs(
                    h_req,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    ptr::null(),
                    (&mut status as *mut u32).cast::<c_void>(),
                    &mut slen,
                    ptr::null_mut(),
                );
                let mut total_len: u32 = 0;
                let mut clen: u32 = 4;
                let _ = query_hdrs(
                    h_req,
                    WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
                    ptr::null(),
                    (&mut total_len as *mut u32).cast::<c_void>(),
                    &mut clen,
                    ptr::null_mut(),
                );
                if (200..300).contains(&status) {
                    if let Ok(mut file) = std::fs::File::create(dest_path) {
                        use std::io::Write;
                        let mut buf = alloc::vec![0u8; 65_536];
                        let mut written = 0u64;
                        ok = true;
                        loop {
                            let mut got = 0u32;
                            if read_data(
                                h_req,
                                buf.as_mut_ptr().cast::<c_void>(),
                                buf.len() as u32,
                                &mut got,
                            ) == 0
                            {
                                ok = false;
                                break;
                            }
                            if got == 0 {
                                break;
                            }
                            if file.write_all(&buf[..got as usize]).is_err() {
                                ok = false;
                                break;
                            }
                            written += got as u64;
                            on_progress(written, total_len as u64);
                        }
                    }
                }
            }

            let _ = close(h_req);
            let _ = close(h_conn);
            let _ = close(h_sess);
            if ok { Ok(()) } else { Err(err::ERR_IO_FAILED) }
        })();

        FreeLibrary(dll);
        res
    }
}

