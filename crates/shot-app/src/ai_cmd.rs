//! CLI `RustShot ai [status | install [lite|standard|multilingual] | remove]` manager.
//!
//! Zero `std::fmt` macros; uses streaming HTTPS downloads (`PlatformBackend::download_url_to_file`)
//! and chunked `shot_core::ai::Sha256` verification before renaming `.part` files into `models/`.

use shot_core::ai::{
    sha256_to_hex, AiProfile, BgEnginePref, Sha256, ALL_BG_AI_ENGINES, DICT_OCR_MULTI,
    DICT_OCR_VI_EN, MODEL_BEN2, MODEL_BIREFNET_LITE, MODEL_ISNET_ANIME, MODEL_ISNET_GENERAL,
    MODEL_MODNET, MODEL_OCR_DET, MODEL_OCR_REC_MULTI, MODEL_OCR_REC_VI_EN, MODEL_ORMBG,
    MODEL_RMBG14, MODEL_RMBG20, MODEL_U2NET, MODEL_U2NETP,
};
use shot_core::fmt_ascii::format_u64;
use shot_core::AppConfig;
use shot_platform::ai_exec::{
    default_install_models_dir, file_exists_nonempty, find_model_file, find_ort_library,
};
use shot_platform::ort::{join_native_path, ort_library_filename};
use shot_platform::PlatformBackend;

use crate::cli::AiCliAction;

#[cfg(windows)]
use shot_platform::win32::io::{write_stderr, write_stdout};

#[cfg(target_os = "linux")]
use shot_platform::linux::io::{write_stderr, write_stdout};

struct ModelAsset {
    filename: &'static str,
    url: &'static str,
    /// Optional 64-char lowercase hex SHA-256 checksum (empty = verify non-empty only).
    sha256_hex: &'static str,
}

fn asset_for_bg_engine(engine: BgEnginePref) -> Option<ModelAsset> {
    let (filename, url) = match engine {
        BgEnginePref::LiteU2NetP => (
            MODEL_U2NETP,
            "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx",
        ),
        BgEnginePref::U2Net => (
            MODEL_U2NET,
            "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2net.onnx",
        ),
        BgEnginePref::ModNet => (
            MODEL_MODNET,
            "https://huggingface.co/Xenova/modnet/resolve/main/onnx/model_quantized.onnx",
        ),
        BgEnginePref::QualityRmbg14 => (
            MODEL_RMBG14,
            "https://huggingface.co/briaai/RMBG-1.4/resolve/main/onnx/model_quantized.onnx",
        ),
        BgEnginePref::Ormbg => (
            MODEL_ORMBG,
            "https://huggingface.co/onnx-community/ormbg-ONNX/resolve/main/onnx/model_quantized.onnx",
        ),
        BgEnginePref::IsNetGeneral => (
            MODEL_ISNET_GENERAL,
            "https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx",
        ),
        BgEnginePref::IsNetAnime => (
            MODEL_ISNET_ANIME,
            "https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-anime.onnx",
        ),
        BgEnginePref::BiRefNetLite => (
            MODEL_BIREFNET_LITE,
            "https://github.com/danielgatis/rembg/releases/download/v0.0.0/BiRefNet-general-bb_swin_v1_tiny-epoch_232.onnx",
        ),
        BgEnginePref::Ben2 => (
            MODEL_BEN2,
            "https://huggingface.co/PramaLLC/BEN2/resolve/main/BEN2_Base.onnx",
        ),
        BgEnginePref::Rmbg20 => (
            MODEL_RMBG20,
            "https://huggingface.co/yamura4/RMBG-2.0-ONNX/resolve/main/onnx/model_quantized.onnx",
        ),
        BgEnginePref::Auto
        | BgEnginePref::FastAlgoV2
        | BgEnginePref::CbCrChromaKey
        | BgEnginePref::RgbSoftThreshold => return None,
    };
    Some(ModelAsset {
        filename,
        url,
        sha256_hex: "",
    })
}

