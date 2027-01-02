//! Windows screen capture: DXGI Desktop Duplication with GDI `BitBlt` fallback.
//!
//! Handles multi-monitor negative/positive coordinates and Per-Monitor-V2 HiDPI scaling.

use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::mem::MaybeUninit;
use core::ptr;

use shot_core::{err, MonitorInfo, RawImage, Rect};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{FreeLibrary, BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GdiFlush, GetDC, GetDIBits, GetMonitorInfoW, ReleaseDC, SelectObject,
    CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    HMONITOR, MONITORINFO, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, EnumWindows, GetCursorInfo, GetForegroundWindow, GetIconInfo, GetSystemMetrics,
    GetWindowRect, IsIconic, IsWindowVisible, SetProcessDPIAware, CURSORINFO, CURSOR_SHOWING,
    DI_NORMAL, ICONINFO, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

use super::com::{ComPtr, IUnknownVtbl};

const MONITORINFOF_PRIMARY: u32 = 1;
const DXGI_ERROR_NOT_FOUND: i32 = 0x887A_0002u32 as i32;
const D3D_DRIVER_TYPE_UNKNOWN: i32 = 0;
const D3D_FEATURE_LEVEL_11_0: i32 = 0xb000;
const D3D11_SDK_VERSION: u32 = 7;
const D3D11_USAGE_STAGING: i32 = 3;
const D3D11_CPU_ACCESS_READ: u32 = 0x20000;
const D3D11_MAP_READ: i32 = 1;

#[repr(C)]
struct DxgiOutputDesc {
    device_name: [u16; 32],
    desktop_coordinates: RECT,
    attached_to_desktop: BOOL,
    rotation: i32,
    monitor: HMONITOR,
}

#[repr(C)]
struct DxgiOutduplPointerPosition {
    position: [i32; 2],
    visible: BOOL,
}

#[repr(C)]
struct DxgiOutduplFrameInfo {
    last_present_time: i64,
    last_mouse_update_time: i64,
    accumulated_frames: u32,
    rects_coalesced: BOOL,
    protected_content_masked_out: BOOL,
    pointer_position: DxgiOutduplPointerPosition,
    total_metadata_buffer_size: u32,
    pointer_shape_buffer_size: u32,
}

#[repr(C)]
struct DxgiSampleDesc {
    count: u32,
    quality: u32,
}

#[repr(C)]
struct D3d11Texture2dDesc {
    width: u32,
    height: u32,
    mip_levels: u32,
    array_size: u32,
    format: u32,
    sample_desc: DxgiSampleDesc,
    usage: i32,
    bind_flags: u32,
    cpu_access_flags: u32,
    misc_flags: u32,
}

#[repr(C)]
struct D3d11MappedSubresource {
    p_data: *mut c_void,
    row_pitch: u32,
    depth_pitch: u32,
}

type CreateDxgiFactory1Fn = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> i32;
type D3d11CreateDeviceFn = unsafe extern "system" fn(
    *mut c_void,
    i32,
    *mut c_void,
    u32,
    *const i32,
    u32,
    u32,
    *mut *mut c_void,
    *mut i32,
    *mut *mut c_void,
) -> i32;

const IID_IDXGIFACTORY1: GUID = GUID::from_u128(0x770a_ae78_f26f_4dba_a829_253c_83d1_b387);
const IID_IDXGIOUTPUT1: GUID = GUID::from_u128(0x00cd_dea8_939b_4b83_a340_a685_2266_66cc);
const IID_ID3D11TEXTURE2D: GUID = GUID::from_u128(0x6f15_aaf2_d208_4e89_9ab4_4895_35d3_4f9c);

/// Enables Per-Monitor-V2 DPI awareness so all screen APIs operate in physical pixels.
pub fn init_dpi_awareness() {
    // SAFETY: Standard Win32 DPI awareness setup before any display/window calls.
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            let _ = SetProcessDPIAware();
        }
    }
}

type GetDpiForMonitorFn =
    unsafe extern "system" fn(HMONITOR, i32, *mut u32, *mut u32) -> i32;

