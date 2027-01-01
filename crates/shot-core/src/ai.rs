//! Pure `#![no_std]` AI Configuration, Tensor Preprocessing, Post-Processing,
//! DBNet Text Box Extraction, CTC UTF-8 Decoding, and Streaming SHA-256 Verification.
//!
//! Zero OS dependencies, `#![forbid(unsafe_code)]`, zero `core::fmt`.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::{RawImage, Rect};

/// Selectable CPU AI model bundle profile.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AiProfile {
    Lite = 0,
    #[default]
    Standard = 1,
    Multilingual = 2,
}

impl AiProfile {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("lite") || s.eq_ignore_ascii_case("light") {
            Some(Self::Lite)
        } else if s.eq_ignore_ascii_case("standard") || s.eq_ignore_ascii_case("std") {
            Some(Self::Standard)
        } else if s.eq_ignore_ascii_case("multilingual")
            || s.eq_ignore_ascii_case("multi")
            || s.eq_ignore_ascii_case("cjk")
        {
            Some(Self::Multilingual)
        } else {
            None
        }
    }

    #[inline]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lite => "lite",
            Self::Standard => "standard",
            Self::Multilingual => "multilingual",
        }
    }

    #[inline]
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::Lite => Self::Standard,
            Self::Standard => Self::Multilingual,
            Self::Multilingual => Self::Lite,
        }
    }
}

/// Preferred Background Removal engine (10 ONNX CPU models + Auto + 3 non-AI algorithms).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BgEnginePref {
    #[default]
    Auto = 0,
    LiteU2NetP = 1,
    U2Net = 2,
    ModNet = 3,
    QualityRmbg14 = 4,
    Ormbg = 5,
    IsNetGeneral = 6,
    IsNetAnime = 7,
    BiRefNetLite = 8,
    Ben2 = 9,
    Rmbg20 = 10,
    FastAlgoV2 = 11,
    CbCrChromaKey = 12,
    RgbSoftThreshold = 13,
}

/// Model preprocessing & postprocessing descriptor shared across `shot-core`, `shot-platform`, and `shot-app`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BgModelSpec {
    pub engine: BgEnginePref,
    pub filename: &'static str,
    pub input_size: u32,
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// When `true`, raw output logits are converted through `sigmoid(x)` before upsampling.
    pub apply_sigmoid: bool,
}

