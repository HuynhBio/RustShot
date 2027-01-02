//! Borderless Floating Minimal Settings Bar on Linux X11 (`theme-setting.md`).
//!
//! - Uses `Override-Redirect` borderless X11 window via `dlopen("libX11.so.6")`.
//! - 100% Event-Driven (`poll()`, 0.0% idle CPU).
//! - Renders SDF vector bar via `shot-core::settings_bar` + FreeType text labels via `freetype.rs`.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_short, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::annotation::TextGlyphEntry;
use shot_core::raster::blend_pixel;
use shot_core::settings_bar::{
    render_settings_bar, BarVariant, SettingsBarState, SettingsHit, SettingsOutcome,
};
use shot_core::shortcuts::{
    collect_shortcut_labels, render_shortcuts_window, ShortcutDialogState, ShortcutHit,
    ShortcutOutcome,
};
use shot_core::{err, AppConfig, DefaultCaptureMode, FontFamily, Language};

use super::dl::DynLib;
use super::freetype::FreeTypeSession;

const POLLIN: c_short = 0x0001;
const ZPIXMAP: c_int = 2;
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

const SHIFT_MASK: c_uint = 1 << 0;
const CONTROL_MASK: c_uint = 1 << 2;
const MOD1_MASK: c_uint = 1 << 3;

const XK_ESCAPE: c_ulong = 0xff1b;
const XK_RETURN: c_ulong = 0xff0d;
const XK_LEFT: c_ulong = 0xff51;
const XK_RIGHT: c_ulong = 0xff53;
const XK_PRINT: c_ulong = 0xff61;
const XK_F1: c_ulong = 0xffbe;
const XK_F12: c_ulong = 0xffc9;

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
    fn fork() -> c_int;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn pipe(fds: *mut c_int) -> c_int;
    fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
    fn execlp(file: *const c_char, arg0: *const c_char, ...) -> c_int;
}

pub(super) fn pick_folder_linux(lang: Language) -> Option<String> {
    let mut fds = [0 as c_int; 2];
    // SAFETY: Standard POSIX pipe + fork + execlp("zenity").
    unsafe {
        if pipe(fds.as_mut_ptr()) != 0 {
            return None;
        }
        let pid = fork();
        if pid < 0 {
            let _ = close(fds[0]);
            let _ = close(fds[1]);
            return None;
        }
        if pid == 0 {
            let _ = close(fds[0]);
            let _ = dup2(fds[1], 1);
            let _ = close(fds[1]);
            let title = match lang {
                Language::Vi => b"--title=Chon thu muc luu anh mac dinh\0".as_ptr(),
                Language::En => b"--title=Select Default Save Folder\0".as_ptr(),
            };
            let cmd = b"zenity\0".as_ptr().cast::<c_char>();
            execlp(
                cmd,
                cmd,
                b"--file-selection\0".as_ptr().cast::<c_char>(),
                b"--directory\0".as_ptr().cast::<c_char>(),
                title.cast::<c_char>(),
                ptr::null::<c_char>(),
            );
            _exit(127);
        }
        let _ = close(fds[1]);
        let mut out = Vec::new();
        let mut buf = [0u8; 256];
        loop {
            let n = read(fds[0], buf.as_mut_ptr().cast::<c_void>(), buf.len());
            if n <= 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        let _ = close(fds[0]);
        let mut status: c_int = 0;
        let _ = waitpid(pid, &mut status, 0);
        if ((status >> 8) & 0xFF) != 0 {
            return None;
        }
        while matches!(out.last(), Some(b'\n' | b'\r')) {
            out.pop();
        }
        let s = String::from_utf8(out).ok()?;
        if s.is_empty() { None } else { Some(s) }
    }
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
type XGrabKeyboardFn =
    unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int, c_int, c_ulong) -> c_int;
type XUngrabKeyboardFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;

fn keysym_to_name(sym: c_ulong) -> Option<&'static str> {
    match sym {
        XK_PRINT => Some("PrintScreen"),
        0x20 => Some("Space"),
        0xff09 => Some("Tab"),
        0xff63 => Some("Insert"),
        0xffff => Some("Delete"),
        0xff50 => Some("Home"),
        0xff57 => Some("End"),
        0xff55 => Some("PgUp"),
        0xff56 => Some("PgDn"),
        0xff52 => Some("Up"),
        0xff54 => Some("Down"),
        0xff51 => Some("Left"),
        0xff53 => Some("Right"),
        s if (XK_F1..=XK_F12).contains(&s) => {
            const FKEYS: [&str; 12] = [
                "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
            ];
            Some(FKEYS[(s - XK_F1) as usize])
        }
        0x30..=0x39 => {
            const DIGS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
            Some(DIGS[(sym - 0x30) as usize])
        }
        0x41..=0x5a => {
            const CHARS: [&str; 26] = [
                "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
                "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
            ];
            Some(CHARS[(sym - 0x41) as usize])
        }
        0x61..=0x7a => {
            const CHARS: [&str; 26] = [
                "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
                "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
            ];
            Some(CHARS[(sym - 0x61) as usize])
        }
        _ => None,
    }
}

