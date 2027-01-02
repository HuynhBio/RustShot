//! Linux X11 screen capture via dynamically loaded `libX11.so.6` + `libXext.so.6` (`XShmGetImage`).
//!
//! Falls back to `XGetImage` if MIT-SHM is unavailable. Supports multi-monitor
//! selection via optional `libXrandr.so.2`.

use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};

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

type XSyncFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type XErrorHandlerFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type XSetErrorHandlerFn = unsafe extern "C" fn(Option<XErrorHandlerFn>) -> Option<XErrorHandlerFn>;

static XSHM_CAP_ERR: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn xshm_cap_error_handler(_dpy: *mut c_void, _ev: *mut c_void) -> c_int {
    XSHM_CAP_ERR.store(true, Ordering::SeqCst);
    0
}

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

        let result = capture_xshm(&x11, dpy, root, &attrs, target)
            .or_else(|_| capture_xgetimage(dpy, root, x_get_image, target));

        x_close(dpy);
        result
    }
}

/// Persistent X11 region capturer keeping one `Display*` and attached `XShmSegmentInfo`
/// across the entire recording or scrolling capture session (eliminates 30 FPS `dlopen` +
/// `XOpenDisplay` + `shmget`/`XShmAttach` kernel teardown churn).
pub(crate) struct X11RegionCapturer {
    _x11: DynLib,
    _xext: Option<DynLib>,
    dpy: *mut c_void,
    root: c_ulong,
    clamped: Rect,
    target_w: u32,
    target_h: u32,
    x_close: XCloseDisplayFn,
    x_get_image: XGetImageFn,
    shm_get_img: Option<XShmGetImageFn>,
    shm_detach: Option<XShmDetachFn>,
    /// Heap-boxed so `(*shm_ximg).obdata` remains a valid pointer after `open()` returns `Self`.
    shminfo: alloc::boxed::Box<XShmSegmentInfo>,
    shm_ximg: *mut XImage,
    shm_addr: *mut c_void,
}

impl Drop for X11RegionCapturer {
    fn drop(&mut self) {
        // SAFETY: Tears down attached XShm segment, XImage, and Display once at session end.
        unsafe {
            if !self.shm_ximg.is_null() {
                if let Some(detach) = self.shm_detach {
                    let _ = detach(self.dpy, &mut *self.shminfo);
                }
                if !self.shm_addr.is_null() && self.shm_addr as isize != -1 {
                    let _ = shmdt(self.shm_addr);
                }
                (*self.shm_ximg).data = ptr::null_mut();
                destroy_ximage(self.shm_ximg);
                self.shm_ximg = ptr::null_mut();
            }
            if !self.dpy.is_null() {
                let _ = (self.x_close)(self.dpy);
                self.dpy = ptr::null_mut();
            }
        }
    }
}