impl BgEnginePref {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("auto") {
            Some(Self::Auto)
        } else if s.eq_ignore_ascii_case("lite")
            || s.eq_ignore_ascii_case("u2netp")
            || s.eq_ignore_ascii_case("u2-netp")
        {
            Some(Self::LiteU2NetP)
        } else if s.eq_ignore_ascii_case("u2net") || s.eq_ignore_ascii_case("u2-net") {
            Some(Self::U2Net)
        } else if s.eq_ignore_ascii_case("modnet") {
            Some(Self::ModNet)
        } else if s.eq_ignore_ascii_case("quality")
            || s.eq_ignore_ascii_case("rmbg14")
            || s.eq_ignore_ascii_case("rmbg-1.4")
        {
            Some(Self::QualityRmbg14)
        } else if s.eq_ignore_ascii_case("ormbg") {
            Some(Self::Ormbg)
        } else if s.eq_ignore_ascii_case("isnet")
            || s.eq_ignore_ascii_case("isnet-general")
            || s.eq_ignore_ascii_case("isnet-general-use")
        {
            Some(Self::IsNetGeneral)
        } else if s.eq_ignore_ascii_case("isnet-anime") || s.eq_ignore_ascii_case("isnet_anime") {
            Some(Self::IsNetAnime)
        } else if s.eq_ignore_ascii_case("birefnet")
            || s.eq_ignore_ascii_case("birefnet-lite")
            || s.eq_ignore_ascii_case("birefnet_lite")
            || s.eq_ignore_ascii_case("birefnet-general-lite")
        {
            Some(Self::BiRefNetLite)
        } else if s.eq_ignore_ascii_case("ben2") {
            Some(Self::Ben2)
        } else if s.eq_ignore_ascii_case("rmbg20")
            || s.eq_ignore_ascii_case("rmbg-2.0")
            || s.eq_ignore_ascii_case("rmbg2")
        {
            Some(Self::Rmbg20)
        } else if s.eq_ignore_ascii_case("cbcr")
            || s.eq_ignore_ascii_case("cbcr_chroma")
            || s.eq_ignore_ascii_case("chroma_key")
            || s.eq_ignore_ascii_case("chroma")
        {
            Some(Self::CbCrChromaKey)
        } else if s.eq_ignore_ascii_case("rgb_soft")
            || s.eq_ignore_ascii_case("rgb_threshold")
            || s.eq_ignore_ascii_case("soft_threshold")
            || s.eq_ignore_ascii_case("rgb")
        {
            Some(Self::RgbSoftThreshold)
        } else if s.eq_ignore_ascii_case("algo_v2")
            || s.eq_ignore_ascii_case("algo_v3")
            || s.eq_ignore_ascii_case("fast")
            || s.eq_ignore_ascii_case("v2")
            || s.eq_ignore_ascii_case("v3")
        {
            Some(Self::FastAlgoV2)
        } else {
            None
        }
    }

    #[inline]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LiteU2NetP => "u2netp",
            Self::U2Net => "u2net",
            Self::ModNet => "modnet",
            Self::QualityRmbg14 => "rmbg-1.4",
            Self::Ormbg => "ormbg",
            Self::IsNetGeneral => "isnet-general-use",
            Self::IsNetAnime => "isnet-anime",
            Self::BiRefNetLite => "birefnet-general-lite",
            Self::Ben2 => "ben2",
            Self::Rmbg20 => "rmbg-2.0",
            Self::CbCrChromaKey => "cbcr",
            Self::RgbSoftThreshold => "rgb_soft",
            Self::FastAlgoV2 => "algo_v3",
        }
    }

    /// Returns `true` when this preference explicitly selects a non-AI algorithmic engine.
    #[inline]
    #[must_use]
    pub const fn is_non_ai(self) -> bool {
        matches!(
            self,
            Self::CbCrChromaKey | Self::RgbSoftThreshold | Self::FastAlgoV2
        )
    }

    /// Resolves the active non-AI algorithm (used when AI is disabled or a non-AI mode is chosen).
    #[inline]
    #[must_use]
    pub const fn non_ai_algo(self) -> crate::filter::NonAiBgAlgo {
        match self {
            Self::CbCrChromaKey => crate::filter::NonAiBgAlgo::CbCrChromaKey,
            Self::FastAlgoV2 => crate::filter::NonAiBgAlgo::MultiCueV3,
            _ => crate::filter::NonAiBgAlgo::RgbSoftThreshold,
        }
    }

    /// Cycles strictly among non-AI algorithms (used in Settings when AI is turned OFF).
    #[inline]
    #[must_use]
    pub const fn cycle_non_ai(self) -> Self {
        match self {
            Self::CbCrChromaKey => Self::RgbSoftThreshold,
            Self::RgbSoftThreshold => Self::FastAlgoV2,
            _ => Self::CbCrChromaKey,
        }
    }

    #[inline]
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::LiteU2NetP,
            Self::LiteU2NetP => Self::U2Net,
            Self::U2Net => Self::ModNet,
            Self::ModNet => Self::QualityRmbg14,
            Self::QualityRmbg14 => Self::Ormbg,
            Self::Ormbg => Self::IsNetGeneral,
            Self::IsNetGeneral => Self::IsNetAnime,
            Self::IsNetAnime => Self::BiRefNetLite,
            Self::BiRefNetLite => Self::Ben2,
            Self::Ben2 => Self::Rmbg20,
            Self::Rmbg20 => Self::CbCrChromaKey,
            Self::CbCrChromaKey => Self::RgbSoftThreshold,
            Self::RgbSoftThreshold => Self::FastAlgoV2,
            Self::FastAlgoV2 => Self::Auto,
        }
    }

    /// Returns the ONNX model preprocessing/postprocessing spec for a concrete AI BG engine.
    #[inline]
    #[must_use]
    pub const fn spec(self) -> Option<BgModelSpec> {
        const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];
        const HALF: [f32; 3] = [0.5, 0.5, 0.5];
        const ONE: [f32; 3] = [1.0, 1.0, 1.0];
        match self {
            Self::LiteU2NetP => Some(BgModelSpec {
                engine: Self::LiteU2NetP,
                filename: MODEL_U2NETP,
                input_size: 320,
                mean: IMAGENET_MEAN,
                std: IMAGENET_STD,
                apply_sigmoid: false,
            }),
            Self::U2Net => Some(BgModelSpec {
                engine: Self::U2Net,
                filename: MODEL_U2NET,
                input_size: 320,
                mean: IMAGENET_MEAN,
                std: IMAGENET_STD,
                apply_sigmoid: false,
            }),
            Self::ModNet => Some(BgModelSpec {
                engine: Self::ModNet,
                filename: MODEL_MODNET,
                input_size: 512,
                mean: HALF,
                std: HALF,
                apply_sigmoid: false,
            }),
            Self::QualityRmbg14 => Some(BgModelSpec {
                engine: Self::QualityRmbg14,
                filename: MODEL_RMBG14,
                input_size: 1024,
                mean: HALF,
                std: ONE,
                apply_sigmoid: false,
            }),
            Self::Ormbg => Some(BgModelSpec {
                engine: Self::Ormbg,
                filename: MODEL_ORMBG,
                input_size: 1024,
                mean: HALF,
                std: ONE,
                apply_sigmoid: false,
            }),
            Self::IsNetGeneral => Some(BgModelSpec {
                engine: Self::IsNetGeneral,
                filename: MODEL_ISNET_GENERAL,
                input_size: 1024,
                mean: HALF,
                std: ONE,
                apply_sigmoid: false,
            }),
            Self::IsNetAnime => Some(BgModelSpec {
                engine: Self::IsNetAnime,
                filename: MODEL_ISNET_ANIME,
                input_size: 1024,
                mean: HALF,
                std: ONE,
                apply_sigmoid: false,
            }),
            Self::BiRefNetLite => Some(BgModelSpec {
                engine: Self::BiRefNetLite,
                filename: MODEL_BIREFNET_LITE,
                input_size: 1024,
                mean: IMAGENET_MEAN,
                std: IMAGENET_STD,
                apply_sigmoid: true,
            }),
            Self::Ben2 => Some(BgModelSpec {
                engine: Self::Ben2,
                filename: MODEL_BEN2,
                input_size: 1024,
                mean: IMAGENET_MEAN,
                std: IMAGENET_STD,
                apply_sigmoid: false,
            }),
            Self::Rmbg20 => Some(BgModelSpec {
                engine: Self::Rmbg20,
                filename: MODEL_RMBG20,
                input_size: 1024,
                mean: IMAGENET_MEAN,
                std: IMAGENET_STD,
                apply_sigmoid: true,
            }),
            Self::Auto | Self::FastAlgoV2 | Self::CbCrChromaKey | Self::RgbSoftThreshold => None,
        }
    }
}

