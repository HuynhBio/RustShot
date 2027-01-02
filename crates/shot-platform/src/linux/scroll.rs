//! Linux Scrolling Screenshot Capture (X11/XWayland + Wayland PipeWire).
//!
//! Draws 4 thin 2px `#EA580C` click-through border strips strictly outside `region` plus
//! the `248×34` Floating Scroll Control Bar (`PX` height, `AUTO/MAN`, `SAVE`, `×`).
//! - On X11 (when `libXtst.so.6` is available): supports Auto-Scroll via `XTestFakeButtonEvent(5)`.
//! - On Wayland / without `libXtst`: starts in smooth Manual Scroll mode (`MAN`) where the user
//!   scrolls with mouse wheel / `PageDown` and RustShot stitches frames live via PipeWire / screencopy.

use alloc::vec;
use core::ffi::{c_char, c_int, c_long, c_short, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::scroll::{
    render_scroll_bar, scroll_bar_position, ScrollBarHit, ScrollBarState, ScrollStitcher,
    StitchOutcome, SCROLL_BAR_H, SCROLL_BAR_W,
};
use shot_core::{err, RawImage, Rect};

use super::dl::DynLib;
use super::io::monotonic_micros;
use super::record::{capture_record_frame, PipeWireFrameReader};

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
const XK_RETURN: c_ulong = 0xff0d;
const XK_SPACE: c_ulong = 0x0020;
const BORDER_PX: i32 = 2;
const SCROLL_STEP_US: u64 = 150_000;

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
    *mut c_void, c_ulong, c_int, c_int, c_uint, c_uint, c_uint, c_int, c_uint,
    *mut c_void, c_ulong, *mut XSetWindowAttributes,
) -> c_ulong;
type XMapRaisedFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XMoveWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int) -> c_int;
type XDestroyWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XCreateGCFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_ulong, *mut c_void) -> *mut c_void;
type XFreeGCFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type XCreateImageFn = unsafe extern "C" fn(
    *mut c_void, *mut c_void, c_uint, c_int, c_int, *mut c_char, c_uint, c_uint, c_int, c_int,
) -> *mut XImage;
type XPutImageFn = unsafe extern "C" fn(
    *mut c_void, c_ulong, *mut c_void, *mut XImage, c_int, c_int, c_int, c_int, c_uint, c_uint,
) -> c_int;
type XPendingFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XNextEventFn = unsafe extern "C" fn(*mut c_void, *mut XEvent) -> c_int;
type XFlushFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type XLookupKeysymFn = unsafe extern "C" fn(*mut XKeyEvent, c_int) -> c_ulong;
type XWarpPointerFn = unsafe extern "C" fn(
    *mut c_void, c_ulong, c_ulong, c_int, c_int, c_uint, c_uint, c_int, c_int,
) -> c_int;
type XTestFakeButtonEventFn = unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong) -> c_int;