impl X11RegionCapturer {
    pub(crate) fn open(target: Rect) -> Result<Self, i32> {
        if target.is_empty() {
            return Err(err::ERR_INVALID_ARG);
        }
        let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;
        // SAFETY: Opens one persistent X11 display and optionally attaches one persistent XShm image.
        unsafe {
            let x_open: XOpenDisplayFn = x11.symbol(b"XOpenDisplay\0")?;
            let x_close: XCloseDisplayFn = x11.symbol(b"XCloseDisplay\0")?;
            let x_root: XDefaultRootWindowFn = x11.symbol(b"XDefaultRootWindow\0")?;
            let x_attrs: XGetWindowAttributesFn = x11.symbol(b"XGetWindowAttributes\0")?;
            let x_get_image: XGetImageFn = x11.symbol(b"XGetImage\0")?;

            let dpy = x_open(ptr::null());
            if dpy.is_null() {
                return Err(err::ERR_NO_DISPLAY);
            }
            let root = x_root(dpy);
            let mut attrs: XWindowAttributes = core::mem::zeroed();
            if x_attrs(dpy, root, &mut attrs) == 0 || attrs.width <= 0 || attrs.height <= 0 {
                x_close(dpy);
                return Err(err::ERR_CAPTURE_FAILED);
            }
            let full = Rect::new(0, 0, attrs.width as u32, attrs.height as u32);
            let Some(clamped) = target.intersect(full) else {
                x_close(dpy);
                return Err(err::ERR_INVALID_ARG);
            };

            let mut xext_opt = None;
            let mut shm_get_img = None;
            let mut shm_detach = None;
            let mut shminfo = alloc::boxed::Box::new(core::mem::zeroed::<XShmSegmentInfo>());
            let mut shm_ximg: *mut XImage = ptr::null_mut();
            let mut shm_addr: *mut c_void = ptr::null_mut();

            if let Ok(xext) = DynLib::open_any(&[b"libXext.so.6\0", b"libXext.so\0"]) {
                if let (
                    Ok(query_ext),
                    Ok(create_img),
                    Ok(shm_attach),
                    Ok(detach_fn),
                    Ok(get_fn),
                    Ok(x_sync),
                    Ok(x_set_err),
                ) = (
                    xext.symbol::<XShmQueryExtensionFn>(b"XShmQueryExtension\0"),
                    xext.symbol::<XShmCreateImageFn>(b"XShmCreateImage\0"),
                    xext.symbol::<XShmAttachFn>(b"XShmAttach\0"),
                    xext.symbol::<XShmDetachFn>(b"XShmDetach\0"),
                    xext.symbol::<XShmGetImageFn>(b"XShmGetImage\0"),
                    x11.symbol::<XSyncFn>(b"XSync\0"),
                    x11.symbol::<XSetErrorHandlerFn>(b"XSetErrorHandler\0"),
                ) {
                    if query_ext(dpy) != 0 {
                        let ximg = create_img(
                            dpy,
                            attrs.visual,
                            attrs.depth as c_uint,
                            ZPIXMAP,
                            ptr::null_mut(),
                            &mut *shminfo,
                            clamped.w,
                            clamped.h,
                        );
                        if !ximg.is_null() {
                            let total_bytes =
                                ((*ximg).bytes_per_line as usize).checked_mul(clamped.h as usize);
                            if let Some(tb) = total_bytes {
                                shminfo.shmid = shmget(IPC_PRIVATE, tb, IPC_CREAT | 0o600);
                                if shminfo.shmid >= 0 {
                                    let addr = shmat(shminfo.shmid, ptr::null(), 0);
                                    if addr as isize != -1 {
                                        shminfo.shmaddr = addr.cast::<c_char>();
                                        (*ximg).data = shminfo.shmaddr;
                                        shminfo.read_only = 0;
                                        XSHM_CAP_ERR.store(false, Ordering::SeqCst);
                                        let prev = x_set_err(Some(xshm_cap_error_handler));
                                        let attached = shm_attach(dpy, &mut *shminfo) != 0;
                                        let _ = x_sync(dpy, 0);
                                        let _ = x_set_err(prev);
                                        let _ = shmctl(shminfo.shmid, IPC_RMID, ptr::null_mut());
                                        if attached && !XSHM_CAP_ERR.load(Ordering::SeqCst) {
                                            shm_ximg = ximg;
                                            shm_addr = addr;
                                            shm_get_img = Some(get_fn);
                                            shm_detach = Some(detach_fn);
                                            xext_opt = Some(xext);
                                        } else {
                                            let _ = shmdt(addr);
                                            (*ximg).data = ptr::null_mut();
                                            destroy_ximage(ximg);
                                        }
                                    } else {
                                        let _ = shmctl(shminfo.shmid, IPC_RMID, ptr::null_mut());
                                        destroy_ximage(ximg);
                                    }
                                } else {
                                    destroy_ximage(ximg);
                                }
                            } else {
                                destroy_ximage(ximg);
                            }
                        }
                    }
                }
            }

            Ok(Self {
                _x11: x11,
                _xext: xext_opt,
                dpy,
                root,
                clamped,
                target_w: target.w,
                target_h: target.h,
                x_close,
                x_get_image,
                shm_get_img,
                shm_detach,
                shminfo,
                shm_ximg,
                shm_addr,
            })
        }
    }

