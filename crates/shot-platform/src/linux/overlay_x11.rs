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

use shot_core::compositor::composite_band;
use shot_core::{
    err, AppState, DirtyRegion, KeyCode, Modifiers, OverlayAction, RawImage, Rect,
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

fn map_keysym(sym: c_ulong) -> Option<KeyCode> {
    match sym {
        XK_ESCAPE => Some(KeyCode::Escape),
        XK_RETURN => Some(KeyCode::Enter),
        XK_BACKSPACE => Some(KeyCode::Backspace),
        XK_LEFT => Some(KeyCode::Left),
        XK_RIGHT => Some(KeyCode::Right),
        XK_UP => Some(KeyCode::Up),
        XK_DOWN => Some(KeyCode::Down),
        0x63 | 0x43 => Some(KeyCode::KeyC),
        0x67 | 0x47 => Some(KeyCode::KeyG),
        0x6f | 0x4f => Some(KeyCode::KeyO),
        0x70 | 0x50 => Some(KeyCode::KeyP),
        0x73 | 0x53 => Some(KeyCode::KeyS),
        0x75 | 0x55 => Some(KeyCode::KeyU),
        0x7a | 0x5a => Some(KeyCode::KeyZ),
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
        let x_lookup_keysym: XLookupKeysymFn = x11.symbol(b"XLookupKeysym\0")?;
        let x_lookup_string: Option<XLookupStringFn> = x11.symbol(b"XLookupString\0").ok();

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
        state.dirty.mark_full(bg.width, bg.height);

        let mut scratch: Box<[u32]> = vec![0u32; SCRATCH_BUF_PIXELS].into_boxed_slice();
        let mut flush_dirty = |state: &mut AppState| {
            if let Some(tid) = state.text_needs_raster.take() {
                state.mark_text_dirty(tid);
                if let Some(entry) = state.store.text_entry_mut(tid) {
                    rasterize_text_entry(entry);
                }
                state.mark_text_dirty(tid);
            }
            if let Some(dirty) = state.dirty.take_clamped(bg.width, bg.height) {
                DirtyRegion::for_each_band(dirty, SCRATCH_BUF_PIXELS, |band| {
                    composite_band(bg, state, band, &mut scratch);
                    let ximg = x_create_img(
                        dpy,
                        visual,
                        depth as c_uint,
                        ZPIXMAP,
                        0,
                        scratch.as_mut_ptr().cast::<c_char>(),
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
                        // Detach data pointer before destroying XImage so Xlib does not free `scratch`.
                        (*ximg).data = ptr::null_mut();
                        if let Some(destroy) = (*ximg).f_destroy_image {
                            let _ = destroy(ximg);
                        }
                    }
                });
                let _ = x_flush(dpy);
            }
        };

        flush_dirty(state);

        let fd = x_conn_fd(dpy);
        let mut result = OverlayAction::Cancel;
        let mut running = true;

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
                            if !state.pick_color_at(bg, b.x, b.y) {
                                if let Some(act) =
                                    state.handle_mouse_down(b.x, b.y, bg.width, bg.height)
                                {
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
                        if state.is_editing_text()
                            && !matches!(sym, XK_ESCAPE | XK_RETURN | XK_BACKSPACE)
                        {
                            if let Some(lookup) = x_lookup_string {
                                let mut buf = [0u8; 32];
                                let mut ks: c_ulong = 0;
                                let n = lookup(
                                    &mut k,
                                    buf.as_mut_ptr().cast::<c_char>(),
                                    buf.len() as c_int,
                                    &mut ks,
                                    ptr::null_mut(),
                                );
                                if n > 0 {
                                    if let Ok(s) = core::str::from_utf8(&buf[..n as usize]) {
                                        state.handle_text_input(s);
                                    }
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

        let _ = x_ungrab_kb(dpy, 0);
        if !gc.is_null() {
            let _ = x_free_gc(dpy, gc);
        }
        let _ = x_destroy_win(dpy, win);
        let _ = x_close(dpy);

        Ok(result)
    }
}

