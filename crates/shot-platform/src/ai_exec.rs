//! Platform-shared CPU AI OCR model discovery & execution (PaddleOCR/VietOCR).
//!
//! Strictly Lazy-Loaded: `onnxruntime` is only opened when the user invokes AI OCR,
//! and dropped immediately after inference so idle RAM remains `0 MB`.

use alloc::string::String;
use alloc::vec::Vec;

use shot_core::ai::{
    ctc_greedy_decode_utf8, extract_dbnet_text_boxes, join_ocr_lines, preprocess_rgb_nchw,
    preprocess_rgb_nchw_into, AiConfig, AiProfile, OcrEnginePref, DICT_OCR_MULTI, DICT_OCR_VI_EN,
    MODEL_OCR_DET, MODEL_OCR_REC_MULTI, MODEL_OCR_REC_VI_EN,
};
use shot_core::{err, RawImage, Rect};

use crate::ort::{join_native_path, ort_library_filename, OrtRuntime};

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

/// Resolves the installation directory for OCR models: `<exe_dir>/models/ocr`
/// (or `<cfg.models_dir>/ocr` if `models_dir` is explicitly overridden in `rustshot.ini`).
#[must_use]
pub fn default_install_ocr_dir(cfg: &AiConfig, portable: bool) -> String {
    join_native_path(&default_install_models_dir(cfg, portable), "ocr")
}

/// Resolves candidate OCR model directories in priority order:
/// 1. `<models_dir>/ocr` for each candidate `models/` directory (primary)
/// 2. `<models_dir>` itself (legacy fallback for pre-existing installs)
#[must_use]
pub fn candidate_ocr_dirs(cfg: &AiConfig) -> Vec<String> {
    let base = candidate_models_dirs(cfg);
    let mut dirs = Vec::with_capacity(base.len() * 2);
    for d in &base {
        dirs.push(join_native_path(d, "ocr"));
    }
    dirs.extend(base);
    dirs
}

fn find_file_in_dirs(dirs: &[String], filename: &str) -> Option<String> {
    for dir in dirs {
        let p = join_native_path(dir, filename);
        if file_exists_nonempty(&p) {
            return Some(p);
        }
    }
    None
}

/// Finds `onnxruntime.dll` / `libonnxruntime.so` inside any candidate `models/` directory.
#[must_use]
pub fn find_ort_library(cfg: &AiConfig) -> Option<String> {
    let dirs = candidate_models_dirs(cfg);
    find_file_in_dirs(&dirs, ort_library_filename())
}

/// Finds a specific model or dictionary file inside any candidate `models/` directory.
#[must_use]
pub fn find_model_file(cfg: &AiConfig, filename: &str) -> Option<String> {
    let dirs = candidate_models_dirs(cfg);
    find_file_in_dirs(&dirs, filename)
}

/// Finds an OCR model or dictionary file inside `<models_dir>/ocr/` (with legacy fallback to `<models_dir>/`).
#[must_use]
pub fn find_ocr_model_file(cfg: &AiConfig, filename: &str) -> Option<String> {
    let dirs = candidate_ocr_dirs(cfg);
    find_file_in_dirs(&dirs, filename)
}

/// Picks `(det_path, rec_path, dict_path)` for ONNX OCR according to `cfg`.
#[must_use]
pub fn resolve_ocr_models(cfg: &AiConfig) -> Option<(String, String, String)> {
    if cfg.ocr_engine == OcrEnginePref::OsNative {
        return None;
    }
    let dirs = candidate_ocr_dirs(cfg);
    let det = find_file_in_dirs(&dirs, MODEL_OCR_DET)?;
    let prefer_multi = cfg.ocr_engine == OcrEnginePref::MultilingualCjk
        || (cfg.ocr_engine == OcrEnginePref::Auto && cfg.profile == AiProfile::Multilingual);

    let find_multi = || {
        find_file_in_dirs(&dirs, MODEL_OCR_REC_MULTI)
            .and_then(|r| find_file_in_dirs(&dirs, DICT_OCR_MULTI).map(|d| (r, d)))
    };
    let find_vien = || {
        find_file_in_dirs(&dirs, MODEL_OCR_REC_VI_EN)
            .and_then(|r| find_file_in_dirs(&dirs, DICT_OCR_VI_EN).map(|d| (r, d)))
    };

    let (rec, dict) = if prefer_multi {
        find_multi().or_else(find_vien)?
    } else {
        find_vien().or_else(find_multi)?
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

    // Open `onnxruntime` + `OrtEnv` ONCE and share across det & rec sessions.
    let rt = OrtRuntime::open(&ort_path)?;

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
    let mut det_sess = rt.create_session(&det_path, 4)?;
    let boxes = det_sess.run_f32_1in_1out_with(
        &[1, 3, det_h as i64, det_w as i64],
        &mut det_in,
        |det_dims, det_out| {
            let (map_h, map_w) = if det_dims.len() >= 4 {
                (det_dims[2] as u32, det_dims[3] as u32)
            } else {
                (det_h, det_w)
            };
            extract_dbnet_text_boxes(det_out, map_w, map_h, vis.w, vis.h, 0.3)
        },
    )?;
    drop(det_sess);
    drop(det_in);
    if boxes.is_empty() {
        return Ok(Some(String::new()));
    }

    // 2. Recognition stage: crop each detected box to height=48, reuse input tensor buffer,
    //    and decode directly from the borrowed ORT output slice (zero `.to_vec()` clone).
    let mut rec_sess = rt.create_session(&rec_path, 4)?;
    let mut recognized: Vec<(Rect, String)> = Vec::with_capacity(boxes.len());
    let mut rec_in: Vec<f32> = Vec::new();

    for b in boxes {
        let abs_box = Rect::new(vis.x + b.x, vis.y + b.y, b.w, b.h);
        let rec_h = 48u32;
        let rec_w = (((b.w as f32 / b.h.max(1) as f32) * rec_h as f32) as u32).clamp(32, 1024);
        if !preprocess_rgb_nchw_into(
            img,
            abs_box,
            rec_w,
            rec_h,
            [0.5, 0.5, 0.5],
            [0.5, 0.5, 0.5],
            &mut rec_in,
        ) {
            continue;
        }
        if let Ok(Some(line)) = rec_sess.run_f32_1in_1out_with(
            &[1, 3, rec_h as i64, rec_w as i64],
            &mut rec_in,
            |rdims, rout| {
                if rdims.len() >= 3 {
                    let steps = rdims[1] as usize;
                    let classes = rdims[2] as usize;
                    let line = ctc_greedy_decode_utf8(rout, steps, classes, &vocab);
                    if !line.trim().is_empty() {
                        return Some(line);
                    }
                }
                None
            },
        ) {
            recognized.push((b, line));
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

    #[test]
    fn ocr_dir_lives_inside_models_dir_and_is_prioritized() {
        let cfg = AiConfig {
            models_dir: String::from("custom_models"),
            ..AiConfig::default()
        };
        let ocr_dir = default_install_ocr_dir(&cfg, false);
        assert!(
            ocr_dir.ends_with("custom_models\\ocr") || ocr_dir.ends_with("custom_models/ocr"),
            "unexpected ocr_dir: {ocr_dir}"
        );
        let dirs = candidate_ocr_dirs(&cfg);
        assert_eq!(dirs[0], ocr_dir);
    }
}

