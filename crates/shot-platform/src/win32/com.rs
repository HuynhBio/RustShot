//! Minimal RAII COM pointer wrapper for zero-overhead Win32 COM calls.

use core::ffi::c_void;

/// Standard `IUnknown` vtable prefix shared by all COM interfaces.
#[repr(C)]
pub struct IUnknownVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const windows_sys::core::GUID, *mut *mut c_void) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
}

/// Owned COM interface pointer (`*mut *const V`) that calls `IUnknown::Release` on drop.
pub struct ComPtr<V> {
    ptr: *mut *const V,
}

impl<V> ComPtr<V> {
    /// Wraps a non-null COM interface pointer.
    ///
    /// # Safety
    /// `ptr` must be a valid COM interface pointer whose vtable begins with `IUnknownVtbl`,
    /// and ownership of one reference count is transferred to this `ComPtr`.
    #[inline]
    pub unsafe fn from_raw(ptr: *mut c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self {
                ptr: ptr.cast::<*const V>(),
            })
        }
    }

    #[inline]
    pub fn as_raw(&self) -> *mut c_void {
        self.ptr.cast::<c_void>()
    }

    /// Returns a reference to the interface vtable.
    ///
    /// # Safety
    /// The underlying COM pointer is non-null and valid for the lifetime of `self`.
    #[inline]
    pub unsafe fn vtbl(&self) -> &V {
        &**self.ptr
    }

    /// Queries another COM interface by IID.
    ///
    /// # Safety
    /// `U` must be the exact vtable layout for `iid`.
    pub unsafe fn query_interface<U>(&self, iid: &windows_sys::core::GUID) -> Result<ComPtr<U>, i32> {
        let mut out: *mut c_void = core::ptr::null_mut();
        let unk = &*(self.ptr.cast::<*const IUnknownVtbl>());
        let hr = ((**unk).query_interface)(self.as_raw(), iid, &mut out);
        if hr < 0 {
            return Err(hr);
        }
        ComPtr::from_raw(out).ok_or(-1)
    }
}

impl<V> Drop for ComPtr<V> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: Every COM interface starts with IUnknownVtbl and this ComPtr owns one ref.
            unsafe {
                let unk = &*(self.ptr.cast::<*const IUnknownVtbl>());
                ((**unk).release)(self.ptr.cast::<c_void>());
            }
        }
    }
}

/// RAII guard for `CoInitializeEx` / `CoUninitialize`.
pub struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    pub fn init_sta() -> Result<Self, i32> {
        use windows_sys::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
        use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

        // SAFETY: Standard COM initialization on current thread.
        let hr = unsafe { CoInitializeEx(core::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            // COM is already initialized in MTA on this thread; WIC/DXGI still work.
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(hr)
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Matches successful CoInitializeEx call in `init_sta`.
            unsafe {
                windows_sys::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

