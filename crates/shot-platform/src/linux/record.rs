//! Linux X11 Click-Through Recording Frame + Floating Mini Control Bar + Built-in GIF Recorder.
//!
//! Milestone 1A:
//! - Draws 4 thin 2px `#EA580C` border windows strictly OUTSIDE `region` so the interior is
//!   100% click-through and the border never appears in the recorded GIF.
//! - Renders the `212×34` Mini Control Bar outside the capture bounds with `poll()` frame pacing.

use alloc::string::String;
use alloc::vec;
use core::ffi::{c_char, c_int, c_long, c_short, c_uint, c_ulong, c_void};
use core::ptr;

use shot_core::fmt_ascii::format_u64;
use shot_core::gif::GifEncoder;
use shot_core::mouse_fx::{
    render_mouse_effects_on_frame, synthesize_click_wav_48k, MouseFxRuntime, MOUSE_BTN_LEFT,
    MOUSE_BTN_MIDDLE, MOUSE_BTN_RIGHT,
};
use shot_core::rec_ui::{
    align_even_rect, mix_pcm_i16_stereo, rec_bar_position, render_rec_bar, RecBarHit,
    RecordFormat, RecordInitOptions, RecordPhase, RecordSessionState, REC_BAR_H, REC_BAR_MAX_H,
    REC_BAR_W,
};
use shot_core::{err, CursorKind, KeyCode, Modifiers, RawImage, Rect};

use super::dl::DynLib;
use super::io::{monotonic_micros, write_file_bytes};
use super::portal::ScreenCastSession;
use super::wayland;
use super::x11::{capture_region, X11RegionCapturer};

const POLLIN: c_short = 0x0001;
const ZPIXMAP: c_int = 2;
const CW_BACK_PIXEL: c_ulong = 1 << 1;
const CW_BORDER_PIXEL: c_ulong = 1 << 3;
const CW_OVERRIDE_REDIRECT: c_ulong = 1 << 9;
const CW_EVENT_MASK: c_ulong = 1 << 11;
const CW_COLORMAP: c_ulong = 1 << 13;

#[repr(C)]
struct XVisualInfo {
    visual: *mut c_void,
    visualid: c_ulong,
    screen: c_int,
    depth: c_int,
    class: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
    colormap_size: c_int,
    bits_per_rgb: c_int,
}

#[repr(C)]
struct XRect16 {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
}

type XMatchVisualInfoFn =
    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, *mut XVisualInfo) -> c_int;
type XCreateColormapFn = unsafe extern "C" fn(*mut c_void, c_ulong, *mut c_void, c_int) -> c_ulong;
type XFreeColormapFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XInternAtomFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_ulong;
type XGetSelectionOwnerFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_ulong;
type XCreateFontCursorFn = unsafe extern "C" fn(*mut c_void, c_uint) -> c_ulong;
type XFreeCursorFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XDefineCursorFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_ulong) -> c_int;

#[inline]
fn x11_cursor_glyph_for_kind(kind: CursorKind) -> c_uint {
    match kind {
        CursorKind::Arrow => 68,       // XC_left_ptr
        CursorKind::Crosshair => 34,   // XC_crosshair
        CursorKind::IBeam => 152,      // XC_xterm
        CursorKind::Hand => 60,        // XC_hand2
        CursorKind::Move => 52,        // XC_fleur
        CursorKind::SizeNwSe => 134,   // XC_top_left_corner
        CursorKind::SizeNeSw => 136,   // XC_top_right_corner
        CursorKind::SizeNs => 116,     // XC_sb_v_double_arrow
        CursorKind::SizeEw => 108,     // XC_sb_h_double_arrow
        CursorKind::Pencil => 86,      // XC_pencil
        CursorKind::Highlighter => 124, // XC_spraycan
        CursorKind::Eraser => 24,      // XC_circle
    }
}

type XShapeCombineRectsFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    c_int,
    c_int,
    c_int,
    *const XRect16,
    c_int,
    c_int,
    c_int,
);

/// 32-bit ARGB composited live overlay window on X11 for real-time on-screen Drawing & Mouse FX.
///
/// Uses `XShapeCombineRectangles(ShapeInput)` to toggle seamlessly between 100% click-through
/// (normal recording with live Mouse FX / existing annotations visible) and interactive input
/// capture (while Live Draw mode is active).
struct X11LiveOverlay {
    _xext: DynLib,
    win: c_ulong,
    cmap: c_ulong,
    gc: *mut c_void,
    visual: *mut c_void,
    w: u32,
    h: u32,
    mapped: bool,
    interactive: bool,
    buf: alloc::vec::Vec<u32>,
    shape_combine: XShapeCombineRectsFn,
    free_cmap: XFreeColormapFn,
}

impl X11LiveOverlay {
    unsafe fn try_create(
        x11: &DynLib,
        dpy: *mut c_void,
        screen: c_int,
        root: c_ulong,
        ui_region: Rect,
        x_create_win: XCreateWindowFn,
        x_create_gc: XCreateGCFn,
    ) -> Option<Self> {
        // Only enable 32-bit ARGB overlay when an X11 compositor (`_NET_WM_CM_S0`) is active.
        let intern: XInternAtomFn = x11.symbol(b"XInternAtom\0").ok()?;
        let get_owner: XGetSelectionOwnerFn = x11.symbol(b"XGetSelectionOwner\0").ok()?;
        let cm_atom = intern(dpy, b"_NET_WM_CM_S0\0".as_ptr().cast::<c_char>(), 1);
        if cm_atom == 0 || get_owner(dpy, cm_atom) == 0 {
            return None;
        }
        let match_vis: XMatchVisualInfoFn = x11.symbol(b"XMatchVisualInfo\0").ok()?;
        let create_cmap: XCreateColormapFn = x11.symbol(b"XCreateColormap\0").ok()?;
        let free_cmap: XFreeColormapFn = x11.symbol(b"XFreeColormap\0").ok()?;
        let xext = DynLib::open_any(&[b"libXext.so.6\0", b"libXext.so\0"]).ok()?;
        let shape_combine: XShapeCombineRectsFn =
            xext.symbol(b"XShapeCombineRectangles\0").ok()?;

        let mut vinfo: XVisualInfo = core::mem::zeroed();
        // TrueColor = 4, depth = 32
        if match_vis(dpy, screen, 32, 4, &mut vinfo) == 0 || vinfo.visual.is_null() {
            return None;
        }
        let cmap = create_cmap(dpy, root, vinfo.visual, 0);
        if cmap == 0 {
            return None;
        }

        let mut attrs: XSetWindowAttributes = core::mem::zeroed();
        attrs.background_pixel = 0;
        attrs.border_pixel = 0;
        attrs.colormap = cmap;
        attrs.override_redirect = 1;
        attrs.event_mask =
            KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK;
        let win = x_create_win(
            dpy,
            root,
            ui_region.x,
            ui_region.y,
            ui_region.w,
            ui_region.h,
            0,
            32,
            1, // InputOutput
            vinfo.visual,
            CW_BACK_PIXEL | CW_BORDER_PIXEL | CW_OVERRIDE_REDIRECT | CW_EVENT_MASK | CW_COLORMAP,
            &mut attrs,
        );
        if win == 0 {
            let _ = free_cmap(dpy, cmap);
            return None;
        }
        let gc = x_create_gc(dpy, win, 0, ptr::null_mut());
        // Start click-through (`ShapeInput = 2`, 0 rectangles, `ShapeSet = 0`).
        shape_combine(dpy, win, 2, 0, 0, ptr::null(), 0, 0, 0);

        Some(Self {
            _xext: xext,
            win,
            cmap,
            gc,
            visual: vinfo.visual,
            w: ui_region.w,
            h: ui_region.h,
            mapped: false,
            interactive: false,
            buf: alloc::vec![0u32; (ui_region.w as usize).saturating_mul(ui_region.h as usize)],
            shape_combine,
            free_cmap,
        })
    }