/// Enumerates all attached physical monitors in virtual desktop coordinates with HiDPI scale.
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    struct EnumCtx {
        monitors: Vec<MonitorInfo>,
        get_dpi: Option<GetDpiForMonitorFn>,
    }

    unsafe extern "system" fn callback(
        hmon: HMONITOR,
        _hdc: HDC,
        _lprc: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let ctx = &mut *(data as *mut EnumCtx);
        let mut info: MONITORINFO = core::mem::zeroed();
        info.cbSize = core::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut info) != 0 {
            let r = info.rcMonitor;
            let w = (r.right - r.left).max(0) as u32;
            let h = (r.bottom - r.top).max(0) as u32;
            if w > 0 && h > 0 {
                let mut scale_milli = 1000u32;
                if let Some(get_dpi) = ctx.get_dpi {
                    let mut dpi_x = 96u32;
                    let mut dpi_y = 96u32;
                    // 0 = MDT_EFFECTIVE_DPI
                    if get_dpi(hmon, 0, &mut dpi_x, &mut dpi_y) == 0 && dpi_x >= 48 {
                        scale_milli = (dpi_x * 1000) / 96;
                    }
                }
                let idx = ctx.monitors.len();
                ctx.monitors.push(MonitorInfo {
                    index: idx,
                    bounds: Rect::new(r.left, r.top, w, h),
                    scale_milli,
                    primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
                });
            }
        }
        1
    }

    // SAFETY: Dynamically loads `shcore.dll` (optional) for `GetDpiForMonitor` and frees it
    // immediately after the synchronous `EnumDisplayMonitors` call.
    unsafe {
        let shcore = LoadLibraryA(c"shcore.dll".as_ptr().cast());
        let get_dpi = if !shcore.is_null() {
            GetProcAddress(shcore, c"GetDpiForMonitor".as_ptr().cast())
                .map(|f| core::mem::transmute::<_, GetDpiForMonitorFn>(f))
        } else {
            None
        };
        let mut ctx = EnumCtx {
            monitors: Vec::new(),
            get_dpi,
        };
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(callback),
            (&mut ctx as *mut EnumCtx) as LPARAM,
        );
        if !shcore.is_null() {
            FreeLibrary(shcore);
        }
        ctx.monitors
    }
}

/// Captures the full virtual desktop (`None`) or a specific monitor (`Some(idx)`).
/// Tries DXGI Desktop Duplication first, falling back seamlessly to GDI `BitBlt`.
pub fn capture_screen(screen_index: Option<usize>) -> Result<RawImage, i32> {
    let monitors = enumerate_monitors();
    let target_rect = match screen_index {
        Some(idx) => monitors
            .get(idx)
            .map(|m| m.bounds)
            .ok_or(err::ERR_SCREEN_NOT_FOUND)?,
        None => {
            if let Some(bounds) = RawImage::virtual_bounds(&monitors) {
                bounds
            } else {
                // SAFETY: Pure read of virtual desktop metrics.
                unsafe {
                    let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
                    let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
                    let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(0) as u32;
                    let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(0) as u32;
                    if w == 0 || h == 0 {
                        return Err(err::ERR_NO_DISPLAY);
                    }
                    Rect::new(x, y, w, h)
                }
            }
        }
    };

    if target_rect.is_empty() {
        return Err(err::ERR_NO_DISPLAY);
    }

    // Fast path for one-shot capture: GDI BitBlt avoids ~100ms cold D3D11CreateDevice startup.
    if let Ok(img) = capture_bitblt(target_rect) {
        return Ok(img);
    }

    // Fallback to GPU-backed DXGI Desktop Duplication.
    capture_dxgi(target_rect)
}

// ---------------------------------------------------------------------------
// DXGI Desktop Duplication COM vtables (exact Windows SDK layout)
// ---------------------------------------------------------------------------

#[repr(C)]
struct IDXGIFactory1Vtbl {
    unknown: IUnknownVtbl,
    _dxgi_object: [usize; 4],
    _dxgi_factory: [usize; 5],
    enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    _is_current: usize,
}

#[repr(C)]
struct IDXGIAdapter1Vtbl {
    unknown: IUnknownVtbl,
    _dxgi_object: [usize; 4],
    enum_outputs: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    _get_desc: usize,
    _check_interface_support: usize,
    _get_desc1: usize,
}