/// Runs an interactive scrolling capture session on Linux and returns the stitched `RawImage`.
pub fn run_scroll_capture(
    region: Rect,
    canvas_size: (u32, u32),
) -> Result<Option<RawImage>, i32> {
    if region.w < 32 || region.h < 48 {
        return Err(err::ERR_INVALID_ARG);
    }
    let on_wayland = super::has_env(b"WAYLAND_DISPLAY\0");
    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;

    // Optional `libXtst.so.6` for X11 auto-scroll (`XTestFakeButtonEvent` button 5).
    let xtst = if !on_wayland {
        DynLib::open_any(&[b"libXtst.so.6\0", b"libXtst.so\0"]).ok()
    } else {
        None
    };

    // SAFETY: Standard libX11 window & event loop lifecycle; all resources freed before return.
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
        let x_warp: Option<XWarpPointerFn> = x11.symbol(b"XWarpPointer\0").ok();
        let xtest_btn: Option<XTestFakeButtonEventFn> = xtst
            .as_ref()
            .and_then(|lib| lib.symbol(b"XTestFakeButtonEvent\0").ok());

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }
        let scr = x_screen(dpy);
        let root = x_root(dpy);
        let visual = x_visual(dpy, scr);
        let depth = x_depth(dpy, scr);
        let desktop = Rect::new(0, 0, x_dw(dpy, scr).max(1) as u32, x_dh(dpy, scr).max(1) as u32);
        let canvas = Rect::new(
            0,
            0,
            if canvas_size.0 > 0 { canvas_size.0 } else { desktop.w },
            if canvas_size.1 > 0 { canvas_size.1 } else { desktop.h },
        );

        let ui_region = if canvas.w > 0 && canvas.h > 0 && (canvas.w != desktop.w || canvas.h != desktop.h) {
            Rect::new(
                ((region.x as i64) * (desktop.w as i64) / (canvas.w as i64)) as i32,
                ((region.y as i64) * (desktop.h as i64) / (canvas.h as i64)) as i32,
                (((region.w as u64) * (desktop.w as u64) / (canvas.w as u64)).max(2)) as u32,
                (((region.h as u64) * (desktop.h as u64) / (canvas.h as u64)).max(2)) as u32,
            )
        } else {
            region
        };

        let mut pw_reader = if on_wayland {
            PipeWireFrameReader::try_open(region, canvas)
        } else {
            None
        };

        // 4 thin 2px border strips strictly outside `ui_region`.
        let strips = [
            (ui_region.x - BORDER_PX, ui_region.y - BORDER_PX, ui_region.w + (BORDER_PX * 2) as u32, BORDER_PX as u32),
            (ui_region.x - BORDER_PX, ui_region.y + ui_region.h as i32, ui_region.w + (BORDER_PX * 2) as u32, BORDER_PX as u32),
            (ui_region.x - BORDER_PX, ui_region.y, BORDER_PX as u32, ui_region.h),
            (ui_region.x + ui_region.w as i32, ui_region.y, BORDER_PX as u32, ui_region.h),
        ];
        let mut strip_wins = [0 as c_ulong; 4];
        let mut border_attrs: XSetWindowAttributes = core::mem::zeroed();
        border_attrs.override_redirect = 1;
        border_attrs.background_pixel = 0x00EA_580C;
        for (i, &(sx, sy, sw, sh)) in strips.iter().enumerate() {
            let swin = x_create_win(
                dpy, root, sx, sy, sw, sh, 0, depth, 1, visual,
                CW_OVERRIDE_REDIRECT | CW_BACK_PIXEL, &mut border_attrs,
            );
            let _ = x_map_raised(dpy, swin);
            strip_wins[i] = swin;
        }

        let (bx, by) = scroll_bar_position(ui_region, desktop);
        let mut bar_attrs: XSetWindowAttributes = core::mem::zeroed();
        bar_attrs.override_redirect = 1;
        bar_attrs.event_mask =
            EXPOSURE_MASK | KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK;
        let bar_win = x_create_win(
            dpy, root, bx, by, SCROLL_BAR_W, SCROLL_BAR_H, 0, depth, 1, visual,
            CW_OVERRIDE_REDIRECT | CW_EVENT_MASK, &mut bar_attrs,
        );
        let gc = x_create_gc(dpy, bar_win, 0, ptr::null_mut());
        super::x11::apply_x11_rounded_shape(dpy, bar_win, SCROLL_BAR_W, SCROLL_BAR_H, 8);
        let _ = x_map_raised(dpy, bar_win);

        let can_auto = xtest_btn.is_some();
        let mut x11_cap: Option<super::x11::X11RegionCapturer> = if !on_wayland {
            super::x11::X11RegionCapturer::open(region).ok()
        } else {
            None
        };
        let mut frame_scratch: alloc::vec::Vec<u32> = alloc::vec::Vec::new();
        let mut stitcher = ScrollStitcher::new(region.w, region.h);
        if pw_reader.is_none() {
            if let Some(ref mut cap) = x11_cap {
                if cap.capture_into(&mut frame_scratch).is_ok() {
                    let _ = stitcher.push_frame(&frame_scratch);
                }
            } else if let Ok(first) = capture_record_frame(region, on_wayland) {
                let _ = stitcher.push_frame(&first.pixels);
            }
        }
        // Start in Manual mode so the user can scroll by hand immediately OR click AUTO (X11 XTest).
        let mut bar = ScrollBarState::new(false, stitcher.total_height().max(region.h));
        let mut bar_buf = vec![0xFF18_1A1Fu32; (SCROLL_BAR_W as usize) * (SCROLL_BAR_H as usize)];
        let mut needs_redraw = true;
        let mut dragging: Option<(i32, i32)> = None;
        let mut stale_ticks = 0u32;
        let mut auto_tick_div = 0u8;
        let mut last_step_us = monotonic_micros();
        let mut save_requested = false;
        let mut cancelled = false;
        let fd = x_fd(dpy);

        while !save_requested && !cancelled {
            if needs_redraw {
                render_scroll_bar(&mut bar_buf, &bar);
                let ximg = x_create_img(
                    dpy, visual, depth as c_uint, ZPIXMAP, 0,
                    bar_buf.as_mut_ptr().cast::<c_char>(),
                    SCROLL_BAR_W, SCROLL_BAR_H, 32, (SCROLL_BAR_W * 4) as c_int,
                );
                if !ximg.is_null() {
                    let _ = x_put_img(dpy, bar_win, gc, ximg, 0, 0, 0, 0, SCROLL_BAR_W, SCROLL_BAR_H);
                    (*ximg).data = ptr::null_mut();
                    if let Some(destroy) = (*ximg).f_destroy_image {
                        let _ = destroy(ximg);
                    }
                }
                let _ = x_flush(dpy);
                needs_redraw = false;
            }

            if x_pending(dpy) == 0 {
                let mut pfds = [
                    PollFd { fd, events: POLLIN, revents: 0 },
                    PollFd { fd: pw_reader.as_ref().map_or(-1, |pw| pw.stdout_fd), events: POLLIN, revents: 0 },
                ];
                let nfds: c_ulong = if pfds[1].fd >= 0 { 2 } else { 1 };
                let _ = poll(pfds.as_mut_ptr(), nfds, 120);
            }

            if let Some(ref mut pw) = pw_reader {
                pw.drain_latest();
                if pw.eof && !pw.has_frame {
                    pw_reader = None;
                }
            }

            let now = monotonic_micros();
            if now.saturating_sub(last_step_us) >= SCROLL_STEP_US {
                last_step_us = now;
                let fallback_frame: Option<RawImage>;
                let frame_slice: Option<&[u32]> = if let Some(ref pw) = pw_reader {
                    if pw.has_frame {
                        Some(&pw.latest)
                    } else {
                        None
                    }
                } else if let Some(ref mut cap) = x11_cap {
                    if cap.capture_into(&mut frame_scratch).is_ok() {
                        Some(&frame_scratch)
                    } else {
                        None
                    }
                } else {
                    fallback_frame = capture_record_frame(region, on_wayland).ok();
                    fallback_frame.as_ref().map(|f| &f.pixels[..])
                };
                if let Some(px) = frame_slice {
                    match stitcher.push_frame(px) {
                        StitchOutcome::Initial
                        | StitchOutcome::Appended(_)
                        | StitchOutcome::AppendedFallback(_) => {
                            stale_ticks = 0;
                            bar.total_height = stitcher.total_height();
                            bar.frames = stitcher.frame_count();
                            needs_redraw = true;
                        }
                        StitchOutcome::EndOfScroll => {
                            if bar.auto_scroll {
                                stale_ticks += 1;
                                if stale_ticks >= 4 {
                                    break;
                                }
                            }
                        }
                        StitchOutcome::MaxHeightReached => {
                            break;
                        }
                    }
                }
                if bar.auto_scroll {
                    auto_tick_div = auto_tick_div.wrapping_add(1);
                    if (auto_tick_div & 1) == 0 {
                        if let Some(fake_btn) = xtest_btn {
                            if let Some(warp) = x_warp {
                                let cx = ui_region.x + (ui_region.w as i32) / 2;
                                let cy = ui_region.y + (ui_region.h as i32) / 2;
                                let _ = warp(dpy, 0, root, 0, 0, 0, 0, cx, cy);
                            }
                            for _ in 0..3 {
                                let _ = fake_btn(dpy, 5, 1, 0);
                                let _ = fake_btn(dpy, 5, 0, 0);
                            }
                            let _ = x_flush(dpy);
                        }
                    }
                }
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
                        } else if bar.handle_mouse_move(m.x, m.y) {
                            needs_redraw = true;
                        }
                    }
                    EV_BUTTON_PRESS => {
                        let b = ev.button;
                        if b.button == 1 {
                            match ScrollBarState::hit_test(b.x, b.y) {
                                ScrollBarHit::Drag => dragging = Some((b.x, b.y)),
                                ScrollBarHit::SetAuto => {
                                    if can_auto && !bar.auto_scroll {
                                        bar.auto_scroll = true;
                                        stale_ticks = 0;
                                        auto_tick_div = 0;
                                        needs_redraw = true;
                                    }
                                }
                                ScrollBarHit::SetManual => {
                                    if bar.auto_scroll {
                                        bar.auto_scroll = false;
                                        stale_ticks = 0;
                                        needs_redraw = true;
                                    }
                                }
                                ScrollBarHit::Save => {
                                    save_requested = true;
                                    break;
                                }
                                ScrollBarHit::Cancel => {
                                    cancelled = true;
                                    break;
                                }
                            }
                        }
                    }
                    EV_BUTTON_RELEASE => dragging = None,
                    EV_KEY_PRESS => {
                        let mut k = ev.key;
                        let sym = x_lookup_ks(&mut k, 0);
                        if sym == XK_ESCAPE {
                            cancelled = true;
                            break;
                        } else if sym == XK_RETURN {
                            save_requested = true;
                            break;
                        } else if sym == XK_SPACE && can_auto {
                            bar.auto_scroll = !bar.auto_scroll;
                            stale_ticks = 0;
                            needs_redraw = true;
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
        drop(pw_reader);

        if cancelled || stitcher.frame_count() == 0 {
            Ok(None)
        } else {
            Ok(Some(stitcher.finish()))
        }
    }
}