    /// Captures one frame into reusable `out` (`target_w * target_h` pixels) without re-opening X11/SHM.
    pub(crate) fn capture_into(&mut self, out: &mut Vec<u32>) -> Result<(), i32> {
        let tw = self.target_w as usize;
        let th = self.target_h as usize;
        let need = tw.checked_mul(th).ok_or(err::ERR_ALLOC_FAILED)?;
        // SAFETY: Reads from persistent `self.shm_ximg` or fallback `XGetImage`.
        unsafe {
            if !self.shm_ximg.is_null() {
                if let Some(get_fn) = self.shm_get_img {
                    if get_fn(
                        self.dpy,
                        self.root,
                        self.shm_ximg,
                        self.clamped.x,
                        self.clamped.y,
                        !0u64 as c_ulong,
                    ) != 0
                    {
                        return copy_ximage_into(&*self.shm_ximg, self.clamped, tw, th, need, out);
                    }
                }
            }
            let ximg = (self.x_get_image)(
                self.dpy,
                self.root,
                self.clamped.x,
                self.clamped.y,
                self.clamped.w,
                self.clamped.h,
                !0u64 as c_ulong,
                ZPIXMAP,
            );
            if ximg.is_null() {
                return Err(err::ERR_CAPTURE_FAILED);
            }
            let res = copy_ximage_into(&*ximg, self.clamped, tw, th, need, out);
            destroy_ximage(ximg);
            res
        }
    }
}

unsafe fn copy_ximage_into(
    ximg: &XImage,
    clamped: Rect,
    tw: usize,
    th: usize,
    need: usize,
    out: &mut Vec<u32>,
) -> Result<(), i32> {
    if ximg.data.is_null() || ximg.bits_per_pixel != 32 {
        return Err(err::ERR_CAPTURE_FAILED);
    }
    let cw = (clamped.w as usize).min(tw);
    let ch = (clamped.h as usize).min(th);
    if out.len() != need {
        out.resize(need, 0xFF00_0000);
    } else if cw < tw || ch < th {
        out.fill(0xFF00_0000);
    }
    let stride_bytes = ximg.bytes_per_line as usize;
    let base = ximg.data.cast::<u8>();
    for y in 0..ch {
        let row_ptr = base.add(y * stride_bytes).cast::<u32>();
        let dst = &mut out[y * tw..y * tw + cw];
        for (x, slot) in dst.iter_mut().enumerate() {
            *slot = ptr::read_unaligned(row_ptr.add(x)) | 0xFF00_0000;
        }
    }
    Ok(())
}