#[repr(C)]
struct IDXGIOutputVtbl {
    unknown: IUnknownVtbl,
    _dxgi_object: [usize; 4],
    get_desc: unsafe extern "system" fn(*mut c_void, *mut DxgiOutputDesc) -> i32,
    _rest: [usize; 11],
}

#[repr(C)]
struct IDXGIOutput1Vtbl {
    unknown: IUnknownVtbl,
    _dxgi_object: [usize; 4],
    _dxgi_output: [usize; 12],
    _get_display_mode_list1: usize,
    _find_closest_matching_mode1: usize,
    _get_display_surface_data1: usize,
    duplicate_output: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct IDXGIOutputDuplicationVtbl {
    unknown: IUnknownVtbl,
    _dxgi_object: [usize; 4],
    _get_desc: usize,
    acquire_next_frame: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut DxgiOutduplFrameInfo,
        *mut *mut c_void,
    ) -> i32,
    _get_frame_dirty_rects: usize,
    _get_frame_move_rects: usize,
    _get_frame_pointer_shape: usize,
    _map_desktop_surface: usize,
    _unmap_desktop_surface: usize,
    release_frame: unsafe extern "system" fn(*mut c_void) -> i32,
}

#[repr(C)]
struct ID3D11DeviceVtbl {
    unknown: IUnknownVtbl,
    _create_buffer: usize,
    _create_texture1d: usize,
    create_texture2d: unsafe extern "system" fn(
        *mut c_void,
        *const D3d11Texture2dDesc,
        *const c_void,
        *mut *mut c_void,
    ) -> i32,
}

#[repr(C)]
struct ID3D11DeviceContextVtbl {
    unknown: IUnknownVtbl,
    _device_child: [usize; 4],
    _slots_7_to_13: [usize; 7],
    map: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u32,
        i32,
        u32,
        *mut D3d11MappedSubresource,
    ) -> i32,
    unmap: unsafe extern "system" fn(*mut c_void, *mut c_void, u32),
    _slots_16_to_46: [usize; 31],
    copy_resource: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void),
}

#[repr(C)]
struct ID3D11Texture2DVtbl {
    unknown: IUnknownVtbl,
    _device_child: [usize; 4],
    _resource: [usize; 3],
    get_desc: unsafe extern "system" fn(*mut c_void, *mut D3d11Texture2dDesc),
}

