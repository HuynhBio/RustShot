//! Zero-bloat dynamic ONNX Runtime C API loader (`LoadLibraryW` on Windows, `dlopen` on Linux).
//!
//! Loads `onnxruntime.dll` / `libonnxruntime.so` strictly on demand (Lazy Load: 0 ms cold start,
//! 0 MB idle RAM) and calls the stable `OrtApi` vtable (`ORT_API_VERSION = 17`).

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::ptr;

use shot_core::err;

/// Primary ONNX Runtime C API version (1.17+), with automatic fallback to v10 (1.10–1.16)
/// since all 23 slots used by RustShot live in the immutable `0..=100` core table.
pub const ORT_API_VERSION: u32 = 17;
pub const ORT_API_VERSION_FALLBACK: u32 = 10;

const ORT_LOGGING_LEVEL_ERROR: c_int = 3;
const ORT_ENABLE_ALL: c_int = 99;
const ORT_ARENA_ALLOCATOR: c_int = 1;
const ORT_MEM_TYPE_DEFAULT: c_int = 0;
const ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT: c_int = 1;

// Exact `struct OrtApi` vtable slot indices (guaranteed immutable across ORT versions).
const SLOT_CREATE_ENV: usize = 3;
const SLOT_CREATE_SESSION: usize = 7;
const SLOT_RUN: usize = 9;
const SLOT_CREATE_SESSION_OPTIONS: usize = 10;
const SLOT_DISABLE_CPU_MEM_ARENA: usize = 19;
const SLOT_SET_GRAPH_OPT_LEVEL: usize = 23;
const SLOT_SET_INTRA_OP_THREADS: usize = 24;
const SLOT_SESSION_GET_INPUT_NAME: usize = 36;
const SLOT_SESSION_GET_OUTPUT_NAME: usize = 37;
const SLOT_CREATE_TENSOR_WITH_DATA: usize = 49;
const SLOT_GET_TENSOR_MUTABLE_DATA: usize = 51;
const SLOT_GET_DIMENSIONS_COUNT: usize = 61;
const SLOT_GET_DIMENSIONS: usize = 62;
const SLOT_GET_TENSOR_TYPE_AND_SHAPE: usize = 65;
const SLOT_CREATE_CPU_MEMORY_INFO: usize = 69;
const SLOT_ALLOCATOR_FREE: usize = 76;
const SLOT_GET_ALLOCATOR_DEFAULT: usize = 78;
const SLOT_RELEASE_ENV: usize = 92;
const SLOT_RELEASE_STATUS: usize = 93;
const SLOT_RELEASE_MEMORY_INFO: usize = 94;
const SLOT_RELEASE_SESSION: usize = 95;
const SLOT_RELEASE_VALUE: usize = 96;
const SLOT_RELEASE_TENSOR_TYPE_AND_SHAPE_INFO: usize = 99;
const SLOT_RELEASE_SESSION_OPTIONS: usize = 100;

#[repr(C)]
struct OrtApiBase {
    get_api: unsafe extern "system" fn(u32) -> *const *const c_void,
    get_version_string: unsafe extern "system" fn() -> *const c_char,
}

type OrtGetApiBaseFn = unsafe extern "system" fn() -> *const OrtApiBase;

#[cfg(windows)]
type OrtChar = u16;
#[cfg(not(windows))]
type OrtChar = c_char;

type FnCreateEnv =
    unsafe extern "system" fn(c_int, *const c_char, *mut *mut c_void) -> *mut c_void;
type FnCreateSession = unsafe extern "system" fn(
    *mut c_void,
    *const OrtChar,
    *mut c_void,
    *mut *mut c_void,
) -> *mut c_void;
type FnRun = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const *const c_char,
    *const *const c_void,
    usize,
    *const *const c_char,
    usize,
    *mut *mut c_void,
) -> *mut c_void;
type FnCreateSessionOptions = unsafe extern "system" fn(*mut *mut c_void) -> *mut c_void;
type FnDisableCpuMemArena = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
type FnSetGraphOptLevel = unsafe extern "system" fn(*mut c_void, c_int) -> *mut c_void;
type FnSetIntraOpThreads = unsafe extern "system" fn(*mut c_void, c_int) -> *mut c_void;
type FnSessionGetIoName = unsafe extern "system" fn(
    *const c_void,
    usize,
    *mut c_void,
    *mut *mut c_char,
) -> *mut c_void;
type FnCreateTensorWithData = unsafe extern "system" fn(
    *const c_void,
    *mut c_void,
    usize,
    *const i64,
    usize,
    c_int,
    *mut *mut c_void,
) -> *mut c_void;
type FnGetTensorMutableData =
    unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> *mut c_void;
