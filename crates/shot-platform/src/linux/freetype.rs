//! Linux UTF-8 / Vietnamese text rasterizer via dynamically loaded `libfreetype.so.6`.
//!
//! Zero external font crates; loads system sans-serif TrueType font on demand.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use core::ptr;
use std::sync::OnceLock;

use shot_core::{FontFamily, TextGlyphEntry};

use super::dl::DynLib;

const FT_LOAD_RENDER: i32 = 1 << 2;

const SANS_FONTS: &[&[u8]] = &[
    b"/usr/share/fonts/noto/NotoSans-Regular.ttf\0",
    b"/usr/share/fonts/noto/NotoSans[wdth,wght].ttf\0",
    b"/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSans.ttf\0",
    b"/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf\0",
    b"/usr/share/fonts/liberation/LiberationSans-Regular.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf\0",
    b"/usr/share/fonts/gnu-free/FreeSans.ttf\0",
    b"/usr/share/fonts/cantarell/Cantarell-VF.otf\0",
    b"/usr/share/fonts/adwaita-sans/AdwaitaSans-Regular.ttf\0",
];

static DISCOVERED_FONT: OnceLock<Option<Vec<u8>>> = OnceLock::new();

fn scan_fonts_dir(dir: &std::path::Path, depth: u8, best: &mut Option<(u8, Vec<u8>)>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_fonts_dir(&path, depth - 1, best);
            if best.as_ref().is_some_and(|(score, _)| *score >= 3) {
                return;
            }
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".ttf") || lower.ends_with(".otf")) {
            continue;
        }
        if lower.contains("emoji")
            || lower.contains("symbol")
            || lower.contains("math")
            || lower.contains("icons")
            || lower.contains("dingbat")
        {
            continue;
        }
        let score = if lower.contains("notosans") && !lower.contains("cjk") && !lower.contains("mono")
        {
            3
        } else if lower.contains("sans") || lower.contains("dejavu") || lower.contains("liberation") {
            2
        } else {
            1
        };
        if best.as_ref().is_none_or(|(cur, _)| score > *cur) {
            if let Some(pstr) = path.to_str() {
                let mut v = pstr.as_bytes().to_vec();
                v.push(0);
                *best = Some((score, v));
            }
        }
    }
}

fn discovered_system_font() -> Option<&'static [u8]> {
    DISCOVERED_FONT
        .get_or_init(|| {
            let mut best = None;
            scan_fonts_dir(std::path::Path::new("/usr/share/fonts"), 4, &mut best);
            best.map(|(_, path)| path)
        })
        .as_deref()
}
const SERIF_FONTS: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSerif.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf\0",
    b"/usr/share/fonts/truetype/noto/NotoSerif-Regular.ttf\0",
];
const MONO_FONTS: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSansMono.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf\0",
    b"/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf\0",
];

const SANS_BOLD: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSans-Bold.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf\0",
];
const SANS_ITALIC: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSans-Oblique.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationSans-Italic.ttf\0",
];
const SANS_BOLD_ITALIC: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSans-BoldOblique.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSans-BoldOblique.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationSans-BoldItalic.ttf\0",
];
const SERIF_BOLD: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf\0",
];
const SERIF_ITALIC: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSerif-Italic.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf\0",
];
const SERIF_BOLD_ITALIC: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSerif-BoldItalic.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSerif-BoldItalic.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf\0",
];
const MONO_BOLD: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf\0",
];
const MONO_ITALIC: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Oblique.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSansMono-Oblique.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationMono-Italic.ttf\0",
];
const MONO_BOLD_ITALIC: &[&[u8]] = &[
    b"/usr/share/fonts/truetype/dejavu/DejaVuSansMono-BoldOblique.ttf\0",
    b"/usr/share/fonts/TTF/DejaVuSansMono-BoldOblique.ttf\0",
    b"/usr/share/fonts/truetype/liberation/LiberationMono-BoldItalic.ttf\0",
];

