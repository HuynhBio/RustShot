//! Linux X11 Click-Through Recording Frame + Floating Mini Control Bar + Built-in GIF Recorder.
//!
//! Milestone 1A:
//! - Draws 4 thin 2px `#EA580C` border windows strictly OUTSIDE `region` so the interior is
//!   100% click-through and the border never appears in the recorded GIF.
//! - Renders the `212×34` Mini Control Bar outside the capture bounds with `poll()` frame pacing.

use alloc::vec;
use core::ffi::{c_char, c_int, c_long, c_short, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::gif::GifEncoder;
use shot_core::rec_ui::{
    rec_bar_position, render_rec_bar, RecBarHit, RecordFormat, RecordPhase, RecordSessionState,
    REC_BAR_H, REC_BAR_W,
};
use shot_core::{err, Rect};

use super::dl::DynLib;
use super::io::{monotonic_micros, write_file_bytes};
use super::x11::capture_region;

const POLLIN: c_short = 0x0001;
const ZPIXMAP: c_int = 2;
const CW_BACK_PIXEL: c_ulong = 1 << 1;
const CW_OVERRIDE_REDIRECT: c_ulong = 1 << 9;
const CW_EVENT_MASK: c_ulong = 1 << 11;

const KEY_PRESS_MASK: c_long = 1 << 0;
const BUTTON_PRESS_MASK: c_long = 1 << 2;
const BUTTON_RELEASE_MASK: c_long = 1 << 3;
const POINTER_MOTION_MASK: c_long = 1 << 6;
const EXPOSURE_MASK: c_long = 1 << 15;

const EV_KEY_PRESS: c_int = 2;
const EV_BUTTON_PRESS: c_int = 4;
const EV_BUTTON_RELEASE: c_int = 5;
const EV_MOTION_NOTIFY: c_int = 6;
const EV_EXPOSE: c_int = 12;

const XK_ESCAPE: c_ulong = 0xff1b;
const BORDER_PX: i32 = 2;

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
    f_create_image: Option<unsafe extern "C" fn()>,
    f_destroy_image: Option<unsafe extern "C" fn(*mut XImage) -> c_int>,
}

extern "C" {
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
}

type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type XCloseDisplayFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XDefaultScreenFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XDefaultRootWindowFn = unsafe extern "C" fn(*mut c_void) -> c_ulong;
type XDefaultVisualFn = unsafe extern "C" fn(*mut c_void, c_int) -> *mut c_void;
type XDefaultDepthFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type XDisplayWidthFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type XDisplayHeightFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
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
type XMapRaisedFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XMoveWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int) -> c_int;
type XDestroyWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XCreateGCFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_ulong, *mut c_void) -> *mut c_void;
type XFreeGCFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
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

