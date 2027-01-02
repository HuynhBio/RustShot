//! Windows native Save As dialog via dynamically loaded `comdlg32.dll` (`GetSaveFileNameW`).
//!
//! Zero external crates and zero extra `windows-sys` features.

use alloc::string::String;
use alloc::vec;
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

use super::to_wide_nul;

/// Opens the native Windows Save As dialog filtered to PNG images.
/// Returns `Ok(Some(path))` on confirm or `Ok(None)` if the user cancelled.
pub fn pick_save_as_path(default_name: &str, default_dir: &str) -> Result<Option<String>, i32> {
    // SAFETY: Dynamically loads `comdlg32.dll`, calls `GetSaveFileNameW` with valid UTF-16
    // buffers, and frees the library handle before return.
    unsafe {
        let dll = LoadLibraryA(c"comdlg32.dll".as_ptr().cast());
        if dll.is_null() {
            return Err(err::ERR_LIBRARY_LOAD);
        }

        let res = (|| -> Result<Option<String>, i32> {
            let sym = GetProcAddress(dll, c"GetSaveFileNameW".as_ptr().cast())
                .ok_or(err::ERR_LIBRARY_LOAD)?;
            let get_save_file_name: GetSaveFileNameWFn = core::mem::transmute(sym);

            // Double-NUL terminated filter string: "PNG Image (*.png)\0*.png\0All Files (*.*)\0*.*\0\0"
            const FILTER_W: [u16; 46] = [
                b'P' as u16, b'N' as u16, b'G' as u16, b' ' as u16, b'I' as u16, b'm' as u16,
                b'a' as u16, b'g' as u16, b'e' as u16, b' ' as u16, b'(' as u16, b'*' as u16,
                b'.' as u16, b'p' as u16, b'n' as u16, b'g' as u16, b')' as u16, 0,
                b'*' as u16, b'.' as u16, b'p' as u16, b'n' as u16, b'g' as u16, 0,
                b'A' as u16, b'l' as u16, b'l' as u16, b' ' as u16, b'F' as u16, b'i' as u16,
                b'l' as u16, b'e' as u16, b's' as u16, b' ' as u16, b'(' as u16, b'*' as u16,
                b'.' as u16, b'*' as u16, b')' as u16, 0,
                b'*' as u16, b'.' as u16, b'*' as u16, 0, 0, 0,
            ];
            const DEF_EXT_W: [u16; 4] = [b'p' as u16, b'n' as u16, b'g' as u16, 0];
            let init_dir = if default_dir.is_empty() {
                None
            } else {
                Some(to_wide_nul(default_dir))
            };

            let mut file_buf = [0u16; 1024];
            for (i, u) in default_name.encode_utf16().take(file_buf.len() - 1).enumerate() {
                file_buf[i] = u;
            }

            let mut ofn: OpenFileNameW = core::mem::zeroed();
            ofn.l_struct_size = core::mem::size_of::<OpenFileNameW>() as u32;
            ofn.lpstr_filter = FILTER_W.as_ptr();
            ofn.n_filter_index = 1;
            ofn.lpstr_file = file_buf.as_mut_ptr();
            ofn.n_max_file = file_buf.len() as u32;
            ofn.lpstr_initial_dir = init_dir.as_ref().map_or(ptr::null(), |v| v.as_ptr());
            ofn.flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
            ofn.lpstr_def_ext = DEF_EXT_W.as_ptr();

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

const BIF_RETURNONLYFSDIRS: u32 = 0x0000_0001;
const BIF_NEWDIALOGSTYLE: u32 = 0x0000_0040;

#[repr(C)]
struct BrowseInfoW {
    hwnd_owner: HWND,
    pidl_root: *const c_void,
    psz_display_name: *mut u16,
    lpsz_title: *const u16,
    ul_flags: u32,
    lpfn: *const c_void,
    lparam: isize,
    i_image: i32,
}

type ShBrowseForFolderWFn = unsafe extern "system" fn(*mut BrowseInfoW) -> *mut c_void;
type ShGetPathFromIdListWFn = unsafe extern "system" fn(*const c_void, *mut u16) -> i32;
type CoTaskMemFreeFn = unsafe extern "system" fn(*mut c_void);

/// Opens the native Windows folder selection dialog via `shell32.dll` (`SHBrowseForFolderW`).
pub fn pick_folder_path(hwnd_owner: HWND, title: &str) -> Option<String> {
    // SAFETY: Dynamically loads `shell32.dll` and `ole32.dll`, frees returned PIDL and DLLs.
    unsafe {
        let shell = LoadLibraryA(c"shell32.dll".as_ptr().cast());
        if shell.is_null() {
            return None;
        }
        let ole = LoadLibraryA(c"ole32.dll".as_ptr().cast());

        let result = (|| -> Option<String> {
            let browse: ShBrowseForFolderWFn =
                core::mem::transmute(GetProcAddress(shell, c"SHBrowseForFolderW".as_ptr().cast())?);
            let get_path: ShGetPathFromIdListWFn =
                core::mem::transmute(GetProcAddress(shell, c"SHGetPathFromIDListW".as_ptr().cast())?);
            let co_free: Option<CoTaskMemFreeFn> = if !ole.is_null() {
                GetProcAddress(ole, c"CoTaskMemFree".as_ptr().cast())
                    .map(|f| core::mem::transmute::<_, CoTaskMemFreeFn>(f))
            } else {
                None
            };

            let title_w = to_wide_nul(title);
            let mut disp = vec![0u16; 260];
            let mut bi = BrowseInfoW {
                hwnd_owner,
                pidl_root: ptr::null(),
                psz_display_name: disp.as_mut_ptr(),
                lpsz_title: title_w.as_ptr(),
                ul_flags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
                lpfn: ptr::null(),
                lparam: 0,
                i_image: 0,
            };

            let pidl = browse(&mut bi);
            if pidl.is_null() {
                return None;
            }
            let mut path_buf = vec![0u16; 1024];
            let ok = get_path(pidl, path_buf.as_mut_ptr());
            if let Some(free_fn) = co_free {
                free_fn(pidl);
            }
            if ok == 0 {
                return None;
            }
            let len = path_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(path_buf.len());
            let s = String::from_utf16(&path_buf[..len]).ok()?;
            if s.is_empty() { None } else { Some(s) }
        })();

        if !ole.is_null() {
            FreeLibrary(ole);
        }
        FreeLibrary(shell);
        result
    }
}

