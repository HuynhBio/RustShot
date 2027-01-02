//! Platform-shared CPU AI OCR model discovery & execution (PaddleOCR/VietOCR).
//!
//! Strictly Lazy-Loaded: `onnxruntime` is only opened when the user invokes AI OCR,
//! and dropped immediately after inference so idle RAM remains `0 MB`.

use alloc::string::String;
use alloc::vec::Vec;

use shot_core::ai::{
    ctc_greedy_decode_utf8, extract_dbnet_text_boxes, join_ocr_lines, preprocess_rgb_nchw,
    AiConfig, AiProfile, OcrEnginePref, DICT_OCR_MULTI, DICT_OCR_VI_EN, MODEL_OCR_DET,
    MODEL_OCR_REC_MULTI, MODEL_OCR_REC_VI_EN,
};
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
/// 1. Explicit `cfg.models_dir` from `rustshot.ini` (if set)
/// 2. `<exe_dir>/models` right next to the `RustShot` executable (always default)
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
    if dirs.is_empty() {
        dirs.push(String::from("models"));
    }
    dirs
}

/// Resolves the installation directory for AI models: always `<exe_dir>/models` right next to
/// the executable (unless `cfg.models_dir` is explicitly overridden in `rustshot.ini`).
#[must_use]
pub fn default_install_models_dir(cfg: &AiConfig, _portable: bool) -> String {
    if !cfg.models_dir.is_empty() {
        return cfg.models_dir.clone();
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            if let Some(p) = parent.to_str() {
                return join_native_path(p, "models");
            }
        }
    }
    String::from("models")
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
/// Returns `Ok(None)` when AI is disabled or ONNX runtime / OCR models are not installed.
pub fn run_ai_ocr_onnx(img: &RawImage, crop: Rect, cfg: &AiConfig) -> Result<Option<String>, i32> {
    if !cfg.enabled {
        return Ok(None);
    }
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
        let cfg = AiConfig {
            models_dir: String::from("nonexistent_models_dir_98765"),
            ..AiConfig::default()
        };
        let img = RawImage::new(32, 32, alloc::vec![0xFFFF_FFFFu32; 32 * 32].into_boxed_slice());
        assert_eq!(run_ai_ocr_onnx(&img, img.full_rect(), &cfg), Ok(None));
    }
}

