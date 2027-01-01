//! Platform-shared CPU AI model discovery & execution (Remove Background + PaddleOCR/VietOCR).
//!
//! Strictly Lazy-Loaded: `onnxruntime` is only opened when the user invokes AI BG Removal or OCR,
//! and dropped immediately after inference so idle RAM remains `0 MB`.

use alloc::string::String;
use alloc::vec::Vec;

use shot_core::ai::{
    ctc_greedy_decode_utf8, extract_dbnet_text_boxes, join_ocr_lines, preprocess_rgb_nchw,
    upsample_matte_bilinear, AiConfig, AiProfile, BgEnginePref, OcrEnginePref, DICT_OCR_MULTI,
    DICT_OCR_VI_EN, MODEL_OCR_DET, MODEL_OCR_REC_MULTI, MODEL_OCR_REC_VI_EN, MODEL_RMBG14,
    MODEL_U2NETP,
};
use shot_core::filter::BgRemoveMask;
use shot_core::{err, RawImage, Rect};

use crate::ort::{join_native_path, ort_library_filename, OrtSessionRunner};

/// Checks if a file exists and is non-empty on disk.
#[must_use]
pub fn file_exists_nonempty(path: &str) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

/// Resolves candidate `models/` directories in priority order:
/// 1. Explicit `cfg.models_dir` from `rustshot.ini`
/// 2. Portable `<exe_dir>/models`
/// 3. User data dir (`%APPDATA%\RustShot\models` on Windows / `~/.local/share/rustshot/models` on Linux)
#[must_use]
pub fn candidate_models_dirs(cfg: &AiConfig) -> Vec<String> {
    let mut dirs = Vec::new();
    if !cfg.models_dir.is_empty() {
        dirs.push(cfg.models_dir.clone());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            if let Some(p) = parent.to_str() {
                dirs.push(join_native_path(p, "models"));
            }
        }
    }
    #[cfg(windows)]
    if let Ok(appdata) = std::env::var("APPDATA") {
        let base = join_native_path(&appdata, "RustShot");
        dirs.push(join_native_path(&base, "models"));
    }
    #[cfg(not(windows))]
    if let Ok(home) = std::env::var("HOME") {
        let base = join_native_path(&home, ".local/share/rustshot");
        dirs.push(join_native_path(&base, "models"));
    }
    dirs
}

/// Resolves the primary installation directory for `RustShot ai install`.
#[must_use]
pub fn default_install_models_dir(cfg: &AiConfig, portable: bool) -> String {
    if !cfg.models_dir.is_empty() {
        return cfg.models_dir.clone();
    }
    if portable {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                if let Some(p) = parent.to_str() {
                    return join_native_path(p, "models");
                }
            }
        }
    }
    let cands = candidate_models_dirs(cfg);
    cands.last().cloned().unwrap_or_else(|| String::from("models"))
}

/// Finds `onnxruntime.dll` / `libonnxruntime.so` inside any candidate `models/` directory.
#[must_use]
pub fn find_ort_library(cfg: &AiConfig) -> Option<String> {
    let lib_name = ort_library_filename();
    for dir in candidate_models_dirs(cfg) {
        let p = join_native_path(&dir, lib_name);
        if file_exists_nonempty(&p) {
            return Some(p);
        }
    }
    None
}

/// Finds a specific model or dictionary file inside any candidate `models/` directory.
#[must_use]
pub fn find_model_file(cfg: &AiConfig, filename: &str) -> Option<String> {
    for dir in candidate_models_dirs(cfg) {
        let p = join_native_path(&dir, filename);
        if file_exists_nonempty(&p) {
            return Some(p);
        }
    }
    None
}

/// Picks `(model_path, input_size, mean, std)` for AI background removal according to `cfg`.
#[must_use]
pub fn resolve_bg_model(cfg: &AiConfig) -> Option<(String, u32, [f32; 3], [f32; 3])> {
    if cfg.bg_engine == BgEnginePref::FastAlgoV2 {
        return None;
    }
    let rmbg = find_model_file(cfg, MODEL_RMBG14);
    let u2 = find_model_file(cfg, MODEL_U2NETP);
    match cfg.bg_engine {
        BgEnginePref::LiteU2NetP => {
            u2.map(|p| (p, 320, [0.485, 0.456, 0.406], [0.229, 0.224, 0.225]))
        }
        BgEnginePref::QualityRmbg14 => {
            rmbg.map(|p| (p, 1024, [0.5, 0.5, 0.5], [1.0, 1.0, 1.0]))
        }
        BgEnginePref::Auto => match cfg.profile {
            AiProfile::Lite => u2
                .map(|p| (p, 320, [0.485, 0.456, 0.406], [0.229, 0.224, 0.225]))
                .or_else(|| rmbg.map(|p| (p, 1024, [0.5, 0.5, 0.5], [1.0, 1.0, 1.0]))),
            AiProfile::Standard | AiProfile::Multilingual => rmbg
                .map(|p| (p, 1024, [0.5, 0.5, 0.5], [1.0, 1.0, 1.0]))
                .or_else(|| u2.map(|p| (p, 320, [0.485, 0.456, 0.406], [0.229, 0.224, 0.225]))),
        },
        BgEnginePref::FastAlgoV2 => None,
    }
}