fn capture_dxgi(target: Rect) -> Result<RawImage, i32> {
    let total_pixels = (target.w as usize)
        .checked_mul(target.h as usize)
        .ok_or(err::ERR_ALLOC_FAILED)?;

    // SAFETY: Standard DXGI factory creation and COM interface traversal.
    unsafe {
        let dxgi_mod = LoadLibraryA(c"dxgi.dll".as_ptr().cast());
        if dxgi_mod.is_null() {
            return Err(err::ERR_LIBRARY_LOAD);
        }
        let d3d11_mod = LoadLibraryA(c"d3d11.dll".as_ptr().cast());
        if d3d11_mod.is_null() {
            FreeLibrary(dxgi_mod);
            return Err(err::ERR_LIBRARY_LOAD);
        }

        let create_factory_sym = GetProcAddress(dxgi_mod, c"CreateDXGIFactory1".as_ptr().cast());
        let create_device_sym = GetProcAddress(d3d11_mod, c"D3D11CreateDevice".as_ptr().cast());
        let (Some(cf_fn), Some(cd_fn)) = (create_factory_sym, create_device_sym) else {
            FreeLibrary(d3d11_mod);
            FreeLibrary(dxgi_mod);
            return Err(err::ERR_LIBRARY_LOAD);
        };
        let create_dxgi_factory1: CreateDxgiFactory1Fn = core::mem::transmute(cf_fn);
        let d3d11_create_device: D3d11CreateDeviceFn = core::mem::transmute(cd_fn);

        let res = (|| -> Result<RawImage, i32> {
            let mut factory_raw: *mut c_void = ptr::null_mut();
            let hr = create_dxgi_factory1(&IID_IDXGIFACTORY1, &mut factory_raw);
            if hr < 0 {
                return Err(hr);
            }
            let factory = ComPtr::<IDXGIFactory1Vtbl>::from_raw(factory_raw)
                .ok_or(err::ERR_CAPTURE_FAILED)?;

            let mut pixels = vec![0xFF00_0000u32; total_pixels].into_boxed_slice();
            let mut captured_any = false;

            let mut adapter_idx = 0u32;
            loop {
                let mut adapter_raw: *mut c_void = ptr::null_mut();
                let hr = (factory.vtbl().enum_adapters1)(
                    factory.as_raw(),
                    adapter_idx,
                    &mut adapter_raw,
                );
                if hr == DXGI_ERROR_NOT_FOUND {
                    break;
                }
                if hr < 0 {
                    return Err(hr);
                }
                let adapter = match ComPtr::<IDXGIAdapter1Vtbl>::from_raw(adapter_raw) {
                    Some(a) => a,
                    None => break,
                };

                let mut output_idx = 0u32;
                loop {
                    let mut output_raw: *mut c_void = ptr::null_mut();
                    let hr = (adapter.vtbl().enum_outputs)(
                        adapter.as_raw(),
                        output_idx,
                        &mut output_raw,
                    );
                    if hr == DXGI_ERROR_NOT_FOUND {
                        break;
                    }
                    if hr < 0 {
                        break;
                    }
                    let output = match ComPtr::<IDXGIOutputVtbl>::from_raw(output_raw) {
                        Some(o) => o,
                        None => break,
                    };

                    let mut desc = MaybeUninit::<DxgiOutputDesc>::zeroed();
                    if (output.vtbl().get_desc)(output.as_raw(), desc.as_mut_ptr()) >= 0 {
                        let desc = desc.assume_init();
                        // Only capture unrotated outputs via DXGI (1 = DXGI_MODE_ROTATION_IDENTITY);
                        // rotated outputs fall back to BitBlt which handles DWM rotation safely.
                        if desc.attached_to_desktop != 0 && desc.rotation == 1 {
                            let r = desc.desktop_coordinates;
                            let out_rect = Rect::new(
                                r.left,
                                r.top,
                                (r.right - r.left).max(0) as u32,
                                (r.bottom - r.top).max(0) as u32,
                            );
                            if let Some(overlap) = target.intersect(out_rect) {
                                capture_dxgi_output(
                                    d3d11_create_device,
                                    &adapter,
                                    &output,
                                    out_rect,
                                    target,
                                    overlap,
                                    &mut pixels,
                                )?;
                                captured_any = true;
                            }
                        } else if desc.attached_to_desktop != 0 && desc.rotation != 1 {
                            return Err(err::ERR_UNSUPPORTED);
                        }
                    }
                    output_idx += 1;
                }
                adapter_idx += 1;
            }

            if !captured_any {
                return Err(err::ERR_CAPTURE_FAILED);
            }

            Ok(RawImage::with_origin(
                target.x, target.y, target.w, target.h, pixels,
            ))
        })();

        FreeLibrary(d3d11_mod);
        FreeLibrary(dxgi_mod);
        res
    }
}