    unsafe fn set_interactive(&mut self, dpy: *mut c_void, interactive: bool) {
        if self.interactive == interactive {
            return;
        }
        self.interactive = interactive;
        if interactive {
            let r = XRect16 {
                x: 0,
                y: 0,
                width: self.w.min(u16::MAX as u32) as u16,
                height: self.h.min(u16::MAX as u32) as u16,
            };
            (self.shape_combine)(dpy, self.win, 2, 0, 0, &r, 1, 0, 0);
        } else {
            (self.shape_combine)(dpy, self.win, 2, 0, 0, ptr::null(), 0, 0, 0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn present(
        &mut self,
        dpy: *mut c_void,
        x_create_img: XCreateImageFn,
        x_put_img: XPutImageFn,
        session: &RecordSessionState,
        fx_rt: &mut MouseFxRuntime,
        ui_region: Rect,
        now_us: u64,
        bg_snap: Option<&[u32]>,
    ) {
        let len = (self.w as usize).saturating_mul(self.h as usize);
        if self.buf.len() < len {
            self.buf.resize(len, 0);
        }
        self.buf[..len].fill(0);

        if !session.live_draw.store.is_empty() || session.live_draw.popup_color_pos.is_some() {
            if let Some(bg) = bg_snap.filter(|b| b.len() == len) {
                session
                    .live_draw
                    .render_preview_on_overlay_with_bg(&mut self.buf[..len], self.w, self.h, Some(bg));
            } else {
                session
                    .live_draw
                    .render_preview_on_argb_overlay(&mut self.buf[..len], self.w, self.h);
            }
        }
        if session.mouse_fx.any_enabled() {
            let mut ovl_fx = session.mouse_fx;
            // Magnifier requires opaque background pixels; render it directly on captured video frames.
            ovl_fx.magnifier = false;
            // Active drawing tools override Large Cursor FX; Select has lower priority than FX.
            ovl_fx.large_cursor = session.effective_large_cursor();
            render_mouse_effects_on_frame(
                &mut self.buf[..len],
                self.w,
                self.h,
                ui_region.x,
                ui_region.y,
                &ovl_fx,
                fx_rt,
                now_us,
                true,
            );
        }

        // Convert straight ARGB32 to premultiplied ARGB32 required by X11 32-bit compositors.
        for px in &mut self.buf[..len] {
            let p = *px;
            let a = p >> 24;
            if a == 0 {
                *px = 0;
            } else if a < 255 {
                let r = (((p >> 16) & 0xFF) * a + 127) / 255;
                let g = (((p >> 8) & 0xFF) * a + 127) / 255;
                let b = ((p & 0xFF) * a + 127) / 255;
                *px = (a << 24) | (r << 16) | (g << 8) | b;
            }
        }

        let ximg = x_create_img(
            dpy,
            self.visual,
            32,
            ZPIXMAP,
            0,
            self.buf.as_mut_ptr().cast::<c_char>(),
            self.w,
            self.h,
            32,
            (self.w * 4) as c_int,
        );
        if !ximg.is_null() {
            let _ = x_put_img(dpy, self.win, self.gc, ximg, 0, 0, 0, 0, self.w, self.h);
            (*ximg).data = ptr::null_mut();
            if let Some(destroy) = (*ximg).f_destroy_image {
                let _ = destroy(ximg);
            }
        }
    }

    unsafe fn destroy(
        &mut self,
        dpy: *mut c_void,
        x_free_gc: XFreeGCFn,
        x_destroy_win: XDestroyWindowFn,
    ) {
        if !self.gc.is_null() {
            let _ = x_free_gc(dpy, self.gc);
            self.gc = ptr::null_mut();
        }
        if self.win != 0 {
            let _ = x_destroy_win(dpy, self.win);
            self.win = 0;
        }
        if self.cmap != 0 {
            let _ = (self.free_cmap)(dpy, self.cmap);
            self.cmap = 0;
        }
    }
}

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
const SIGPIPE: c_int = 13;
const SIGTERM: c_int = 15;
const SIG_DFL: usize = 0;
const SIG_IGN: usize = 1;
const F_SETFD: c_int = 2;
const F_GETFL: c_int = 3;
const F_SETFL: c_int = 4;
const F_SETPIPE_SZ: c_int = 1031;
const O_NONBLOCK: c_int = 0x800;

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

const EINTR: c_int = 4;
const EAGAIN: c_int = 11;
const POLLOUT: c_short = 0x0004;
const POLLERR: c_short = 0x0008;
const POLLHUP: c_short = 0x0010;

extern "C" {
    fn __errno_location() -> *mut c_int;
    fn getenv(name: *const c_char) -> *const c_char;
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    fn fork() -> c_int;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn kill(pid: c_int, sig: c_int) -> c_int;
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    fn pipe(fds: *mut c_int) -> c_int;
    fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn _exit(status: c_int) -> !;
    fn execvp(file: *const c_char, argv: *const *const c_char) -> c_int;
    fn signal(sig: c_int, handler: usize) -> usize;
}

/// Zero-flash Wayland PipeWire frame reader (`Muffin/Mutter ScreenCast` + `gst-launch-1.0 pipewiresrc`).
pub(super) struct PipeWireFrameReader {
    _session: ScreenCastSession,
    pid: c_int,
    pub(super) stdout_fd: c_int,
    frame_bytes: usize,
    acc: alloc::vec::Vec<u8>,
    pub(super) latest: alloc::vec::Vec<u32>,
    pub(super) has_frame: bool,
    pub(super) eof: bool,
}

impl PipeWireFrameReader {
    pub(super) fn try_open(region: Rect, canvas: Rect) -> Option<Self> {
        let session = ScreenCastSession::open_area(region).ok()?;
        let area_cropped = session.area_cropped;

        // Build all argument strings and `argv` BEFORE `fork()` so the forked child performs
        // strictly async-signal-safe syscalls (zero heap allocations after `fork()`).
        let mut nb = [0u8; 20];
        let mut path_arg = String::from("path=");
        if let Ok(s) = core::str::from_utf8(format_u64(session.node_id as u64, &mut nb)) {
            path_arg.push_str(s);
        }
        path_arg.push('\0');

        // Normalize the full monitor stream to exact `canvas` dimensions BEFORE `videocrop`
        // so HiDPI logical/physical scaling mismatches (e.g. KDE Plasma 6 Wayland) never
        // shift or stretch the cropped region!
        let canvas_w = canvas.w.max((region.x.max(0) as u32) + region.w);
        let canvas_h = canvas.h.max((region.y.max(0) as u32) + region.h);

        let mut full_caps = String::from("video/x-raw,format=BGRA,width=");
        if let Ok(s) = core::str::from_utf8(format_u64(canvas_w as u64, &mut nb)) {
            full_caps.push_str(s);
        }
        full_caps.push_str(",height=");
        if let Ok(s) = core::str::from_utf8(format_u64(canvas_h as u64, &mut nb)) {
            full_caps.push_str(s);
        }
        full_caps.push('\0');

        let mut out_caps = String::from("video/x-raw,format=BGRA,width=");
        if let Ok(s) = core::str::from_utf8(format_u64(region.w as u64, &mut nb)) {
            out_caps.push_str(s);
        }
        out_caps.push_str(",height=");
        if let Ok(s) = core::str::from_utf8(format_u64(region.h as u64, &mut nb)) {
            out_caps.push_str(s);
        }
        out_caps.push('\0');

        let left = region.x.max(0) as u64;
        let top = region.y.max(0) as u64;
        let right = (canvas_w as i32 - region.x - region.w as i32).max(0) as u64;
        let bottom = (canvas_h as i32 - region.y - region.h as i32).max(0) as u64;

        let mut l_arg = String::from("left=");
        if let Ok(s) = core::str::from_utf8(format_u64(left, &mut nb)) { l_arg.push_str(s); }
        l_arg.push('\0');
        let mut t_arg = String::from("top=");
        if let Ok(s) = core::str::from_utf8(format_u64(top, &mut nb)) { t_arg.push_str(s); }
        t_arg.push('\0');
        let mut r_arg = String::from("right=");
        if let Ok(s) = core::str::from_utf8(format_u64(right, &mut nb)) { r_arg.push_str(s); }
        r_arg.push('\0');
        let mut b_arg = String::from("bottom=");
        if let Ok(s) = core::str::from_utf8(format_u64(bottom, &mut nb)) { b_arg.push_str(s); }
        b_arg.push('\0');

        let mut fd_arg = String::from("fd=");
        if session.pw_fd >= 0 {
            if let Ok(s) = core::str::from_utf8(format_u64(session.pw_fd as u64, &mut nb)) {
                fd_arg.push_str(s);
            }
            fd_arg.push('\0');
        }

        let mut argv: alloc::vec::Vec<*const c_char> = alloc::vec::Vec::with_capacity(36);
        let mut push = |s: &[u8]| argv.push(s.as_ptr().cast::<c_char>());
        push(b"gst-launch-1.0\0");
        push(b"-q\0");
        push(b"pipewiresrc\0");
        if session.pw_fd >= 0 {
            push(fd_arg.as_bytes());
        }
        push(path_arg.as_bytes());
        push(b"do-timestamp=true\0");
        push(b"always-copy=true\0");
        push(b"keepalive-time=33\0");
        // Force CPU-readable system-memory buffers (avoids black DMABuf frames on VMs/virtio-gpu).
        push(b"!\0");
        push(b"video/x-raw\0");
        push(b"!\0");
        push(b"videoconvert\0");
        if area_cropped {
            push(b"!\0");
            push(b"videoscale\0");
            push(b"!\0");
            push(out_caps.as_bytes());
        } else {
            push(b"!\0");
            push(b"videoscale\0");
            push(b"!\0");
            push(full_caps.as_bytes());
            if left > 0 || top > 0 || right > 0 || bottom > 0 {
                push(b"!\0");
                push(b"videocrop\0");
                push(l_arg.as_bytes());
                push(t_arg.as_bytes());
                push(r_arg.as_bytes());
                push(b_arg.as_bytes());
            }
        }
        push(b"!\0");
        push(b"fdsink\0");
        push(b"fd=1\0");
        argv.push(ptr::null());

        let mut fds = [0 as c_int; 2];
        // SAFETY: Spawns `gst-launch-1.0 -q pipewiresrc ... ! fdsink fd=1`
        // with strictly async-signal-safe syscalls between `fork()` and `execvp()`.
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
                let _ = signal(SIGPIPE, SIG_DFL);
                let _ = close(fds[0]);
                let _ = dup2(fds[1], 1);
                let _ = close(fds[1]);
                if session.pw_fd >= 0 {
                    // Clear FD_CLOEXEC so `gst-launch-1.0` inherits the authorized PipeWire FD.
                    let _ = fcntl(session.pw_fd, F_SETFD, 0);
                }
                execvp(b"gst-launch-1.0\0".as_ptr().cast::<c_char>(), argv.as_ptr());
                _exit(127);
            }
            let _ = close(fds[1]);
            let fl = fcntl(fds[0], F_GETFL, 0);
            if fl >= 0 {
                let _ = fcntl(fds[0], F_SETFL, fl | O_NONBLOCK);
            }
            // Request a larger 1 MB pipe buffer (best-effort) to minimize syscalls per 1080p frame.
            let _ = fcntl(fds[0], F_SETPIPE_SZ, 1024 * 1024);
            let frame_bytes = (region.w as usize) * (region.h as usize) * 4;
            Some(Self {
                _session: session,
                pid,
                stdout_fd: fds[0],
                frame_bytes,
                acc: alloc::vec::Vec::with_capacity(frame_bytes),
                latest: vec![0xFF00_0000u32; (region.w as usize) * (region.h as usize)],
                has_frame: false,
                eof: false,
            })
        }
    }

    /// Non-blockingly drains all complete BGRA frames currently queued from PipeWire.
    /// Returns `true` if at least one fresh frame arrived.
    pub(super) fn drain_latest(&mut self) -> bool {
        let mut got = false;
        let mut tmp = [0u8; 65536];
        // SAFETY: Non-blocking read from `gst-launch-1.0` stdout pipe.
        unsafe {
            loop {
                let need = (self.frame_bytes - self.acc.len()).min(tmp.len());
                let n = read(self.stdout_fd, tmp.as_mut_ptr().cast::<c_void>(), need);
                if n == 0 {
                    self.eof = true;
                    break;
                }
                if n < 0 {
                    break;
                }
                self.acc.extend_from_slice(&tmp[..n as usize]);
                if self.acc.len() == self.frame_bytes {
                    ptr::copy_nonoverlapping(
                        self.acc.as_ptr(),
                        self.latest.as_mut_ptr().cast::<u8>(),
                        self.frame_bytes,
                    );
                    for px in self.latest.iter_mut() {
                        *px |= 0xFF00_0000;
                    }
                    self.acc.clear();
                    self.has_frame = true;
                    got = true;
                }
            }
        }
        got
    }
}

impl Drop for PipeWireFrameReader {
    fn drop(&mut self) {
        // SAFETY: Terminates and reaps `gst-launch-1.0` child cleanly before `ScreenCastSession::drop`.
        unsafe {
            if self.stdout_fd >= 0 {
                let _ = close(self.stdout_fd);
                self.stdout_fd = -1;
            }
            if self.pid > 0 {
                let _ = kill(self.pid, SIGTERM);
                let mut status: c_int = 0;
                let _ = waitpid(self.pid, &mut status, 0);
                self.pid = 0;
            }
        }
    }
}

/// Single non-blocking `parec` raw 48 kHz stereo `s16le` PCM capture stream (PipeWire/PulseAudio).
struct ParecStream {
    pid: c_int,
    fd: c_int,
}

impl ParecStream {
    fn spawn(device: Option<&[u8]>) -> Option<Self> {
        let mut fds = [0 as c_int; 2];
        // SAFETY: Spawns `parec --raw --format=s16le --rate=48000 --channels=2` on non-blocking pipe.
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
                let _ = signal(SIGPIPE, SIG_DFL);
                let _ = close(fds[0]);
                let _ = dup2(fds[1], 1);
                let _ = close(fds[1]);
                let mut argv: alloc::vec::Vec<*const c_char> = alloc::vec::Vec::with_capacity(10);
                let mut push = |s: &[u8]| argv.push(s.as_ptr().cast::<c_char>());
                push(b"parec\0");
                push(b"--raw\0");
                push(b"--format=s16le\0");
                push(b"--rate=48000\0");
                push(b"--channels=2\0");
                push(b"--latency-msec=30\0");
                if let Some(dev) = device {
                    push(b"-d\0");
                    push(dev);
                }
                argv.push(ptr::null());
                execvp(b"parec\0".as_ptr().cast::<c_char>(), argv.as_ptr());
                _exit(127);
            }
            let _ = close(fds[1]);
            let fl = fcntl(fds[0], F_GETFL, 0);
            if fl >= 0 {
                let _ = fcntl(fds[0], F_SETFL, fl | O_NONBLOCK);
            }
            Some(Self { pid, fd: fds[0] })
        }
    }

    fn read_samples(&mut self, out: &mut [i16]) {
        out.fill(0);
        if self.fd < 0 || out.is_empty() {
            return;
        }
        let need_bytes = out.len() * 2;
        let ptr_u8 = out.as_mut_ptr().cast::<u8>();
        let mut got = 0usize;
        // SAFETY: Non-blocking read into aligned `i16` slice.
        unsafe {
            while got < need_bytes {
                let n = read(self.fd, ptr_u8.add(got).cast::<c_void>(), need_bytes - got);
                if n <= 0 {
                    break;
                }
                got += n as usize;
            }
        }
    }
}

