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

fn to_wide_nul(s: &str) -> Vec<u16> {
    let mut w: Vec<u16> = s.encode_utf16().collect();
    w.push(0);
    w
}

/// Uploads `png_bytes` to Imgur (`https://api.imgur.com/3/image`) using `winhttp.dll`.
pub fn upload_imgur(png_bytes: &[u8], client_id: &str) -> Result<String, i32> {
    if png_bytes.is_empty() || client_id.is_empty() {
        return Err(err::ERR_INVALID_ARG);
    }

    // SAFETY: Standard WinHTTP dynamic loading and handle lifecycle cleanup.
    unsafe {
        let dll = LoadLibraryA(b"winhttp.dll\0".as_ptr());
        if dll.is_null() {
            return Err(err::ERR_LIBRARY_LOAD);
        }

        let res = (|| -> Result<String, i32> {
            let open: WinHttpOpenFn = core::mem::transmute(
                GetProcAddress(dll, b"WinHttpOpen\0".as_ptr()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let connect: WinHttpConnectFn = core::mem::transmute(
                GetProcAddress(dll, b"WinHttpConnect\0".as_ptr()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let open_req: WinHttpOpenRequestFn = core::mem::transmute(
                GetProcAddress(dll, b"WinHttpOpenRequest\0".as_ptr())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let add_hdrs: WinHttpAddRequestHeadersFn = core::mem::transmute(
                GetProcAddress(dll, b"WinHttpAddRequestHeaders\0".as_ptr())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let send_req: WinHttpSendRequestFn = core::mem::transmute(
                GetProcAddress(dll, b"WinHttpSendRequest\0".as_ptr())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let recv_resp: WinHttpReceiveResponseFn = core::mem::transmute(
                GetProcAddress(dll, b"WinHttpReceiveResponse\0".as_ptr())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let read_data: WinHttpReadDataFn = core::mem::transmute(
                GetProcAddress(dll, b"WinHttpReadData\0".as_ptr()).ok_or(err::ERR_LIBRARY_LOAD)?,
            );
            let close: WinHttpCloseHandleFn = core::mem::transmute(
                GetProcAddress(dll, b"WinHttpCloseHandle\0".as_ptr())
                    .ok_or(err::ERR_LIBRARY_LOAD)?,
            );

            let agent = to_wide_nul("RustShot/0.1");
            let host = to_wide_nul("api.imgur.com");
            let verb = to_wide_nul("POST");
            let path = to_wide_nul("/3/image");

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

