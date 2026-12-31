//! Linux X11 screen capture via dynamically loaded `libX11.so.6` + `libXext.so.6` (`XShmGetImage`).
//!
//! Falls back to `XGetImage` if MIT-SHM is unavailable. Supports multi-monitor
//! selection via optional `libXrandr.so.2`.

use alloc::vec;
use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::{err, RawImage, Rect};

use super::dl::DynLib;

const ZPIXMAP: c_int = 2;
const IPC_PRIVATE: c_int = 0;
const IPC_CREAT: c_int = 0o1000;
const IPC_RMID: c_int = 0;

#[repr(C)]
struct XShmSegmentInfo {
    shmseg: c_ulong,
    shmid: c_int,
    shmaddr: *mut c_char,
    read_only: c_int,
}

#[repr(C)]
struct XWindowAttributes {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border_width: c_int,
    depth: c_int,
    visual: *mut c_void,
    root: c_ulong,
    class: c_int,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    colormap: c_ulong,
    map_installed: c_int,
    map_state: c_int,
    all_event_masks: c_long,
    your_event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    screen: *mut c_void,
}

#[repr(C)]
struct XImage {
    width: c_int,
    height: c_int,
    xoffset: c_int,
    format: c_int,
    data: *mut c_char,
    byte_order: c_int,
    bitmap_unit: c_int,
    bitmap_bit_order: c_int,
    bitmap_pad: c_int,
    depth: c_int,
    bytes_per_line: c_int,
    bits_per_pixel: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
    obdata: *mut c_char,
    f_create_image: *mut c_void,
    f_destroy_image: Option<unsafe extern "C" fn(*mut XImage) -> c_int>,
}

#[repr(C)]
struct XRRMonitorInfo {
    name: c_ulong,
    primary: c_int,
    automatic: c_int,
    noutput: c_int,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    mwidth: c_int,
    mheight: c_int,
    outputs: *mut c_ulong,
}

extern "C" {
    fn shmget(key: c_int, size: usize, shmflg: c_int) -> c_int;
    fn shmat(shmid: c_int, shmaddr: *const c_void, shmflg: c_int) -> *mut c_void;
    fn shmdt(shmaddr: *const c_void) -> c_int;
    fn shmctl(shmid: c_int, cmd: c_int, buf: *mut c_void) -> c_int;
}

type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XDefaultRootWindowFn = unsafe extern "C" fn(*mut c_void) -> c_ulong;
type XGetWindowAttributesFn =
    unsafe extern "C" fn(*mut c_void, c_ulong, *mut XWindowAttributes) -> c_int;
type XGetImageFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_ulong,
    c_int,
) -> *mut XImage;

type XShmQueryExtensionFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XShmCreateImageFn = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    c_uint,
    c_int,
    *mut c_char,
    *mut XShmSegmentInfo,
    c_uint,
    c_uint,
) -> *mut XImage;
type XShmAttachFn = unsafe extern "C" fn(*mut c_void, *mut XShmSegmentInfo) -> c_int;
type XShmDetachFn = unsafe extern "C" fn(*mut c_void, *mut XShmSegmentInfo) -> c_int;
type XShmGetImageFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    *mut XImage,
    c_int,
    c_int,
    c_ulong,
) -> c_int;

type XRRGetMonitorsFn =
    unsafe extern "C" fn(*mut c_void, c_ulong, c_int, *mut c_int) -> *mut XRRMonitorInfo;
type XRRFreeMonitorsFn = unsafe extern "C" fn(*mut XRRMonitorInfo);

/// Captures the full X11 virtual root window (`None`) or a specific RandR monitor (`Some(idx)`).
pub fn capture_screen(screen_index: Option<usize>) -> Result<RawImage, i32> {
    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;

    // SAFETY: Standard libX11 C ABI symbols.
    unsafe {
        let x_open: XOpenDisplayFn = x11.symbol(b"XOpenDisplay\0")?;
        let x_close: XCloseDisplayFn = x11.symbol(b"XCloseDisplay\0")?;
        let x_root: XDefaultRootWindowFn = x11.symbol(b"XDefaultRootWindow\0")?;
        let x_get_attrs: XGetWindowAttributesFn = x11.symbol(b"XGetWindowAttributes\0")?;
        let x_get_image: XGetImageFn = x11.symbol(b"XGetImage\0")?;

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }

        let root = x_root(dpy);
        let mut attrs: XWindowAttributes = core::mem::zeroed();
        if x_get_attrs(dpy, root, &mut attrs) == 0 || attrs.width <= 0 || attrs.height <= 0 {
            x_close(dpy);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let target = match screen_index {
            Some(idx) => match query_randr_monitor(dpy, root, idx) {
                Ok(r) => r,
                Err(code) => {
                    x_close(dpy);
                    return Err(code);
                }
            },
            None => Rect::new(0, 0, attrs.width as u32, attrs.height as u32),
        };

        let result = capture_xshm(dpy, root, &attrs, target)
            .or_else(|_| capture_xgetimage(dpy, root, x_get_image, target));

        x_close(dpy);
        result
    }
}