type FnGetDimensionsCount =
    unsafe extern "system" fn(*const c_void, *mut usize) -> *mut c_void;
type FnGetDimensions =
    unsafe extern "system" fn(*const c_void, *mut i64, usize) -> *mut c_void;
type FnGetTensorTypeAndShape =
    unsafe extern "system" fn(*const c_void, *mut *mut c_void) -> *mut c_void;
type FnCreateCpuMemoryInfo =
    unsafe extern "system" fn(c_int, c_int, *mut *mut c_void) -> *mut c_void;
type FnAllocatorFree = unsafe extern "system" fn(*mut c_void, *mut c_void) -> *mut c_void;
type FnGetAllocatorDefault = unsafe extern "system" fn(*mut *mut c_void) -> *mut c_void;
type FnRelease = unsafe extern "system" fn(*mut c_void);

#[inline]
unsafe fn slot<T: Copy>(api: *const *const c_void, idx: usize) -> T {
    let p = *api.add(idx);
    core::mem::transmute_copy(&p)
}

#[inline]
unsafe fn check_status(api: *const *const c_void, status: *mut c_void) -> Result<(), i32> {
    if status.is_null() {
        Ok(())
    } else {
        let rel: FnRelease = slot(api, SLOT_RELEASE_STATUS);
        rel(status);
        Err(err::ERR_ENCODE_FAILED)
    }
}

struct OrtLibHandle {
    #[cfg(windows)]
    module: windows_sys::Win32::Foundation::HMODULE,
    #[cfg(target_os = "linux")]
    lib: super::linux::dl::DynLib,
}

impl OrtLibHandle {
    fn open(path: &str) -> Result<Self, i32> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
            let mut wide: Vec<u16> = path.encode_utf16().collect();
            wide.push(0);
            // SAFETY: Valid null-terminated UTF-16 path passed to `LoadLibraryW`.
            let module = unsafe { LoadLibraryW(wide.as_ptr()) };
            if module.is_null() {
                return Err(err::ERR_LIBRARY_LOAD);
            }
            Ok(Self { module })
        }
        #[cfg(target_os = "linux")]
        {
            let mut cpath = Vec::with_capacity(path.len() + 1);
            cpath.extend_from_slice(path.as_bytes());
            cpath.push(0);
            let lib = super::linux::dl::DynLib::open_any(&[cpath.as_slice()])?;
            Ok(Self { lib })
        }
    }

    unsafe fn get_api_base(&self) -> Result<*const OrtApiBase, i32> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
            let sym = GetProcAddress(self.module, b"OrtGetApiBase\0".as_ptr());
            let Some(f) = sym else {
                return Err(err::ERR_LIBRARY_LOAD);
            };
            let get_base: OrtGetApiBaseFn = core::mem::transmute(f);
            let base = get_base();
            if base.is_null() {
                Err(err::ERR_LIBRARY_LOAD)
            } else {
                Ok(base)
            }
        }
        #[cfg(target_os = "linux")]
        {
            let get_base: OrtGetApiBaseFn = self.lib.symbol(b"OrtGetApiBase\0")?;
            let base = get_base();
            if base.is_null() {
                Err(err::ERR_LIBRARY_LOAD)
            } else {
                Ok(base)
            }
        }
    }
}

#[cfg(windows)]
impl Drop for OrtLibHandle {
    fn drop(&mut self) {
        if !self.module.is_null() {
            // SAFETY: `self.module` was returned by `LoadLibraryW`.
            unsafe {
                windows_sys::Win32::Foundation::FreeLibrary(self.module);
            }
        }
    }
}

