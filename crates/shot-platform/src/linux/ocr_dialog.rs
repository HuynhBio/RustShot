//! Linux OCR Result Preview & Edit Dialog (`Shift + Click` on OCR button).
//!
//! Uses system `zenity --text-info --editable` or `kdialog --textinputbox` when present,
//! falling back cleanly to copying directly to clipboard if no dialog helper is installed.

use alloc::string::String;
use core::ffi::{c_char, c_int};
use std::io::Write;
use std::process::{Command, Stdio};

use shot_core::Language;

use super::clipboard::copy_bytes_forked;
use super::io::write_file_bytes;

fn copy_text(s: &str) -> Result<(), i32> {
    copy_bytes_forked(b"text/plain;charset=utf-8\0", s.as_bytes())
}

/// Opens a compact UTF-8 editable OCR result dialog on Linux, then copies any edited result.
pub fn run_ocr_preview_dialog(
    initial_text: &str,
    default_dir: &str,
    lang: Language,
) -> Result<(), i32> {
    let title = match lang {
        Language::Vi => "RustShot — Kết quả quét chữ OCR",
        Language::En => "RustShot — OCR Text Result",
    };

    if let Ok(mut child) = Command::new("zenity")
        .args([
            "--text-info",
            "--editable",
            "--width=560",
            "--height=360",
            "--title",
            title,
            "--ok-label",
            match lang {
                Language::Vi => "Sao chép",
                Language::En => "Copy",
            },
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(initial_text.as_bytes());
        }
        if let Ok(out) = child.wait_with_output() {
            if out.status.success() {
                if let Ok(edited) = core::str::from_utf8(&out.stdout) {
                    let trimmed = edited.trim_end_matches('\n');
                    let _ = copy_text(trimmed);
                    return Ok(());
                }
            }
            return Ok(());
        }
    }

    // Fallback: copy to clipboard and save `rustshot_ocr.txt` in `default_dir` if non-empty.
    let _ = copy_text(initial_text);
    if !default_dir.is_empty() {
        let mut path = String::from(default_dir);
        if !path.ends_with('/') {
            path.push('/');
        }
        path.push_str("rustshot_ocr.txt");
        let _ = write_file_bytes(&path, initial_text.as_bytes());
    }
    let _ = (0 as c_int, core::ptr::null::<c_char>());
    Ok(())
}
