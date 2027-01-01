//! Linux X11 borderless event-driven overlay window (Phase 2).
//!
//! - Uses `Override-Redirect` fullscreen window via `dlopen("libX11.so.6")`.
//! - 100% Event-Driven: blocks in POSIX `poll()` on `ConnectionNumber(dpy)` (0.0% idle CPU).
//! - Single-Buffer + Banded Dirty-Rect compositing into one fixed 512 KB scratch strip
//!   blitted via `XShmPutImage` (with `XPutImage` fallback).

use alloc::boxed::Box;
use alloc::vec;
use core::ffi::{c_char, c_int, c_long, c_short, c_uint, c_ulong, c_void};
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};

use shot_core::compositor::composite_band;
use shot_core::{
    err, AppState, CursorKind, DirtyRegion, KeyCode, Modifiers, OverlayAction, RawImage, Rect,
    SCRATCH_BUF_PIXELS,
};

use super::dl::DynLib;
use super::freetype::rasterize_text_entry;

const POLLIN: c_short = 0x0001;
const ZPIXMAP: c_int = 2;
const CW_OVERRIDE_REDIRECT: c_ulong = 1 << 9;
const CW_EVENT_MASK: c_ulong = 1 << 11;

const EXPOSURE_MASK: c_long = 1 << 15;
const KEY_PRESS_MASK: c_long = 1 << 0;
const BUTTON_PRESS_MASK: c_long = 1 << 2;
const BUTTON_RELEASE_MASK: c_long = 1 << 3;
const POINTER_MOTION_MASK: c_long = 1 << 6;

const EV_KEY_PRESS: c_int = 2;
const EV_BUTTON_PRESS: c_int = 4;
const EV_BUTTON_RELEASE: c_int = 5;
const EV_MOTION_NOTIFY: c_int = 6;
const EV_EXPOSE: c_int = 12;

const SHIFT_MASK: c_uint = 1 << 0;
const CONTROL_MASK: c_uint = 1 << 2;

const XK_BACKSPACE: c_ulong = 0xff08;
const XK_TAB: c_ulong = 0xff09;
const XK_ESCAPE: c_ulong = 0xff1b;
const XK_RETURN: c_ulong = 0xff0d;
const XK_LEFT: c_ulong = 0xff51;
const XK_UP: c_ulong = 0xff52;
const XK_RIGHT: c_ulong = 0xff53;
const XK_DOWN: c_ulong = 0xff54;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: c_short,
    revents: c_short,
}