/// All 10 supported CPU ONNX background removal engines (ordered from highest quality to lightest).
pub const ALL_BG_AI_ENGINES: [BgEnginePref; 10] = [
    BgEnginePref::Rmbg20,
    BgEnginePref::BiRefNetLite,
    BgEnginePref::Ben2,
    BgEnginePref::Ormbg,
    BgEnginePref::QualityRmbg14,
    BgEnginePref::IsNetGeneral,
    BgEnginePref::IsNetAnime,
    BgEnginePref::ModNet,
    BgEnginePref::U2Net,
    BgEnginePref::LiteU2NetP,
];

/// Preferred OCR text recognition engine.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OcrEnginePref {
    #[default]
    Auto = 0,
    ViEn = 1,
    MultilingualCjk = 2,
    OsNative = 3,
}

impl OcrEnginePref {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("auto") {
            Some(Self::Auto)
        } else if s.eq_ignore_ascii_case("vi_en")
            || s.eq_ignore_ascii_case("vien")
            || s.eq_ignore_ascii_case("vi")
        {
            Some(Self::ViEn)
        } else if s.eq_ignore_ascii_case("multilingual")
            || s.eq_ignore_ascii_case("multi")
            || s.eq_ignore_ascii_case("cjk")
        {
            Some(Self::MultilingualCjk)
        } else if s.eq_ignore_ascii_case("os_native")
            || s.eq_ignore_ascii_case("native")
            || s.eq_ignore_ascii_case("winrt")
        {
            Some(Self::OsNative)
        } else {
            None
        }
    }

    #[inline]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::ViEn => "vi_en",
            Self::MultilingualCjk => "multilingual",
            Self::OsNative => "os_native",
        }
    }

    #[inline]
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::ViEn,
            Self::ViEn => Self::MultilingualCjk,
            Self::MultilingualCjk => Self::OsNative,
            Self::OsNative => Self::Auto,
        }
    }
}

/// `[AI]` section settings persisted in `rustshot.ini`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiConfig {
    /// Master toggle: when `true`, RustShot uses CPU AI models (auto-downloaded on Save in Settings).
    pub enabled: bool,
    pub profile: AiProfile,
    pub bg_engine: BgEnginePref,
    pub ocr_engine: OcrEnginePref,
    pub models_dir: String,
}

/// Standard filenames inside `models/`.
pub const MODEL_U2NETP: &str = "u2netp-int8.onnx";
pub const MODEL_U2NET: &str = "u2net.onnx";
pub const MODEL_MODNET: &str = "modnet.onnx";
pub const MODEL_RMBG14: &str = "rmbg-1.4-int8.onnx";
pub const MODEL_ORMBG: &str = "ormbg.onnx";
pub const MODEL_ISNET_GENERAL: &str = "isnet-general-use.onnx";
pub const MODEL_ISNET_ANIME: &str = "isnet-anime.onnx";
pub const MODEL_BIREFNET_LITE: &str = "birefnet-general-lite.onnx";
pub const MODEL_BEN2: &str = "ben2.onnx";
pub const MODEL_RMBG20: &str = "rmbg-2.0.onnx";
pub const MODEL_OCR_DET: &str = "ppocr_v5_det_int8.onnx";
pub const MODEL_OCR_REC_VI_EN: &str = "ppocr_v5_latin_vi_rec_int8.onnx";
pub const MODEL_OCR_REC_MULTI: &str = "ppocr_v5_cjk_multi_rec_int8.onnx";
pub const DICT_OCR_VI_EN: &str = "dict_vi_en.txt";
pub const DICT_OCR_MULTI: &str = "dict_multi_cjk.txt";

/// Pure `#![no_std]` IEEE-754 half-precision (`f16` / `ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT16`)
/// to `f32` conversion. Handles zero, subnormals, normals, infinities, and NaNs.
#[inline]
#[must_use]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = ((bits >> 10) & 0x1F) as u32;
    let mant = (bits & 0x03FF) as u32;
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        // Subnormal f16 -> normalized f32.
        let mut m = mant;
        let mut e = 127u32 - 14;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03FF;
        return f32::from_bits(sign | (e << 23) | (m << 13));
    }
    if exp == 31 {
        let f_mant = if mant == 0 { 0 } else { (mant << 13) | 0x0040_0000 };
        return f32::from_bits(sign | 0x7F80_0000 | f_mant);
    }
    f32::from_bits(sign | ((exp + (127 - 15)) << 23) | (mant << 13))
}