/// Returns `true` when both `onnxruntime` and a matching AI background-removal model are installed.
#[must_use]
pub fn has_ai_bg_model(cfg: &AiConfig) -> bool {
    find_ort_library(cfg).is_some() && resolve_bg_model(cfg).is_some()
}

/// Runs CPU ONNX background removal (`RMBG-1.4` or `U2-Netp`) on `crop` inside `img`.
/// Returns `Ok(None)` if AI model/runtime is not installed or disabled (caller falls back to V2).
pub fn run_ai_remove_bg(
    img: &RawImage,
    crop: Rect,
    cfg: &AiConfig,
) -> Result<Option<BgRemoveMask>, i32> {
    let Some(vis) = img.clamp_crop(crop) else {
        return Ok(None);
    };
    if vis.w < 8 || vis.h < 8 {
        return Ok(None);
    }
    let Some(ort_path) = find_ort_library(cfg) else {
        return Ok(None);
    };
    let Some((model_path, size, mean, std)) = resolve_bg_model(cfg) else {
        return Ok(None);
    };

    let mut input = preprocess_rgb_nchw(img, vis, size, size, mean, std);
    if input.is_empty() {
        return Ok(None);
    }

    let mut runner = OrtSessionRunner::load(&ort_path, &model_path, 4)?;
    let shape = [1i64, 3, size as i64, size as i64];
    let (out_dims, out_data) = runner.run_f32_1in_1out(&shape, &mut input)?;

    // Determine output spatial dimensions (supports [1, 1, H, W] and [1, H, W]).
    let (oh, ow) = if out_dims.len() >= 4 {
        (out_dims[2] as u32, out_dims[3] as u32)
    } else if out_dims.len() == 3 {
        (out_dims[1] as u32, out_dims[2] as u32)
    } else {
        (size, size)
    };
    let alpha = upsample_matte_bilinear(&out_data, ow, oh, vis.w, vis.h);
    if alpha.len() != (vis.w as usize) * (vis.h as usize) {
        return Err(err::ERR_ENCODE_FAILED);
    }

    // Estimate average background RGB from pixels where alpha == 0 for clean edge decontamination.
    let stride = img.width as usize;
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut cnt = 0u64;
    for y in 0..vis.h as usize {
        let src_row = (vis.y as usize + y) * stride + vis.x as usize;
        let a_row = y * vis.w as usize;
        for x in 0..vis.w as usize {
            if alpha[a_row + x] <= 8 {
                let px = img.pixels[src_row + x];
                sum_r += ((px >> 16) & 0xFF) as u64;
                sum_g += ((px >> 8) & 0xFF) as u64;
                sum_b += (px & 0xFF) as u64;
                cnt += 1;
            }
        }
    }
    let bg_rgb = if cnt > 0 {
        ((sum_r / cnt) as u8, (sum_g / cnt) as u8, (sum_b / cnt) as u8)
    } else {
        (255, 255, 255)
    };

    Ok(Some(BgRemoveMask { bg_rgb, alpha }))
}

/// Picks `(det_path, rec_path, dict_path)` for ONNX OCR according to `cfg`.
#[must_use]
pub fn resolve_ocr_models(cfg: &AiConfig) -> Option<(String, String, String)> {
    if cfg.ocr_engine == OcrEnginePref::OsNative {
        return None;
    }
    let det = find_model_file(cfg, MODEL_OCR_DET)?;
    let prefer_multi = cfg.ocr_engine == OcrEnginePref::MultilingualCjk
        || (cfg.ocr_engine == OcrEnginePref::Auto && cfg.profile == AiProfile::Multilingual);

    let multi_pair = find_model_file(cfg, MODEL_OCR_REC_MULTI)
        .and_then(|r| find_model_file(cfg, DICT_OCR_MULTI).map(|d| (r, d)));
    let vien_pair = find_model_file(cfg, MODEL_OCR_REC_VI_EN)
        .and_then(|r| find_model_file(cfg, DICT_OCR_VI_EN).map(|d| (r, d)));

    let (rec, dict) = if prefer_multi {
        multi_pair.or(vien_pair)?
    } else {
        vien_pair.or(multi_pair)?
    };
    Some((det, rec, dict))
}