#[repr(C)]
struct XSetWindowAttributes {
    background_pixmap: c_ulong,
    background_pixel: c_ulong,
    border_pixmap: c_ulong,
    border_pixel: c_ulong,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    colormap: c_ulong,
    cursor: c_ulong,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XAnyEvent {
    ev_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    window: c_ulong,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XButtonEvent {
    ev_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    window: c_ulong,
    root: c_ulong,
    subwindow: c_ulong,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    button: c_uint,
    same_screen: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XMotionEvent {
    ev_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    window: c_ulong,
    root: c_ulong,
    subwindow: c_ulong,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    is_hint: c_char,
    same_screen: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XKeyEvent {
    ev_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    window: c_ulong,
    root: c_ulong,
    subwindow: c_ulong,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    keycode: c_uint,
    same_screen: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XExposeEvent {
    ev_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    window: c_ulong,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    count: c_int,
}

#[repr(C)]
union XEvent {
    ev_type: c_int,
    any: XAnyEvent,
    button: XButtonEvent,
    motion: XMotionEvent,
    key: XKeyEvent,
    expose: XExposeEvent,
    pad: [c_long; 24],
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

const LC_CTYPE: c_int = 0;
const XIM_PREEDIT_NOTHING: c_long = 0x0008;
const XIM_STATUS_NOTHING: c_long = 0x0400;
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

extern "C" {
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
    fn shmget(key: c_int, size: usize, shmflg: c_int) -> c_int;
    fn shmat(shmid: c_int, shmaddr: *const c_void, shmflg: c_int) -> *mut c_void;
    fn shmdt(shmaddr: *const c_void) -> c_int;
    fn shmctl(shmid: c_int, cmd: c_int, buf: *mut c_void) -> c_int;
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
type XShmPutImageFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    *mut c_void,
    *mut XImage,
    c_int,
    c_int,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_int,
) -> c_int;
type XSyncFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type XErrorHandlerFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type XSetErrorHandlerFn = unsafe extern "C" fn(Option<XErrorHandlerFn>) -> Option<XErrorHandlerFn>;

static XSHM_ATTACH_ERR: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn xshm_error_handler(_dpy: *mut c_void, _ev: *mut c_void) -> c_int {
    XSHM_ATTACH_ERR.store(true, Ordering::SeqCst);
    0
}
type XCreateFontCursorFn = unsafe extern "C" fn(*mut c_void, c_uint) -> c_ulong;
type XDefineCursorFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_ulong) -> c_int;
type XFreeCursorFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XCreatePixmapFn =
    unsafe extern "C" fn(*mut c_void, c_ulong, c_uint, c_uint, c_uint) -> c_ulong;
type XFreePixmapFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XCreatePixmapCursorFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_ulong,
    *mut XColor,
    *mut XColor,
    c_uint,
    c_uint,
) -> c_ulong;

#[repr(C)]
struct XColor {
    pixel: c_ulong,
    red: u16,
    green: u16,
    blue: u16,
    flags: i8,
    pad: i8,
}

/// Fixed 512 KB MIT-SHM strip attached once to X11 for zero-socket-copy `XShmPutImage` blits.
/// `shminfo` MUST be heap-boxed because `XShmCreateImage` stores `&mut shminfo` inside `ximg->obdata`.
struct XShmStrip {
    _xext: DynLib,
    dpy: *mut c_void,
    ximg: *mut XImage,
    shminfo: Box<XShmSegmentInfo>,
    shm_detach: XShmDetachFn,
    shm_put: XShmPutImageFn,
}

impl XShmStrip {
    unsafe fn try_create(
        x11: &DynLib,
        dpy: *mut c_void,
        visual: *mut c_void,
        depth: c_int,
    ) -> Option<Self> {
        let xext = DynLib::open_any(&[b"libXext.so.6\0", b"libXext.so\0"]).ok()?;
        let query_ext: XShmQueryExtensionFn = xext.symbol(b"XShmQueryExtension\0").ok()?;
        let create_img: XShmCreateImageFn = xext.symbol(b"XShmCreateImage\0").ok()?;
        let shm_attach: XShmAttachFn = xext.symbol(b"XShmAttach\0").ok()?;
        let shm_detach: XShmDetachFn = xext.symbol(b"XShmDetach\0").ok()?;
        let shm_put: XShmPutImageFn = xext.symbol(b"XShmPutImage\0").ok()?;
        let x_sync: XSyncFn = x11.symbol(b"XSync\0").ok()?;
        let x_set_err: XSetErrorHandlerFn = x11.symbol(b"XSetErrorHandler\0").ok()?;

        if query_ext(dpy) == 0 {
            return None;
        }

        // Heap-box `shminfo` so its address stays pinned after `XShmStrip` is returned by value.
        let mut shminfo: Box<XShmSegmentInfo> = Box::new(core::mem::zeroed());
        // Use 1024×128 (= SCRATCH_BUF_PIXELS) to stay within X11's 16-bit CARD16 width limit.
        let ximg = create_img(
            dpy,
            visual,
            depth as c_uint,
            ZPIXMAP,
            ptr::null_mut(),
            &mut *shminfo,
            1024,
            (SCRATCH_BUF_PIXELS / 1024) as c_uint,
        );
        if ximg.is_null() {
            return None;
        }

        let total_bytes = SCRATCH_BUF_PIXELS * 4;
        shminfo.shmid = shmget(IPC_PRIVATE, total_bytes, IPC_CREAT | 0o600);
        if shminfo.shmid < 0 {
            if let Some(d) = (*ximg).f_destroy_image {
                let _ = d(ximg);
            }
            return None;
        }

        let addr = shmat(shminfo.shmid, ptr::null(), 0);
        if addr as isize == -1 {
            let _ = shmctl(shminfo.shmid, IPC_RMID, ptr::null_mut());
            if let Some(d) = (*ximg).f_destroy_image {
                let _ = d(ximg);
            }
            return None;
        }

        shminfo.shmaddr = addr.cast::<c_char>();
        shminfo.read_only = 0;
        (*ximg).data = shminfo.shmaddr;

        // Sync after `XShmAttach` BEFORE `IPC_RMID` and trap any async BadShmSeg/BadAccess
        // error so XWayland/container environments fall back cleanly to `XPutImage`.
        XSHM_ATTACH_ERR.store(false, Ordering::SeqCst);
        let prev_handler = x_set_err(Some(xshm_error_handler));
        let attached = shm_attach(dpy, &mut *shminfo) != 0;
        let _ = x_sync(dpy, 0);
        let _ = x_set_err(prev_handler);
        let _ = shmctl(shminfo.shmid, IPC_RMID, ptr::null_mut());

        if !attached || XSHM_ATTACH_ERR.load(Ordering::SeqCst) {
            let _ = shmdt(addr);
            (*ximg).data = ptr::null_mut();
            if let Some(d) = (*ximg).f_destroy_image {
                let _ = d(ximg);
            }
            return None;
        }

        Some(Self {
            _xext: xext,
            dpy,
            ximg,
            shminfo,
            shm_detach,
            shm_put,
        })
    }

    #[inline]
    unsafe fn pixels_mut(&mut self) -> &mut [u32] {
        core::slice::from_raw_parts_mut(self.shminfo.shmaddr.cast::<u32>(), SCRATCH_BUF_PIXELS)
    }

    unsafe fn blit(&mut self, win: c_ulong, gc: *mut c_void, band: Rect) {
        (*self.ximg).width = band.w as c_int;
        (*self.ximg).height = band.h as c_int;
        (*self.ximg).bytes_per_line = (band.w * 4) as c_int;
        let _ = (self.shm_put)(
            self.dpy,
            win,
            gc,
            self.ximg,
            0,
            0,
            band.x,
            band.y,
            band.w,
            band.h,
            0,
        );
    }
}

impl Drop for XShmStrip {
    fn drop(&mut self) {
        // SAFETY: Detaches MIT-SHM segment, unmaps shared memory, and destroys XImage.
        unsafe {
            let _ = (self.shm_detach)(self.dpy, &mut *self.shminfo);
            let _ = shmdt(self.shminfo.shmaddr.cast::<c_void>());
            (*self.ximg).data = ptr::null_mut();
            if let Some(d) = (*self.ximg).f_destroy_image {
                let _ = d(self.ximg);
            }
        }
    }
}

type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XDefaultScreenFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XRootWindowFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_ulong;
type XDefaultVisualFn = unsafe extern "C" fn(*mut c_void, c_int) -> *mut c_void;
type XDefaultDepthFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type XConnectionNumberFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XCreateWindowFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_int,
    c_int,
    c_uint,
    c_uint,
    c_uint,
    c_int,
    c_uint,
    *mut c_void,
    c_ulong,
    *mut XSetWindowAttributes,
) -> c_ulong;
type XDestroyWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XMapRaisedFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XCreateGcFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_ulong, *mut c_void) -> *mut c_void;
type XFreeGcFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type XGrabKeyboardFn =
    unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int, c_int, c_ulong) -> c_int;
type XUngrabKeyboardFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XCreateImageFn = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    c_uint,
    c_int,
    c_int,
    *mut c_char,
    c_uint,
    c_uint,
    c_int,
    c_int,
) -> *mut XImage;
type XPutImageFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    *mut c_void,
    *mut XImage,
    c_int,
    c_int,
    c_int,
    c_int,
    c_uint,
    c_uint,
) -> c_int;
type XPendingFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XNextEventFn = unsafe extern "C" fn(*mut c_void, *mut XEvent) -> c_int;
type XFlushFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XLookupKeysymFn = unsafe extern "C" fn(*mut XKeyEvent, c_int) -> c_ulong;
type XLookupStringFn =
    unsafe extern "C" fn(*mut XKeyEvent, *mut c_char, c_int, *mut c_ulong, *mut c_void) -> c_int;
type XOpenImFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_char, *mut c_char) -> *mut c_void;
type XCloseImFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XCreateIcFn = unsafe extern "C" fn(*mut c_void, ...) -> *mut c_void;
type XDestroyIcFn = unsafe extern "C" fn(*mut c_void);
type XUtf8LookupStringFn = unsafe extern "C" fn(
    *mut c_void,
    *mut XKeyEvent,
    *mut c_char,
    c_int,
    *mut c_ulong,
    *mut c_int,
) -> c_int;

fn map_keysym(sym: c_ulong) -> Option<KeyCode> {
    match sym {
        XK_ESCAPE => Some(KeyCode::Escape),
        XK_RETURN => Some(KeyCode::Enter),
        XK_BACKSPACE => Some(KeyCode::Backspace),
        0xffff => Some(KeyCode::Delete),
        XK_TAB => Some(KeyCode::Tab),
        XK_LEFT => Some(KeyCode::Left),
        XK_RIGHT => Some(KeyCode::Right),
        XK_UP => Some(KeyCode::Up),
        XK_DOWN => Some(KeyCode::Down),
        0x30..=0x39 | 0x41..=0x5A | 0x61..=0x7A => KeyCode::from_ascii(sym as u8),
        _ => None,
    }
}

/// Runs the X11 borderless overlay using `poll()` event loop + 512 KB banded dirty-rect blits.
pub fn run_overlay(bg: &RawImage, state: &mut AppState) -> Result<OverlayAction, i32> {
    if bg.width == 0 || bg.height == 0 {
        return Err(err::ERR_INVALID_ARG);
    }

    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;

    // SAFETY: Standard libX11 C ABI symbols; all X11 resources are freed before return.
    unsafe {
        let x_open: XOpenDisplayFn = x11.symbol(b"XOpenDisplay\0")?;
        let x_close: XCloseDisplayFn = x11.symbol(b"XCloseDisplay\0")?;
        let x_screen: XDefaultScreenFn = x11.symbol(b"XDefaultScreen\0")?;
        let x_root: XRootWindowFn = x11.symbol(b"XRootWindow\0")?;
        let x_visual: XDefaultVisualFn = x11.symbol(b"XDefaultVisual\0")?;
        let x_depth: XDefaultDepthFn = x11.symbol(b"XDefaultDepth\0")?;
        let x_conn_fd: XConnectionNumberFn = x11.symbol(b"XConnectionNumber\0")?;
        let x_create_win: XCreateWindowFn = x11.symbol(b"XCreateWindow\0")?;
        let x_destroy_win: XDestroyWindowFn = x11.symbol(b"XDestroyWindow\0")?;
        let x_map_raised: XMapRaisedFn = x11.symbol(b"XMapRaised\0")?;
        let x_create_gc: XCreateGcFn = x11.symbol(b"XCreateGC\0")?;
        let x_free_gc: XFreeGcFn = x11.symbol(b"XFreeGC\0")?;
        let x_grab_kb: XGrabKeyboardFn = x11.symbol(b"XGrabKeyboard\0")?;
        let x_ungrab_kb: XUngrabKeyboardFn = x11.symbol(b"XUngrabKeyboard\0")?;
        let x_create_img: XCreateImageFn = x11.symbol(b"XCreateImage\0")?;
        let x_put_img: XPutImageFn = x11.symbol(b"XPutImage\0")?;
        let x_pending: XPendingFn = x11.symbol(b"XPending\0")?;
        let x_next_ev: XNextEventFn = x11.symbol(b"XNextEvent\0")?;
        let x_flush: XFlushFn = x11.symbol(b"XFlush\0")?;
        let x_sync: Option<XSyncFn> = x11.symbol(b"XSync\0").ok();
        let x_lookup_keysym: XLookupKeysymFn = x11.symbol(b"XLookupKeysym\0")?;
        let x_lookup_string: Option<XLookupStringFn> = x11.symbol(b"XLookupString\0").ok();
        let x_open_im: Option<XOpenImFn> = x11.symbol(b"XOpenIM\0").ok();
        let x_close_im: Option<XCloseImFn> = x11.symbol(b"XCloseIM\0").ok();
        let x_create_ic: Option<XCreateIcFn> = x11.symbol(b"XCreateIC\0").ok();
        let x_destroy_ic: Option<XDestroyIcFn> = x11.symbol(b"XDestroyIC\0").ok();
        let x_utf8_lookup: Option<XUtf8LookupStringFn> = x11.symbol(b"Xutf8LookupString\0").ok();

        let _ = setlocale(LC_CTYPE, b"\0".as_ptr().cast::<c_char>());

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }

        let screen = x_screen(dpy);
        let root = x_root(dpy, screen);
        let visual = x_visual(dpy, screen);
        let depth = x_depth(dpy, screen);

        let mut swa: XSetWindowAttributes = core::mem::zeroed();
        swa.override_redirect = 1;
        swa.event_mask =
            EXPOSURE_MASK | KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK;

        let win = x_create_win(
            dpy,
            root,
            bg.origin_x,
            bg.origin_y,
            bg.width,
            bg.height,
            0,
            depth,
            1, // InputOutput
            visual,
            CW_OVERRIDE_REDIRECT | CW_EVENT_MASK,
            &mut swa,
        );
        if win == 0 {
            x_close(dpy);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let gc = x_create_gc(dpy, win, 0, ptr::null_mut());
        x_map_raised(dpy, win);
        let _ = x_grab_kb(dpy, win, 1, 1, 1, 0);

        // Open XIM / XIC for full UTF-8 / Vietnamese IME input via `Xutf8LookupString`.
        let xim = match x_open_im {
            Some(f) => f(dpy, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()),
            None => ptr::null_mut(),
        };
        let xic = if !xim.is_null() {
            match x_create_ic {
                Some(f) => f(
                    xim,
                    b"inputStyle\0".as_ptr().cast::<c_char>(),
                    XIM_PREEDIT_NOTHING | XIM_STATUS_NOTHING,
                    b"clientWindow\0".as_ptr().cast::<c_char>(),
                    win,
                    ptr::null::<c_char>(),
                ),
                None => ptr::null_mut(),
            }
        } else {
            ptr::null_mut()
        };

        state.dirty.mark_full(bg.width, bg.height);

        let mut shm_strip = XShmStrip::try_create(&x11, dpy, visual, depth);
        let mut fallback_scratch: Box<[u32]> = if shm_strip.is_some() {
            Box::new([])
        } else {
            vec![0u32; SCRATCH_BUF_PIXELS].into_boxed_slice()
        };

        let mut flush_dirty = |state: &mut AppState| {
            if state.bg_remove_needs_ai {
                if let Some(sel) = state.selection {
                    let mask = crate::ai_exec::run_ai_remove_bg(bg, sel, &state.ai_config)
                        .ok()
                        .flatten();
                    state.apply_ai_bg_remove_mask(sel, mask, bg);
                } else {
                    state.bg_remove_needs_ai = false;
                }
            }
            if let Some(tid) = state.text_needs_raster.take() {
                state.mark_text_dirty(tid);
                if let Some(entry) = state.store.text_entry_mut(tid) {
                    rasterize_text_entry(entry);
                }
                state.mark_text_dirty(tid);
            }
            if let Some(dirty) = state.dirty.take_clamped(bg.width, bg.height) {
                state.sync_bg_remove_cache(bg);
                DirtyRegion::for_each_band(dirty, SCRATCH_BUF_PIXELS, |band| {
                    if let Some(ref mut strip) = shm_strip {
                        composite_band(bg, state, band, strip.pixels_mut());
                        strip.blit(win, gc, band);
                        if let Some(sync_fn) = x_sync {
                            let _ = sync_fn(dpy, 0);
                        }
                    } else {
                        composite_band(bg, state, band, &mut fallback_scratch);
                        let ximg = x_create_img(
                            dpy,
                            visual,
                            depth as c_uint,
                            ZPIXMAP,
                            0,
                            fallback_scratch.as_mut_ptr().cast::<c_char>(),
                            band.w,
                            band.h,
                            32,
                            (band.w * 4) as c_int,
                        );
                        if !ximg.is_null() {
                            let _ = x_put_img(
                                dpy,
                                win,
                                gc,
                                ximg,
                                0,
                                0,
                                band.x,
                                band.y,
                                band.w,
                                band.h,
                            );
                            (*ximg).data = ptr::null_mut();
                            if let Some(destroy) = (*ximg).f_destroy_image {
                                let _ = destroy(ximg);
                            }
                        }
                    }
                });
                let _ = x_flush(dpy);
            }
        };

        flush_dirty(state);

        let x_create_font_cursor: Option<XCreateFontCursorFn> =
            x11.symbol(b"XCreateFontCursor\0").ok();
        let x_define_cursor: Option<XDefineCursorFn> = x11.symbol(b"XDefineCursor\0").ok();
        let x_free_cursor: Option<XFreeCursorFn> = x11.symbol(b"XFreeCursor\0").ok();
        let x_create_pixmap: Option<XCreatePixmapFn> = x11.symbol(b"XCreatePixmap\0").ok();
        let x_free_pixmap: Option<XFreePixmapFn> = x11.symbol(b"XFreePixmap\0").ok();
        let x_create_pixmap_cursor: Option<XCreatePixmapCursorFn> =
            x11.symbol(b"XCreatePixmapCursor\0").ok();

        let fd = x_conn_fd(dpy);
        let mut result = OverlayAction::Cancel;
        let mut running = true;
        let mut last_cursor: Option<CursorKind> = None;
        let mut active_xcursor: c_ulong = 0;

        let sync_xcursor = |desired: CursorKind,
                            last: &mut Option<CursorKind>,
                            cur_id: &mut c_ulong| {
            if *last == Some(desired) {
                return;
            }
            *last = Some(desired);
            if let Some(define_fn) = x_define_cursor {
                let new_c = if matches!(desired, CursorKind::Pencil | CursorKind::Highlighter) {
                    // Blank 1×1 cursor so the SDF Pencil/Highlighter drawn by `shot-core` is the sole pointer.
                    if let (Some(mk_pm), Some(mk_cur)) = (x_create_pixmap, x_create_pixmap_cursor) {
                        let pm = mk_pm(dpy, win, 1, 1, 1);
                        if pm != 0 {
                            let mut zero_col: XColor = core::mem::zeroed();
                            let c = mk_cur(dpy, pm, pm, &mut zero_col, &mut zero_col, 0, 0);
                            if let Some(free_pm) = x_free_pixmap {
                                let _ = free_pm(dpy, pm);
                            }
                            c
                        } else {
                            0
                        }
                    } else if let Some(create_fn) = x_create_font_cursor {
                        create_fn(dpy, 86) // XC_pencil fallback
                    } else {
                        0
                    }
                } else if let Some(create_fn) = x_create_font_cursor {
                    let shape: c_uint = match desired {
                        CursorKind::Arrow => 68,     // XC_left_ptr
                        CursorKind::Crosshair => 34, // XC_crosshair
                        CursorKind::IBeam => 152,    // XC_xterm
                        CursorKind::Hand => 60,      // XC_hand2
                        CursorKind::Move => 52,      // XC_fleur
                        CursorKind::SizeNwSe => 134, // XC_top_left_corner
                        CursorKind::SizeNeSw => 136, // XC_top_right_corner
                        CursorKind::SizeNs => 116,   // XC_sb_v_double_arrow
                        CursorKind::SizeEw => 108,   // XC_sb_h_double_arrow
                        CursorKind::Pencil | CursorKind::Highlighter => 86,
                    };
                    create_fn(dpy, shape)
                } else {
                    0
                };
                if new_c != 0 {
                    let _ = define_fn(dpy, win, new_c);
                    if *cur_id != 0 {
                        if let Some(free_fn) = x_free_cursor {
                            let _ = free_fn(dpy, *cur_id);
                        }
                    }
                    *cur_id = new_c;
                }
            }
        };
        sync_xcursor(state.desired_cursor(), &mut last_cursor, &mut active_xcursor);

        while running {
            while x_pending(dpy) > 0 {
                let mut ev: XEvent = core::mem::zeroed();
                x_next_ev(dpy, &mut ev);
                match ev.ev_type {
                    EV_EXPOSE => {
                        let e = ev.expose;
                        if e.width > 0 && e.height > 0 {
                            state
                                .dirty
                                .mark(Rect::new(e.x, e.y, e.width as u32, e.height as u32));
                        }
                    }
                    EV_BUTTON_PRESS => {
                        let b = ev.button;
                        if b.button == 3 {
                            if let Some(act) =
                                state.handle_right_click(b.x, b.y, bg.width, bg.height)
                            {
                                result = act;
                                running = false;
                                break;
                            }
                        } else if b.button == 4 {
                            state.handle_mouse_wheel(120);
                        } else if b.button == 5 {
                            state.handle_mouse_wheel(-120);
                        } else if b.button == 1 {
                            let mods = Modifiers {
                                shift: (b.state & SHIFT_MASK) != 0,
                                ctrl: (b.state & CONTROL_MASK) != 0,
                            };
                            if !state.pick_color_at(bg, b.x, b.y) {
                                if let Some(act) = state.handle_mouse_down_with_mods(
                                    b.x,
                                    b.y,
                                    mods,
                                    bg.width,
                                    bg.height,
                                ) {
                                    result = act;
                                    running = false;
                                    break;
                                }
                            }
                        }
                    }
                    EV_MOTION_NOTIFY => {
                        let m = ev.motion;
                        let mods = Modifiers {
                            shift: (m.state & SHIFT_MASK) != 0,
                            ctrl: (m.state & CONTROL_MASK) != 0,
                        };
                        state.handle_mouse_move_with_mods(m.x, m.y, mods, bg.width, bg.height);
                    }
                    EV_BUTTON_RELEASE => {
                        let b = ev.button;
                        if b.button == 1 {
                            if let Some(act) = state.handle_mouse_up(b.x, b.y, bg.width, bg.height)
                            {
                                result = act;
                                running = false;
                                break;
                            }
                        }
                    }
                    EV_KEY_PRESS => {
                        let mut k = ev.key;
                        let mods = Modifiers {
                            shift: (k.state & SHIFT_MASK) != 0,
                            ctrl: (k.state & CONTROL_MASK) != 0,
                        };
                        let sym = x_lookup_keysym(&mut k, 0);
                        if state.can_accept_text_input()
                            && !mods.ctrl
                            && !matches!(
                                sym,
                                XK_ESCAPE
                                    | XK_RETURN
                                    | XK_BACKSPACE
                                    | XK_TAB
                                    | XK_LEFT
                                    | XK_RIGHT
                                    | XK_UP
                                    | XK_DOWN
                            )
                        {
                            let mut buf = [0u8; 64];
                            let mut ks: c_ulong = 0;
                            let n = if !xic.is_null() {
                                if let Some(utf8_fn) = x_utf8_lookup {
                                    let mut status: c_int = 0;
                                    utf8_fn(
                                        xic,
                                        &mut k,
                                        buf.as_mut_ptr().cast::<c_char>(),
                                        buf.len() as c_int,
                                        &mut ks,
                                        &mut status,
                                    )
                                } else {
                                    0
                                }
                            } else if let Some(lookup) = x_lookup_string {
                                lookup(
                                    &mut k,
                                    buf.as_mut_ptr().cast::<c_char>(),
                                    buf.len() as c_int,
                                    &mut ks,
                                    ptr::null_mut(),
                                )
                            } else {
                                0
                            };
                            if n > 0 {
                                if let Ok(s) = core::str::from_utf8(&buf[..n as usize]) {
                                    state.handle_text_input(s);
                                }
                            }
                        } else if let Some(kc) = map_keysym(sym) {
                            if let Some(act) =
                                state.handle_key_down(kc, mods, bg.width, bg.height)
                            {
                                result = act;
                                running = false;
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }

            if !running {
                break;
            }

            sync_xcursor(state.desired_cursor(), &mut last_cursor, &mut active_xcursor);
            flush_dirty(state);

            // 100% Event-Driven: sleep indefinitely in `poll()` until X11 delivers input.
            if x_pending(dpy) == 0 {
                let mut pfd = PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                };
                let _ = poll(&mut pfd, 1, -1);
            }
        }

        drop(flush_dirty);
        drop(shm_strip);
        let _ = x_ungrab_kb(dpy, 0);
        if !xic.is_null() {
            if let Some(destroy_ic) = x_destroy_ic {
                destroy_ic(xic);
            }
        }
        if !xim.is_null() {
            if let Some(close_im) = x_close_im {
                let _ = close_im(xim);
            }
        }
        if !gc.is_null() {
            let _ = x_free_gc(dpy, gc);
        }
        if active_xcursor != 0 {
            if let Some(free_fn) = x_free_cursor {
                let _ = free_fn(dpy, active_xcursor);
            }
        }
        let _ = x_destroy_win(dpy, win);
        let _ = x_close(dpy);

        Ok(result)
    }
}