/// Captures an arbitrary virtual desktop sub-rectangle via X11 `XShmGetImage` / `XGetImage`.
pub(crate) fn capture_region(target: Rect) -> Result<RawImage, i32> {
    if target.is_empty() {
        return Err(err::ERR_INVALID_ARG);
    }
    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;
    // SAFETY: Standard libX11 capture sequence with display cleanup.
    unsafe {
        let x_open: XOpenDisplayFn = x11.symbol(b"XOpenDisplay\0")?;
        let x_close: XCloseDisplayFn = x11.symbol(b"XCloseDisplay\0")?;
        let x_root: XDefaultRootWindowFn = x11.symbol(b"XDefaultRootWindow\0")?;
        let x_attrs: XGetWindowAttributesFn = x11.symbol(b"XGetWindowAttributes\0")?;
        let x_get_image: XGetImageFn = x11.symbol(b"XGetImage\0")?;

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }
        let root = x_root(dpy);
        let mut attrs: XWindowAttributes = core::mem::zeroed();
        if x_attrs(dpy, root, &mut attrs) == 0 || attrs.width <= 0 || attrs.height <= 0 {
            x_close(dpy);
            return Err(err::ERR_CAPTURE_FAILED);
        }
        let full = Rect::new(0, 0, attrs.width as u32, attrs.height as u32);
        let Some(clamped) = target.intersect(full) else {
            x_close(dpy);
            return Err(err::ERR_INVALID_ARG);
        };
        let res = capture_xshm(&x11, dpy, root, &attrs, clamped)
            .or_else(|_| capture_xgetimage(dpy, root, x_get_image, clamped));
        x_close(dpy);
        res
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
    x11: &DynLib,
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
    let x_sync: XSyncFn = x11.symbol(b"XSync\0")?;
    let x_set_err: XSetErrorHandlerFn = x11.symbol(b"XSetErrorHandler\0")?;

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
    if addr as isize == -1 {
        let _ = shmctl(shminfo.shmid, IPC_RMID, ptr::null_mut());
        destroy_ximage(ximg);
        return Err(err::ERR_CAPTURE_FAILED);
    }

    shminfo.shmaddr = addr.cast::<c_char>();
    (*ximg).data = shminfo.shmaddr;
    shminfo.read_only = 0;

    XSHM_CAP_ERR.store(false, Ordering::SeqCst);
    let prev_handler = x_set_err(Some(xshm_cap_error_handler));
    let attached = shm_attach(dpy, &mut shminfo) != 0;
    let _ = x_sync(dpy, 0);
    let _ = x_set_err(prev_handler);
    let _ = shmctl(shminfo.shmid, IPC_RMID, ptr::null_mut());

    if !attached || XSHM_CAP_ERR.load(Ordering::SeqCst) {
        let _ = shmdt(addr);
        (*ximg).data = ptr::null_mut();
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
    let mut pixels = Vec::with_capacity(total);
    let stride_bytes = ximg.bytes_per_line as usize;
    let base = ximg.data.cast::<u8>();

    for y in 0..h {
        let row_ptr = base.add(y * stride_bytes).cast::<u32>();
        for x in 0..w {
            pixels.push(ptr::read_unaligned(row_ptr.add(x)) | 0xFF00_0000);
        }
    }

    Ok(RawImage::with_origin(
        target.x,
        target.y,
        target.w,
        target.h,
        pixels.into_boxed_slice(),
    ))
}

type XQueryTreeFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    *mut c_ulong,
    *mut c_ulong,
    *mut *mut c_ulong,
    *mut c_uint,
) -> c_int;
type XTranslateCoordinatesFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_ulong,
    c_int,
    c_int,
    *mut c_int,
    *mut c_int,
    *mut c_ulong,
) -> c_int;
type XGetInputFocusFn = unsafe extern "C" fn(*mut c_void, *mut c_ulong, *mut c_int) -> c_int;
type XInternAtomFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_ulong;
type XGetWindowPropertyFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_ulong,
    c_long,
    c_long,
    c_int,
    c_ulong,
    *mut c_ulong,
    *mut c_int,
    *mut c_ulong,
    *mut c_ulong,
    *mut *mut u8,
) -> c_int;
type XFreeFn = unsafe extern "C" fn(*mut c_void) -> c_int;

const IS_VIEWABLE: c_int = 2;
const XA_ATOM: c_ulong = 4;
const XA_CARDINAL: c_ulong = 6;
const XA_WINDOW: c_ulong = 33;

unsafe fn read_x11_ulong_prop(
    dpy: *mut c_void,
    win: c_ulong,
    atom: c_ulong,
    req_type: c_ulong,
    max_items: c_long,
    get_prop: XGetWindowPropertyFn,
    free_fn: XFreeFn,
) -> Vec<c_ulong> {
    if atom == 0 {
        return Vec::new();
    }
    let mut actual_type: c_ulong = 0;
    let mut actual_fmt: c_int = 0;
    let mut nitems: c_ulong = 0;
    let mut bytes_after: c_ulong = 0;
    let mut prop: *mut u8 = ptr::null_mut();
    let mut out = Vec::new();
    if get_prop(
        dpy,
        win,
        atom,
        0,
        max_items,
        0,
        req_type,
        &mut actual_type,
        &mut actual_fmt,
        &mut nitems,
        &mut bytes_after,
        &mut prop,
    ) == 0
        && !prop.is_null()
    {
        if actual_fmt == 32 && nitems > 0 {
            let count = (nitems as usize).min(max_items as usize);
            out.reserve(count);
            let p = prop.cast::<c_ulong>();
            for i in 0..count {
                out.push(ptr::read_unaligned(p.add(i)));
            }
        }
        let _ = free_fn(prop.cast::<c_void>());
    }
    out
}

