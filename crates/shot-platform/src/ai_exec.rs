//! Platform-shared CPU AI model discovery & execution (Remove Background + PaddleOCR/VietOCR).
//!
//! Strictly Lazy-Loaded: `onnxruntime` is only opened when the user invokes AI BG Removal or OCR,
//! and dropped immediately after inference so idle RAM remains `0 MB`.

use alloc::string::String;
use alloc::vec::Vec;

use shot_core::ai::{
    apply_sigmoid_if_logits, ctc_greedy_decode_utf8, extract_dbnet_text_boxes, join_ocr_lines,
    preprocess_rgb_nchw, upsample_matte_bilinear, AiConfig, AiProfile, BgEnginePref, BgModelSpec,
    OcrEnginePref, ALL_BG_AI_ENGINES, DICT_OCR_MULTI, DICT_OCR_VI_EN, MODEL_OCR_DET,
    MODEL_OCR_REC_MULTI, MODEL_OCR_REC_VI_EN,
};
use shot_core::filter::{refine_ai_matte_edges, BgRemoveMask};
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

/// Lists candidate `(model_path, BgModelSpec)` pairs in priority order for `cfg`.
fn resolve_bg_model_candidates(cfg: &AiConfig) -> Vec<(String, BgModelSpec)> {
    let mut out = Vec::new();
    if cfg.bg_engine.is_non_ai() {
        return out;
    }
    if let Some(spec) = cfg.bg_engine.spec() {
        if let Some(p) = find_model_file(cfg, spec.filename) {
            out.push((p, spec));
        }
        return out;
    }
    // `BgEnginePref::Auto`: in `Lite` profile try fast models first; otherwise highest-quality first.
    if cfg.profile == AiProfile::Lite {
        for eng in [BgEnginePref::LiteU2NetP, BgEnginePref::ModNet, BgEnginePref::U2Net] {
            if let Some(spec) = eng.spec() {
                if let Some(p) = find_model_file(cfg, spec.filename) {
                    out.push((p, spec));
                }
            }
        }
    }
    for eng in ALL_BG_AI_ENGINES {
        if let Some(spec) = eng.spec() {
            if out.iter().any(|(_, s)| s.engine == spec.engine) {
                continue;
            }
            if let Some(p) = find_model_file(cfg, spec.filename) {
                out.push((p, spec));
            }
        }
    }
    out
}

/// Picks `(model_path, BgModelSpec)` for AI background removal across all 10 supported models.
#[must_use]
pub fn resolve_bg_model(cfg: &AiConfig) -> Option<(String, BgModelSpec)> {
    resolve_bg_model_candidates(cfg).into_iter().next()
}

/// Returns `true` when AI is enabled and both `onnxruntime` and a matching AI BG model exist.
#[must_use]
pub fn has_ai_bg_model(cfg: &AiConfig) -> bool {
    cfg.enabled && find_ort_library(cfg).is_some() && resolve_bg_model(cfg).is_some()
}

/// Extracts `(width, height, plane_offset)` for the alpha matte plane from any common ONNX layout:
/// `[1, 1, H, W]`, `[1, 4, H, W]` (RGBA alpha = channel 3), `[1, H, W, 1]` (NHWC), `[1, H, W]`, `[H, W]`.
fn decode_matte_layout(out_dims: &[i64], fallback_w: u32, fallback_h: u32) -> (u32, u32, usize) {
    if out_dims.len() >= 4 {
        let d1 = out_dims[1].max(1) as u32;
        let d2 = out_dims[2].max(1) as u32;
        let d3 = out_dims[3].max(1) as u32;
        if d3 == 1 && d1 > 4 && d2 > 4 {
            // NHWC: [1, H, W, 1]
            (d2, d1, 0)
        } else if d1 == 4 && d2 > 4 && d3 > 4 {
            // NCHW RGBA: [1, 4, H, W] -> alpha is channel 3
            let plane = (d2 as usize).saturating_mul(d3 as usize);
            (d3, d2, plane.saturating_mul(3))
        } else {
            // Standard NCHW: [1, C, H, W]
            (d3, d2, 0)
        }
    } else if out_dims.len() == 3 {
        let d0 = out_dims[0].max(1) as u32;
        let d1 = out_dims[1].max(1) as u32;
        let d2 = out_dims[2].max(1) as u32;
        if d2 == 1 && d0 > 4 && d1 > 4 {
            (d1, d0, 0)
        } else {
            (d2, d1, 0)
        }
    } else if out_dims.len() == 2 {
        (out_dims[1].max(1) as u32, out_dims[0].max(1) as u32, 0)
    } else {
        (fallback_w, fallback_h, 0)
    }
}