impl Drop for ParecStream {
    fn drop(&mut self) {
        // SAFETY: Cleanly stops and reaps `parec` child process.
        unsafe {
            if self.fd >= 0 {
                let _ = close(self.fd);
                self.fd = -1;
            }
            if self.pid > 0 {
                let _ = kill(self.pid, SIGTERM);
                let mut st: c_int = 0;
                let _ = waitpid(self.pid, &mut st, 0);
                self.pid = 0;
            }
        }
    }
}

/// Live-toggleable Linux System Audio + Microphone mixer feeding `ffmpeg`'s `pipe:3` AAC stream.
pub(super) struct LinuxAudioMixer {
    sys: Option<ParecStream>,
    mic: Option<ParecStream>,
    want_sys: bool,
    want_mic: bool,
    mix_buf: alloc::vec::Vec<i16>,
    tmp_buf: alloc::vec::Vec<i16>,
}

impl LinuxAudioMixer {
    pub(super) fn new() -> Self {
        Self {
            sys: None,
            mic: None,
            want_sys: false,
            want_mic: false,
            mix_buf: alloc::vec::Vec::new(),
            tmp_buf: alloc::vec::Vec::new(),
        }
    }

    /// Dynamically starts or stops System Audio / Microphone capture at any point during recording.
    pub(super) fn sync(&mut self, want_sys: bool, want_mic: bool) {
        if want_sys != self.want_sys {
            self.want_sys = want_sys;
            self.sys = if want_sys {
                ParecStream::spawn(Some(b"@DEFAULT_MONITOR@\0"))
            } else {
                None
            };
        }
        if want_mic != self.want_mic {
            self.want_mic = want_mic;
            self.mic = if want_mic { ParecStream::spawn(None) } else { None };
        }
    }

    /// Produces exactly `stereo_frames` of mixed 48 kHz stereo PCM (silence when muted).
    pub(super) fn next_chunk(&mut self, stereo_frames: usize) -> &[i16] {
        let samples = stereo_frames * 2;
        self.mix_buf.clear();
        self.mix_buf.resize(samples, 0);
        if let Some(ref mut s) = self.sys {
            self.tmp_buf.resize(samples, 0);
            s.read_samples(&mut self.tmp_buf);
            mix_pcm_i16_stereo(&mut self.mix_buf, &self.tmp_buf);
        }
        if let Some(ref mut m) = self.mic {
            self.tmp_buf.resize(samples, 0);
            m.read_samples(&mut self.tmp_buf);
            mix_pcm_i16_stereo(&mut self.mix_buf, &self.tmp_buf);
        }
        &self.mix_buf
    }
}

/// Non-blocking `poll()` dual-pipe writer for FFmpeg `pipe:0` (video) and optional `pipe:3` (audio).
///
/// Interleaves writes whenever either pipe becomes writable and enforces a 3-second stall timeout
/// so a stuck or dead `ffmpeg` process can NEVER freeze the X11/Wayland UI event loop.
unsafe fn write_dual_pipes_nonblock(
    video_fd: c_int,
    v_ptr: *const u8,
    v_len: usize,
    audio_fd: c_int,
    a_ptr: *const u8,
    a_len: usize,
) -> bool {
    let mut v_off = 0usize;
    let mut a_off = if audio_fd >= 0 { 0usize } else { a_len };
    let deadline_us = monotonic_micros().saturating_add(3_000_000);

    while v_off < v_len || a_off < a_len {
        let mut pfds = [
            PollFd { fd: -1, events: 0, revents: 0 },
            PollFd { fd: -1, events: 0, revents: 0 },
        ];
        let mut nfds: c_ulong = 0;
        let v_slot = if v_off < v_len {
            let idx = nfds as usize;
            pfds[idx] = PollFd { fd: video_fd, events: POLLOUT, revents: 0 };
            nfds += 1;
            Some(idx)
        } else {
            None
        };
        let a_slot = if a_off < a_len && audio_fd >= 0 {
            let idx = nfds as usize;
            pfds[idx] = PollFd { fd: audio_fd, events: POLLOUT, revents: 0 };
            nfds += 1;
            Some(idx)
        } else {
            None
        };

        let now = monotonic_micros();
        if now >= deadline_us {
            return false;
        }
        let rem_ms = (((deadline_us - now) / 1000).clamp(1, 500)) as c_int;
        let rc = poll(pfds.as_mut_ptr(), nfds, rem_ms);
        if rc < 0 {
            if *__errno_location() == EINTR {
                continue;
            }
            return false;
        }
        if rc == 0 {
            continue;
        }

        if let Some(i) = a_slot {
            let rev = pfds[i].revents;
            if (rev & (POLLERR | POLLHUP)) != 0 {
                a_off = a_len;
            } else if (rev & POLLOUT) != 0 {
                let n = write(audio_fd, a_ptr.add(a_off).cast::<c_void>(), a_len - a_off);
                if n > 0 {
                    a_off += n as usize;
                } else if n < 0 {
                    let e = *__errno_location();
                    if e != EINTR && e != EAGAIN {
                        a_off = a_len;
                    }
                }
            }
        }

        if let Some(i) = v_slot {
            let rev = pfds[i].revents;
            if (rev & (POLLERR | POLLHUP)) != 0 {
                return false;
            }
            if (rev & POLLOUT) != 0 {
                let n = write(video_fd, v_ptr.add(v_off).cast::<c_void>(), v_len - v_off);
                if n > 0 {
                    v_off += n as usize;
                } else if n < 0 {
                    let e = *__errno_location();
                    if e != EINTR && e != EAGAIN {
                        return false;
                    }
                } else {
                    return false;
                }
            }
        }
    }
    true
}

/// RAII child-process pipe streaming raw BGRA frames (`pipe:0`) + live mixed PCM audio (`pipe:3`) to `ffmpeg`.
pub(super) struct FfmpegPipe {
    pid: c_int,
    stdin_fd: c_int,
    audio_fd: c_int,
    fps: u32,
    expected_bytes: usize,
    audio: LinuxAudioMixer,
    path: String,
    frames: u64,
    failed: bool,
}