unsafe fn query_x11_window_rect(
    dpy: *mut c_void,
    root: c_ulong,
    win: c_ulong,
    get_attrs: XGetWindowAttributesFn,
    translate: XTranslateCoordinatesFn,
) -> Option<Rect> {
    let mut attrs: XWindowAttributes = core::mem::zeroed();
    if get_attrs(dpy, win, &mut attrs) == 0
        || attrs.map_state != IS_VIEWABLE
        || attrs.override_redirect != 0
    {
        return None;
    }
    if attrs.width < 24 || attrs.height < 24 {
        return None;
    }
    let mut rx: c_int = 0;
    let mut ry: c_int = 0;
    let mut child: c_ulong = 0;
    if translate(dpy, win, root, 0, 0, &mut rx, &mut ry, &mut child) == 0 {
        return None;
    }
    Some(Rect::new(rx, ry, attrs.width as u32, attrs.height as u32))
}

unsafe fn adjust_x11_frame_extents(
    dpy: *mut c_void,
    win: c_ulong,
    mut r: Rect,
    atom_net_frame: c_ulong,
    atom_gtk_frame: c_ulong,
    get_prop: XGetWindowPropertyFn,
    free_fn: XFreeFn,
) -> Rect {
    // Expand by server-side WM frame (`_NET_FRAME_EXTENTS`: left, right, top, bottom).
    let net_ext = read_x11_ulong_prop(dpy, win, atom_net_frame, XA_CARDINAL, 4, get_prop, free_fn);
    if net_ext.len() == 4 {
        let l = (net_ext[0] as i32).clamp(0, 128);
        let ri = (net_ext[1] as i32).clamp(0, 128);
        let t = (net_ext[2] as i32).clamp(0, 128);
        let b = (net_ext[3] as i32).clamp(0, 128);
        r = Rect::new(
            r.x - l,
            r.y - t,
            r.w.saturating_add((l + ri) as u32),
            r.h.saturating_add((t + b) as u32),
        );
    }
    // Inset by GTK3/GTK4 client-side shadow margin (`_GTK_FRAME_EXTENTS`: left, right, top, bottom).
    let gtk_ext = read_x11_ulong_prop(dpy, win, atom_gtk_frame, XA_CARDINAL, 4, get_prop, free_fn);
    if gtk_ext.len() == 4 {
        let l = (gtk_ext[0] as i32).clamp(0, 128);
        let ri = (gtk_ext[1] as i32).clamp(0, 128);
        let t = (gtk_ext[2] as i32).clamp(0, 128);
        let b = (gtk_ext[3] as i32).clamp(0, 128);
        let nw = (r.w as i32) - l - ri;
        let nh = (r.h as i32) - t - b;
        if nw >= 24 && nh >= 24 {
            r = Rect::new(r.x + l, r.y + t, nw as u32, nh as u32);
        }
    }
    r
}