fn ocr_assets_for_profile(profile: AiProfile) -> &'static [ModelAsset] {
    const VI_EN: &[ModelAsset] = &[
        ModelAsset {
            filename: MODEL_OCR_DET,
            url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/detection/v5/det.onnx",
            sha256_hex: "",
        },
        ModelAsset {
            filename: MODEL_OCR_REC_VI_EN,
            url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/latin/rec.onnx",
            sha256_hex: "",
        },
        ModelAsset {
            filename: DICT_OCR_VI_EN,
            url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/latin/dict.txt",
            sha256_hex: "",
        },
    ];
    const MULTI: &[ModelAsset] = &[
        ModelAsset {
            filename: MODEL_OCR_DET,
            url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/detection/v5/det.onnx",
            sha256_hex: "",
        },
        ModelAsset {
            filename: MODEL_OCR_REC_MULTI,
            url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/chinese/rec.onnx",
            sha256_hex: "",
        },
        ModelAsset {
            filename: DICT_OCR_MULTI,
            url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/chinese/dict.txt",
            sha256_hex: "",
        },
    ];
    match profile {
        AiProfile::Multilingual => MULTI,
        AiProfile::Lite | AiProfile::Standard => VI_EN,
    }
}

fn download_one_asset(
    backend: &impl PlatformBackend,
    install_dir: &str,
    asset: &ModelAsset,
) -> bool {
    let dest = join_native_path(install_dir, asset.filename);
    if file_exists_nonempty(&dest) {
        let _ = write_stdout(b"  [SKIP] ");
        let _ = write_stdout(asset.filename.as_bytes());
        let _ = write_stdout(b" (already present)\n");
        return true;
    }
    let mut part = dest.clone();
    part.push_str(".part");
    let _ = write_stdout(b"  [GET]  ");
    let _ = write_stdout(asset.filename.as_bytes());
    let _ = write_stdout(b" ... ");
    let mut last_mb = 0u64;
    let dl = backend.download_url_to_file(asset.url, &part, &mut |done, _total| {
        let mb = done / (1024 * 1024);
        if mb > last_mb {
            last_mb = mb;
            let mut nb = [0u8; 20];
            let _ = write_stdout(format_u64(mb, &mut nb));
            let _ = write_stdout(b"MB ");
        }
    });
    if dl.is_ok() && verify_file_sha256(&part, asset.sha256_hex) {
        let _ = std::fs::rename(&part, &dest);
        let _ = write_stdout(b"OK\n");
        true
    } else {
        let _ = std::fs::remove_file(&part);
        let _ = write_stdout(b"FAILED\n");
        false
    }
}

fn print_status_line(label: &[u8], found: Option<&str>) {
    let _ = write_stdout(b"  ");
    let _ = write_stdout(label);
    if let Some(p) = found {
        let _ = write_stdout(b": [OK] ");
        let _ = write_stdout(p.as_bytes());
        let _ = write_stdout(b"\n");
    } else {
        let _ = write_stdout(b": [MISSING]\n");
    }
}

fn verify_file_sha256(path: &str, expected_hex: &str) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    let mut total = 0u64;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n as u64;
                hasher.update(&buf[..n]);
            }
            Err(_) => return false,
        }
    }
    if total == 0 {
        return false;
    }
    if expected_hex.is_empty() {
        return true;
    }
    let hex = sha256_to_hex(&hasher.finalize());
    hex.as_slice() == expected_hex.as_bytes()
}