/// Pure `#![no_std]` `f32` to IEEE-754 half-precision (`f16`) conversion (round-to-nearest).
#[inline]
#[must_use]
pub fn f32_to_f16(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;
    if exp == 255 {
        return if mant == 0 {
            sign | 0x7C00
        } else {
            sign | 0x7E00 | ((mant >> 13) as u16).max(1)
        };
    }
    let half_exp = exp - 127 + 15;
    if half_exp >= 31 {
        return sign | 0x7C00;
    }
    if half_exp <= 0 {
        if half_exp < -10 {
            return sign;
        }
        let m = (mant | 0x0080_0000) >> (14 - half_exp);
        return sign | ((m + 1) >> 1) as u16;
    }
    let rounded = mant + 0x0000_1000;
    if (rounded & 0x0080_0000) != 0 {
        let next_exp = half_exp + 1;
        if next_exp >= 31 {
            sign | 0x7C00
        } else {
            sign | ((next_exp as u16) << 10)
        }
    } else {
        sign | ((half_exp as u16) << 10) | ((rounded >> 13) as u16)
    }
}

/// Pure `#![no_std]` fast `exp(x)` approximation (`x` clamped to `[-16, 16]`) using range
/// reduction `exp(x) = 2^k * exp(r)` with a degree-4 minimax polynomial (max error < 1e-4).
#[inline]
fn fast_exp_f32(x: f32) -> f32 {
    let x = x.clamp(-16.0, 16.0);
    const INV_LN2: f32 = 1.442_695;
    const LN2: f32 = 0.693_147_2;
    let kf = x * INV_LN2;
    let k = if kf >= 0.0 {
        (kf + 0.5) as i32
    } else {
        (kf - 0.5) as i32
    };
    let r = x - (k as f32) * LN2;
    let poly = 1.0 + r * (1.0 + r * (0.5 + r * (0.166_666_7 + r * 0.041_666_7)));
    let bits = ((k + 127).clamp(1, 254) as u32) << 23;
    poly * f32::from_bits(bits)
}

/// Applies in-place sigmoid `1 / (1 + exp(-x))` to raw logit model outputs (such as
/// `BiRefNet_lite`, `RMBG-2.0`, `BEN2`) when `force_sigmoid` is set and values lie outside `[0, 1]`.
pub fn apply_sigmoid_if_logits(matte: &mut [f32], force_sigmoid: bool) {
    let mut has_logits = false;
    for &v in matte.iter() {
        if v.is_finite() && (v < -0.05 || v > 1.05) {
            has_logits = true;
            break;
        }
    }
    if !has_logits {
        // Already in `[0, 1]` (e.g. ONNX export with baked Sigmoid node) — do not double-sigmoid!
        let _ = force_sigmoid;
        return;
    }
    for v in matte.iter_mut() {
        let x = if v.is_finite() { *v } else { 0.0 };
        *v = 1.0 / (1.0 + fast_exp_f32(-x));
    }
}