pub(super) fn composite_labels_freetype(
    buf: &mut [u32],
    w: u32,
    h: u32,
    cfg: &AppConfig,
    bar: &SettingsBarState,
) {
    let Some(mut ft) = FreeTypeSession::open() else {
        return;
    };
    let labels = bar.text_labels(cfg, 1.0);
    for lbl in labels {
        if lbl.text.is_empty() {
            continue;
        }
        let mut entry = TextGlyphEntry {
            text: String::from(lbl.text),
            font_size: 13,
            font_family: FontFamily::Sans,
            bold: lbl.bold,
            italic: false,
            angle_mdeg: 0,
            centered: false,
            parent_idx: None,
            caption_pos: shot_core::TextPosition::Top,
            caption_offset: (0, 0),
            width: 0,
            height: 0,
            alpha: alloc::boxed::Box::new([]),
        };
        ft.rasterize_entry(&mut entry);
        if entry.width == 0 || entry.height == 0 {
            continue;
        }
        let ox = if lbl.centered {
            lbl.rect.x + ((lbl.rect.w as i32) - (entry.width as i32)) / 2
        } else {
            lbl.rect.x
        };
        let oy = lbl.rect.y + ((lbl.rect.h as i32) - (entry.height as i32)) / 2;
        let max_x = (lbl.rect.x + lbl.rect.w as i32).min(w as i32);
        let max_y = (lbl.rect.y + lbl.rect.h as i32).min(h as i32);
        let rgb = lbl.color & 0x00FF_FFFF;

        for gy in 0..entry.height {
            let py = oy + gy as i32;
            if py < lbl.rect.y || py < 0 || py >= max_y {
                continue;
            }
            for gx in 0..entry.width {
                let px = ox + gx as i32;
                if px < lbl.rect.x || px < 0 || px >= max_x {
                    continue;
                }
                let a = entry.alpha[(gy as usize) * (entry.width as usize) + (gx as usize)] as u32;
                if a > 0 {
                    let idx = (py as usize) * (w as usize) + (px as usize);
                    buf[idx] = blend_pixel(buf[idx], (a << 24) | rgb);
                }
            }
        }
    }
}

/// Opens the borderless Floating Minimal Settings Bar on Linux X11; returns `Ok(true)` if saved.
pub fn run_settings_dialog(cfg: &mut AppConfig) -> Result<bool, i32> {
    run_bar_dialog(cfg, BarVariant::FullSettings)
}

/// Opens the ultra-compact 3-group Mode Picker Bar (`theme-gui.md`) on Linux X11.
pub fn run_mode_picker(cfg: &mut AppConfig) -> Result<Option<DefaultCaptureMode>, i32> {
    let ok = run_bar_dialog(cfg, BarVariant::CompactMode)?;
    Ok(if ok { Some(cfg.default_mode) } else { None })
}