fn run_single_bg_model(
    img: &RawImage,
    vis: Rect,
    ort_path: &str,
    model_path: &str,
    spec: BgModelSpec,
) -> Result<BgRemoveMask, i32> {
    let mut runner = OrtSessionRunner::load(ort_path, model_path, 4)?;
    let (in_w, in_h) = runner
        .input_fixed_wh()
        .unwrap_or((spec.input_size, spec.input_size));
    let mut input = preprocess_rgb_nchw(img, vis, in_w, in_h, spec.mean, spec.std);
    if input.is_empty() {
        return Err(err::ERR_INVALID_ARG);
    }

    let shape = [1i64, 3, in_h as i64, in_w as i64];
    let (out_dims, mut out_data) = runner.run_f32_1in_1out(&shape, &mut input)?;
    drop(runner);

    let (ow, oh, plane_off) = decode_matte_layout(&out_dims, in_w, in_h);
    let plane_len = (ow as usize).saturating_mul(oh as usize);
    let plane_end = plane_off.saturating_add(plane_len);
    if plane_len == 0 || out_data.len() < plane_end {
        return Err(err::ERR_ENCODE_FAILED);
    }
    let matte = &mut out_data[plane_off..plane_end];
    apply_sigmoid_if_logits(matte, spec.apply_sigmoid);
    let mut alpha = upsample_matte_bilinear(matte, ow, oh, vis.w, vis.h);
    if alpha.len() != (vis.w as usize) * (vis.h as usize) {
        return Err(err::ERR_ENCODE_FAILED);
    }
    refine_ai_matte_edges(img, vis, &mut alpha);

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

    Ok(BgRemoveMask { bg_rgb, alpha })
}

/// Runs CPU ONNX background removal (any of the 10 supported models) on `crop` inside `img`.
/// Returns `Ok(None)` if AI is disabled or model/runtime is not installed (caller falls back to V3).
pub fn run_ai_remove_bg(
    img: &RawImage,
    crop: Rect,
    cfg: &AiConfig,
) -> Result<Option<BgRemoveMask>, i32> {
    if !cfg.enabled {
        return Ok(None);
    }
    let Some(vis) = img.clamp_crop(crop) else {
        return Ok(None);
    };
    if vis.w < 8 || vis.h < 8 {
        return Ok(None);
    }
    let Some(ort_path) = find_ort_library(cfg) else {
        return Ok(None);
    };
    let candidates = resolve_bg_model_candidates(cfg);
    if candidates.is_empty() {
        return Ok(None);
    }

    let mut last_err = err::ERR_ENCODE_FAILED;
    for (model_path, spec) in candidates {
        match run_single_bg_model(img, vis, &ort_path, &model_path, spec) {
            Ok(mask) => return Ok(Some(mask)),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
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
        let mut cfg = AiConfig::default();
        cfg.models_dir = String::from("nonexistent_models_dir_98765");
        assert!(!has_ai_bg_model(&cfg));
        let img = RawImage::new(32, 32, alloc::vec![0xFFFF_FFFFu32; 32 * 32].into_boxed_slice());
        assert_eq!(run_ai_remove_bg(&img, img.full_rect(), &cfg), Ok(None));
        assert_eq!(run_ai_ocr_onnx(&img, img.full_rect(), &cfg), Ok(None));
    }

    #[test]
    fn decode_matte_layout_supports_nchw_nhwc_rgba_and_2d() {
        assert_eq!(decode_matte_layout(&[1, 1, 512, 1024], 320, 320), (1024, 512, 0));
        assert_eq!(decode_matte_layout(&[1, 512, 1024, 1], 320, 320), (1024, 512, 0));
        assert_eq!(
            decode_matte_layout(&[1, 4, 256, 256], 320, 320),
            (256, 256, 3 * 256 * 256)
        );
        assert_eq!(decode_matte_layout(&[1, 320, 640], 320, 320), (640, 320, 0));
        assert_eq!(decode_matte_layout(&[480, 640], 320, 320), (640, 480, 0));
    }

    #[test]
    #[ignore]
    fn real_installed_bg_models_produce_valid_masks() {
        let models_dir = r"F:\Git\RustShot\target-min\x86_64-pc-windows-msvc\release-min\models";
        // 128x128 white background with a bright red square in the center [32..96, 32..96].
        let w = 128u32;
        let h = 128u32;
        let mut px = alloc::vec![0xFFFF_FFFFu32; (w * h) as usize];
        for y in 32..96 {
            for x in 32..96 {
                px[(y * w + x) as usize] = 0xFFE6_1A1Au32;
            }
        }
        let img = RawImage::new(w, h, px.into_boxed_slice());

        for eng in [
            BgEnginePref::QualityRmbg14,
            BgEnginePref::Ben2,
            BgEnginePref::Rmbg20,
        ] {
            let mut cfg = AiConfig::default();
            cfg.enabled = true;
            cfg.bg_engine = eng;
            cfg.models_dir = String::from(models_dir);
            if !has_ai_bg_model(&cfg) {
                continue;
            }
            let mask = run_ai_remove_bg(&img, img.full_rect(), &cfg)
                .expect("AI model inference must succeed")
                .expect("AI model must return Some(BgRemoveMask)");
            let center = mask.alpha[(64 * w + 64) as usize];
            let corner = mask.alpha[(4 * w + 4) as usize];
            assert!(
                center >= 200 && corner <= 20,
                "model {} produced invalid matte: center={} corner={}",
                eng.as_str(),
                center,
                corner
            );
        }
    }
}