/// Runs 2-stage CPU ONNX OCR (`PP-OCRv5 det` -> `rec` + CTC UTF-8 decode) on `crop` inside `img`.
/// Returns `Ok(None)` when ONNX runtime or OCR models are not installed.
pub fn run_ai_ocr_onnx(img: &RawImage, crop: Rect, cfg: &AiConfig) -> Result<Option<String>, i32> {
    let Some(vis) = img.clamp_crop(crop) else {
        return Ok(Some(String::new()));
    };
    if vis.w < 8 || vis.h < 8 {
        return Ok(Some(String::new()));
    }
    let Some(ort_path) = find_ort_library(cfg) else {
        return Ok(None);
    };
    let Some((det_path, rec_path, dict_path)) = resolve_ocr_models(cfg) else {
        return Ok(None);
    };

    let dict_raw = std::fs::read_to_string(&dict_path).map_err(|_| err::ERR_IO_FAILED)?;
    let vocab: Vec<&str> = dict_raw.lines().collect();
    if vocab.is_empty() {
        return Err(err::ERR_INVALID_ARG);
    }

    // 1. Detection stage: resize longest edge <= 960, rounded to multiple of 32.
    let max_side = 960.0f32;
    let scale = (max_side / (vis.w.max(vis.h) as f32)).min(1.0);
    let det_w = (((vis.w as f32 * scale) as u32).max(32) + 16) & !31;
    let det_h = (((vis.h as f32 * scale) as u32).max(32) + 16) & !31;

    let mut det_in = preprocess_rgb_nchw(
        img,
        vis,
        det_w,
        det_h,
        [0.485, 0.456, 0.406],
        [0.229, 0.224, 0.225],
    );
    let mut det_runner = OrtSessionRunner::load(&ort_path, &det_path, 4)?;
    let (det_dims, det_out) =
        det_runner.run_f32_1in_1out(&[1, 3, det_h as i64, det_w as i64], &mut det_in)?;
    drop(det_runner);

    let (map_h, map_w) = if det_dims.len() >= 4 {
        (det_dims[2] as u32, det_dims[3] as u32)
    } else {
        (det_h, det_w)
    };
    let boxes = extract_dbnet_text_boxes(&det_out, map_w, map_h, vis.w, vis.h, 0.3);
    if boxes.is_empty() {
        return Ok(Some(String::new()));
    }

    // 2. Recognition stage: crop each detected box to height=48, run CTC greedy decode.
    let mut rec_runner = OrtSessionRunner::load(&ort_path, &rec_path, 4)?;
    let mut recognized: Vec<(Rect, String)> = Vec::with_capacity(boxes.len());

    for b in boxes {
        let abs_box = Rect::new(vis.x + b.x, vis.y + b.y, b.w, b.h);
        let rec_h = 48u32;
        let rec_w = (((b.w as f32 / b.h.max(1) as f32) * rec_h as f32) as u32).clamp(32, 1024);
        let mut rec_in = preprocess_rgb_nchw(
            img,
            abs_box,
            rec_w,
            rec_h,
            [0.5, 0.5, 0.5],
            [0.5, 0.5, 0.5],
        );
        if rec_in.is_empty() {
            continue;
        }
        if let Ok((rdims, rout)) =
            rec_runner.run_f32_1in_1out(&[1, 3, rec_h as i64, rec_w as i64], &mut rec_in)
        {
            if rdims.len() >= 3 {
                let steps = rdims[1] as usize;
                let classes = rdims[2] as usize;
                let line = ctc_greedy_decode_utf8(&rout, steps, classes, &vocab);
                if !line.trim().is_empty() {
                    recognized.push((b, line));
                }
            }
        }
    }

    Ok(Some(join_ocr_lines(&recognized)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_models_returns_none_cleanly() {
        let mut cfg = AiConfig::default();
        cfg.models_dir = String::from("nonexistent_models_dir_98765");
        assert!(!has_ai_bg_model(&cfg));
        let img = RawImage::new(32, 32, alloc::vec![0xFFFF_FFFFu32; 32 * 32].into_boxed_slice());
        assert_eq!(run_ai_remove_bg(&img, img.full_rect(), &cfg), Ok(None));
        assert_eq!(run_ai_ocr_onnx(&img, img.full_rect(), &cfg), Ok(None));
    }
}