/// RAII wrapper around an ONNX Runtime CPU session (dynamically loaded, zero static deps).
pub struct OrtSessionRunner {
    _lib: OrtLibHandle,
    api: *const *const c_void,
    env: *mut c_void,
    opts: *mut c_void,
    session: *mut c_void,
    mem_info: *mut c_void,
    input_name_c: Vec<u8>,
    output_name_c: Vec<u8>,
}

impl Drop for OrtSessionRunner {
    fn drop(&mut self) {
        // SAFETY: Every pointer was created by `self.api` and released in reverse order.
        unsafe {
            if !self.mem_info.is_null() {
                let rel: FnRelease = slot(self.api, SLOT_RELEASE_MEMORY_INFO);
                rel(self.mem_info);
            }
            if !self.session.is_null() {
                let rel: FnRelease = slot(self.api, SLOT_RELEASE_SESSION);
                rel(self.session);
            }
            if !self.opts.is_null() {
                let rel: FnRelease = slot(self.api, SLOT_RELEASE_SESSION_OPTIONS);
                rel(self.opts);
            }
            if !self.env.is_null() {
                let rel: FnRelease = slot(self.api, SLOT_RELEASE_ENV);
                rel(self.env);
            }
        }
    }
}

impl OrtSessionRunner {
    /// Dynamically loads `ort_lib_path`, opens `model_path` on CPU (`1..=4` threads, arena off),
    /// and queries the model's primary input & output tensor names.
    pub fn load(ort_lib_path: &str, model_path: &str, threads: u32) -> Result<Self, i32> {
        let lib = OrtLibHandle::open(ort_lib_path)?;
        // SAFETY: `api` is validated non-null from `OrtGetApiBase()->GetApi(ORT_API_VERSION)`.
        unsafe {
            let base = lib.get_api_base()?;
            let mut api = ((*base).get_api)(ORT_API_VERSION);
            if api.is_null() {
                api = ((*base).get_api)(ORT_API_VERSION_FALLBACK);
            }
            if api.is_null() {
                return Err(err::ERR_UNSUPPORTED);
            }

            let mut env: *mut c_void = ptr::null_mut();
            let create_env: FnCreateEnv = slot(api, SLOT_CREATE_ENV);
            check_status(
                api,
                create_env(
                    ORT_LOGGING_LEVEL_ERROR,
                    b"RustShot\0".as_ptr().cast::<c_char>(),
                    &mut env,
                ),
            )?;

            let mut opts: *mut c_void = ptr::null_mut();
            let create_opts: FnCreateSessionOptions = slot(api, SLOT_CREATE_SESSION_OPTIONS);
            if let Err(e) = check_status(api, create_opts(&mut opts)) {
                let rel: FnRelease = slot(api, SLOT_RELEASE_ENV);
                rel(env);
                return Err(e);
            }

            // Configure CPU execution: disable persistent arena (frees RAM right away) + cap threads.
            let disable_arena: FnDisableCpuMemArena = slot(api, SLOT_DISABLE_CPU_MEM_ARENA);
            let _ = check_status(api, disable_arena(opts));
            let set_opt: FnSetGraphOptLevel = slot(api, SLOT_SET_GRAPH_OPT_LEVEL);
            let _ = check_status(api, set_opt(opts, ORT_ENABLE_ALL));
            let set_threads: FnSetIntraOpThreads = slot(api, SLOT_SET_INTRA_OP_THREADS);
            let _ = check_status(api, set_threads(opts, threads.clamp(1, 4) as c_int));

            // Platform-correct `ORTCHAR_T` path encoding (UTF-16 on Windows, UTF-8 on Linux).
            let mut session: *mut c_void = ptr::null_mut();
            let create_sess: FnCreateSession = slot(api, SLOT_CREATE_SESSION);
            let sess_status = {
                #[cfg(windows)]
                {
                    let mut wide: Vec<u16> = model_path.encode_utf16().collect();
                    wide.push(0);
                    create_sess(env, wide.as_ptr(), opts, &mut session)
                }
                #[cfg(not(windows))]
                {
                    let mut cpath = Vec::with_capacity(model_path.len() + 1);
                    cpath.extend_from_slice(model_path.as_bytes());
                    cpath.push(0);
                    create_sess(env, cpath.as_ptr().cast::<c_char>(), opts, &mut session)
                }
            };
            if let Err(e) = check_status(api, sess_status) {
                let rel_o: FnRelease = slot(api, SLOT_RELEASE_SESSION_OPTIONS);
                let rel_e: FnRelease = slot(api, SLOT_RELEASE_ENV);
                rel_o(opts);
                rel_e(env);
                return Err(e);
            }

            let mut mem_info: *mut c_void = ptr::null_mut();
            let create_mi: FnCreateCpuMemoryInfo = slot(api, SLOT_CREATE_CPU_MEMORY_INFO);
            if let Err(e) = check_status(
                api,
                create_mi(ORT_ARENA_ALLOCATOR, ORT_MEM_TYPE_DEFAULT, &mut mem_info),
            ) {
                let rel_s: FnRelease = slot(api, SLOT_RELEASE_SESSION);
                let rel_o: FnRelease = slot(api, SLOT_RELEASE_SESSION_OPTIONS);
                let rel_e: FnRelease = slot(api, SLOT_RELEASE_ENV);
                rel_s(session);
                rel_o(opts);
                rel_e(env);
                return Err(e);
            }

            let mut runner = Self {
                _lib: lib,
                api,
                env,
                opts,
                session,
                mem_info,
                input_name_c: Vec::new(),
                output_name_c: Vec::new(),
            };
            runner.input_name_c = runner.query_io_name(true)?;
            runner.output_name_c = runner.query_io_name(false)?;
            Ok(runner)
        }
    }

