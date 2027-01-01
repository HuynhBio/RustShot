//! Minimal safe-wrapped `dlopen` / `dlsym` / `dlclose` loader for Linux.
//!
//! Zero external crates; loads system shared libraries dynamically on demand.

use core::ffi::{c_char, c_int, c_void};
use shot_core::err;

const RTLD_LAZY: c_int = 0x00001;
const RTLD_LOCAL: c_int = 0x00000;
/// Keep mapped on `dlclose`: X11 extensions (`libXext`, `libXrandr`) register `XESetCloseDisplay`
/// hooks on `Display*` that `XCloseDisplay` invokes *after* extension wrappers drop.
const RTLD_NODELETE: c_int = 0x01000;

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

/// Owned handle to a dynamically loaded shared library.
pub struct DynLib {
    handle: *mut c_void,
}

impl DynLib {
    /// Opens the first available shared library from `candidates` (each must be NUL-terminated).
    pub fn open_any(candidates: &[&[u8]]) -> Result<Self, i32> {
        for &name in candidates {
            if name.last() != Some(&0) {
                continue;
            }
            // SAFETY: `name` is verified NUL-terminated. `RTLD_NODELETE` prevents unmapping
            // extension callbacks (e.g. `libXext` / `libXrandr` `XESetCloseDisplay` hooks)
            // before `XCloseDisplay` runs.
            let handle = unsafe {
                dlopen(
                    name.as_ptr().cast::<c_char>(),
                    RTLD_LAZY | RTLD_LOCAL | RTLD_NODELETE,
                )
            };
            if !handle.is_null() {
                return Ok(Self { handle });
            }
        }
        Err(err::ERR_LIBRARY_LOAD)
    }

    /// Resolves a NUL-terminated symbol name and transmutes it to function/data pointer `T`.
    ///
    /// # Safety
    /// Caller must ensure `T` matches the exact C ABI signature of `symbol`.
    pub unsafe fn symbol<T: Copy>(&self, symbol: &[u8]) -> Result<T, i32> {
        if symbol.last() != Some(&0) {
            return Err(err::ERR_INVALID_ARG);
        }
        let ptr = dlsym(self.handle, symbol.as_ptr().cast::<c_char>());
        if ptr.is_null() {
            return Err(err::ERR_LIBRARY_LOAD);
        }
        Ok(core::mem::transmute_copy(&ptr))
    }
}

impl Drop for DynLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `self.handle` was returned by `dlopen`.
            unsafe {
                dlclose(self.handle);
            }
        }
    }
}