/// Captures a single DXGI output into the overlapping region of `dst_pixels`.
///
/// # Safety
/// `adapter` and `output` must be valid DXGI COM objects belonging to the same factory.
unsafe fn capture_dxgi_output(
    d3d11_create_device: D3d11CreateDeviceFn,
    adapter: &ComPtr<IDXGIAdapter1Vtbl>,
    output: &ComPtr<IDXGIOutputVtbl>,
    out_rect: Rect,
    target: Rect,
    overlap: Rect,
    dst_pixels: &mut [u32],
) -> Result<(), i32> {
    let feature_levels = [D3D_FEATURE_LEVEL_11_0];
    let mut device_raw: *mut c_void = ptr::null_mut();
    let mut context_raw: *mut c_void = ptr::null_mut();
    let mut chosen_level = 0i32;

    let hr = d3d11_create_device(
        adapter.as_raw(),
        D3D_DRIVER_TYPE_UNKNOWN,
        ptr::null_mut(),
        0,
        feature_levels.as_ptr(),
        feature_levels.len() as u32,
        D3D11_SDK_VERSION,
        &mut device_raw,
        &mut chosen_level,
        &mut context_raw,
    );
    if hr < 0 {
        return Err(hr);
    }
    let device = ComPtr::<ID3D11DeviceVtbl>::from_raw(device_raw).ok_or(err::ERR_CAPTURE_FAILED)?;
    let context =
        ComPtr::<ID3D11DeviceContextVtbl>::from_raw(context_raw).ok_or(err::ERR_CAPTURE_FAILED)?;

    let output1 = output.query_interface::<IDXGIOutput1Vtbl>(&IID_IDXGIOUTPUT1)?;
    let mut dupl_raw: *mut c_void = ptr::null_mut();
    let hr = (output1.vtbl().duplicate_output)(output1.as_raw(), device.as_raw(), &mut dupl_raw);
    if hr < 0 {
        return Err(hr);
    }
    let dupl =
        ComPtr::<IDXGIOutputDuplicationVtbl>::from_raw(dupl_raw).ok_or(err::ERR_CAPTURE_FAILED)?;

    // Acquire up to 2 short frames; bail out quickly to BitBlt if desktop is completely static
    // and DXGI returns an unpresented frame (last_present_time == 0).
    let mut desktop_res_opt: Option<ComPtr<IUnknownVtbl>> = None;
    for _ in 0..2 {
        let mut frame_info = MaybeUninit::<DxgiOutduplFrameInfo>::zeroed();
        let mut res_raw: *mut c_void = ptr::null_mut();
        let hr = (dupl.vtbl().acquire_next_frame)(
            dupl.as_raw(),
            16,
            frame_info.as_mut_ptr(),
            &mut res_raw,
        );
        if hr < 0 {
            return Err(hr);
        }
        let info = frame_info.assume_init();
        if info.last_present_time != 0 || info.accumulated_frames > 0 {
            desktop_res_opt = ComPtr::<IUnknownVtbl>::from_raw(res_raw);
            break;
        }
        // Release empty metadata frame and try once more.
        let _drop_res = ComPtr::<IUnknownVtbl>::from_raw(res_raw);
        let _ = (dupl.vtbl().release_frame)(dupl.as_raw());
    }

    let desktop_res = match desktop_res_opt {
        Some(r) => r,
        None => return Err(err::ERR_CAPTURE_FAILED),
    };

    let result = (|| -> Result<(), i32> {
        let gpu_tex = desktop_res.query_interface::<ID3D11Texture2DVtbl>(&IID_ID3D11TEXTURE2D)?;
        let mut tex_desc = MaybeUninit::<D3d11Texture2dDesc>::zeroed();
        (gpu_tex.vtbl().get_desc)(gpu_tex.as_raw(), tex_desc.as_mut_ptr());
        let mut staging_desc = tex_desc.assume_init();
        staging_desc.usage = D3D11_USAGE_STAGING;
        staging_desc.bind_flags = 0;
        staging_desc.cpu_access_flags = D3D11_CPU_ACCESS_READ;
        staging_desc.misc_flags = 0;

        let mut staging_raw: *mut c_void = ptr::null_mut();
        let hr = (device.vtbl().create_texture2d)(
            device.as_raw(),
            &staging_desc,
            ptr::null(),
            &mut staging_raw,
        );
        if hr < 0 {
            return Err(hr);
        }
        let staging =
            ComPtr::<ID3D11Texture2DVtbl>::from_raw(staging_raw).ok_or(err::ERR_CAPTURE_FAILED)?;

        (context.vtbl().copy_resource)(context.as_raw(), staging.as_raw(), gpu_tex.as_raw());

        let mut mapped = MaybeUninit::<D3d11MappedSubresource>::zeroed();
        let hr = (context.vtbl().map)(
            context.as_raw(),
            staging.as_raw(),
            0,
            D3D11_MAP_READ,
            0,
            mapped.as_mut_ptr(),
        );
        if hr < 0 {
            return Err(hr);
        }
        let mapped = mapped.assume_init();

        let src_x = (overlap.x - out_rect.x) as usize;
        let src_y = (overlap.y - out_rect.y) as usize;
        let dst_x = (overlap.x - target.x) as usize;
        let dst_y = (overlap.y - target.y) as usize;
        let tex_w = staging_desc.width as usize;
        let tex_h = staging_desc.height as usize;
        let src_pitch = mapped.row_pitch as usize;
        let max_pitch_px = src_pitch / 4;
        if src_x >= tex_w || src_y >= tex_h || src_x >= max_pitch_px || mapped.p_data.is_null() {
            (context.vtbl().unmap)(context.as_raw(), staging.as_raw(), 0);
            return Err(err::ERR_CAPTURE_FAILED);
        }
        let copy_w = (overlap.w as usize)
            .min(tex_w - src_x)
            .min(max_pitch_px - src_x)
            .min((target.w as usize).saturating_sub(dst_x));
        let copy_h = (overlap.h as usize)
            .min(tex_h - src_y)
            .min((target.h as usize).saturating_sub(dst_y));
        let dst_stride = target.w as usize;
        let src_base = mapped.p_data as *const u8;

        for row in 0..copy_h {
            let src_ptr = src_base
                .add((src_y + row) * src_pitch + src_x * 4)
                .cast::<u32>();
            let dst_offset = (dst_y + row) * dst_stride + dst_x;
            for col in 0..copy_w {
                dst_pixels[dst_offset + col] = ptr::read_unaligned(src_ptr.add(col)) | 0xFF00_0000;
            }
        }

        (context.vtbl().unmap)(context.as_raw(), staging.as_raw(), 0);
        Ok(())
    })();

    drop(desktop_res);
    let _ = (dupl.vtbl().release_frame)(dupl.as_raw());
    result
}