impl FfmpegPipe {
    fn try_spawn(
        path: String,
        w: u32,
        h: u32,
        fps: u32,
        want_sys_audio: bool,
        want_mic: bool,
    ) -> Option<Self> {
        // Construct all argument strings and `argv` BEFORE `fork()` (async-signal-safe child).
        let mut sb = [0u8; 20];
        let mut size_arg = String::with_capacity(16);
        if let Ok(sw) = core::str::from_utf8(format_u64(w as u64, &mut sb)) {
            size_arg.push_str(sw);
        }
        size_arg.push('x');
        if let Ok(sh) = core::str::from_utf8(format_u64(h as u64, &mut sb)) {
            size_arg.push_str(sh);
        }
        size_arg.push('\0');

        let mut fps_arg = String::with_capacity(8);
        if let Ok(sf) = core::str::from_utf8(format_u64(fps as u64, &mut sb)) {
            fps_arg.push_str(sf);
        }
        fps_arg.push('\0');

        let mut out_arg = String::with_capacity(path.len() + 1);
        out_arg.push_str(&path);
        out_arg.push('\0');

        let with_audio = want_sys_audio || want_mic;
        let mut argv: alloc::vec::Vec<*const c_char> = alloc::vec::Vec::with_capacity(60);
        let mut push = |s: &[u8]| argv.push(s.as_ptr().cast::<c_char>());
        push(b"ffmpeg\0");
        push(b"-y\0");
        push(b"-loglevel\0");
        push(b"error\0");
        // Input 0: raw BGRA video frames (disable 5s probe so FFmpeg reads frame 1 immediately)
        push(b"-probesize\0");
        push(b"32\0");
        push(b"-analyzeduration\0");
        push(b"0\0");
        push(b"-thread_queue_size\0");
        push(b"64\0");
        push(b"-f\0");
        push(b"rawvideo\0");
        push(b"-pix_fmt\0");
        push(b"bgra\0");
        push(b"-s\0");
        push(size_arg.as_bytes());
        push(b"-r\0");
        push(fps_arg.as_bytes());
        push(b"-i\0");
        push(b"pipe:0\0");
        if with_audio {
            // Input 1: live-mixed 48 kHz stereo PCM audio
            push(b"-probesize\0");
            push(b"32\0");
            push(b"-analyzeduration\0");
            push(b"0\0");
            push(b"-thread_queue_size\0");
            push(b"64\0");
            push(b"-f\0");
            push(b"s16le\0");
            push(b"-ar\0");
            push(b"48000\0");
            push(b"-ac\0");
            push(b"2\0");
            push(b"-i\0");
            push(b"pipe:3\0");
            push(b"-map\0");
            push(b"0:v\0");
            push(b"-map\0");
            push(b"1:a\0");
        }
        push(b"-c:v\0");
        push(b"libx264\0");
        push(b"-preset\0");
        push(b"ultrafast\0");
        push(b"-tune\0");
        push(b"zerolatency\0");
        push(b"-pix_fmt\0");
        push(b"yuv420p\0");
        if with_audio {
            push(b"-c:a\0");
            push(b"aac\0");
            push(b"-b:a\0");
            push(b"128k\0");
            push(b"-shortest\0");
        } else {
            push(b"-an\0");
        }
        push(b"-movflags\0");
        push(b"+faststart\0");
        push(out_arg.as_bytes());
        argv.push(ptr::null());

        let mut fds = [0 as c_int; 2];
        let mut afds = [-1 as c_int; 2];
        // SAFETY: POSIX pipe(s) to `ffmpeg`; strictly async-signal-safe syscalls after `fork()`.
        unsafe {
            let _ = signal(SIGPIPE, SIG_IGN);
            if pipe(fds.as_mut_ptr()) != 0 {
                return None;
            }
            if with_audio && pipe(afds.as_mut_ptr()) != 0 {
                let _ = close(fds[0]);
                let _ = close(fds[1]);
                return None;
            }
            let pid = fork();
            if pid < 0 {
                let _ = close(fds[0]);
                let _ = close(fds[1]);
                if afds[0] >= 0 { let _ = close(afds[0]); }
                if afds[1] >= 0 { let _ = close(afds[1]); }
                return None;
            }
            if pid == 0 {
                let _ = signal(SIGPIPE, SIG_DFL);
                let _ = close(fds[1]);
                if afds[1] >= 0 { let _ = close(afds[1]); }
                let _ = dup2(fds[0], 0);
                let _ = close(fds[0]);
                if afds[0] >= 0 {
                    let _ = dup2(afds[0], 3);
                    if afds[0] != 3 {
                        let _ = close(afds[0]);
                    }
                }
                execvp(b"ffmpeg\0".as_ptr().cast::<c_char>(), argv.as_ptr());
                _exit(127);
            }
            let _ = close(fds[0]);
            if afds[0] >= 0 { let _ = close(afds[0]); }
            // Enlarge video pipe buffer to 1 MB (best-effort) and switch write fds to O_NONBLOCK.
            let _ = fcntl(fds[1], F_SETPIPE_SZ, 1 << 20);
            let fl = fcntl(fds[1], F_GETFL);
            if fl >= 0 {
                let _ = fcntl(fds[1], F_SETFL, fl | O_NONBLOCK);
            }
            if afds[1] >= 0 {
                let afl = fcntl(afds[1], F_GETFL);
                if afl >= 0 {
                    let _ = fcntl(afds[1], F_SETFL, afl | O_NONBLOCK);
                }
            }
            let mut audio = LinuxAudioMixer::new();
            if with_audio {
                audio.sync(want_sys_audio, want_mic);
            }
            Some(Self {
                pid,
                stdin_fd: fds[1],
                audio_fd: afds[1],
                fps: fps.max(1),
                expected_bytes: (w as usize).saturating_mul(h as usize).saturating_mul(4),
                audio,
                path,
                frames: 0,
                failed: false,
            })
        }
    }

    fn sync_audio(&mut self, want_sys: bool, want_mic: bool) {
        if self.audio_fd >= 0 {
            self.audio.sync(want_sys, want_mic);
        }
    }

    fn push_frame(&mut self, pixels: &[u32]) -> bool {
        if self.failed || self.stdin_fd < 0 {
            return false;
        }
        let byte_len = pixels.len() * 4;
        if byte_len != self.expected_bytes {
            return false;
        }
        let (a_ptr, a_len) = if self.audio_fd >= 0 {
            let stereo_frames = (48_000 / self.fps.max(1)) as usize;
            let pcm = self.audio.next_chunk(stereo_frames);
            (pcm.as_ptr().cast::<u8>(), pcm.len() * 2)
        } else {
            (ptr::null(), 0)
        };
        // SAFETY: Non-blocking `poll()` writer interleaves video & audio pipes with stall timeout.
        let ok = unsafe {
            write_dual_pipes_nonblock(
                self.stdin_fd,
                pixels.as_ptr().cast::<u8>(),
                byte_len,
                self.audio_fd,
                a_ptr,
                a_len,
            )
        };
        if !ok {
            self.failed = true;
            return false;
        }
        self.frames += 1;
        true
    }

    fn finish(mut self) -> Result<Option<String>, i32> {
        let ok = self.close_and_wait();
        if ok && self.frames > 0 && !self.failed {
            Ok(Some(core::mem::take(&mut self.path)))
        } else {
            Ok(None)
        }
    }

    fn close_and_wait(&mut self) -> bool {
        self.audio.sync(false, false);
        // SAFETY: Closes both pipes so ffmpeg receives EOF on video & audio and writes moov atom.
        unsafe {
            if self.stdin_fd >= 0 {
                let _ = close(self.stdin_fd);
                self.stdin_fd = -1;
            }
            if self.audio_fd >= 0 {
                let _ = close(self.audio_fd);
                self.audio_fd = -1;
            }
        }
        if self.pid > 0 {
            let mut status: c_int = 0;
            // SAFETY: Reaps child process to prevent zombies.
            unsafe {
                let _ = waitpid(self.pid, &mut status, 0);
            }
            self.pid = 0;
            return ((status >> 8) & 0xFF) == 0;
        }
        false
    }
}

impl Drop for FfmpegPipe {
    fn drop(&mut self) {
        let _ = self.close_and_wait();
    }
}

pub(super) enum LinuxEncoder {
    Mp4(FfmpegPipe),
    Gif { writer: GifEncoder, path: String },
}

impl LinuxEncoder {
    pub(super) fn open(
        base_no_ext: &str,
        region: Rect,
        format: RecordFormat,
        fps: u32,
        want_sys: bool,
        want_mic: bool,
    ) -> Self {
        if format == RecordFormat::Mp4 {
            let mut mp4_path = String::with_capacity(base_no_ext.len() + 4);
            mp4_path.push_str(base_no_ext);
            mp4_path.push_str(".mp4");
            if let Some(ff) =
                FfmpegPipe::try_spawn(mp4_path, region.w, region.h, fps, want_sys, want_mic)
            {
                return Self::Mp4(ff);
            }
        }
        let mut gif_path = String::with_capacity(base_no_ext.len() + 4);
        gif_path.push_str(base_no_ext);
        gif_path.push_str(".gif");
        Self::Gif {
            writer: GifEncoder::new(region.w as u16, region.h as u16),
            path: gif_path,
        }
    }

    pub(super) fn actual_format(&self) -> RecordFormat {
        match self {
            Self::Mp4(_) => RecordFormat::Mp4,
            Self::Gif { .. } => RecordFormat::Gif,
        }
    }

    pub(super) fn sync_audio(&mut self, want_sys: bool, want_mic: bool) {
        if let Self::Mp4(ff) = self {
            ff.sync_audio(want_sys, want_mic);
        }
    }

    pub(super) fn push_frame(&mut self, pixels: &[u32], delay_cs: u16, base_no_ext: &str, region: Rect) {
        let fell_back = match self {
            Self::Mp4(ff) => !ff.push_frame(pixels),
            Self::Gif { writer, .. } => {
                writer.push_frame_bgra(pixels, delay_cs);
                false
            }
        };
        if fell_back {
            // Graceful fallback to built-in GIF if system `ffmpeg` is missing or exited with 127.
            let mut gif = Self::open(base_no_ext, region, RecordFormat::Gif, 15, false, false);
            if let Self::Gif { ref mut writer, .. } = gif {
                writer.push_frame_bgra(pixels, delay_cs);
            }
            *self = gif;
        }
    }