/// Downloads and extracts `onnxruntime.dll` (Windows) or `libonnxruntime.so` (Linux) using
/// the OS built-in `tar` utility (Windows 10/11 & Linux both ship `tar` out of the box).
fn ensure_ort_runtime(backend: &impl PlatformBackend, install_dir: &str) -> bool {
    let dst = join_native_path(install_dir, ort_library_filename());
    if file_exists_nonempty(&dst) {
        return true;
    }
    #[cfg(windows)]
    let (url, archive_name, inner_rel) = (
        "https://github.com/microsoft/onnxruntime/releases/download/v1.20.1/onnxruntime-win-x64-1.20.1.zip",
        "ort_tmp.zip",
        "onnxruntime-win-x64-1.20.1/lib/onnxruntime.dll",
    );
    #[cfg(not(windows))]
    let (url, archive_name, inner_rel) = (
        "https://github.com/microsoft/onnxruntime/releases/download/v1.20.1/onnxruntime-linux-x64-1.20.1.tgz",
        "ort_tmp.tgz",
        "onnxruntime-linux-x64-1.20.1/lib/libonnxruntime.so.1.20.1",
    );

    let archive_path = join_native_path(install_dir, archive_name);
    let _ = write_stdout(b"  [GET]  ");
    let _ = write_stdout(ort_library_filename().as_bytes());
    let _ = write_stdout(b" ... ");
    let mut last_mb = 0u64;
    let dl = backend.download_url_to_file(url, &archive_path, &mut |done, _| {
        let mb = done / (1024 * 1024);
        if mb > last_mb {
            last_mb = mb;
            let mut nb = [0u8; 20];
            let _ = write_stdout(format_u64(mb, &mut nb));
            let _ = write_stdout(b"MB ");
        }
    });
    if dl.is_err() {
        let _ = std::fs::remove_file(&archive_path);
        let _ = write_stdout(b"FAILED\n");
        return false;
    }

    let mut extracted = false;
    let mut cmd = std::process::Command::new("tar");
    cmd.args(["-xf", &archive_path, "-C", install_dir, inner_rel]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    if cmd.status().is_ok_and(|s| s.success()) {
        let src = join_native_path(install_dir, inner_rel);
        if std::fs::rename(&src, &dst).is_ok() || std::fs::copy(&src, &dst).is_ok() {
            extracted = file_exists_nonempty(&dst);
        }
        // Clean up temporary extracted subdirectory.
        #[cfg(windows)]
        let top_dir = join_native_path(install_dir, "onnxruntime-win-x64-1.20.1");
        #[cfg(not(windows))]
        let top_dir = join_native_path(install_dir, "onnxruntime-linux-x64-1.20.1");
        let _ = std::fs::remove_dir_all(&top_dir);
    }
    let _ = std::fs::remove_file(&archive_path);
    let _ = write_stdout(if extracted { b"OK\n" } else { b"FAILED\n" });
    extracted
}

/// Ensures `onnxruntime` + all models for `cfg.ai.profile` are installed (auto-downloads missing files).
/// Called automatically when the user turns AI ON in `RustShot --setting` and saves.
pub fn ensure_ai_models_installed(backend: &impl PlatformBackend, cfg: &AppConfig) -> i32 {
    run_ai_command(backend, AiCliAction::Install(Some(cfg.ai.profile)), cfg)
}

/// Executes `RustShot ai status | install [profile] | remove` and returns process exit code.
pub fn run_ai_command(
    backend: &impl PlatformBackend,
    action: AiCliAction,
    cfg: &AppConfig,
) -> i32 {
    let install_dir = default_install_models_dir(&cfg.ai, cfg.portable);
    match action {
        AiCliAction::Status => {
            let _ = write_stdout(b"RustShot CPU AI Status\n");
            let _ = write_stdout(b"  ai_enabled : ");
            let _ = write_stdout(if cfg.ai.enabled { b"true" } else { b"false" });
            let _ = write_stdout(b"\n  models_dir : ");
            let _ = write_stdout(install_dir.as_bytes());
            let _ = write_stdout(b"\n  ai_profile : ");
            let _ = write_stdout(cfg.ai.profile.as_str().as_bytes());
            let _ = write_stdout(b"\n  bg_engine  : ");
            let _ = write_stdout(cfg.ai.bg_engine.as_str().as_bytes());
            let _ = write_stdout(b"\n  ocr_engine : ");
            let _ = write_stdout(cfg.ai.ocr_engine.as_str().as_bytes());
            let _ = write_stdout(b"\n\nInstalled Runtime & Models:\n");
            print_status_line(
                ort_library_filename().as_bytes(),
                find_ort_library(&cfg.ai).as_deref(),
            );
            for eng in ALL_BG_AI_ENGINES {
                if let Some(spec) = eng.spec() {
                    print_status_line(
                        spec.filename.as_bytes(),
                        find_model_file(&cfg.ai, spec.filename).as_deref(),
                    );
                }
            }
            for name in [
                MODEL_OCR_DET,
                MODEL_OCR_REC_VI_EN,
                DICT_OCR_VI_EN,
                MODEL_OCR_REC_MULTI,
                DICT_OCR_MULTI,
            ] {
                print_status_line(name.as_bytes(), find_model_file(&cfg.ai, name).as_deref());
            }
            #[cfg(windows)]
            let _ = write_stdout(b"  Windows Native OCR (WinRT): [OK] Built-in fallback\n");
            0
        }
        AiCliAction::Install(profile_opt) => {
            let profile = profile_opt.unwrap_or(cfg.ai.profile);
            if std::fs::create_dir_all(&install_dir).is_err() {
                let _ = write_stderr(b"error: cannot create models directory\n");
                return 1;
            }
            let _ = write_stdout(b"Installing RustShot CPU AI pack [");
            let _ = write_stdout(profile.as_str().as_bytes());
            let _ = write_stdout(b"] into: ");
            let _ = write_stdout(install_dir.as_bytes());
            let _ = write_stdout(b"\n");

            let mut failed = false;
            if find_ort_library(&cfg.ai).is_none() && !ensure_ort_runtime(backend, &install_dir) {
                failed = true;
            }
            let bg_engine = if cfg.ai.bg_engine.spec().is_some() {
                cfg.ai.bg_engine
            } else if profile == AiProfile::Lite {
                BgEnginePref::LiteU2NetP
            } else {
                BgEnginePref::QualityRmbg14
            };
            if let Some(bg_asset) = asset_for_bg_engine(bg_engine) {
                if !download_one_asset(backend, &install_dir, &bg_asset) {
                    failed = true;
                }
            }
            for asset in ocr_assets_for_profile(profile) {
                if !download_one_asset(backend, &install_dir, asset) {
                    failed = true;
                }
            }
            if find_ort_library(&cfg.ai).is_none() {
                let _ = write_stdout(b"\nNote: Place ");
                let _ = write_stdout(ort_library_filename().as_bytes());
                let _ = write_stdout(b" (ONNX Runtime v1.17+) inside:\n  ");
                let _ = write_stdout(install_dir.as_bytes());
                let _ = write_stdout(b"\n");
            }
            if failed { 1 } else { 0 }
        }
        AiCliAction::InstallBgModel(engine) => {
            if std::fs::create_dir_all(&install_dir).is_err() {
                let _ = write_stderr(b"error: cannot create models directory\n");
                return 1;
            }
            let mut failed = false;
            if find_ort_library(&cfg.ai).is_none() && !ensure_ort_runtime(backend, &install_dir) {
                failed = true;
            }
            if let Some(bg_asset) = asset_for_bg_engine(engine) {
                if !download_one_asset(backend, &install_dir, &bg_asset) {
                    failed = true;
                }
            }
            if failed { 1 } else { 0 }
        }
        AiCliAction::Remove => {
            let mut removed = 0u64;
            for eng in ALL_BG_AI_ENGINES {
                if let Some(spec) = eng.spec() {
                    let p = join_native_path(&install_dir, spec.filename);
                    if std::fs::remove_file(&p).is_ok() {
                        removed += 1;
                    }
                }
            }
            for name in [
                ort_library_filename(),
                MODEL_OCR_DET,
                MODEL_OCR_REC_VI_EN,
                DICT_OCR_VI_EN,
                MODEL_OCR_REC_MULTI,
                DICT_OCR_MULTI,
            ] {
                let p = join_native_path(&install_dir, name);
                if std::fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
            let _ = std::fs::remove_dir(&install_dir);
            let mut nb = [0u8; 20];
            let _ = write_stdout(b"Removed ");
            let _ = write_stdout(format_u64(removed, &mut nb));
            let _ = write_stdout(b" AI files from ");
            let _ = write_stdout(install_dir.as_bytes());
            let _ = write_stdout(b"\n");
            0
        }
    }
}