/// Composites the current Windows OS cursor onto `mem_dc` in `target`-local coordinates.
/// Required for screen recording because GDI `BitBlt` never captures the hardware cursor plane.
unsafe fn draw_cursor_on_dc(mem_dc: HDC, target: Rect) {
    let mut ci: CURSORINFO = core::mem::zeroed();
    ci.cbSize = core::mem::size_of::<CURSORINFO>() as u32;
    if GetCursorInfo(&mut ci) == 0 || (ci.flags & CURSOR_SHOWING) == 0 || ci.hCursor.is_null() {
        return;
    }
    let mut hx = 0i32;
    let mut hy = 0i32;
    let mut ii: ICONINFO = core::mem::zeroed();
    if GetIconInfo(ci.hCursor, &mut ii) != 0 {
        hx = ii.xHotspot as i32;
        hy = ii.yHotspot as i32;
        if !ii.hbmMask.is_null() {
            DeleteObject(ii.hbmMask);
        }
        if !ii.hbmColor.is_null() {
            DeleteObject(ii.hbmColor);
        }
    }
    let dx = ci.ptScreenPos.x - target.x - hx;
    let dy = ci.ptScreenPos.y - target.y - hy;
    let _ = DrawIconEx(
        mem_dc,
        dx,
        dy,
        ci.hCursor,
        0,
        0,
        0,
        ptr::null_mut(),
        DI_NORMAL,
    );
}

/// GDI `BitBlt` capture for any virtual desktop rectangle `target` (fast path & screenshots).
pub(crate) fn capture_bitblt(target: Rect) -> Result<RawImage, i32> {
    capture_bitblt_with_cursor(target, false)
}