/// Enumerates viewable top-level X11 windows in top-to-bottom Z-order.
///
/// Prefers EWMH `_NET_CLIENT_LIST_STACKING` (filtering current workspace, hidden/minimized,
/// desktop/dock windows, and stripping `_GTK_FRAME_EXTENTS` invisible shadows) with automatic
/// fallback to `XQueryTree` on minimal non-EWMH window managers.
pub fn enumerate_windows() -> Vec<Rect> {
    let Ok(x11) = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"]) else {
        return Vec::new();
    };
    // SAFETY: Standard libX11 EWMH / XQueryTree sequence; frees returned lists and closes display.
    unsafe {
        let Ok(x_open): Result<XOpenDisplayFn, _> = x11.symbol(b"XOpenDisplay\0") else {
            return Vec::new();
        };
        let Ok(x_close): Result<XCloseDisplayFn, _> = x11.symbol(b"XCloseDisplay\0") else {
            return Vec::new();
        };
        let Ok(x_root): Result<XDefaultRootWindowFn, _> = x11.symbol(b"XDefaultRootWindow\0")
        else {
            return Vec::new();
        };
        let Ok(x_attrs): Result<XGetWindowAttributesFn, _> =
            x11.symbol(b"XGetWindowAttributes\0")
        else {
            return Vec::new();
        };
        let Ok(x_tree): Result<XQueryTreeFn, _> = x11.symbol(b"XQueryTree\0") else {
            return Vec::new();
        };
        let Ok(x_translate): Result<XTranslateCoordinatesFn, _> =
            x11.symbol(b"XTranslateCoordinates\0")
        else {
            return Vec::new();
        };
        let Ok(x_free): Result<XFreeFn, _> = x11.symbol(b"XFree\0") else {
            return Vec::new();
        };
        let x_intern: Option<XInternAtomFn> = x11.symbol(b"XInternAtom\0").ok();
        let x_get_prop: Option<XGetWindowPropertyFn> = x11.symbol(b"XGetWindowProperty\0").ok();

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return Vec::new();
        }
        let root = x_root(dpy);
        let mut out = Vec::new();

        // 1. Prefer EWMH `_NET_CLIENT_LIST_STACKING` (true top-level app windows in Z-order).
        if let (Some(intern), Some(get_prop)) = (x_intern, x_get_prop) {
            let atom_stacking =
                intern(dpy, b"_NET_CLIENT_LIST_STACKING\0".as_ptr().cast::<c_char>(), 1);
            let clients =
                read_x11_ulong_prop(dpy, root, atom_stacking, XA_WINDOW, 512, get_prop, x_free);
            if !clients.is_empty() {
                let atom_cur_desk =
                    intern(dpy, b"_NET_CURRENT_DESKTOP\0".as_ptr().cast::<c_char>(), 1);
                let atom_wm_desk = intern(dpy, b"_NET_WM_DESKTOP\0".as_ptr().cast::<c_char>(), 1);
                let atom_wm_state = intern(dpy, b"_NET_WM_STATE\0".as_ptr().cast::<c_char>(), 1);
                let atom_hidden =
                    intern(dpy, b"_NET_WM_STATE_HIDDEN\0".as_ptr().cast::<c_char>(), 1);
                let atom_win_type =
                    intern(dpy, b"_NET_WM_WINDOW_TYPE\0".as_ptr().cast::<c_char>(), 1);
                let atom_desktop = intern(
                    dpy,
                    b"_NET_WM_WINDOW_TYPE_DESKTOP\0".as_ptr().cast::<c_char>(),
                    1,
                );
                let atom_dock = intern(
                    dpy,
                    b"_NET_WM_WINDOW_TYPE_DOCK\0".as_ptr().cast::<c_char>(),
                    1,
                );
                let atom_net_frame =
                    intern(dpy, b"_NET_FRAME_EXTENTS\0".as_ptr().cast::<c_char>(), 1);
                let atom_gtk_frame =
                    intern(dpy, b"_GTK_FRAME_EXTENTS\0".as_ptr().cast::<c_char>(), 1);

                let cur_desk = read_x11_ulong_prop(
                    dpy,
                    root,
                    atom_cur_desk,
                    XA_CARDINAL,
                    1,
                    get_prop,
                    x_free,
                )
                .first()
                .copied();

                // `_NET_CLIENT_LIST_STACKING` is bottom-to-top; iterate in reverse for top-to-bottom.
                for &win in clients.iter().rev() {
                    if let Some(cd) = cur_desk {
                        let wdesk = read_x11_ulong_prop(
                            dpy,
                            win,
                            atom_wm_desk,
                            XA_CARDINAL,
                            1,
                            get_prop,
                            x_free,
                        );
                        if let Some(&wd) = wdesk.first() {
                            // `0xFFFF_FFFF` (u32::MAX) means sticky / visible on all workspaces.
                            if wd != cd && (wd as u32) != u32::MAX {
                                continue;
                            }
                        }
                    }
                    if atom_hidden != 0 {
                        let states = read_x11_ulong_prop(
                            dpy,
                            win,
                            atom_wm_state,
                            XA_ATOM,
                            16,
                            get_prop,
                            x_free,
                        );
                        if states.contains(&atom_hidden) {
                            continue;
                        }
                    }
                    if atom_desktop != 0 || atom_dock != 0 {
                        let wtypes = read_x11_ulong_prop(
                            dpy,
                            win,
                            atom_win_type,
                            XA_ATOM,
                            8,
                            get_prop,
                            x_free,
                        );
                        if (atom_desktop != 0 && wtypes.contains(&atom_desktop))
                            || (atom_dock != 0 && wtypes.contains(&atom_dock))
                        {
                            continue;
                        }
                    }
                    if let Some(r) = query_x11_window_rect(dpy, root, win, x_attrs, x_translate) {
                        let adj = adjust_x11_frame_extents(
                            dpy,
                            win,
                            r,
                            atom_net_frame,
                            atom_gtk_frame,
                            get_prop,
                            x_free,
                        );
                        out.push(adj);
                    }
                }
                if !out.is_empty() {
                    x_close(dpy);
                    return out;
                }
            }
        }

        // 2. Fallback to `XQueryTree` on minimal non-EWMH WMs.
        let mut root_ret: c_ulong = 0;
        let mut parent_ret: c_ulong = 0;
        let mut children: *mut c_ulong = ptr::null_mut();
        let mut nchildren: c_uint = 0;

        if x_tree(
            dpy,
            root,
            &mut root_ret,
            &mut parent_ret,
            &mut children,
            &mut nchildren,
        ) != 0
            && !children.is_null()
        {
            let slice = core::slice::from_raw_parts(children, nchildren as usize);
            // XQueryTree returns bottom-to-top; iterate in reverse for top-to-bottom Z-order.
            for &win in slice.iter().rev() {
                if let Some(r) = query_x11_window_rect(dpy, root, win, x_attrs, x_translate) {
                    out.push(r);
                }
            }
            let _ = x_free(children.cast::<c_void>());
        }

        x_close(dpy);
        out
    }
}