fn font_candidates(family: FontFamily, bold: bool, italic: bool) -> &'static [&'static [u8]] {
    match (family, bold, italic) {
        (FontFamily::Sans, false, false) => SANS_FONTS,
        (FontFamily::Sans, true, false) => SANS_BOLD,
        (FontFamily::Sans, false, true) => SANS_ITALIC,
        (FontFamily::Sans, true, true) => SANS_BOLD_ITALIC,
        (FontFamily::Serif, false, false) => SERIF_FONTS,
        (FontFamily::Serif, true, false) => SERIF_BOLD,
        (FontFamily::Serif, false, true) => SERIF_ITALIC,
        (FontFamily::Serif, true, true) => SERIF_BOLD_ITALIC,
        (FontFamily::Mono, false, false) => MONO_FONTS,
        (FontFamily::Mono, true, false) => MONO_BOLD,
        (FontFamily::Mono, false, true) => MONO_ITALIC,
        (FontFamily::Mono, true, true) => MONO_BOLD_ITALIC,
    }
}

#[repr(C)]
struct FtVector {
    x: c_long,
    y: c_long,
}

#[repr(C)]
struct FtBitmap {
    rows: c_uint,
    width: c_uint,
    pitch: c_int,
    buffer: *const u8,
    num_grays: u16,
    pixel_mode: u8,
    palette_mode: u8,
    palette: *mut c_void,
}

#[repr(C)]
struct FtGlyphMetrics {
    width: c_long,
    height: c_long,
    hori_bearing_x: c_long,
    hori_bearing_y: c_long,
    hori_advance: c_long,
    vert_bearing_x: c_long,
    vert_bearing_y: c_long,
    vert_advance: c_long,
}

#[repr(C)]
struct FtGlyphSlotRec {
    library: *mut c_void,
    face: *mut c_void,
    next: *mut c_void,
    glyph_index: c_uint,
    generic_data: *mut c_void,
    generic_finalizer: *mut c_void,
    metrics: FtGlyphMetrics,
    linear_hori_advance: c_long,
    linear_vert_advance: c_long,
    advance: FtVector,
    format: c_uint,
    bitmap: FtBitmap,
    bitmap_left: c_int,
    bitmap_top: c_int,
}

#[repr(C)]
struct FtFacePrefix {
    num_faces: c_long,
    face_index: c_long,
    face_flags: c_long,
    style_flags: c_long,
    num_glyphs: c_long,
    family_name: *const c_char,
    style_name: *const c_char,
    num_fixed_sizes: c_int,
    available_sizes: *mut c_void,
    num_charmaps: c_int,
    charmaps: *mut c_void,
    generic_data: *mut c_void,
    generic_finalizer: *mut c_void,
    bbox_xmin: c_long,
    bbox_ymin: c_long,
    bbox_xmax: c_long,
    bbox_ymax: c_long,
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    height: i16,
    max_advance_width: i16,
    max_advance_height: i16,
    underline_position: i16,
    underline_thickness: i16,
    glyph: *mut FtGlyphSlotRec,
}

type FtInitFn = unsafe extern "C" fn(*mut *mut c_void) -> c_int;
type FtDoneFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type FtNewFaceFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_long, *mut *mut c_void) -> c_int;
type FtDoneFaceFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type FtSetPixelSizesFn = unsafe extern "C" fn(*mut c_void, c_uint, c_uint) -> c_int;
type FtLoadCharFn = unsafe extern "C" fn(*mut c_void, c_ulong, i32) -> c_int;