/// GDI `BitBlt` capture for `target`, optionally compositing the live OS cursor via `DrawIconEx`.
pub(crate) fn capture_bitblt_with_cursor(
    target: Rect,
    include_cursor: bool,
) -> Result<RawImage, i32> {
    let total_pixels = (target.w as usize)
        .checked_mul(target.h as usize)
        .ok_or(err::ERR_ALLOC_FAILED)?;

    // SAFETY: Standard Win32 GDI screen capture; all GDI handles are released before return.
    unsafe {
        let screen_dc = GetDC(ptr::null_mut());
        if screen_dc.is_null() {
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(ptr::null_mut(), screen_dc);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let bmp = CreateCompatibleBitmap(screen_dc, target.w as i32, target.h as i32);
        if bmp.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(ptr::null_mut(), screen_dc);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let old_obj = SelectObject(mem_dc, bmp);
        let blt_ok = BitBlt(
            mem_dc,
            0,
            0,
            target.w as i32,
            target.h as i32,
            screen_dc,
            target.x,
            target.y,
            SRCCOPY | CAPTUREBLT,
        );
        if blt_ok != 0 && include_cursor {
            draw_cursor_on_dc(mem_dc, target);
        }

        // Allocate uninitialized capacity so we avoid zero-filling 8–32 MB before `GetDIBits`
        // overwrites every pixel.
        let mut pixels_vec: Vec<u32> = Vec::with_capacity(total_pixels);
        let mut bmi = super::top_down_bmi(target.w, target.h);

        let lines = if blt_ok != 0 {
            GetDIBits(
                mem_dc,
                bmp,
                0,
                target.h,
                pixels_vec.as_mut_ptr().cast::<c_void>(),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        // Release GDI bitmap & DCs immediately before touching the pixel buffer to minimize Peak RSS.
        SelectObject(mem_dc, old_obj);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(ptr::null_mut(), screen_dc);

        if blt_ok == 0 || lines != target.h as i32 {
            return Err(err::ERR_CAPTURE_FAILED);
        }

        // SAFETY: `GetDIBits` returned `lines == target.h`, guaranteeing all `total_pixels`
        // 32-bit BGRA pixels were initialized.
        pixels_vec.set_len(total_pixels);
        let mut pixels = pixels_vec.into_boxed_slice();

        // GDI leaves alpha byte as 0x00; normalize to opaque 0xFF.
        for p in pixels.iter_mut() {
            *p |= 0xFF00_0000;
        }

        Ok(RawImage::with_origin(
            target.x, target.y, target.w, target.h, pixels,
        ))
    }
}

/// Persistent Win32 GDI region capturer backed by a single top-down 32-bit `CreateDIBSection`.
/// Eliminates per-frame kernel DC/bitmap allocation, `GetDIBits` copies, and heap `Vec<u32>` churn
/// during 30–60 FPS screen recording and scrolling capture.
pub(crate) struct GdiRegionCapturer {
    region: Rect,
    screen_dc: HDC,
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u32,
    len: usize,
}

impl Drop for GdiRegionCapturer {
    fn drop(&mut self) {
        // SAFETY: Releases GDI objects created in `GdiRegionCapturer::new` in reverse order.
        unsafe {
            if !self.mem_dc.is_null() && !self.old_obj.is_null() {
                SelectObject(self.mem_dc, self.old_obj);
            }
            if !self.dib.is_null() {
                DeleteObject(self.dib);
            }
            if !self.mem_dc.is_null() {
                DeleteDC(self.mem_dc);
            }
            if !self.screen_dc.is_null() {
                ReleaseDC(ptr::null_mut(), self.screen_dc);
            }
        }
    }
}

impl GdiRegionCapturer {
    pub(crate) fn new(region: Rect) -> Result<Self, i32> {
        if region.is_empty() {
            return Err(err::ERR_INVALID_ARG);
        }
        let len = (region.w as usize)
            .checked_mul(region.h as usize)
            .ok_or(err::ERR_ALLOC_FAILED)?;

        // SAFETY: Standard Win32 `CreateDIBSection` with guaranteed cleanup on failure or `Drop`.
        unsafe {
            let screen_dc = GetDC(ptr::null_mut());
            if screen_dc.is_null() {
                return Err(err::ERR_CAPTURE_FAILED);
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                ReleaseDC(ptr::null_mut(), screen_dc);
                return Err(err::ERR_CAPTURE_FAILED);
            }
            let bmi = super::top_down_bmi(region.w, region.h);
            let mut raw_bits: *mut c_void = ptr::null_mut();
            let dib = CreateDIBSection(
                mem_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut raw_bits,
                ptr::null_mut(),
                0,
            );
            if dib.is_null() || raw_bits.is_null() {
                if !dib.is_null() {
                    DeleteObject(dib);
                }
                DeleteDC(mem_dc);
                ReleaseDC(ptr::null_mut(), screen_dc);
                return Err(err::ERR_CAPTURE_FAILED);
            }
            let old_obj = SelectObject(mem_dc, dib);
            Ok(Self {
                region,
                screen_dc,
                mem_dc,
                dib,
                old_obj,
                bits: raw_bits.cast::<u32>(),
                len,
            })
        }
    }

    /// Captures one frame directly into the persistent DIB section and returns a mutable BGRA slice.
    /// Set `normalize_alpha = false` when feeding MP4/GIF/scroll consumers that ignore the alpha byte.
    pub(crate) fn capture_slice(
        &mut self,
        include_cursor: bool,
        normalize_alpha: bool,
    ) -> Result<&mut [u32], i32> {
        // SAFETY: `self.mem_dc` selects `self.dib` backed by `self.bits[..self.len]`.
        unsafe {
            let ok = BitBlt(
                self.mem_dc,
                0,
                0,
                self.region.w as i32,
                self.region.h as i32,
                self.screen_dc,
                self.region.x,
                self.region.y,
                SRCCOPY | CAPTUREBLT,
            );
            if ok == 0 {
                return Err(err::ERR_CAPTURE_FAILED);
            }
            if include_cursor {
                draw_cursor_on_dc(self.mem_dc, self.region);
            }
            let _ = GdiFlush();
            let slice = core::slice::from_raw_parts_mut(self.bits, self.len);
            if normalize_alpha {
                for p in slice.iter_mut() {
                    *p |= 0xFF00_0000;
                }
            }
            Ok(slice)
        }
    }
}

type DwmGetWindowAttributeFn =
    unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> i32;

const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const DWMWA_CLOAKED: u32 = 14;

unsafe fn query_window_rect(hwnd: HWND, dwm_get: Option<DwmGetWindowAttributeFn>) -> Option<Rect> {
    if hwnd.is_null() || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        return None;
    }
    if let Some(dwm) = dwm_get {
        let mut cloaked: u32 = 0;
        if dwm(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            core::mem::size_of::<u32>() as u32,
        ) == 0
            && cloaked != 0
        {
            return None;
        }
        let mut r: RECT = core::mem::zeroed();
        if dwm(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut r as *mut RECT).cast::<c_void>(),
            core::mem::size_of::<RECT>() as u32,
        ) == 0
        {
            let w = (r.right - r.left).max(0) as u32;
            let h = (r.bottom - r.top).max(0) as u32;
            if w >= 24 && h >= 24 {
                return Some(Rect::new(r.left, r.top, w, h));
            }
            return None;
        }
    }
    let mut r: RECT = core::mem::zeroed();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return None;
    }
    let w = (r.right - r.left).max(0) as u32;
    let h = (r.bottom - r.top).max(0) as u32;
    if w >= 24 && h >= 24 {
        Some(Rect::new(r.left, r.top, w, h))
    } else {
        None
    }
}

