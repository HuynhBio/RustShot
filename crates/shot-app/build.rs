//! Embeds `assets/rustshot.ico` into `shot-app.exe` on Windows using `rc.exe` or `windres`
//! with zero external build-dependencies. Does nothing on Linux (uses external SVG + .desktop).

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=rustshot.rc");
    println!("cargo:rerun-if-changed=../../assets/rustshot.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = manifest_dir.join("rustshot.rc");
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "msvc" {
        let res_path = out_dir.join("rustshot.res");
        if let Some(rc_exe) = find_rc_exe() {
            let status = Command::new(rc_exe)
                .args(["/nologo", "/fo"])
                .arg(&res_path)
                .arg(&rc_path)
                .status();
            if let Ok(s) = status {
                if s.success() {
                    println!("cargo:rustc-link-arg-bin=RustShot={}", res_path.display());
                }
            }
        }
    } else if target_env == "gnu" {
        let obj_path = out_dir.join("rustshot_rc.o");
        let status = Command::new("windres")
            .arg(&rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&obj_path)
            .status();
        if let Ok(s) = status {
            if s.success() {
                println!("cargo:rustc-link-arg-bin=RustShot={}", obj_path.display());
            }
        }
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits_root).ok()?;
    let mut best: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let candidate = entry.path().join("x64").join("rc.exe");
        if candidate.is_file() {
            if best.as_ref().map_or(true, |b| candidate > *b) {
                best = Some(candidate);
            }
        }
    }
    best
}