    unsafe fn query_io_name(&self, is_input: bool) -> Result<Vec<u8>, i32> {
        let mut alloc_ptr: *mut c_void = ptr::null_mut();
        let get_alloc: FnGetAllocatorDefault = slot(self.api, SLOT_GET_ALLOCATOR_DEFAULT);
        check_status(self.api, get_alloc(&mut alloc_ptr))?;

        let mut name_ptr: *mut c_char = ptr::null_mut();
        let get_name: FnSessionGetIoName = slot(
            self.api,
            if is_input {
                SLOT_SESSION_GET_INPUT_NAME
            } else {
                SLOT_SESSION_GET_OUTPUT_NAME
            },
        );
        check_status(self.api, get_name(self.session, 0, alloc_ptr, &mut name_ptr))?;
        if name_ptr.is_null() {
            return Err(err::ERR_ENCODE_FAILED);
        }

        let mut len = 0usize;
        while *name_ptr.add(len) != 0 && len < 256 {
            len += 1;
        }
        let mut out = Vec::with_capacity(len + 1);
        out.extend_from_slice(core::slice::from_raw_parts(name_ptr.cast::<u8>(), len));
        out.push(0);

        let free_fn: FnAllocatorFree = slot(self.api, SLOT_ALLOCATOR_FREE);
        let _ = check_status(self.api, free_fn(alloc_ptr, name_ptr.cast::<c_void>()));
        Ok(out)
    }