/// Rasterizes UTF-8 `entry.text` into `entry.alpha` via `libfreetype.so.6`.
pub fn rasterize_text_entry(entry: &mut TextGlyphEntry) {
    if entry.text.is_empty() {
        entry.width = 0;
        entry.height = 0;
        entry.alpha = Box::new([]);
        return;
    }

    let Ok(ft) = DynLib::open_any(&[b"libfreetype.so.6\0", b"libfreetype.so\0"]) else {
        return;
    };

    // SAFETY: Standard FreeType 2 C ABI symbols; face and library are freed before return.
    unsafe {
        let Ok(ft_init): Result<FtInitFn, _> = ft.symbol(b"FT_Init_FreeType\0") else {
            return;
        };
        let Ok(ft_done): Result<FtDoneFn, _> = ft.symbol(b"FT_Done_FreeType\0") else {
            return;
        };
        let Ok(ft_new_face): Result<FtNewFaceFn, _> = ft.symbol(b"FT_New_Face\0") else {
            return;
        };
        let Ok(ft_done_face): Result<FtDoneFaceFn, _> = ft.symbol(b"FT_Done_Face\0") else {
            return;
        };
        let Ok(ft_set_px): Result<FtSetPixelSizesFn, _> = ft.symbol(b"FT_Set_Pixel_Sizes\0")
        else {
            return;
        };
        let Ok(ft_load_char): Result<FtLoadCharFn, _> = ft.symbol(b"FT_Load_Char\0") else {
            return;
        };

        let mut lib: *mut c_void = ptr::null_mut();
        if ft_init(&mut lib) != 0 || lib.is_null() {
            return;
        }

        let mut face: *mut c_void = ptr::null_mut();
        for &font_path in font_candidates(entry.font_family, entry.bold, entry.italic)
            .iter()
            .chain(SANS_FONTS.iter())
        {
            if ft_new_face(lib, font_path.as_ptr().cast::<c_char>(), 0, &mut face) == 0
                && !face.is_null()
            {
                break;
            }
        }
        if face.is_null() {
            if let Some(dyn_path) = discovered_system_font() {
                let _ = ft_new_face(lib, dyn_path.as_ptr().cast::<c_char>(), 0, &mut face);
            }
        }
        if face.is_null() {
            let _ = ft_done(lib);
            return;
        }

        let px_size = (entry.font_size as c_uint).clamp(12, 96);
        let _ = ft_set_px(face, 0, px_size);

        // Pass 1: measure total width.
        let mut total_w: i32 = 4;
        for ch in entry.text.chars() {
            if ft_load_char(face, ch as c_ulong, FT_LOAD_RENDER) == 0 {
                let slot = (*face.cast::<FtFacePrefix>()).glyph;
                if !slot.is_null() {
                    total_w += ((*slot).advance.x >> 6) as i32;
                }
            }
        }

        let w = (total_w.max(8) as u32).min(4096);
        let h = (px_size + px_size / 3 + 4).min(1024);
        let baseline = px_size as i32;
        let mut alpha = vec![0u8; (w as usize) * (h as usize)].into_boxed_slice();

        // Pass 2: blit each glyph bitmap into `alpha`.
        let mut pen_x: i32 = 2;
        for ch in entry.text.chars() {
            if ft_load_char(face, ch as c_ulong, FT_LOAD_RENDER) != 0 {
                continue;
            }
            let slot = (*face.cast::<FtFacePrefix>()).glyph;
            if slot.is_null() {
                continue;
            }
            let bmp = &(*slot).bitmap;
            if !bmp.buffer.is_null() && bmp.width > 0 && bmp.rows > 0 {
                let dst_x0 = pen_x + (*slot).bitmap_left;
                let dst_y0 = baseline - (*slot).bitmap_top;
                let pitch = bmp.pitch.unsigned_abs() as usize;
                for row in 0..bmp.rows as usize {
                    let dy = dst_y0 + row as i32;
                    if dy < 0 || dy as u32 >= h {
                        continue;
                    }
                    for col in 0..bmp.width as usize {
                        let dx = dst_x0 + col as i32;
                        if dx < 0 || dx as u32 >= w {
                            continue;
                        }
                        let cov = *bmp.buffer.add(row * pitch + col);
                        let idx = (dy as usize) * (w as usize) + (dx as usize);
                        if cov > alpha[idx] {
                            alpha[idx] = cov;
                        }
                    }
                }
            }
            pen_x += ((*slot).advance.x >> 6) as i32;
        }

        let _ = ft_done_face(face);
        let _ = ft_done(lib);

        entry.width = w;
        entry.height = h;
        entry.alpha = alpha;
    }
}