    pub(super) fn finish(self) -> Result<Option<String>, i32> {
        match self {
            Self::Mp4(ff) => ff.finish(),
            Self::Gif { writer, path } => {
                if writer.frame_count() == 0 {
                    return Ok(None);
                }
                let bytes = writer.finish();
                write_file_bytes(&path, &bytes)?;
                Ok(Some(path))
            }
        }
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
type XUnmapWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XMoveWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int) -> c_int;
type XResizeWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_uint, c_uint) -> c_int;
type XDestroyWindowFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;
type XQueryPointerFn = unsafe extern "C" fn(
    *mut c_void,
    c_ulong,
    *mut c_ulong,
    *mut c_ulong,
    *mut c_int,
    *mut c_int,
    *mut c_int,
    *mut c_int,
    *mut c_uint,
) -> c_int;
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
type XSyncFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type XLookupKeysymFn = unsafe extern "C" fn(*mut XKeyEvent, c_int) -> c_ulong;
type XLookupStringFn =
    unsafe extern "C" fn(*mut XKeyEvent, *mut c_char, c_int, *mut c_ulong, *mut c_void) -> c_int;
type XGrabKeyboardFn =
    unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int, c_int, c_ulong) -> c_int;
type XUngrabKeyboardFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_int;

/// Non-blocking synthesized click sound player for Linux (`paplay` / `aplay` via double-fork).
pub(super) struct LinuxClickSound {
    ready: bool,
}

impl LinuxClickSound {
    pub(super) fn new() -> Self {
        let l = synthesize_click_wav_48k(false);
        let r = synthesize_click_wav_48k(true);
        let ok = write_file_bytes("/tmp/rustshot_click_l.wav", &l).is_ok()
            && write_file_bytes("/tmp/rustshot_click_r.wav", &r).is_ok();
        Self { ready: ok }
    }

    pub(super) fn play(&self, is_right: bool) {
        if !self.ready {
            return;
        }
        let path: &[u8] = if is_right {
            b"/tmp/rustshot_click_r.wav\0"
        } else {
            b"/tmp/rustshot_click_l.wav\0"
        };
        // SAFETY: Double-fork detaches child so `paplay`/`aplay` never blocks or leaves zombies.
        unsafe {
            let pid = fork();
            if pid == 0 {
                let pid2 = fork();
                if pid2 == 0 {
                    let argv_pa: [*const c_char; 3] = [
                        b"paplay\0".as_ptr().cast(),
                        path.as_ptr().cast(),
                        ptr::null(),
                    ];
                    execvp(argv_pa[0], argv_pa.as_ptr());
                    let argv_a: [*const c_char; 4] = [
                        b"aplay\0".as_ptr().cast(),
                        b"-q\0".as_ptr().cast(),
                        path.as_ptr().cast(),
                        ptr::null(),
                    ];
                    execvp(argv_a[0], argv_a.as_ptr());
                    _exit(127);
                }
                _exit(0);
            } else if pid > 0 {
                let mut st: c_int = 0;
                let _ = waitpid(pid, &mut st, 0);
            }
        }
    }
}

impl Drop for LinuxClickSound {
    fn drop(&mut self) {
        if self.ready {
            let _ = std::fs::remove_file("/tmp/rustshot_click_l.wav");
            let _ = std::fs::remove_file("/tmp/rustshot_click_r.wav");
        }
    }
}

/// Optional X11/XWayland global pointer + button + Ctrl poller for video-only mouse effects on Linux.
pub(super) struct LinuxPointerPoller {
    _x11: DynLib,
    dpy: *mut c_void,
    root: c_ulong,
    query: XQueryPointerFn,
    close: XCloseDisplayFn,
}

impl LinuxPointerPoller {
    pub(super) fn try_open() -> Option<Self> {
        let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"]).ok()?;
        // SAFETY: Standard libX11 connection for `XQueryPointer`.
        unsafe {
            let open: XOpenDisplayFn = x11.symbol(b"XOpenDisplay\0").ok()?;
            let close: XCloseDisplayFn = x11.symbol(b"XCloseDisplay\0").ok()?;
            let root_fn: XDefaultRootWindowFn = x11.symbol(b"XDefaultRootWindow\0").ok()?;
            let query: XQueryPointerFn = x11.symbol(b"XQueryPointer\0").ok()?;
            let dpy = open(ptr::null());
            if dpy.is_null() {
                return None;
            }
            let root = root_fn(dpy);
            Some(Self {
                _x11: x11,
                dpy,
                root,
                query,
                close,
            })
        }
    }

    pub(super) fn poll_into(
        &self,
        rt: &mut MouseFxRuntime,
        now_us: u64,
        scale_x_num: i64,
        scale_x_den: i64,
        scale_y_num: i64,
        scale_y_den: i64,
    ) -> u8 {
        let mut r_ret: c_ulong = 0;
        let mut c_ret: c_ulong = 0;
        let mut rx: c_int = 0;
        let mut ry: c_int = 0;
        let mut wx: c_int = 0;
        let mut wy: c_int = 0;
        let mut mask: c_uint = 0;
        // SAFETY: Valid X11 display and root window.
        let ok = unsafe {
            (self.query)(
                self.dpy,
                self.root,
                &mut r_ret,
                &mut c_ret,
                &mut rx,
                &mut ry,
                &mut wx,
                &mut wy,
                &mut mask,
            )
        };
        if ok == 0 {
            return 0;
        }
        let px = if scale_x_den > 0 {
            ((rx as i64) * scale_x_num / scale_x_den) as i32
        } else {
            rx
        };
        let py = if scale_y_den > 0 {
            ((ry as i64) * scale_y_num / scale_y_den) as i32
        } else {
            ry
        };
        let mut btns = 0u8;
        if (mask & (1 << 8)) != 0 {
            btns |= MOUSE_BTN_LEFT;
        }
        if (mask & (1 << 9)) != 0 {
            btns |= MOUSE_BTN_MIDDLE;
        }
        if (mask & (1 << 10)) != 0 {
            btns |= MOUSE_BTN_RIGHT;
        }
        let ctrl = (mask & (1 << 2)) != 0;
        rt.update(px, py, btns, ctrl, now_us)
    }
}

impl Drop for LinuxPointerPoller {
    fn drop(&mut self) {
        if !self.dpy.is_null() {
            // SAFETY: Valid X11 Display opened in `try_open`.
            unsafe {
                let _ = (self.close)(self.dpy);
            }
            self.dpy = ptr::null_mut();
        }
    }
}

fn is_wayland_session() -> bool {
    // SAFETY: NUL-terminated env var name.
    let p = unsafe { getenv(b"WAYLAND_DISPLAY\0".as_ptr().cast::<c_char>()) };
    !p.is_null() && unsafe { *p != 0 }
}

/// Ensures the captured frame matches exact `(w, h)` dimensions expected by `ffmpeg` / `GifEncoder`.
fn fit_exact_size(img: RawImage, w: u32, h: u32) -> RawImage {
    if img.width == w && img.height == h {
        return img;
    }
    let mut out = vec![0xFF00_0000u32; (w as usize) * (h as usize)].into_boxed_slice();
    let copy_w = img.width.min(w) as usize;
    let copy_h = img.height.min(h) as usize;
    let src_stride = img.width as usize;
    let dst_stride = w as usize;
    for y in 0..copy_h {
        let s = y * src_stride;
        let d = y * dst_stride;
        out[d..d + copy_w].copy_from_slice(&img.pixels[s..s + copy_w]);
    }
    RawImage::new(w, h, out)
}

/// Crops `region` out of a full-screen `RawImage`.
fn crop_from_full(full: &RawImage, region: Rect) -> RawImage {
    let mut out = vec![0xFF00_0000u32; (region.w as usize) * (region.h as usize)].into_boxed_slice();
    let fw = full.width as i32;
    let fh = full.height as i32;
    let rx0 = region.x - full.origin_x;
    let ry0 = region.y - full.origin_y;
    for dy in 0..region.h as i32 {
        let sy = ry0 + dy;
        if sy < 0 || sy >= fh {
            continue;
        }
        let src_row = (sy as usize) * (full.width as usize);
        let dst_row = (dy as usize) * (region.w as usize);
        for dx in 0..region.w as i32 {
            let sx = rx0 + dx;
            if sx >= 0 && sx < fw {
                out[dst_row + dx as usize] = full.pixels[src_row + sx as usize];
            }
        }
    }
    RawImage::new(region.w, region.h, out)
}

/// Captures one recording frame on both Wayland (`zwlr_screencopy` / silent fullscreen
/// `Screenshot` + crop — avoids Cinnamon `ScreenshotArea`'s hardcoded white flashspot)
/// and X11 (`XShmGetImage`).
pub(super) fn capture_record_frame(region: Rect, on_wayland: bool) -> Result<RawImage, i32> {
    if on_wayland {
        if let Ok(full) = wayland::capture_screen(None) {
            return Ok(crop_from_full(&full, region));
        }
    }
    capture_region(region).map(|img| fit_exact_size(img, region.w, region.h))
}

