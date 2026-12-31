//! Windows native Save As dialog via dynamically loaded `comdlg32.dll` (`GetSaveFileNameW`).
//!
//! Zero external crates and zero extra `windows-sys` features.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr;

use shot_core::err;
use windows_sys::Win32::Foundation::{FreeLibrary, HINSTANCE, HWND};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;

#[repr(C)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: HWND,
    h_instance: HINSTANCE,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: isize,
    lpfn_hook: *const c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

type GetSaveFileNameWFn = unsafe extern "system" fn(*mut OpenFileNameW) -> i32;

fn to_wide_nul(s: &str) -> Vec<u16> {
    let mut w: Vec<u16> = s.encode_utf16().collect();
    w.push(0);
    w
}

/// Opens the native Windows Save As dialog filtered to PNG images.
/// Returns `Ok(Some(path))` on confirm or `Ok(None)` if the user cancelled.
pub fn pick_save_as_path(default_name: &str, default_dir: &str) -> Result<Option<String>, i32> {
    // SAFETY: Dynamically loads `comdlg32.dll`, calls `GetSaveFileNameW` with valid UTF-16
    // buffers, and frees the library handle before return.
    unsafe {
        let dll = LoadLibraryA(b"comdlg32.dll\0".as_ptr());
        if dll.is_null() {
            return Err(err::ERR_LIBRARY_LOAD);
        }

        let res = (|| -> Result<Option<String>, i32> {
            let sym = GetProcAddress(dll, b"GetSaveFileNameW\0".as_ptr())
                .ok_or(err::ERR_LIBRARY_LOAD)?;
            let get_save_file_name: GetSaveFileNameWFn = core::mem::transmute(sym);

            // Double-NUL terminated filter string: "PNG Image (*.png)\0*.png\0All Files (*.*)\0*.*\0\0"
            let mut filter: Vec<u16> = "PNG Image (*.png)\0*.png\0All Files (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect();
            let def_ext = to_wide_nul("png");
            let init_dir = if default_dir.is_empty() {
                None
            } else {
                Some(to_wide_nul(default_dir))
            };

            let mut file_buf = vec![0u16; 1024];
            for (i, u) in default_name.encode_utf16().take(file_buf.len() - 1).enumerate() {
                file_buf[i] = u;
            }

            let mut ofn: OpenFileNameW = core::mem::zeroed();
            ofn.l_struct_size = core::mem::size_of::<OpenFileNameW>() as u32;
            ofn.lpstr_filter = filter.as_mut_ptr();
            ofn.n_filter_index = 1;
            ofn.lpstr_file = file_buf.as_mut_ptr();
            ofn.n_max_file = file_buf.len() as u32;
            ofn.lpstr_initial_dir = init_dir.as_ref().map_or(ptr::null(), |v| v.as_ptr());
            ofn.flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
            ofn.lpstr_def_ext = def_ext.as_ptr();

            let ok = get_save_file_name(&mut ofn);
            if ok == 0 {
                return Ok(None);
            }

            let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            let path = String::from_utf16(&file_buf[..len]).map_err(|_| err::ERR_IO_FAILED)?;
            if path.is_empty() {
                Ok(None)
            } else {
                Ok(Some(path))
            }
        })();

        FreeLibrary(dll);
        res
    }
}