fn run_bar_dialog(cfg: &mut AppConfig, variant: BarVariant) -> Result<bool, i32> {
    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;

    // SAFETY: Standard libX11 borderless window lifecycle; all resources freed before return.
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
        let x_grab_kb: XGrabKeyboardFn = x11.symbol(b"XGrabKeyboard\0")?;
        let x_ungrab_kb: XUngrabKeyboardFn = x11.symbol(b"XUngrabKeyboard\0")?;

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }
        let scr = x_screen(dpy);
        let root = x_root(dpy);
        let visual = x_visual(dpy, scr);
        let depth = x_depth(dpy, scr);
        let (w, h) = SettingsBarState::physical_size_for(variant, 1.0);
        let mut win_x = (x_dw(dpy, scr) - w as i32).max(0) / 2;
        let mut win_y = (x_dh(dpy, scr) - h as i32).max(0) / 2;

        let mut attrs: XSetWindowAttributes = core::mem::zeroed();
        attrs.override_redirect = 1;
        attrs.event_mask =
            EXPOSURE_MASK | KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK;

        let win = x_create_win(
            dpy,
            root,
            win_x,
            win_y,
            w,
            h,
            0,
            depth,
            1, // InputOutput
            visual,
            CW_OVERRIDE_REDIRECT | CW_EVENT_MASK,
            &mut attrs,
        );
        let gc = x_create_gc(dpy, win, 0, ptr::null_mut());
        super::x11::apply_x11_rounded_shape(dpy, win, w, h, 12);
        let _ = x_map_raised(dpy, win);
        let _ = x_grab_kb(dpy, win, 1, 1, 1, 0);

        let mut bar = SettingsBarState::for_variant(variant);
        let mut buf = vec![0xFF18_1A1Fu32; (w as usize) * (h as usize)];
        let mut needs_redraw = true;
        let mut dragging: Option<(i32, i32)> = None;
        let mut saved = false;
        let mut running = true;
        let fd = x_fd(dpy);

        while running {
            if needs_redraw {
                render_settings_bar(&mut buf, w, h, cfg, &bar, 1.0);
                composite_labels_freetype(&mut buf, w, h, cfg, &bar);
                let ximg = x_create_img(
                    dpy,
                    visual,
                    depth as c_uint,
                    ZPIXMAP,
                    0,
                    buf.as_mut_ptr().cast::<c_char>(),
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
                needs_redraw = false;
            }

            if x_pending(dpy) == 0 {
                let mut pfd = PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                };
                let _ = poll(&mut pfd, 1, -1);
            }

            while x_pending(dpy) > 0 {
                let mut ev: XEvent = core::mem::zeroed();
                let _ = x_next_ev(dpy, &mut ev);
                match ev.ev_type {
                    EV_EXPOSE => needs_redraw = true,
                    EV_MOTION_NOTIFY => {
                        let m = ev.motion;
                        if let Some((ox, oy)) = dragging {
                            win_x = m.x_root - ox;
                            win_y = m.y_root - oy;
                            let _ = x_move_win(dpy, win, win_x, win_y);
                            let _ = x_flush(dpy);
                        } else if bar.handle_mouse_move(m.x, m.y, 1.0) {
                            needs_redraw = true;
                        }
                    }
                    EV_BUTTON_PRESS => {
                        let b = ev.button;
                        if b.button == 1 {
                            if SettingsBarState::hit_test_for(bar.variant, b.x, b.y, 1.0)
                                == SettingsHit::Drag
                            {
                                dragging = Some((b.x, b.y));
                            } else {
                                match bar.handle_click(cfg, b.x, b.y, 1.0) {
                                    Some(SettingsOutcome::Save) => {
                                        saved = true;
                                        running = false;
                                        break;
                                    }
                                    Some(SettingsOutcome::Cancel) => {
                                        saved = false;
                                        running = false;
                                        break;
                                    }
                                    Some(SettingsOutcome::PickSaveDir) => {
                                        let _ = x_ungrab_kb(dpy, 0);
                                        if let Some(dir) = pick_folder_linux(cfg.language) {
                                            cfg.save_dir = dir;
                                        }
                                        let _ = x_grab_kb(dpy, win, 1, 1, 1, 0);
                                        needs_redraw = true;
                                    }
                                    Some(SettingsOutcome::OpenShortcuts) => {
                                        let _ = x_ungrab_kb(dpy, 0);
                                        let _ = run_shortcuts_dialog(cfg);
                                        let _ = x_grab_kb(dpy, win, 1, 1, 1, 0);
                                        needs_redraw = true;
                                    }
                                    None => needs_redraw = true,
                                }
                            }
                        }
                    }
                    EV_BUTTON_RELEASE => {
                        dragging = None;
                    }
                    EV_KEY_PRESS => {
                        let mut k = ev.key;
                        let sym = x_lookup_ks(&mut k, 0);
                        if sym == XK_ESCAPE {
                            if bar.handle_escape() == Some(SettingsOutcome::Cancel) {
                                saved = false;
                                running = false;
                                break;
                            }
                            needs_redraw = true;
                        } else if bar.listening.is_some() {
                            if let Some(name) = keysym_to_name(sym) {
                                let ctrl = (k.state & CONTROL_MASK) != 0;
                                let alt = (k.state & MOD1_MASK) != 0;
                                let shift = (k.state & SHIFT_MASK) != 0;
                                let combo = SettingsBarState::format_hotkey(ctrl, alt, shift, name);
                                if bar.record_hotkey(cfg, &combo) {
                                    needs_redraw = true;
                                }
                            }
                        } else if sym == XK_RETURN {
                            if bar.handle_enter() == Some(SettingsOutcome::Save) {
                                saved = true;
                                running = false;
                                break;
                            }
                        } else if sym == XK_LEFT {
                            bar.step_mode(cfg, -1);
                            needs_redraw = true;
                        } else if sym == XK_RIGHT {
                            bar.step_mode(cfg, 1);
                            needs_redraw = true;
                        } else if (0x31..=0x33).contains(&sym)
                            && bar.select_mode_digit(cfg, (sym - 0x30) as u8)
                        {
                            needs_redraw = true;
                        }
                    }
                    _ => {}
                }
            }
        }

        let _ = x_ungrab_kb(dpy, 0);
        if !gc.is_null() {
            let _ = x_free_gc(dpy, gc);
        }
        let _ = x_destroy_win(dpy, win);
        let _ = x_close(dpy);
        Ok(saved)
    }
}