/// Returns the bounding rect of the currently focused X11 window (prefers EWMH `_NET_ACTIVE_WINDOW`).
pub fn active_window_rect() -> Option<Rect> {
    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"]).ok()?;
    // SAFETY: Standard libX11 EWMH property & input focus query with cleanup.
    unsafe {
        let x_open: XOpenDisplayFn = x11.symbol(b"XOpenDisplay\0").ok()?;
        let x_close: XCloseDisplayFn = x11.symbol(b"XCloseDisplay\0").ok()?;
        let x_root: XDefaultRootWindowFn = x11.symbol(b"XDefaultRootWindow\0").ok()?;
        let x_attrs: XGetWindowAttributesFn = x11.symbol(b"XGetWindowAttributes\0").ok()?;
        let x_translate: XTranslateCoordinatesFn =
            x11.symbol(b"XTranslateCoordinates\0").ok()?;
        let x_focus: XGetInputFocusFn = x11.symbol(b"XGetInputFocus\0").ok()?;
        let x_intern: Option<XInternAtomFn> = x11.symbol(b"XInternAtom\0").ok();
        let x_get_prop: Option<XGetWindowPropertyFn> = x11.symbol(b"XGetWindowProperty\0").ok();
        let x_free: Option<XFreeFn> = x11.symbol(b"XFree\0").ok();

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return None;
        }
        let root = x_root(dpy);

        // 1. Prefer EWMH `_NET_ACTIVE_WINDOW` (gives the true top-level frame on X11 WMs).
        let mut rect: Option<Rect> = None;
        if let (Some(intern), Some(get_prop), Some(free_fn)) = (x_intern, x_get_prop, x_free) {
            let atom = intern(dpy, b"_NET_ACTIVE_WINDOW\0".as_ptr().cast::<c_char>(), 1);
            if atom != 0 {
                let mut actual_type: c_ulong = 0;
                let mut actual_fmt: c_int = 0;
                let mut nitems: c_ulong = 0;
                let mut bytes_after: c_ulong = 0;
                let mut prop: *mut u8 = ptr::null_mut();
                if get_prop(
                    dpy,
                    root,
                    atom,
                    0,
                    1,
                    0,
                    33, // XA_WINDOW
                    &mut actual_type,
                    &mut actual_fmt,
                    &mut nitems,
                    &mut bytes_after,
                    &mut prop,
                ) == 0
                    && !prop.is_null()
                {
                    if nitems >= 1 && actual_fmt == 32 {
                        let active_win = ptr::read_unaligned(prop.cast::<c_ulong>());
                        if active_win > 1 && active_win != root {
                            rect = query_x11_window_rect(dpy, root, active_win, x_attrs, x_translate);
                        }
                    }
                    let _ = free_fn(prop.cast::<c_void>());
                }
            }
        }

        // 2. Fallback to `XGetInputFocus`.
        if rect.is_none() {
            let mut focus_win: c_ulong = 0;
            let mut revert_to: c_int = 0;
            let _ = x_focus(dpy, &mut focus_win, &mut revert_to);
            if focus_win > 1 && focus_win != root {
                rect = query_x11_window_rect(dpy, root, focus_win, x_attrs, x_translate);
            }
        }
        x_close(dpy);
        rect.or_else(|| enumerate_windows().into_iter().next())
    }
}