unsafe fn query_randr_monitor(
    dpy: *mut c_void,
    root: c_ulong,
    index: usize,
) -> Result<Rect, i32> {
    let xrandr = DynLib::open_any(&[b"libXrandr.so.2\0", b"libXrandr.so\0"])?;
    let get_monitors: XRRGetMonitorsFn = xrandr.symbol(b"XRRGetMonitors\0")?;
    let free_monitors: XRRFreeMonitorsFn = xrandr.symbol(b"XRRFreeMonitors\0")?;

    let mut count: c_int = 0;
    let list = get_monitors(dpy, root, 1, &mut count);
    if list.is_null() || count <= 0 {
        return Err(err::ERR_SCREEN_NOT_FOUND);
    }

    let rect = if index < count as usize {
        let m = &*list.add(index);
        if m.width > 0 && m.height > 0 {
            Ok(Rect::new(m.x, m.y, m.width as u32, m.height as u32))
        } else {
            Err(err::ERR_SCREEN_NOT_FOUND)
        }
    } else {
        Err(err::ERR_SCREEN_NOT_FOUND)
    };

    free_monitors(list);
    rect
}

unsafe fn capture_xshm(
    dpy: *mut c_void,
    root: c_ulong,
    attrs: &XWindowAttributes,
    target: Rect,
) -> Result<RawImage, i32> {
    let xext = DynLib::open_any(&[b"libXext.so.6\0", b"libXext.so\0"])?;
    let query_ext: XShmQueryExtensionFn = xext.symbol(b"XShmQueryExtension\0")?;
    let create_img: XShmCreateImageFn = xext.symbol(b"XShmCreateImage\0")?;
    let shm_attach: XShmAttachFn = xext.symbol(b"XShmAttach\0")?;
    let shm_detach: XShmDetachFn = xext.symbol(b"XShmDetach\0")?;
    let shm_get_img: XShmGetImageFn = xext.symbol(b"XShmGetImage\0")?;

    if query_ext(dpy) == 0 {
        return Err(err::ERR_UNSUPPORTED);
    }

    let mut shminfo: XShmSegmentInfo = core::mem::zeroed();
    let ximg = create_img(
        dpy,
        attrs.visual,
        attrs.depth as c_uint,
        ZPIXMAP,
        ptr::null_mut(),
        &mut shminfo,
        target.w,
        target.h,
    );
    if ximg.is_null() {
        return Err(err::ERR_CAPTURE_FAILED);
    }

    let bytes_per_line = (*ximg).bytes_per_line as usize;
    let total_bytes = bytes_per_line
        .checked_mul(target.h as usize)
        .ok_or(err::ERR_ALLOC_FAILED)?;

    shminfo.shmid = shmget(IPC_PRIVATE, total_bytes, IPC_CREAT | 0o600);
    if shminfo.shmid < 0 {
        destroy_ximage(ximg);
        return Err(err::ERR_CAPTURE_FAILED);
    }

    let addr = shmat(shminfo.shmid, ptr::null(), 0);
    // Mark segment for automatic removal once detached.
    let _ = shmctl(shminfo.shmid, IPC_RMID, ptr::null_mut());
    if addr as isize == -1 {
        destroy_ximage(ximg);
        return Err(err::ERR_CAPTURE_FAILED);
    }

    shminfo.shmaddr = addr.cast::<c_char>();
    (*ximg).data = shminfo.shmaddr;
    shminfo.read_only = 0;

    if shm_attach(dpy, &mut shminfo) == 0 {
        let _ = shmdt(addr);
        destroy_ximage(ximg);
        return Err(err::ERR_CAPTURE_FAILED);
    }

    let ok = shm_get_img(dpy, root, ximg, target.x, target.y, !0u64 as c_ulong);
    let raw = if ok != 0 {
        extract_ximage_bgra(&*ximg, target)
    } else {
        Err(err::ERR_CAPTURE_FAILED)
    };

    let _ = shm_detach(dpy, &mut shminfo);
    let _ = shmdt(addr);
    (*ximg).data = ptr::null_mut();
    destroy_ximage(ximg);

    raw
}

unsafe fn capture_xgetimage(
    dpy: *mut c_void,
    root: c_ulong,
    x_get_image: XGetImageFn,
    target: Rect,
) -> Result<RawImage, i32> {
    let ximg = x_get_image(
        dpy,
        root,
        target.x,
        target.y,
        target.w,
        target.h,
        !0u64 as c_ulong,
        ZPIXMAP,
    );
    if ximg.is_null() {
        return Err(err::ERR_CAPTURE_FAILED);
    }
    let res = extract_ximage_bgra(&*ximg, target);
    destroy_ximage(ximg);
    res
}

unsafe fn destroy_ximage(ximg: *mut XImage) {
    if let Some(destroy) = (*ximg).f_destroy_image {
        let _ = destroy(ximg);
    }
}

unsafe fn extract_ximage_bgra(ximg: &XImage, target: Rect) -> Result<RawImage, i32> {
    if ximg.data.is_null() || ximg.bits_per_pixel != 32 {
        return Err(err::ERR_CAPTURE_FAILED);
    }
    let w = target.w as usize;
    let h = target.h as usize;
    let total = w.checked_mul(h).ok_or(err::ERR_ALLOC_FAILED)?;
    let mut pixels = vec![0xFF00_0000u32; total].into_boxed_slice();
    let stride_bytes = ximg.bytes_per_line as usize;
    let base = ximg.data.cast::<u8>();

    for y in 0..h {
        let row_ptr = base.add(y * stride_bytes).cast::<u32>();
        let dst = &mut pixels[y * w..(y + 1) * w];
        for x in 0..w {
            dst[x] = ptr::read_unaligned(row_ptr.add(x)) | 0xFF00_0000;
        }
    }

    Ok(RawImage::with_origin(
        target.x, target.y, target.w, target.h, pixels,
    ))
}