/// Runs the click-through 4-strip recording border + Mini Control Bar and writes `.mp4` or `.gif`.
pub fn run_recording_session(
    region: Rect,
    canvas_size: (u32, u32),
    output_base_no_ext: &str,
    init: &RecordInitOptions,
) -> Result<Option<String>, i32> {
    let region = align_even_rect(region).ok_or(err::ERR_INVALID_ARG)?;
    if region.w > u16::MAX as u32 || region.h > u16::MAX as u32 {
        return Err(err::ERR_INVALID_ARG);
    }

    let x11 = DynLib::open_any(&[b"libX11.so.6\0", b"libX11.so\0"])?;
    let on_wayland = is_wayland_session();

    // Start in `Idle` (Ready) so the user can choose `MP4` or `GIF` before starting capture.
    let fps = init.fps.clamp(5, 60);
    let mut session = RecordSessionState::from_init(init);
    let mut enc: Option<LinuxEncoder> = None;
    let mut pw_reader: Option<PipeWireFrameReader> = None;
    let mut x11_cap: Option<X11RegionCapturer> = if !on_wayland {
        X11RegionCapturer::open(region).ok()
    } else {
        None
    };
    let mut frame_scratch: alloc::vec::Vec<u32> = alloc::vec::Vec::new();
    let mut last_frame_elapsed_us: u64 = 0;

    let start_enc = |session: &mut RecordSessionState,
                     enc: &mut Option<LinuxEncoder>,
                     pw_reader: &mut Option<PipeWireFrameReader>,
                     last_frame_elapsed_us: &mut u64,
                     desktop: Rect| {
        let want_fmt = session.format;
        let use_fps = if fps > 0 && want_fmt == RecordFormat::Mp4 {
            fps
        } else {
            want_fmt.default_fps()
        };
        // Open Wayland ScreenCast + PipeWire BEFORE starting the encoder & timer so any
        // portal monitor-selection prompt does not eat into the recorded timeline.
        *pw_reader = if on_wayland {
            PipeWireFrameReader::try_open(region, desktop)
        } else {
            None
        };
        let mut e = LinuxEncoder::open(
            output_base_no_ext,
            region,
            want_fmt,
            use_fps,
            session.capture_system_audio,
            session.capture_mic,
        );
        let actual = e.actual_format();
        session.format = actual;
        session.start_recording(monotonic_micros(), if actual == want_fmt { use_fps } else { 0 });
        *last_frame_elapsed_us = 0;
        if pw_reader.is_none() {
            if let Ok(first) = capture_record_frame(region, on_wayland) {
                e.push_frame(&first.pixels, session.gif_delay_cs(), output_base_no_ext, region);
                session.format = e.actual_format();
            }
        }
        *enc = Some(e);
    };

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
        let x_unmap_win: XUnmapWindowFn = x11.symbol(b"XUnmapWindow\0")?;
        let x_move_win: XMoveWindowFn = x11.symbol(b"XMoveWindow\0")?;
        let x_resize_win: XResizeWindowFn = x11.symbol(b"XResizeWindow\0")?;
        let x_destroy_win: XDestroyWindowFn = x11.symbol(b"XDestroyWindow\0")?;
        let x_query_ptr: XQueryPointerFn = x11.symbol(b"XQueryPointer\0")?;
        let x_create_gc: XCreateGCFn = x11.symbol(b"XCreateGC\0")?;
        let x_free_gc: XFreeGCFn = x11.symbol(b"XFreeGC\0")?;
        let x_create_img: XCreateImageFn = x11.symbol(b"XCreateImage\0")?;
        let x_put_img: XPutImageFn = x11.symbol(b"XPutImage\0")?;
        let x_pending: XPendingFn = x11.symbol(b"XPending\0")?;
        let x_next_ev: XNextEventFn = x11.symbol(b"XNextEvent\0")?;
        let x_flush: XFlushFn = x11.symbol(b"XFlush\0")?;
        let x_sync: Option<XSyncFn> = x11.symbol(b"XSync\0").ok();
        let x_lookup_ks: XLookupKeysymFn = x11.symbol(b"XLookupKeysym\0")?;
        let x_lookup_str: Option<XLookupStringFn> = x11.symbol(b"XLookupString\0").ok();
        let x_grab_kb: Option<XGrabKeyboardFn> = x11.symbol(b"XGrabKeyboard\0").ok();
        let x_ungrab_kb: Option<XUngrabKeyboardFn> = x11.symbol(b"XUngrabKeyboard\0").ok();
        let x_create_cur: Option<XCreateFontCursorFn> = x11.symbol(b"XCreateFontCursor\0").ok();
        let x_free_cur: Option<XFreeCursorFn> = x11.symbol(b"XFreeCursor\0").ok();
        let x_define_cur: Option<XDefineCursorFn> = x11.symbol(b"XDefineCursor\0").ok();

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

        // Map visual X11 border/bar coordinates if XWayland logical desktop differs from capture canvas.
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

        // 4 thin 2px border strips strictly OUTSIDE `ui_region` (100% click-through interior).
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

        let (bx, by) = rec_bar_position(ui_region, desktop);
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
        super::x11::apply_x11_rounded_shape(dpy, bar_win, REC_BAR_W, REC_BAR_H, 8);
        let _ = x_map_raised(dpy, bar_win);

        // Live 32-bit ARGB overlay for real-time Drawing & Mouse FX on composited X11 (GNOME/KDE/XFCE).
        // Falls back to an `InputOnly` catcher on non-composited X11 WMs.
        let mut live_ovl = if !on_wayland {
            let scr = x_screen(dpy);
            X11LiveOverlay::try_create(&x11, dpy, scr, root, ui_region, x_create_win, x_create_gc)
        } else {
            None
        };
        let draw_win = if let Some(ref ovl) = live_ovl {
            ovl.win
        } else {
            let mut draw_attrs: XSetWindowAttributes = core::mem::zeroed();
            draw_attrs.override_redirect = 1;
            draw_attrs.event_mask =
                KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK;
            x_create_win(
                dpy,
                root,
                ui_region.x,
                ui_region.y,
                ui_region.w,
                ui_region.h,
                0,
                0,
                2, // InputOnly
                ptr::null_mut(),
                CW_OVERRIDE_REDIRECT | CW_EVENT_MASK,
                &mut draw_attrs,
            )
        };
        let mut draw_mapped = false;
        let mut kb_grabbed = false;
        let mut active_xcur: c_ulong = 0;
        let mut active_xcur_glyph: c_uint = 0;
        let mut hover_draw_pos: (i32, i32) = (-1, -1);

        let mut bar_buf = vec![0xFF18_1A1Fu32; (REC_BAR_W as usize) * (REC_BAR_MAX_H as usize)];
        let mut bar_h = REC_BAR_H;
        let mut fx_rt = MouseFxRuntime::new();
        let click_sound = LinuxClickSound::new();
        let mut needs_redraw = true;
        let mut ovl_dirty = false;
        let mut blur_bg_snap: alloc::vec::Vec<u32> = alloc::vec::Vec::new();
        let mut prev_draw_enabled = false;
        let mut dragging: Option<(i32, i32)> = None;
        let fd = x_fd(dpy);

        while session.phase != RecordPhase::Finalizing {
            // Keep a clean desktop snapshot (captured with `live_ovl` hidden, identical to
            // Screenshot mode) for the entire Live Draw / privacy-filter lifetime so `Blur` and
            // `Pixelate` execute the exact Screenshot algorithm on pure desktop pixels.
            if !session.live_draw.enabled && !session.live_draw.has_privacy_filters() {
                if !blur_bg_snap.is_empty() {
                    blur_bg_snap.clear();
                }
            }
            let need_fresh_bg = (session.live_draw.enabled && !prev_draw_enabled)
                || (session.live_draw.has_privacy_filters() && blur_bg_snap.is_empty());
            if need_fresh_bg {
                if let Some(ref mut cap) = x11_cap {
                    let was_mapped = live_ovl.as_ref().is_some_and(|o| o.mapped);
                    if was_mapped {
                        if let Some(ref ovl) = live_ovl {
                            let _ = x_unmap_win(dpy, ovl.win);
                            kb_grabbed = false;
                            if let Some(sync_fn) = x_sync {
                                let _ = sync_fn(dpy, 0);
                            } else {
                                let _ = x_flush(dpy);
                            }
                        }
                    }
                    let _ = cap.capture_into(&mut blur_bg_snap);
                    // Resample if XWayland logical `ui_region` differs from capture `region`.
                    let need_len = (ui_region.w as usize).saturating_mul(ui_region.h as usize);
                    if blur_bg_snap.len() == (region.w as usize).saturating_mul(region.h as usize)
                        && blur_bg_snap.len() != need_len
                        && ui_region.w > 0
                        && ui_region.h > 0
                    {
                        let mut resampled = vec![0xFF00_0000u32; need_len];
                        let rw = region.w as usize;
                        let rh = region.h as usize;
                        let uw = ui_region.w as usize;
                        let uh = ui_region.h as usize;
                        for dy in 0..uh {
                            let sy = (dy * rh) / uh;
                            let srow = sy * rw;
                            let drow = dy * uw;
                            for dx in 0..uw {
                                let sx = (dx * rw) / uw;
                                resampled[drow + dx] = blur_bg_snap[srow + sx];
                            }
                        }
                        blur_bg_snap = resampled;
                    }
                    if was_mapped {
                        if let Some(ref ovl) = live_ovl {
                            let _ = x_map_raised(dpy, ovl.win);
                            let _ = x_map_raised(dpy, bar_win);
                            ovl_dirty = true;
                        }
                    }
                }
            }
            prev_draw_enabled = session.live_draw.enabled;
            if let Some(ref mut ovl) = live_ovl {
                let want_ovl_map = session.live_draw.enabled
                    || !session.live_draw.store.is_empty()
                    || session.live_draw.popup_color_pos.is_some()
                    || session.mouse_fx.any_enabled();
                if want_ovl_map != ovl.mapped {
                    if want_ovl_map {
                        let _ = x_map_raised(dpy, ovl.win);
                        let _ = x_map_raised(dpy, bar_win);
                        ovl_dirty = true;
                    } else {
                        let _ = x_unmap_win(dpy, ovl.win);
                    }
                    let _ = x_flush(dpy);
                    ovl.mapped = want_ovl_map;
                }
                if ovl.mapped {
                    ovl.set_interactive(dpy, session.live_draw.enabled);
                    if session.live_draw.enabled {
                        let _ = x_map_raised(dpy, bar_win);
                    }
                }
            } else if session.live_draw.enabled != draw_mapped && draw_win != 0 {
                if session.live_draw.enabled {
                    let _ = x_map_raised(dpy, draw_win);
                    let _ = x_map_raised(dpy, bar_win);
                } else {
                    let _ = x_unmap_win(dpy, draw_win);
                }
                let _ = x_flush(dpy);
                draw_mapped = session.live_draw.enabled;
            }
            // `override_redirect` X11 windows do not receive WM focus automatically; grab the
            // keyboard while Live Draw is active so caption typing & tool shortcuts never leak
            // into the launching terminal, and release immediately when Live Draw turns off.
            let want_kb_grab = session.live_draw.enabled && draw_win != 0;
            if want_kb_grab != kb_grabbed {
                if want_kb_grab {
                    if let Some(grab) = x_grab_kb {
                        if grab(dpy, draw_win, 1, 1, 1, 0) == 0 {
                            kb_grabbed = true;
                        }
                    }
                } else {
                    if let Some(ungrab) = x_ungrab_kb {
                        let _ = ungrab(dpy, 0);
                    }
                    kb_grabbed = false;
                }
                let _ = x_flush(dpy);
            }
            if session.live_draw.enabled && draw_win != 0 {
                let want_glyph = if session.live_draw.popup_color_pos.is_some() {
                    68 // XC_left_ptr
                } else {
                    x11_cursor_glyph_for_kind(
                        session
                            .live_draw
                            .cursor_kind_at(hover_draw_pos.0, hover_draw_pos.1),
                    )
                };
                if want_glyph != active_xcur_glyph {
                    if let (Some(mk), Some(def)) = (x_create_cur, x_define_cur) {
                        let new_cur = mk(dpy, want_glyph);
                        if new_cur != 0 {
                            let _ = def(dpy, draw_win, new_cur);
                            if active_xcur != 0 {
                                if let Some(fr) = x_free_cur {
                                    let _ = fr(dpy, active_xcur);
                                }
                            }
                            active_xcur = new_cur;
                            active_xcur_glyph = want_glyph;
                            let _ = x_flush(dpy);
                        }
                    }
                }
            }
            let want_h = session.bar_height();
            if want_h != bar_h {
                bar_h = want_h;
                let _ = x_resize_win(dpy, bar_win, REC_BAR_W, bar_h);
                super::x11::apply_x11_rounded_shape(dpy, bar_win, REC_BAR_W, bar_h, 8);
                needs_redraw = true;
            }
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
                    bar_h,
                    32,
                    (REC_BAR_W * 4) as c_int,
                );
                if !ximg.is_null() {
                    let _ = x_put_img(dpy, bar_win, gc, ximg, 0, 0, 0, 0, REC_BAR_W, bar_h);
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
                // Poll BOTH X11 display fd and PipeWire stdout fd so full multi-MB frames drain
                // immediately at 30-60 FPS instead of stalling on the 64 KB Linux pipe buffer!
                let mut pfds = [
                    PollFd {
                        fd,
                        events: POLLIN,
                        revents: 0,
                    },
                    PollFd {
                        fd: pw_reader.as_ref().map_or(-1, |pw| pw.stdout_fd),
                        events: POLLIN,
                        revents: 0,
                    },
                ];
                let nfds: c_ulong = if pfds[1].fd >= 0 { 2 } else { 1 };
                let _ = poll(pfds.as_mut_ptr(), nfds, timeout_ms);
            }

            let now = monotonic_micros();
            if session.mouse_fx.any_enabled() {
                let mut r_ret: c_ulong = 0;
                let mut c_ret: c_ulong = 0;
                let mut rx: c_int = 0;
                let mut ry: c_int = 0;
                let mut wx: c_int = 0;
                let mut wy: c_int = 0;
                let mut mask: c_uint = 0;
                if x_query_ptr(
                    dpy,
                    root,
                    &mut r_ret,
                    &mut c_ret,
                    &mut rx,
                    &mut ry,
                    &mut wx,
                    &mut wy,
                    &mut mask,
                ) != 0
                {
                    let px = if desktop.w > 0 {
                        ((rx as i64) * (canvas.w as i64) / (desktop.w as i64)) as i32
                    } else {
                        rx
                    };
                    let py = if desktop.h > 0 {
                        ((ry as i64) * (canvas.h as i64) / (desktop.h as i64)) as i32
                    } else {
                        ry
                    };
                    let mut btns = 0u8;
                    if (mask & (1 << 8)) != 0 {
                        btns |= MOUSE_BTN_LEFT;
                    }
                    if (mask & (1 << 9)) != 0 {
                        btns |= MOUSE_BTN_MIDDLE;
                    }
                    if (mask & (1 << 10)) != 0 {
                        btns |= MOUSE_BTN_RIGHT;
                    }
                    let ctrl = (mask & (1 << 2)) != 0;
                    let newly = fx_rt.update(px, py, btns, ctrl, now);
                    if newly != 0 && session.mouse_fx.click_sound {
                        click_sound.play((newly & MOUSE_BTN_RIGHT) != 0);
                    }
                    ovl_dirty = true;
                }
            }
            if let Some(ref mut ovl) = live_ovl {
                if ovl.mapped && (ovl_dirty || needs_redraw) {
                    let bg_opt = if !blur_bg_snap.is_empty() {
                        Some(blur_bg_snap.as_slice())
                    } else {
                        None
                    };
                    ovl.present(
                        dpy,
                        x_create_img,
                        x_put_img,
                        &session,
                        &mut fx_rt,
                        ui_region,
                        now,
                        bg_opt,
                    );
                    let _ = x_flush(dpy);
                    ovl_dirty = false;
                }
            }
            if let Some(ref mut pw) = pw_reader {
                pw.drain_latest();
                if pw.eof && !pw.has_frame {
                    pw_reader = None;
                }
            }
            if session.tick(now) {
                let needs_mutate = !session.live_draw.store.is_empty()
                    || session.mouse_fx.any_enabled();
                let mut fallback_owned: Option<RawImage> = None;
                let frame_ready: bool = if let Some(ref pw) = pw_reader {
                    if pw.has_frame {
                        if needs_mutate {
                            frame_scratch.resize(pw.latest.len(), 0);
                            frame_scratch.copy_from_slice(&pw.latest);
                        }
                        true
                    } else {
                        false
                    }
                } else if let Some(ref mut cap) = x11_cap {
                    cap.capture_into(&mut frame_scratch).is_ok()
                } else {
                    fallback_owned = capture_record_frame(region, on_wayland).ok();
                    fallback_owned.is_some()
                };
                if frame_ready {
                    if let Some(ref mut e) = enc {
                        let pixels: &[u32] = if let Some(ref pw) = pw_reader {
                            if needs_mutate {
                                session.live_draw.render_on_frame(&mut frame_scratch, region.w, region.h);
                                render_mouse_effects_on_frame(
                                    &mut frame_scratch,
                                    region.w,
                                    region.h,
                                    region.x,
                                    region.y,
                                    &session.mouse_fx,
                                    &mut fx_rt,
                                    now,
                                    true,
                                );
                                &frame_scratch
                            } else {
                                &pw.latest
                            }
                        } else if x11_cap.is_some() {
                            let ovl_active = live_ovl.as_ref().is_some_and(|o| o.mapped);
                            if needs_mutate {
                                if ovl_active {
                                    // Live ARGB overlay is already captured by XShmGetImage (including
                                    // real Blur/Mosaic when `blur_bg_snap` is active). Only apply
                                    // fallback filters if `blur_bg_snap` was unavailable, plus Ctrl Magnifier.
                                    let has_blur = session.live_draw.has_privacy_filters();
                                    if has_blur && blur_bg_snap.is_empty() {
                                        session
                                            .live_draw
                                            .render_filters_only_on_frame(&mut frame_scratch, region.w, region.h);
                                    }
                                    if session.mouse_fx.magnifier && fx_rt.ctrl_held {
                                        let mut mag_only = shot_core::mouse_fx::MouseFxConfig::default();
                                        mag_only.magnifier = true;
                                        render_mouse_effects_on_frame(
                                            &mut frame_scratch,
                                            region.w,
                                            region.h,
                                            region.x,
                                            region.y,
                                            &mag_only,
                                            &mut fx_rt,
                                            now,
                                            true,
                                        );
                                    }
                                } else {
                                    session.live_draw.render_on_frame(&mut frame_scratch, region.w, region.h);
                                    let mut eff_fx = session.mouse_fx;
                                    eff_fx.large_cursor = session.effective_large_cursor();
                                    render_mouse_effects_on_frame(
                                        &mut frame_scratch,
                                        region.w,
                                        region.h,
                                        region.x,
                                        region.y,
                                        &eff_fx,
                                        &mut fx_rt,
                                        now,
                                        true,
                                    );
                                }
                            }
                            &frame_scratch
                        } else {
                            let f = fallback_owned.as_mut().unwrap();
                            if needs_mutate {
                                session.live_draw.render_on_frame(&mut f.pixels, region.w, region.h);
                                render_mouse_effects_on_frame(
                                    &mut f.pixels,
                                    region.w,
                                    region.h,
                                    region.x,
                                    region.y,
                                    &session.mouse_fx,
                                    &mut fx_rt,
                                    now,
                                    true,
                                );
                            }
                            &f.pixels
                        };
                        let dt_us = session.elapsed_us.saturating_sub(last_frame_elapsed_us);
                        last_frame_elapsed_us = session.elapsed_us;
                        match e.actual_format() {
                            RecordFormat::Mp4 => {
                                let interval = session.frame_interval_us().max(1);
                                let repeats = ((dt_us + interval / 2) / interval).clamp(1, 30);
                                for _ in 0..repeats {
                                    e.push_frame(
                                        pixels,
                                        session.gif_delay_cs(),
                                        output_base_no_ext,
                                        region,
                                    );
                                    if e.actual_format() != RecordFormat::Mp4 {
                                        break;
                                    }
                                }
                            }
                            RecordFormat::Gif => {
                                let delay_cs = ((dt_us + 5_000) / 10_000).clamp(2, 500) as u16;
                                e.push_frame(pixels, delay_cs, output_base_no_ext, region);
                            }
                        }
                        session.format = e.actual_format();
                    }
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
                        if m.window == draw_win {
                            let sx = if ui_region.w > 0 {
                                ((m.x as i64) * (region.w as i64) / (ui_region.w as i64)) as i32
                            } else {
                                m.x
                            };
                            let sy = if ui_region.h > 0 {
                                ((m.y as i64) * (region.h as i64) / (ui_region.h as i64)) as i32
                            } else {
                                m.y
                            };
                            hover_draw_pos = (sx, sy);
                            if session.live_draw.handle_popup_color_drag(sx, sy) {
                                needs_redraw = true;
                                ovl_dirty = true;
                            } else if session.live_draw.drawing {
                                let mods = Modifiers {
                                    shift: (m.state & 1) != 0,
                                    ctrl: (m.state & 4) != 0,
                                };
                                session.live_draw.update_stroke_with_mods(
                                    sx,
                                    sy,
                                    mods,
                                    region.w,
                                    region.h,
                                );
                                ovl_dirty = true;
                            }
                        } else if session.handle_color_picker_drag(m.x, m.y) {
                            needs_redraw = true;
                        } else if let Some((ox, oy)) = dragging {
                            let _ = x_move_win(dpy, bar_win, m.x_root - ox, m.y_root - oy);
                            let _ = x_flush(dpy);
                        } else if session.handle_mouse_move(m.x, m.y) {
                            needs_redraw = true;
                        }
                    }
                    EV_BUTTON_PRESS => {
                        let b = ev.button;
                        if b.button == 3 && session.live_draw.enabled {
                            if b.window == draw_win {
                                let sx = if ui_region.w > 0 {
                                    ((b.x as i64) * (region.w as i64) / (ui_region.w as i64)) as i32
                                } else {
                                    b.x
                                };
                                let sy = if ui_region.h > 0 {
                                    ((b.y as i64) * (region.h as i64) / (ui_region.h as i64)) as i32
                                } else {
                                    b.y
                                };
                                if session
                                    .live_draw
                                    .handle_right_click(sx, sy, region.w, region.h)
                                {
                                    needs_redraw = true;
                                    ovl_dirty = true;
                                }
                            } else {
                                session.live_draw.color_picker_open =
                                    !session.live_draw.color_picker_open;
                                session.live_draw.popup_color_pos = None;
                                session.live_draw.color_drag =
                                    shot_core::rec_ui::LiveColorDrag::None;
                                needs_redraw = true;
                            }
                        } else if b.window == draw_win && b.button == 1 && session.live_draw.enabled {
                            let sx = if ui_region.w > 0 {
                                ((b.x as i64) * (region.w as i64) / (ui_region.w as i64)) as i32
                            } else {
                                b.x
                            };
                            let sy = if ui_region.h > 0 {
                                ((b.y as i64) * (region.h as i64) / (ui_region.h as i64)) as i32
                            } else {
                                b.y
                            };
                            if session.live_draw.handle_popup_color_down(sx, sy) {
                                needs_redraw = true;
                                ovl_dirty = true;
                            } else {
                                session
                                    .live_draw
                                    .begin_stroke_in(sx, sy, region.w, region.h);
                                needs_redraw = true;
                                ovl_dirty = true;
                            }
                        } else if b.button == 1 {
                            if session.handle_color_picker_down(b.x, b.y) {
                                needs_redraw = true;
                            } else {
                                let hit = session.hit_test_for(b.x, b.y);
                                if session.apply_fx_click(hit) {
                                    needs_redraw = true;
                                } else {
                                    match hit {
                                        RecBarHit::Drag => dragging = Some((b.x, b.y)),
                                        RecBarHit::ToggleFormat => {
                                            session.toggle_format();
                                            if session.phase != RecordPhase::Idle {
                                                pw_reader = None;
                                                enc = None;
                                                start_enc(
                                                    &mut session,
                                                    &mut enc,
                                                    &mut pw_reader,
                                                    &mut last_frame_elapsed_us,
                                                    canvas,
                                                );
                                            }
                                            needs_redraw = true;
                                        }
                                        RecBarHit::ToggleSystemAudio => {
                                            session.toggle_system_audio();
                                            if let Some(ref mut e) = enc {
                                                e.sync_audio(
                                                    session.capture_system_audio,
                                                    session.capture_mic,
                                                );
                                            }
                                            needs_redraw = true;
                                        }
                                        RecBarHit::ToggleMic => {
                                            session.toggle_mic();
                                            if let Some(ref mut e) = enc {
                                                e.sync_audio(
                                                    session.capture_system_audio,
                                                    session.capture_mic,
                                                );
                                            }
                                            needs_redraw = true;
                                        }
                                        RecBarHit::PauseResume => {
                                            if session.phase == RecordPhase::Idle {
                                                start_enc(
                                                    &mut session,
                                                    &mut enc,
                                                    &mut pw_reader,
                                                    &mut last_frame_elapsed_us,
                                                    canvas,
                                                );
                                            } else {
                                                session.toggle_pause(monotonic_micros());
                                            }
                                            needs_redraw = true;
                                        }
                                        RecBarHit::Stop => {
                                            session.request_stop();
                                            break;
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    EV_BUTTON_RELEASE => {
                        dragging = None;
                        session.end_color_picker_drag();
                        session.live_draw.end_stroke();
                    }
                    EV_KEY_PRESS => {
                        let mut k = ev.key;
                        let sym = x_lookup_ks(&mut k, 0);
                        let shift = (k.state & 1) != 0;
                        let ctrl = (k.state & 4) != 0;
                        if session.live_draw.can_accept_text_input() {
                            if sym == XK_ESCAPE || sym == XK_RETURN {
                                session.live_draw.finish_text_edit();
                            } else if sym == 0xff08 {
                                session.live_draw.handle_backspace();
                            } else if sym == 0xff09 {
                                session.live_draw.cycle_text_font();
                            } else if ctrl && (sym == 0x62 || sym == 0x42) {
                                session.live_draw.toggle_text_bold();
                            } else if ctrl && (sym == 0x69 || sym == 0x49) {
                                session.live_draw.toggle_text_italic();
                            } else if matches!(sym, 0xff51..=0xff54) {
                                let step = if shift { 10 } else { 2 };
                                let (dx, dy) = match sym {
                                    0xff51 => (-step, 0),
                                    0xff53 => (step, 0),
                                    0xff52 => (0, -step),
                                    _ => (0, step),
                                };
                                session
                                    .live_draw
                                    .canvas
                                    .nudge_editing_text(dx, dy, region.w, region.h);
                            } else if !ctrl {
                                let mut buf = [0u8; 32];
                                let mut ks_out: c_ulong = 0;
                                let n = if let Some(lookup) = x_lookup_str {
                                    lookup(
                                        &mut k,
                                        buf.as_mut_ptr().cast::<c_char>(),
                                        buf.len() as c_int,
                                        &mut ks_out,
                                        ptr::null_mut(),
                                    )
                                } else {
                                    0
                                };
                                if n > 0 {
                                    if let Ok(s) = core::str::from_utf8(&buf[..n as usize]) {
                                        if s.chars().all(|c| !c.is_control()) {
                                            session.live_draw.handle_text_input(s);
                                        }
                                    }
                                } else if (0x20..=0x7e).contains(&sym) {
                                    let ch = [sym as u8];
                                    if let Ok(s) = core::str::from_utf8(&ch) {
                                        session.live_draw.handle_text_input(s);
                                    }
                                }
                            }
                            if let Some(tid) = session.live_draw.text_needs_raster.take() {
                                if let Some(entry) = session.live_draw.store.text_entry_mut(tid) {
                                    super::freetype::rasterize_text_entry(entry);
                                }
                            }
                            ovl_dirty = true;
                        } else if session.live_draw.enabled
                            && (sym == 0xffff || sym == 0xff08)
                            && session.live_draw.selected_ann.is_some()
                        {
                            session.live_draw.delete_selected();
                            ovl_dirty = true;
                        } else if session.live_draw.enabled
                            && (sym == 0x72 || sym == 0x52)
                            && !ctrl
                            && session.live_draw.selected_ann.is_some()
                        {
                            session.live_draw.rotate_selected(shift);
                            ovl_dirty = true;
                        } else if session.live_draw.enabled
                            && (sym == 0x7a || sym == 0x5a)
                            && ctrl
                        {
                            if shift {
                                session.live_draw.redo();
                            } else {
                                session.live_draw.undo();
                            }
                            ovl_dirty = true;
                        } else if session.live_draw.enabled
                            && !ctrl
                            && (0x20..=0x7e).contains(&sym)
                            && KeyCode::from_ascii(sym as u8).is_some_and(|kc| {
                                session
                                    .live_draw
                                    .apply_tool_shortcut(kc, Modifiers { shift, ctrl })
                            })
                        {
                            needs_redraw = true;
                            ovl_dirty = true;
                        } else if sym == XK_ESCAPE {
                            if session.live_draw.enabled {
                                if session.live_draw.close_popup_color()
                                    || session.live_draw.selected_ann.take().is_some()
                                {
                                    ovl_dirty = true;
                                } else if session.live_draw.tool != shot_core::ToolKind::Select {
                                    session.live_draw.set_tool(shot_core::ToolKind::Select);
                                    needs_redraw = true;
                                    ovl_dirty = true;
                                } else {
                                    session.live_draw.enabled = false;
                                    session.live_draw.end_stroke();
                                    session.live_draw.finish_text_edit();
                                    needs_redraw = true;
                                    ovl_dirty = true;
                                }
                            } else {
                                session.request_stop();
                                break;
                            }
                        } else if session.phase == RecordPhase::Idle
                            && (sym == XK_RETURN || sym == XK_SPACE)
                        {
                            start_enc(
                                &mut session,
                                &mut enc,
                                &mut pw_reader,
                                &mut last_frame_elapsed_us,
                                canvas,
                            );
                            needs_redraw = true;
                        }
                    }
                    _ => {}
                }
            }
        }

        if kb_grabbed {
            if let Some(ungrab) = x_ungrab_kb {
                let _ = ungrab(dpy, 0);
            }
        }
        if !gc.is_null() {
            let _ = x_free_gc(dpy, gc);
        }
        if active_xcur != 0 {
            if let Some(fr) = x_free_cur {
                let _ = fr(dpy, active_xcur);
            }
        }
        if let Some(ref mut ovl) = live_ovl {
            ovl.destroy(dpy, x_free_gc, x_destroy_win);
        } else if draw_win != 0 {
            let _ = x_destroy_win(dpy, draw_win);
        }
        let _ = x_destroy_win(dpy, bar_win);
        for swin in strip_wins {
            if swin != 0 {
                let _ = x_destroy_win(dpy, swin);
            }
        }
        let _ = x_close(dpy);
    }

    drop(pw_reader);
    match enc {
        Some(e) => e.finish(),
        None => Ok(None),
    }
}