#[repr(C)]
struct XRectangle {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
}

type XShapeCombineRectanglesFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_int,
    c_int,
    c_int,
    *const XRectangle,
    c_int,
    c_int,
    c_int,
);

/// Clips an X11/XWayland window to a rounded rectangle using the X11 SHAPE extension
/// (`libXext.so.6` `XShapeCombineRectangles`) so 24-bit RGB windows never show square corners.
pub(super) unsafe fn apply_x11_rounded_shape(
    dpy: *mut c_void,
    win: c_ulong,
    w: u32,
    h: u32,
    radius: u32,
) {
    if dpy.is_null() || win == 0 || w == 0 || h == 0 || radius == 0 {
        return;
    }
    let Ok(xext) = DynLib::open_any(&[b"libXext.so.6\0", b"libXext.so\0"]) else {
        return;
    };
    let Ok(combine): Result<XShapeCombineRectanglesFn, _> =
        xext.symbol(b"XShapeCombineRectangles\0")
    else {
        return;
    };

    let r = radius.min(w / 2).min(h / 2) as i32;
    if r <= 0 {
        return;
    }
    let mut rects: Vec<XRectangle> = Vec::with_capacity((r as usize) * 2 + 1);
    let rf = r as f32;
    let r2 = rf * rf;

    // Integer scanline inset for row offset `row_from_edge` in `0..r`.
    let inset_for = |row_from_edge: i32| -> i32 {
        let dy = rf - (row_from_edge as f32 + 0.5);
        let dx2 = (r2 - dy * dy).max(0.0);
        // Integer Newton-Raphson sqrt (no libm dependency).
        let mut s = dx2;
        if s > 0.0 {
            let mut g = rf;
            for _ in 0..8 {
                g = 0.5 * (g + s / g);
            }
            s = g;
        }
        ((rf - s).max(0.0) + 0.5) as i32
    };

    // Top rounded corner scanlines (`YXBanded` requires strictly ascending `y`).
    for y in 0..r {
        let ins = inset_for(y);
        let rw = (w as i32 - 2 * ins).max(0);
        if rw > 0 {
            rects.push(XRectangle {
                x: ins as i16,
                y: y as i16,
                width: rw as u16,
                height: 1,
            });
        }
    }
    // Middle full-width band.
    let mid_h = (h as i32 - 2 * r).max(0);
    if mid_h > 0 {
        rects.push(XRectangle {
            x: 0,
            y: r as i16,
            width: w as u16,
            height: mid_h as u16,
        });
    }
    // Bottom rounded corner scanlines.
    for y in (h as i32 - r)..(h as i32) {
        let row_from_bot = (h as i32 - 1) - y;
        let ins = inset_for(row_from_bot);
        let rw = (w as i32 - 2 * ins).max(0);
        if rw > 0 {
            rects.push(XRectangle {
                x: ins as i16,
                y: y as i16,
                width: rw as u16,
                height: 1,
            });
        }
    }

    const SHAPE_BOUNDING: c_int = 0;
    const SHAPE_SET: c_int = 0;
    const YX_BANDED: c_int = 3;
    combine(
        dpy,
        win,
        SHAPE_BOUNDING,
        0,
        0,
        rects.as_ptr(),
        rects.len() as c_int,
        SHAPE_SET,
        YX_BANDED,
    );
}