/// Runs the click-through 4-strip recording border + Mini Control Bar and writes a `.gif` file.
pub fn run_recording_session(region: Rect, output_path: &str, fps: u32) -> Result<bool, i32> {
    if region.is_empty() || region.w > u16::MAX as u32 || region.h > u16::MAX as u32 {
        return Err(err::ERR_INVALID_ARG);
    }

    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;

    let mut session = RecordSessionState::new(RecordFormat::Gif, fps, monotonic_micros(), 0);
    let mut gif = GifEncoder::new(region.w as u16, region.h as u16);

    if let Ok(first) = capture_region(region) {
        gif.push_frame_bgra(&first.pixels, session.gif_delay_cs());
    }

    // SAFETY: Standard libX11 window & event loop lifecycle; all windows/GC/display freed on exit.
    unsafe {
        let x_open: XOpenDisplayFn = x11.symbol(b"XOpenDisplay\0")?;
        let x_close: XCloseDisplayFn = x11.symbol(b"XCloseDisplay\0")?;
        let x_screen: XDefaultScreenFn = x11.symbol(b"XDefaultScreen\0")?;
        let x_root: XDefaultRootWindowFn = x11.symbol(b"XDefaultRootWindow\0")?;
        let x_visual: XDefaultVisualFn = x11.symbol(b"XDefaultVisual\0")?;
        let x_depth: XDefaultDepthFn = x11.symbol(b"XDefaultDepth\0")?;
        let x_dw: XDisplayWidthFn = x11.symbol(b"XDisplayWidth\0")?;
        let x_dh: XDisplayHeightFn = x11.symbol(b"XDisplayHeight\0")?;
        let x_fd: XConnectionNumberFn = x11.symbol(b"XConnectionNumber\0")?;
        let x_create_win: XCreateWindowFn = x11.symbol(b"XCreateWindow\0")?;
        let x_map_raised: XMapRaisedFn = x11.symbol(b"XMapRaised\0")?;
        let x_move_win: XMoveWindowFn = x11.symbol(b"XMoveWindow\0")?;
        let x_destroy_win: XDestroyWindowFn = x11.symbol(b"XDestroyWindow\0")?;
        let x_create_gc: XCreateGCFn = x11.symbol(b"XCreateGC\0")?;
        let x_free_gc: XFreeGCFn = x11.symbol(b"XFreeGC\0")?;
        let x_create_img: XCreateImageFn = x11.symbol(b"XCreateImage\0")?;
        let x_put_img: XPutImageFn = x11.symbol(b"XPutImage\0")?;
        let x_pending: XPendingFn = x11.symbol(b"XPending\0")?;
        let x_next_ev: XNextEventFn = x11.symbol(b"XNextEvent\0")?;
        let x_flush: XFlushFn = x11.symbol(b"XFlush\0")?;
        let x_lookup_ks: XLookupKeysymFn = x11.symbol(b"XLookupKeysym\0")?;

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }
        let scr = x_screen(dpy);
        let root = x_root(dpy);
        let visual = x_visual(dpy, scr);
        let depth = x_depth(dpy, scr);
        let desktop = Rect::new(0, 0, x_dw(dpy, scr).max(1) as u32, x_dh(dpy, scr).max(1) as u32);

        // 4 thin 2px border strips strictly OUTSIDE `region` (100% click-through interior).
        let strips = [
            (region.x - BORDER_PX, region.y - BORDER_PX, region.w + (BORDER_PX * 2) as u32, BORDER_PX as u32),
            (region.x - BORDER_PX, region.y + region.h as i32, region.w + (BORDER_PX * 2) as u32, BORDER_PX as u32),
            (region.x - BORDER_PX, region.y, BORDER_PX as u32, region.h),
            (region.x + region.w as i32, region.y, BORDER_PX as u32, region.h),
        ];
        let mut strip_wins = [0 as c_ulong; 4];
        let mut border_attrs: XSetWindowAttributes = core::mem::zeroed();
        border_attrs.override_redirect = 1;
        border_attrs.background_pixel = 0x00EA_580C;
        for (i, &(sx, sy, sw, sh)) in strips.iter().enumerate() {
            let swin = x_create_win(
                dpy,
                root,
                sx,
                sy,
                sw,
                sh,
                0,
                depth,
                1,
                visual,
                CW_OVERRIDE_REDIRECT | CW_BACK_PIXEL,
                &mut border_attrs,
            );
            let _ = x_map_raised(dpy, swin);
            strip_wins[i] = swin;
        }

        let (bx, by) = rec_bar_position(region, desktop);
        let mut bar_attrs: XSetWindowAttributes = core::mem::zeroed();
        bar_attrs.override_redirect = 1;
        bar_attrs.event_mask =
            EXPOSURE_MASK | KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK;
        let bar_win = x_create_win(
            dpy,
            root,
            bx,
            by,
            REC_BAR_W,
            REC_BAR_H,
            0,
            depth,
            1,
            visual,
            CW_OVERRIDE_REDIRECT | CW_EVENT_MASK,
            &mut bar_attrs,
        );
        let gc = x_create_gc(dpy, bar_win, 0, ptr::null_mut());
        let _ = x_map_raised(dpy, bar_win);

        let mut bar_buf = vec![0xFF18_1A1Fu32; (REC_BAR_W as usize) * (REC_BAR_H as usize)];
        let mut needs_redraw = true;
        let mut dragging: Option<(i32, i32)> = None;
        let fd = x_fd(dpy);

        while session.phase != RecordPhase::Finalizing {
            if needs_redraw {
                render_rec_bar(&mut bar_buf, &session);
                let ximg = x_create_img(
                    dpy,
                    visual,
                    depth as c_uint,
                    ZPIXMAP,
                    0,
                    bar_buf.as_mut_ptr().cast::<c_char>(),
                    REC_BAR_W,
                    REC_BAR_H,
                    32,
                    (REC_BAR_W * 4) as c_int,
                );
                if !ximg.is_null() {
                    let _ = x_put_img(dpy, bar_win, gc, ximg, 0, 0, 0, 0, REC_BAR_W, REC_BAR_H);
                    (*ximg).data = ptr::null_mut();
                    if let Some(destroy) = (*ximg).f_destroy_image {
                        let _ = destroy(ximg);
                    }
                }
                let _ = x_flush(dpy);
                needs_redraw = false;
            }

            let timeout_ms = if session.phase == RecordPhase::Recording {
                session.frame_interval_ms() as c_int
            } else {
                -1
            };
            if x_pending(dpy) == 0 {
                let mut pfd = PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                };
                let _ = poll(&mut pfd, 1, timeout_ms);
            }

            let now = monotonic_micros();
            if session.tick(now) {
                if let Ok(frame) = capture_region(region) {
                    gif.push_frame_bgra(&frame.pixels, session.gif_delay_cs());
                }
                needs_redraw = true;
            }

            while x_pending(dpy) > 0 {
                let mut ev: XEvent = core::mem::zeroed();
                let _ = x_next_ev(dpy, &mut ev);
                match ev.ev_type {
                    EV_EXPOSE => needs_redraw = true,
                    EV_MOTION_NOTIFY => {
                        let m = ev.motion;
                        if let Some((ox, oy)) = dragging {
                            let _ = x_move_win(dpy, bar_win, m.x_root - ox, m.y_root - oy);
                            let _ = x_flush(dpy);
                        } else if session.handle_mouse_move(m.x, m.y) {
                            needs_redraw = true;
                        }
                    }
                    EV_BUTTON_PRESS => {
                        let b = ev.button;
                        if b.button == 1 {
                            match RecordSessionState::hit_test(b.x, b.y) {
                                RecBarHit::Drag => dragging = Some((b.x, b.y)),
                                RecBarHit::ToggleFormat => {
                                    session.toggle_format();
                                    needs_redraw = true;
                                }
                                RecBarHit::PauseResume => {
                                    session.toggle_pause(monotonic_micros());
                                    needs_redraw = true;
                                }
                                RecBarHit::Stop => {
                                    session.request_stop();
                                    break;
                                }
                            }
                        }
                    }
                    EV_BUTTON_RELEASE => dragging = None,
                    EV_KEY_PRESS => {
                        let mut k = ev.key;
                        if x_lookup_ks(&mut k, 0) == XK_ESCAPE {
                            session.request_stop();
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }

        if !gc.is_null() {
            let _ = x_free_gc(dpy, gc);
        }
        let _ = x_destroy_win(dpy, bar_win);
        for swin in strip_wins {
            if swin != 0 {
                let _ = x_destroy_win(dpy, swin);
            }
        }
        let _ = x_close(dpy);
    }

    if gif.frame_count() == 0 {
        return Ok(false);
    }
    let bytes = gif.finish();
    write_file_bytes(output_path, &bytes)?;
    Ok(true)
}