    /// Runs a single `f32` input tensor and returns `(output_shape, output_f32_data)`.
    pub fn run_f32_1in_1out(
        &mut self,
        shape: &[i64],
        data: &mut [f32],
    ) -> Result<(Vec<i64>, Vec<f32>), i32> {
        // SAFETY: Input tensor wraps `data` for the duration of `Run`; output tensor is released before return.
        unsafe {
            let mut in_val: *mut c_void = ptr::null_mut();
            let create_tensor: FnCreateTensorWithData = slot(self.api, SLOT_CREATE_TENSOR_WITH_DATA);
            check_status(
                self.api,
                create_tensor(
                    self.mem_info,
                    data.as_mut_ptr().cast::<c_void>(),
                    core::mem::size_of_val(data),
                    shape.as_ptr(),
                    shape.len(),
                    ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT,
                    &mut in_val,
                ),
            )?;

            let in_names = [self.input_name_c.as_ptr().cast::<c_char>()];
            let in_vals = [in_val as *const c_void];
            let out_names = [self.output_name_c.as_ptr().cast::<c_char>()];
            let mut out_vals: [*mut c_void; 1] = [ptr::null_mut()];

            let run_fn: FnRun = slot(self.api, SLOT_RUN);
            let run_res = check_status(
                self.api,
                run_fn(
                    self.session,
                    ptr::null_mut(),
                    in_names.as_ptr(),
                    in_vals.as_ptr(),
                    1,
                    out_names.as_ptr(),
                    1,
                    out_vals.as_mut_ptr(),
                ),
            );
            let rel_val: FnRelease = slot(self.api, SLOT_RELEASE_VALUE);
            rel_val(in_val);
            if let Err(e) = run_res {
                if !out_vals[0].is_null() {
                    rel_val(out_vals[0]);
                }
                return Err(e);
            }

            let out_val = out_vals[0];
            if out_val.is_null() {
                return Err(err::ERR_ENCODE_FAILED);
            }

            let mut info: *mut c_void = ptr::null_mut();
            let get_info: FnGetTensorTypeAndShape =
                slot(self.api, SLOT_GET_TENSOR_TYPE_AND_SHAPE);
            if let Err(e) = check_status(self.api, get_info(out_val, &mut info)) {
                rel_val(out_val);
                return Err(e);
            }

            let mut ndims: usize = 0;
            let get_ndims: FnGetDimensionsCount = slot(self.api, SLOT_GET_DIMENSIONS_COUNT);
            let ndims_res = check_status(self.api, get_ndims(info, &mut ndims));
            let mut dims = vec![0i64; ndims.min(8)];
            let dims_res = if ndims_res.is_ok() && !dims.is_empty() {
                let get_dims: FnGetDimensions = slot(self.api, SLOT_GET_DIMENSIONS);
                check_status(self.api, get_dims(info, dims.as_mut_ptr(), dims.len()))
            } else {
                ndims_res
            };
            let rel_info: FnRelease = slot(self.api, SLOT_RELEASE_TENSOR_TYPE_AND_SHAPE_INFO);
            rel_info(info);
            if let Err(e) = dims_res {
                rel_val(out_val);
                return Err(e);
            }

            let mut elem_count = 1usize;
            for &d in &dims {
                if d <= 0 {
                    rel_val(out_val);
                    return Err(err::ERR_ENCODE_FAILED);
                }
                elem_count = elem_count
                    .checked_mul(d as usize)
                    .ok_or(err::ERR_ALLOC_FAILED)?;
            }

            let mut raw_ptr: *mut c_void = ptr::null_mut();
            let get_data: FnGetTensorMutableData = slot(self.api, SLOT_GET_TENSOR_MUTABLE_DATA);
            if let Err(e) = check_status(self.api, get_data(out_val, &mut raw_ptr)) {
                rel_val(out_val);
                return Err(e);
            }
            if raw_ptr.is_null() {
                rel_val(out_val);
                return Err(err::ERR_ENCODE_FAILED);
            }

            let slice = core::slice::from_raw_parts(raw_ptr.cast::<f32>(), elem_count);
            let out_vec = slice.to_vec();
            rel_val(out_val);
            Ok((dims, out_vec))
        }
    }
}

/// Platform filename of the ONNX Runtime shared library.
#[must_use]
pub const fn ort_library_filename() -> &'static str {
    #[cfg(windows)]
    {
        "onnxruntime.dll"
    }
    #[cfg(not(windows))]
    {
        "libonnxruntime.so"
    }
}

/// Joins a directory path and child filename using the native separator.
#[must_use]
pub fn join_native_path(dir: &str, name: &str) -> String {
    let mut out = String::with_capacity(dir.len() + name.len() + 2);
    out.push_str(dir);
    if !out.is_empty() && !out.ends_with('/') && !out.ends_with('\\') {
        #[cfg(windows)]
        out.push('\\');
        #[cfg(not(windows))]
        out.push('/');
    }
    out.push_str(name);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ort_library_returns_clean_error_without_panic() {
        let res = OrtSessionRunner::load(
            "nonexistent_onnxruntime_path_12345.dll",
            "nonexistent_model.onnx",
            2,
        );
        assert_eq!(res.err(), Some(err::ERR_LIBRARY_LOAD));
    }
}