/// Opens the borderless Keyboard Shortcuts configuration window (`RustShot shortcut`) on Linux X11/XWayland.
pub fn run_shortcuts_dialog(cfg: &mut AppConfig) -> Result<bool, i32> {
    cfg.sync_shortcuts_from_hotkeys();
    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;

    // SAFETY: Standard libX11 window & poll() event loop; all resources freed before return.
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
        let x_grab_kb: XGrabKeyboardFn = x11.symbol(b"XGrabKeyboard\0")?;
        let x_ungrab_kb: XUngrabKeyboardFn = x11.symbol(b"XUngrabKeyboard\0")?;
        let x_lookup_ks: XLookupKeysymFn = x11.symbol(b"XLookupKeysym\0")?;

        let dpy = x_open(ptr::null());
        if dpy.is_null() {
            return Err(err::ERR_NO_DISPLAY);
        }
        let scr = x_screen(dpy);
        let root = x_root(dpy);
        let visual = x_visual(dpy, scr);
        let depth = x_depth(dpy, scr);
        let (w, h) = ShortcutDialogState::physical_size(1.0);
        let sx = (x_dw(dpy, scr) - w as c_int).max(0) / 2;
        let sy = (x_dh(dpy, scr) - h as c_int).max(0) / 2;

        let mut attrs: XSetWindowAttributes = core::mem::zeroed();
        attrs.override_redirect = 1;
        attrs.event_mask =
            EXPOSURE_MASK | KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK;

        let win = x_create_win(
            dpy,
            root,
            sx,
            sy,
            w,
            h,
            0,
            depth,
            1,
            visual,
            CW_OVERRIDE_REDIRECT | CW_EVENT_MASK,
            &mut attrs,
        );
        let gc = x_create_gc(dpy, win, 0, ptr::null_mut());
        super::x11::apply_x11_rounded_shape(dpy, win, w, h, 12);
        let _ = x_map_raised(dpy, win);
        let _ = x_grab_kb(dpy, win, 1, 1, 1, 0);

        let mut st = ShortcutDialogState::new();
        let mut buf = vec![0xFF18_1A1Fu32; (w as usize) * (h as usize)];
        let mut needs_redraw = true;
        let mut running = true;
        let mut saved = false;
        let mut dragging: Option<(i32, i32)> = None;
        let fd = x_fd(dpy);

        while running {
            if needs_redraw {
                render_shortcuts_window(&mut buf, w, h, &st, 1.0);
                let labels = collect_shortcut_labels(cfg, &st, 1.0);
                if let Some(mut ft) = FreeTypeSession::open() {
                for lbl in &labels {
                    let mut entry = TextGlyphEntry {
                        text: String::from(lbl.text),
                        font_size: 13,
                        font_family: FontFamily::Sans,
                        bold: lbl.bold,
                        italic: false,
                        angle_mdeg: 0,
                        centered: false,
                        parent_idx: None,
                        caption_pos: shot_core::TextPosition::Top,
                        caption_offset: (0, 0),
                        width: 0,
                        height: 0,
                        alpha: alloc::boxed::Box::new([]),
                    };
                    ft.rasterize_entry(&mut entry);
                    if entry.width > 0 && entry.height > 0 {
                        let gx0 = if lbl.centered {
                            lbl.rect.x + ((lbl.rect.w as i32) - (entry.width as i32)) / 2
                        } else {
                            lbl.rect.x
                        };
                        let gy0 = lbl.rect.y + ((lbl.rect.h as i32) - (entry.height as i32)) / 2;
                        let rgb = lbl.color & 0x00FF_FFFF;
                        let gw = entry.width as usize;
                        for row in 0..entry.height as i32 {
                            let py = gy0 + row;
                            if py < 0 || py >= h as i32 { continue; }
                            let dst_row = (py as usize) * (w as usize);
                            let src_row = (row as usize) * gw;
                            for col in 0..entry.width as i32 {
                                let px = gx0 + col;
                                if px < lbl.rect.x || px >= lbl.rect.x + lbl.rect.w as i32 || px < 0 || px >= w as i32 {
                                    continue;
                                }
                                let a = entry.alpha[src_row + col as usize] as u32;
                                if a > 0 {
                                    buf[dst_row + px as usize] =
                                        blend_pixel(buf[dst_row + px as usize], (a << 24) | rgb);
                                }
                            }
                        }
                    }
                }
                }
                let ximg = x_create_img(
                    dpy,
                    visual,
                    depth as c_uint,
                    ZPIXMAP,
                    0,
                    buf.as_mut_ptr().cast::<c_char>(),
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
                needs_redraw = false;
            }

            if x_pending(dpy) == 0 {
                let mut pfd = PollFd { fd, events: POLLIN, revents: 0 };
                if poll(&mut pfd, 1, -1) < 0 {
                    break;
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
                            let _ = x_move_win(dpy, win, m.x_root - ox, m.y_root - oy);
                            let _ = x_flush(dpy);
                        } else if st.handle_mouse_move(m.x, m.y, 1.0) {
                            needs_redraw = true;
                        }
                    }
                    EV_BUTTON_PRESS => {
                        let b = ev.button;
                        if b.button == 1 {
                            if ShortcutDialogState::hit_test(b.x, b.y, 1.0) == ShortcutHit::Drag {
                                dragging = Some((b.x, b.y));
                                if st.listening.take().is_some() {
                                    needs_redraw = true;
                                }
                            } else {
                                match st.handle_click(b.x, b.y, 1.0, cfg) {
                                    Some(ShortcutOutcome::Save) => {
                                        saved = true;
                                        running = false;
                                        break;
                                    }
                                    Some(ShortcutOutcome::Cancel) => {
                                        saved = false;
                                        running = false;
                                        break;
                                    }
                                    None => needs_redraw = true,
                                }
                            }
                        }
                    }
                    EV_BUTTON_RELEASE => dragging = None,
                    EV_KEY_PRESS => {
                        let mut k = ev.key;
                        let sym = x_lookup_ks(&mut k, 0);
                        if sym == XK_ESCAPE {
                            if st.listening.take().is_some() {
                                needs_redraw = true;
                            } else {
                                saved = false;
                                running = false;
                                break;
                            }
                        } else if st.listening.is_some() {
                            if let Some(name) = keysym_to_name(sym) {
                                let ctrl = (k.state & CONTROL_MASK) != 0;
                                let alt = (k.state & MOD1_MASK) != 0;
                                let shift = (k.state & SHIFT_MASK) != 0;
                                if st.assign_key(cfg, ctrl, alt, shift, name) {
                                    needs_redraw = true;
                                }
                            }
                        } else if sym == XK_RETURN {
                            cfg.sync_hotkeys_from_shortcuts();
                            saved = true;
                            running = false;
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }

        let _ = x_ungrab_kb(dpy, 0);
        if !gc.is_null() {
            let _ = x_free_gc(dpy, gc);
        }
        let _ = x_destroy_win(dpy, win);
        let _ = x_close(dpy);
        Ok(saved)
    }
}
