//! Linux X11 borderless Always-on-Top Pin Window (Phase 4).
//!
//! - 100% Event-Driven (`poll()` on X11 socket, 0.0% idle CPU).
//! - Left-drag to move, mouse wheel (buttons 4/5) to zoom, `Esc` or right-click to close.

use core::ffi::{c_char, c_int, c_long, c_short, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::{err, RawImage};

use super::dl::DynLib;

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
const XK_ESCAPE: c_ulong = 0xff1b;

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
union XEvent {
    ev_type: c_int,
    button: XButtonEvent,
    motion: XMotionEvent,
    key: XKeyEvent,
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

extern "C" {
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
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
type XMoveWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int) -> c_int;
type XResizeWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_uint, c_uint) -> c_int;
type XCreateGcFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_ulong, *mut c_void) -> *mut c_void;
type XFreeGcFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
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

/// Opens a borderless floating X11 pin window with drag-to-move and wheel-to-zoom.
pub fn open_pin_window(img: RawImage, pos: (i32, i32)) -> Result<(), i32> {
    if img.width == 0 || img.height == 0 {
        return Err(err::ERR_INVALID_ARG);
    }
    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;

    // SAFETY: Standard libX11 C ABI symbols; all X11 resources freed before return.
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
        let x_move_win: XMoveWindowFn = x11.symbol(b"XMoveWindow\0")?;
        let x_resize_win: XResizeWindowFn = x11.symbol(b"XResizeWindow\0")?;
        let x_create_gc: XCreateGcFn = x11.symbol(b"XCreateGC\0")?;
        let x_free_gc: XFreeGcFn = x11.symbol(b"XFreeGC\0")?;
        let x_create_img: XCreateImageFn = x11.symbol(b"XCreateImage\0")?;
        let x_put_img: XPutImageFn = x11.symbol(b"XPutImage\0")?;
        let x_pending: XPendingFn = x11.symbol(b"XPending\0")?;
        let x_next_ev: XNextEventFn = x11.symbol(b"XNextEvent\0")?;
        let x_flush: XFlushFn = x11.symbol(b"XFlush\0")?;
        let x_lookup_keysym: XLookupKeysymFn = x11.symbol(b"XLookupKeysym\0")?;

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
            pos.0,
            pos.1,
            img.width,
            img.height,
            0,
            depth,
            1,
            visual,
            CW_OVERRIDE_REDIRECT | CW_EVENT_MASK,
            &mut swa,
        );
        if win == 0 {
            let _ = x_close(dpy);
            return Err(err::ERR_CAPTURE_FAILED);
        }

        let gc = x_create_gc(dpy, win, 0, ptr::null_mut());
        let _ = x_map_raised(dpy, win);

        let mut zoom_pct: u32 = 100;
        let mut cur_w = img.width;
        let mut cur_h = img.height;
        // Lazily allocate `scaled` only when zoom != 100% (saves a full duplicate copy at 100%).
        let mut scaled: Vec<u32> = Vec::new();

        let redraw = |buf: &[u32], w: u32, h: u32| {
            let ximg = x_create_img(
                dpy,
                visual,
                depth as c_uint,
                ZPIXMAP,
                0,
                buf.as_ptr() as *mut c_char,
                w,
                h,
                32,
                (w * 4) as c_int,
            );
            if !ximg.is_null() {
                let _ = x_put_img(dpy, win, gc, ximg, 0, 0, 0, 0, w, h);
                (*ximg).data = ptr::null_mut();
                if let Some(destroy) = (*ximg).f_destroy_image {
                    let _ = destroy(ximg);
                }
            }
            let _ = x_flush(dpy);
        };

        redraw(&img.pixels, cur_w, cur_h);

        let mut dragging = false;
        let mut drag_off_x = 0i32;
        let mut drag_off_y = 0i32;
        let fd = x_conn_fd(dpy);
        let mut running = true;

        while running {
            while x_pending(dpy) > 0 {
                let mut ev: XEvent = core::mem::zeroed();
                let _ = x_next_ev(dpy, &mut ev);
                match ev.ev_type {
                    EV_EXPOSE => {
                        let buf: &[u32] = if zoom_pct == 100 { &img.pixels } else { &scaled };
                        redraw(buf, cur_w, cur_h);
                    }
                    EV_BUTTON_PRESS => {
                        let b = ev.button;
                        if b.button == 3 {
                            running = false;
                            break;
                        } else if b.button == 1 {
                            dragging = true;
                            drag_off_x = b.x;
                            drag_off_y = b.y;
                        } else if b.button == 4 || b.button == 5 {
                            let next = if b.button == 4 {
                                (zoom_pct + 10).min(400)
                            } else {
                                zoom_pct.saturating_sub(10).max(25)
                            };
                            if next != zoom_pct {
                                zoom_pct = next;
                                cur_w = ((img.width as u64 * zoom_pct as u64) / 100).max(16) as u32;
                                cur_h =
                                    ((img.height as u64 * zoom_pct as u64) / 100).max(16) as u32;
                                if zoom_pct == 100 {
                                    cur_w = img.width;
                                    cur_h = img.height;
                                    scaled.clear();
                                    scaled.shrink_to_fit();
                                    let _ = x_resize_win(dpy, win, cur_w, cur_h);
                                    redraw(&img.pixels, cur_w, cur_h);
                                } else {
                                    scaled.resize((cur_w as usize) * (cur_h as usize), 0xFF00_0000);
                                    // Nearest-neighbor integer scaling.
                                    for y in 0..cur_h as usize {
                                        let sy = (y * img.height as usize) / cur_h as usize;
                                        for x in 0..cur_w as usize {
                                            let sx = (x * img.width as usize) / cur_w as usize;
                                            scaled[y * cur_w as usize + x] =
                                                img.pixels[sy * img.width as usize + sx];
                                        }
                                    }
                                    let _ = x_resize_win(dpy, win, cur_w, cur_h);
                                    redraw(&scaled, cur_w, cur_h);
                                }
                            }
                        }
                    }
                    EV_MOTION_NOTIFY => {
                        if dragging {
                            let m = ev.motion;
                            let _ = x_move_win(dpy, win, m.x_root - drag_off_x, m.y_root - drag_off_y);
                            let _ = x_flush(dpy);
                        }
                    }
                    EV_BUTTON_RELEASE => {
                        if ev.button.button == 1 {
                            dragging = false;
                        }
                    }
                    EV_KEY_PRESS => {
                        let mut k = ev.key;
                        if x_lookup_keysym(&mut k, 0) == XK_ESCAPE {
                            running = false;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if !running {
                break;
            }
            if x_pending(dpy) == 0 {
                let mut pfd = PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                };
                if poll(&mut pfd, 1, -1) < 0 {
                    break;
                }
            }
        }

        if !gc.is_null() {
            let _ = x_free_gc(dpy, gc);
        }
        let _ = x_destroy_win(dpy, win);
        let _ = x_close(dpy);
    }

    Ok(())
}