/// Bilinearly resizes `crop` from BGRA8888 `img` into an NCHW `f32` tensor (`1 × 3 × dst_h × dst_w`)
/// normalized as `(channel / 255.0 - mean[c]) / std[c]` in RGB channel order.
#[must_use]
pub fn preprocess_rgb_nchw(
    img: &RawImage,
    crop: Rect,
    dst_w: u32,
    dst_h: u32,
    mean: [f32; 3],
    std: [f32; 3],
) -> Vec<f32> {
    let Some(vis) = img.clamp_crop(crop) else {
        return Vec::new();
    };
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let plane = dw.saturating_mul(dh);
    if plane == 0 || vis.w == 0 || vis.h == 0 {
        return Vec::new();
    }

    let mut out = vec![0.0f32; plane * 3];
    let inv_std = [
        if std[0].abs() > 1e-6 { 1.0 / std[0] } else { 1.0 },
        if std[1].abs() > 1e-6 { 1.0 / std[1] } else { 1.0 },
        if std[2].abs() > 1e-6 { 1.0 / std[2] } else { 1.0 },
    ];
    let stride = img.width as usize;
    let x0 = vis.x as usize;
    let y0 = vis.y as usize;
    let sw = vis.w as usize;
    let sh = vis.h as usize;

    let sx_scale = sw as f32 / dw as f32;
    let sy_scale = sh as f32 / dh as f32;

    for dy in 0..dh {
        let fy = ((dy as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (sh - 1) as f32);
        let y_lo = fy as usize;
        let y_hi = (y_lo + 1).min(sh - 1);
        let wy = fy - y_lo as f32;
        let inv_wy = 1.0 - wy;
        let row_lo = (y0 + y_lo) * stride + x0;
        let row_hi = (y0 + y_hi) * stride + x0;
        let dst_row = dy * dw;

        for dx in 0..dw {
            let fx = ((dx as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (sw - 1) as f32);
            let x_lo = fx as usize;
            let x_hi = (x_lo + 1).min(sw - 1);
            let wx = fx - x_lo as f32;
            let inv_wx = 1.0 - wx;

            let p00 = img.pixels[row_lo + x_lo];
            let p10 = img.pixels[row_lo + x_hi];
            let p01 = img.pixels[row_hi + x_lo];
            let p11 = img.pixels[row_hi + x_hi];

            let w00 = inv_wx * inv_wy;
            let w10 = wx * inv_wy;
            let w01 = inv_wx * wy;
            let w11 = wx * wy;

            let r = (((p00 >> 16) & 0xFF) as f32 * w00
                + ((p10 >> 16) & 0xFF) as f32 * w10
                + ((p01 >> 16) & 0xFF) as f32 * w01
                + ((p11 >> 16) & 0xFF) as f32 * w11)
                * (1.0 / 255.0);
            let g = (((p00 >> 8) & 0xFF) as f32 * w00
                + ((p10 >> 8) & 0xFF) as f32 * w10
                + ((p01 >> 8) & 0xFF) as f32 * w01
                + ((p11 >> 8) & 0xFF) as f32 * w11)
                * (1.0 / 255.0);
            let b = ((p00 & 0xFF) as f32 * w00
                + (p10 & 0xFF) as f32 * w10
                + (p01 & 0xFF) as f32 * w01
                + (p11 & 0xFF) as f32 * w11)
                * (1.0 / 255.0);

            let idx = dst_row + dx;
            out[idx] = (r - mean[0]) * inv_std[0];
            out[plane + idx] = (g - mean[1]) * inv_std[1];
            out[plane * 2 + idx] = (b - mean[2]) * inv_std[2];
        }
    }

    out
}

/// Min-max normalizes a model alpha matte (`src_w × src_h`) and bilinearly upsamples it to
/// `dst_w × dst_h` byte alphas (`0..=255`).
#[must_use]
pub fn upsample_matte_bilinear(
    matte: &[f32],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let need_src = sw.saturating_mul(sh);
    let need_dst = dw.saturating_mul(dh);
    if need_src == 0 || need_dst == 0 || matte.len() < need_src {
        return Vec::new();
    }

    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    for &v in &matte[..need_src] {
        if v.is_finite() {
            if v < min_v {
                min_v = v;
            }
            if v > max_v {
                max_v = v;
            }
        }
    }
    let span = max_v - min_v;
    // Stretch min..max to 0..1 when there is meaningful foreground/background contrast
    // (or values lie outside [0, 1]); avoid amplifying flat noise when the whole crop is empty.
    let use_minmax = span > 0.15 || (span > 1e-5 && (min_v < -0.02 || max_v > 1.02));
    let inv_span = if use_minmax { 1.0 / span } else { 0.0 };

    let mut out = vec![0u8; need_dst];
    let sx_scale = sw as f32 / dw as f32;
    let sy_scale = sh as f32 / dh as f32;
    let finite_or_zero = |x: f32| if x.is_finite() { x } else { 0.0 };

    for dy in 0..dh {
        let fy = ((dy as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (sh - 1) as f32);
        let y_lo = fy as usize;
        let y_hi = (y_lo + 1).min(sh - 1);
        let wy = fy - y_lo as f32;
        let inv_wy = 1.0 - wy;
        let r_lo = y_lo * sw;
        let r_hi = y_hi * sw;
        let d_row = dy * dw;

        for dx in 0..dw {
            let fx = ((dx as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (sw - 1) as f32);
            let x_lo = fx as usize;
            let x_hi = (x_lo + 1).min(sw - 1);
            let wx = fx - x_lo as f32;
            let inv_wx = 1.0 - wx;

            let v = finite_or_zero(matte[r_lo + x_lo]) * (inv_wx * inv_wy)
                + finite_or_zero(matte[r_lo + x_hi]) * (wx * inv_wy)
                + finite_or_zero(matte[r_hi + x_lo]) * (inv_wx * wy)
                + finite_or_zero(matte[r_hi + x_hi]) * (wx * wy);

            let norm = if inv_span > 0.0 {
                ((v - min_v) * inv_span).clamp(0.0, 1.0)
            } else {
                v.clamp(0.0, 1.0)
            };
            // Snap extreme tails (< 3% -> 0, > 97% -> 255) for crisp transparent backgrounds.
            let a = if norm <= 0.03 {
                0u8
            } else if norm >= 0.97 {
                255u8
            } else {
                (norm * 255.0 + 0.5) as u8
            };
            out[d_row + dx] = a;
        }
    }

    out
}

/// Extracts axis-aligned text bounding boxes from a DBNet probability map (`map_w × map_h`),
/// unclips slightly to cover ascenders/descenders, and maps them to `orig_w × orig_h`.
#[must_use]
pub fn extract_dbnet_text_boxes(
    prob: &[f32],
    map_w: u32,
    map_h: u32,
    orig_w: u32,
    orig_h: u32,
    thresh: f32,
) -> Vec<Rect> {
    let mw = map_w as usize;
    let mh = map_h as usize;
    let total = mw.saturating_mul(mh);
    if total == 0 || orig_w == 0 || orig_h == 0 || prob.len() < total {
        return Vec::new();
    }

    let mut visited = vec![0u8; total];
    let mut queue = Vec::with_capacity(256);
    let mut boxes = Vec::new();
    let sx = orig_w as f32 / mw as f32;
    let sy = orig_h as f32 / mh as f32;

    for start in 0..total {
        if visited[start] != 0 || prob[start] < thresh {
            continue;
        }
        visited[start] = 1;
        queue.clear();
        queue.push(start as u32);

        let mut head = 0usize;
        let mut min_x = mw;
        let mut min_y = mh;
        let mut max_x = 0usize;
        let mut max_y = 0usize;
        let mut score_sum = 0.0f32;

        while head < queue.len() {
            let idx = queue[head] as usize;
            head += 1;
            let x = idx % mw;
            let y = idx / mw;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            score_sum += prob[idx];

            if x > 0 {
                let n = idx - 1;
                if visited[n] == 0 && prob[n] >= thresh {
                    visited[n] = 1;
                    queue.push(n as u32);
                }
            }
            if x + 1 < mw {
                let n = idx + 1;
                if visited[n] == 0 && prob[n] >= thresh {
                    visited[n] = 1;
                    queue.push(n as u32);
                }
            }
            if y > 0 {
                let n = idx - mw;
                if visited[n] == 0 && prob[n] >= thresh {
                    visited[n] = 1;
                    queue.push(n as u32);
                }
            }
            if y + 1 < mh {
                let n = idx + mw;
                if visited[n] == 0 && prob[n] >= thresh {
                    visited[n] = 1;
                    queue.push(n as u32);
                }
            }
        }

        let count = queue.len();
        let mean_score = score_sum / (count as f32);
        let bw = max_x - min_x + 1;
        let bh = max_y - min_y + 1;
        if count < 4 || bw < 2 || bh < 2 || mean_score < (thresh + 0.15).min(0.6) {
            continue;
        }

        // DBNet unclip expansion (~25% of min dimension) so Vietnamese diacritics aren't clipped.
        let pad = ((bw.min(bh) as f32) * 0.35).max(1.5);
        let ox0 = ((min_x as f32 - pad) * sx).max(0.0) as i32;
        let oy0 = ((min_y as f32 - pad) * sy).max(0.0) as i32;
        let ox1 = (((max_x + 1) as f32 + pad) * sx).min(orig_w as f32) as i32;
        let oy1 = (((max_y + 1) as f32 + pad) * sy).min(orig_h as f32) as i32;
        let rw = (ox1 - ox0).max(0) as u32;
        let rh = (oy1 - oy0).max(0) as u32;
        if rw >= 4 && rh >= 4 {
            boxes.push(Rect::new(ox0, oy0, rw, rh));
        }
    }

    sort_boxes_reading_order(&mut boxes);
    boxes
}

/// Sorts detected text boxes into natural reading order (top-to-bottom lines, left-to-right words).
pub fn sort_boxes_reading_order(boxes: &mut [Rect]) {
    // 1. Primary sort by vertical center `cy`.
    boxes.sort_by(|a, b| {
        let ay = a.y + (a.h as i32) / 2;
        let by = b.y + (b.h as i32) / 2;
        ay.cmp(&by).then_with(|| a.x.cmp(&b.x))
    });

    // 2. Group adjacent boxes whose vertical centers are within `min(h_a, h_b) / 2` and sort by `x`.
    let n = boxes.len();
    let mut i = 0usize;
    while i < n {
        let line_cy = boxes[i].y + (boxes[i].h as i32) / 2;
        let line_h = boxes[i].h as i32;
        let mut j = i + 1;
        while j < n {
            let cy = boxes[j].y + (boxes[j].h as i32) / 2;
            let tol = line_h.min(boxes[j].h as i32).max(8) / 2;
            if (cy - line_cy).abs() <= tol {
                j += 1;
            } else {
                break;
            }
        }
        boxes[i..j].sort_by_key(|r| r.x);
        i = j;
    }
}

/// Joins recognized `(Rect, String)` segments into clean multi-line UTF-8 text.
#[must_use]
pub fn join_ocr_lines(items: &[(Rect, String)]) -> String {
    let mut out = String::new();
    let mut prev_rect: Option<Rect> = None;
    for (r, text) in items {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(pr) = prev_rect {
            let pcy = pr.y + (pr.h as i32) / 2;
            let cy = r.y + (r.h as i32) / 2;
            let tol = (pr.h.min(r.h) as i32).max(8) / 2;
            if (cy - pcy).abs() <= tol {
                out.push(' ');
            } else {
                out.push('\n');
            }
        }
        out.push_str(trimmed);
        prev_rect = Some(*r);
    }
    out
}

/// CTC greedy decoder (`blank_id = 0`) converting `(time_steps × num_classes)` logits into UTF-8.
/// Safely collapses consecutive duplicate tokens and bounds-checks every index against `vocab`.
#[must_use]
pub fn ctc_greedy_decode_utf8(
    logits: &[f32],
    time_steps: usize,
    num_classes: usize,
    vocab: &[&str],
) -> String {
    if time_steps == 0 || num_classes == 0 || logits.len() < time_steps.saturating_mul(num_classes)
    {
        return String::new();
    }

    let mut out = String::new();
    let mut prev_idx: usize = 0;

    for t in 0..time_steps {
        let row = &logits[t * num_classes..(t + 1) * num_classes];
        let mut best_idx = 0usize;
        let mut best_val = f32::NEG_INFINITY;
        for (c, &v) in row.iter().enumerate() {
            if v > best_val {
                best_val = v;
                best_idx = c;
            }
        }
        if best_idx != 0 && best_idx != prev_idx {
            // Standard PaddleOCR CTC vocab: index 0 is blank; class `1..=vocab.len()` maps to `vocab[idx - 1]`.
            if let Some(&token) = vocab.get(best_idx - 1) {
                out.push_str(token);
            }
        }
        prev_idx = best_idx;
    }

    out
}

/// Streaming pure-Rust `#![no_std]` SHA-256 hasher for verifying downloaded ONNX models in chunks.
pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    #[must_use]
    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = [0u8; 32];
        for (i, &word) in self.h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.h[0] = self.h[0].wrapping_add(a);
        self.h[1] = self.h[1].wrapping_add(b);
        self.h[2] = self.h[2].wrapping_add(c);
        self.h[3] = self.h[3].wrapping_add(d);
        self.h[4] = self.h[4].wrapping_add(e);
        self.h[5] = self.h[5].wrapping_add(f);
        self.h[6] = self.h[6].wrapping_add(g);
        self.h[7] = self.h[7].wrapping_add(h);
    }
}

/// One-shot SHA-256 digest over `data`.
#[must_use]
pub fn sha256_digest(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize()
}

/// Formats a 32-byte SHA-256 digest as 64 lowercase ASCII hex bytes.
#[must_use]
pub const fn sha256_to_hex(digest: &[u8; 32]) -> [u8; 64] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 64];
    let mut i = 0;
    while i < 32 {
        out[i * 2] = HEX[(digest[i] >> 4) as usize];
        out[i * 2 + 1] = HEX[(digest[i] & 0xF) as usize];
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_test_vector() {
        let digest = sha256_digest(b"abc");
        let hex = sha256_to_hex(&digest);
        assert_eq!(
            &hex[..],
            b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn preprocess_nchw_and_upsample_matte_handle_non_square_regions() {
        // 16×8 image: left half red, right half blue.
        let mut px = vec![0xFF00_00FFu32; 16 * 8];
        for y in 0..8 {
            for x in 0..8 {
                px[y * 16 + x] = 0xFFFF_0000;
            }
        }
        let img = RawImage::new(16, 8, px.into_boxed_slice());
        let tensor = preprocess_rgb_nchw(
            &img,
            img.full_rect(),
            4,
            4,
            [0.5, 0.5, 0.5],
            [0.5, 0.5, 0.5],
        );
        assert_eq!(tensor.len(), 3 * 4 * 4);
        // Top-left pixel is pure red -> R = (1.0 - 0.5)/0.5 = +1.0, B = -1.0.
        assert!((tensor[0] - 1.0).abs() < 1e-4);
        assert!((tensor[32] - (-1.0)).abs() < 1e-4);

        // Upsample 2×2 matte [0.0, 1.0; 0.0, 1.0] to 200×60.
        let matte = [0.0f32, 1.0, 0.0, 1.0];
        let alpha = upsample_matte_bilinear(&matte, 2, 2, 200, 60);
        assert_eq!(alpha.len(), 200 * 60);
        assert_eq!(alpha[0], 0);
        assert_eq!(alpha[199], 255);
    }

    #[test]
    fn dbnet_box_extraction_sorts_reading_order_and_handles_empty_map() {
        // Empty map -> no boxes.
        let empty = vec![0.0f32; 32 * 32];
        assert!(extract_dbnet_text_boxes(&empty, 32, 32, 320, 320, 0.3).is_empty());

        // 2 lines × 2 words (inserted out of order spatially).
        let mut prob = vec![0.0f32; 64 * 64];
        let fill = |p: &mut [f32], x0: usize, y0: usize, x1: usize, y1: usize| {
            for y in y0..y1 {
                for x in x0..x1 {
                    p[y * 64 + x] = 0.9;
                }
            }
        };
        fill(&mut prob, 36, 40, 56, 48); // Line 2, Word 2
        fill(&mut prob, 8, 41, 24, 49);  // Line 2, Word 1
        fill(&mut prob, 34, 8, 54, 16);  // Line 1, Word 2
        fill(&mut prob, 6, 9, 22, 17);   // Line 1, Word 1

        let boxes = extract_dbnet_text_boxes(&prob, 64, 64, 640, 640, 0.3);
        assert_eq!(boxes.len(), 4);
        assert!(boxes[0].y < boxes[2].y);
        assert!(boxes[0].x < boxes[1].x);
        assert!(boxes[2].x < boxes[3].x);
    }

    #[test]
    fn ctc_decoder_handles_vietnamese_cjk_blanks_and_oob() {
        // Vocab indices are 1-based (0 = CTC blank).
        let vocab = ["X", "i", "n", " ", "c", "h", "à", "o", "你", "好"];
        // Classes: 0(blank) + 10 vocab + 1 extra OOB class = 12 classes.
        let num_classes = 12usize;
        // Sequence: [1('X'), 1('X'), 2('i'), 0(blank), 3('n'), 4(' '), 5('c'), 6('h'), 7('à'), 8('o'), 11(OOB), 9('你'), 10('好')]
        let seq = [1usize, 1, 2, 0, 3, 4, 5, 6, 7, 8, 11, 9, 10];
        let mut logits = vec![-5.0f32; seq.len() * num_classes];
        for (t, &cls) in seq.iter().enumerate() {
            logits[t * num_classes + cls] = 5.0;
        }
        let decoded = ctc_greedy_decode_utf8(&logits, seq.len(), num_classes, &vocab);
        assert_eq!(decoded, "Xin chào你好");
    }

    #[test]
    fn bg_engine_pref_roundtrips_all_10_models_and_sigmoid_handles_logits() {
        for eng in ALL_BG_AI_ENGINES {
            let s = eng.as_str();
            assert_eq!(BgEnginePref::parse(s), Some(eng), "failed roundtrip for {s}");
            let spec = eng.spec().expect("concrete AI engine must have BgModelSpec");
            assert_eq!(spec.engine, eng);
            assert!(spec.input_size >= 320);
        }
        // Raw logits (-6.0, 0.0, +6.0) -> sigmoid -> (~0.0025, 0.5, ~0.9975).
        let mut logits = [-6.0f32, 0.0, 6.0];
        apply_sigmoid_if_logits(&mut logits, true);
        assert!(logits[0] < 0.01);
        assert!((logits[1] - 0.5).abs() < 1e-3);
        assert!(logits[2] > 0.99);

        // Already-normalized `[0, 1]` probabilities must NOT be double-sigmoided.
        let mut probs = [0.0f32, 0.5, 1.0];
        apply_sigmoid_if_logits(&mut probs, true);
        assert_eq!(probs, [0.0, 0.5, 1.0]);
        // Non-AI algorithmic preferences roundtrip cleanly and cycle independently when AI is off.
        for eng in [
            BgEnginePref::CbCrChromaKey,
            BgEnginePref::RgbSoftThreshold,
            BgEnginePref::FastAlgoV2,
        ] {
            assert!(eng.is_non_ai());
            assert_eq!(BgEnginePref::parse(eng.as_str()), Some(eng));
            assert!(eng.spec().is_none());
        }
        assert_eq!(BgEnginePref::CbCrChromaKey.cycle_non_ai(), BgEnginePref::RgbSoftThreshold);
        assert_eq!(BgEnginePref::RgbSoftThreshold.cycle_non_ai(), BgEnginePref::FastAlgoV2);
        assert_eq!(BgEnginePref::FastAlgoV2.cycle_non_ai(), BgEnginePref::CbCrChromaKey);
    }

    #[test]
    fn f16_f32_conversion_handles_normals_subnormals_specials_and_roundtrip() {
        // Exact IEEE-754 half-precision bit patterns.
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert_eq!(f16_to_f32(0x3C00), 1.0);
        assert_eq!(f16_to_f32(0xBC00), -1.0);
        assert_eq!(f16_to_f32(0x3800), 0.5);
        assert_eq!(f16_to_f32(0x4000), 2.0);
        assert!((f16_to_f32(0x0001) - 5.960_464_5e-8).abs() < 1e-10);
        assert!(f16_to_f32(0x7C00).is_infinite() && f16_to_f32(0x7C00).is_sign_positive());
        assert!(f16_to_f32(0xFC00).is_infinite() && f16_to_f32(0xFC00).is_sign_negative());
        assert!(f16_to_f32(0x7E00).is_nan());

        for &v in &[0.0f32, 0.25, 0.5, 0.9912, 1.0, -2.5, 12.75, 65000.0] {
            let h = f32_to_f16(v);
            let back = f16_to_f32(h);
            assert!((back - v).abs() <= v.abs() * 1e-3 + 1e-4, "v={v} back={back}");
        }
        assert!(f16_to_f32(f32_to_f16(f32::NAN)).is_nan());
        assert!(f16_to_f32(f32_to_f16(f32::INFINITY)).is_infinite());
    }

    #[test]
    fn upsample_matte_handles_nan_and_does_not_amplify_flat_background_noise() {
        let flat_bg = [0.002f32, 0.005, 0.008, 0.010];
        let a = upsample_matte_bilinear(&flat_bg, 2, 2, 4, 4);
        assert!(a.iter().all(|&v| v == 0), "flat noise should stay 0, got {a:?}");

        let with_nan = [0.0f32, f32::NAN, 1.0, 1.0];
        let b = upsample_matte_bilinear(&with_nan, 2, 2, 4, 4);
        assert_eq!(b.len(), 16);
        assert_eq!(b[15], 255);
    }
}