/// Enumerates visible top-level Windows in top-to-bottom Z-order using DWM extended bounds.
pub fn enumerate_windows() -> Vec<Rect> {
    struct WinEnumCtx {
        rects: Vec<Rect>,
        dwm_get: Option<DwmGetWindowAttributeFn>,
    }

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut WinEnumCtx);
        if let Some(r) = query_window_rect(hwnd, ctx.dwm_get) {
            ctx.rects.push(r);
        }
        1
    }

    // SAFETY: Dynamically loads `dwmapi.dll` (optional) for crisp frame bounds, then frees it.
    unsafe {
        let dwm_dll = LoadLibraryA(c"dwmapi.dll".as_ptr().cast());
        let dwm_get = if !dwm_dll.is_null() {
            GetProcAddress(dwm_dll, c"DwmGetWindowAttribute".as_ptr().cast())
                .map(|f| core::mem::transmute::<_, DwmGetWindowAttributeFn>(f))
        } else {
            None
        };
        let mut ctx = WinEnumCtx {
            rects: Vec::new(),
            dwm_get,
        };
        EnumWindows(Some(cb), (&mut ctx as *mut WinEnumCtx) as LPARAM);
        if !dwm_dll.is_null() {
            FreeLibrary(dwm_dll);
        }
        ctx.rects
    }
}

/// Returns the bounding rect of the currently active foreground window.
pub fn active_window_rect() -> Option<Rect> {
    // SAFETY: Queries foreground HWND and optional `dwmapi.dll` attribute safely.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let dwm_dll = LoadLibraryA(c"dwmapi.dll".as_ptr().cast());
        let dwm_get = if !dwm_dll.is_null() {
            GetProcAddress(dwm_dll, c"DwmGetWindowAttribute".as_ptr().cast())
                .map(|f| core::mem::transmute::<_, DwmGetWindowAttributeFn>(f))
        } else {
            None
        };
        let rect = query_window_rect(hwnd, dwm_get);
        if !dwm_dll.is_null() {
            FreeLibrary(dwm_dll);
        }
        rect
    }
}
