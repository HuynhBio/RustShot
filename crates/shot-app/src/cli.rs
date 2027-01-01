//! Zero-dependency manual CLI argument parser (no `clap`, no `core::fmt`).

use shot_core::fmt_ascii::parse_u32_ascii;
use shot_core::{AiProfile, BgEnginePref, Language};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiCliAction {
    Status,
    Install(Option<AiProfile>),
    InstallBgModel(BgEnginePref),
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Default,
    Gui,
    Full,
    Screen { index: usize },
    Window,
    Settings,
    Shortcuts,
    Ai(AiCliAction),
    Help,
    Version,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliOptions {
    pub command: Command,
    pub path: Option<String>,
    pub delay_ms: u32,
    pub clipboard: bool,
    pub raw_stdout: bool,
    pub accept_on_select: bool,
    pub last_region: bool,
    pub language: Option<Language>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliError {
    MissingValue,
    InvalidNumber,
    InvalidLanguage,
    UnknownArg,
}

impl CliError {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::MissingValue => b"error: missing value for option\n",
            Self::InvalidNumber => b"error: invalid numeric argument\n",
            Self::InvalidLanguage => b"error: invalid language (use `en` or `vi`)\n",
            Self::UnknownArg => b"error: unknown argument (use -h for help)\n",
        }
    }
}

pub const VERSION_BYTES: &[u8] = b"RustShot 0.1.0\n";

pub const USAGE_EN_BYTES: &[u8] = b"\
RustShot 0.1.0
Usage: RustShot [gui | full | screen [index] | window | setting | shortcut | ai] [OPTIONS]

Commands:
  gui               Interactive capture overlay (hover & click to snap a window)
  full              Capture entire virtual desktop (all monitors)
  screen [index]    Capture a single monitor by 0-based index (default: 0)
  window            Capture the currently focused active window
  setting           Open the compact Settings window (--setting / --settings)
  shortcut          Open the Keyboard Shortcuts window (--shortcut / --shortcuts)
  ai <cmd>          Manage CPU AI models: status | install [lite|standard|multilingual] | remove

Options:
  -p, --path <file>     Save PNG to file path
  -d, --delay <ms>      Delay before capture in milliseconds
  -c, --clipboard       Copy PNG to clipboard
  -r, --raw             Write raw PNG bytes to stdout
  --accept-on-select    Accept selection immediately on mouse release
  --last-region         Restore the previous selection rectangle
  --lang <en|vi>        Set UI language (English or Vietnamese)
  --setting, --settings Open the Settings window
  -v, --version         Show version information
  -h, --help            Show this help message
";

pub const USAGE_VI_BYTES: &[u8] = "\
RustShot 0.1.0
Cách dùng: RustShot [gui | full | screen [số] | window | setting | shortcut | ai] [TÙY CHỌN]

Lệnh:
  gui               Mở cửa sổ chụp & chỉnh sửa (rê chuột & bấm để chọn nhanh 1 cửa sổ)
  full              Chụp toàn bộ màn hình ảo (tất cả màn hình)
  screen [số]       Chụp 1 màn hình theo chỉ số từ 0 (mặc định: 0)
  window            Chụp riêng cửa sổ đang hoạt động (active window)
  setting           Mở cửa sổ Cài đặt (--setting / --settings)
  shortcut          Mở cửa sổ Cài đặt phím tắt (--shortcut / --shortcuts)
  ai <lệnh>         Quản lý mô hình AI CPU: status | install [lite|standard|multilingual] | remove

Tùy chọn:
  -p, --path <file>     Lưu ảnh PNG vào đường dẫn
  -d, --delay <ms>      Trễ trước khi chụp (mili-giây)
  -c, --clipboard       Sao chép ảnh PNG vào Clipboard
  -r, --raw             Xuất dữ liệu PNG thô ra stdout
  --accept-on-select    Tự động lưu/sao chép ngay khi thả chuột chọn vùng
  --last-region         Khôi phục vùng chọn lần gần nhất
  --lang <en|vi>        Chọn ngôn ngữ giao diện (en: Anh, vi: Việt)
  --setting, --settings Mở cửa sổ Cài đặt
  -v, --version         Hiển thị phiên bản ứng dụng
  -h, --help            Hiển thị hướng dẫn này
"
.as_bytes();

#[inline]
pub const fn usage_bytes(lang: Language) -> &'static [u8] {
    match lang {
        Language::En => USAGE_EN_BYTES,
        Language::Vi => USAGE_VI_BYTES,
    }
}

/// Parses CLI arguments (excluding `argv[0]`).
pub fn parse_args<S: AsRef<str>>(args: &[S]) -> Result<CliOptions, CliError> {
    let mut command: Option<Command> = None;
    let mut path: Option<String> = None;
    let mut delay_ms: u32 = 0;
    let mut clipboard = false;
    let mut raw_stdout = false;
    let mut accept_on_select = false;
    let mut last_region = false;
    let mut language: Option<Language> = None;
    let mut show_help = false;
    let mut show_version = false;

    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_ref();
        match arg {
            "-h" | "--help" => {
                show_help = true;
            }
            "-v" | "--version" => {
                show_version = true;
            }
            "gui" | "--gui" if command.is_none() => {
                command = Some(Command::Gui);
            }
            "full" if command.is_none() => {
                command = Some(Command::Full);
            }
            "screen" if command.is_none() => {
                let mut idx = 0usize;
                if let Some(next) = args.get(i + 1) {
                    if let Some(parsed) = parse_u32_ascii(next.as_ref().as_bytes()) {
                        idx = parsed as usize;
                        i += 1;
                    }
                }
                command = Some(Command::Screen { index: idx });
            }
            "window" if command.is_none() => {
                command = Some(Command::Window);
            }
            "setting" | "settings" | "--setting" | "--settings" => {
                command = Some(Command::Settings);
            }
            "shortcut" | "shortcuts" | "--shortcut" | "--shortcuts" => {
                command = Some(Command::Shortcuts);
            }
            "ai" if command.is_none() => {
                let sub = args.get(i + 1).map(|s| s.as_ref()).unwrap_or("status");
                let act = if sub.eq_ignore_ascii_case("status") {
                    if args.get(i + 1).is_some() {
                        i += 1;
                    }
                    AiCliAction::Status
                } else if sub.eq_ignore_ascii_case("install") {
                    i += 1;
                    if let Some(p_arg) = args.get(i + 1) {
                        if let Some(p) = AiProfile::parse(p_arg.as_ref()) {
                            i += 1;
                            AiCliAction::Install(Some(p))
                        } else if let Some(bg) = BgEnginePref::parse(p_arg.as_ref()) {
                            if bg.spec().is_some() {
                                i += 1;
                                AiCliAction::InstallBgModel(bg)
                            } else {
                                AiCliAction::Install(None)
                            }
                        } else {
                            AiCliAction::Install(None)
                        }
                    } else {
                        AiCliAction::Install(None)
                    }
                } else if sub.eq_ignore_ascii_case("remove") || sub.eq_ignore_ascii_case("clean") {
                    i += 1;
                    AiCliAction::Remove
                } else {
                    return Err(CliError::UnknownArg);
                };
                command = Some(Command::Ai(act));
            }
            "-p" | "--path" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                path = Some(val.as_ref().to_owned());
                i += 1;
            }
            "-d" | "--delay" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                delay_ms = parse_u32_ascii(val.as_ref().as_bytes()).ok_or(CliError::InvalidNumber)?;
                i += 1;
            }
            "-n" | "--number" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                let idx =
                    parse_u32_ascii(val.as_ref().as_bytes()).ok_or(CliError::InvalidNumber)? as usize;
                command = Some(Command::Screen { index: idx });
                i += 1;
            }
            "-c" | "--clipboard" => {
                clipboard = true;
            }
            "-r" | "--raw" => {
                raw_stdout = true;
            }
            "--accept-on-select" => {
                accept_on_select = true;
            }
            "--last-region" => {
                last_region = true;
            }
            "--lang" | "-l" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                language = Some(Language::parse(val.as_ref()).ok_or(CliError::InvalidLanguage)?);
                i += 1;
            }
            _ => return Err(CliError::UnknownArg),
        }
        i += 1;
    }

    Ok(CliOptions {
        command: if show_help {
            Command::Help
        } else if show_version {
            Command::Version
        } else {
            command.unwrap_or(Command::Default)
        },
        path,
        delay_ms,
        clipboard,
        raw_stdout,
        accept_on_select,
        last_region,
        language,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_gui() {
        let empty: [&str; 0] = [];
        let opts = parse_args(&empty).unwrap();
        assert_eq!(opts.command, Command::Default);
        assert_eq!(opts.path, None);
        assert_eq!(opts.delay_ms, 0);
        assert!(!opts.clipboard);
        assert!(!opts.raw_stdout);

        assert_eq!(parse_args(&["--setting"]).unwrap().command, Command::Settings);
        assert_eq!(parse_args(&["--settings"]).unwrap().command, Command::Settings);
        assert_eq!(parse_args(&["setting"]).unwrap().command, Command::Settings);
        assert_eq!(parse_args(&["--gui"]).unwrap().command, Command::Gui);
    }

    #[test]
    fn parses_full_with_path_and_delay() {
        let opts = parse_args(&["full", "-p", "out.png", "-d", "250"]).unwrap();
        assert_eq!(opts.command, Command::Full);
        assert_eq!(opts.path.as_deref(), Some("out.png"));
        assert_eq!(opts.delay_ms, 250);
    }

    #[test]
    fn parses_screen_with_index_and_raw() {
        let opts = parse_args(&["screen", "1", "-r"]).unwrap();
        assert_eq!(opts.command, Command::Screen { index: 1 });
        assert!(opts.raw_stdout);
    }

    #[test]
    fn rejects_invalid_delay_and_missing_path() {
        assert_eq!(parse_args(&["full", "-d", "abc"]), Err(CliError::InvalidNumber));
        assert_eq!(parse_args(&["full", "-p"]), Err(CliError::MissingValue));
        assert_eq!(parse_args(&["--bogus"]), Err(CliError::UnknownArg));
    }

    #[test]
    fn parses_gui_phase2_flags() {
        let opts = parse_args(&[
            "gui",
            "--accept-on-select",
            "--last-region",
            "--lang",
            "vi",
            "-p",
            "sel.png",
        ])
        .unwrap();
        assert_eq!(opts.command, Command::Gui);
        assert!(opts.accept_on_select);
        assert!(opts.last_region);
        assert_eq!(opts.language, Some(Language::Vi));
        assert_eq!(opts.path.as_deref(), Some("sel.png"));
        assert_eq!(parse_args(&["gui", "--lang", "jp"]), Err(CliError::InvalidLanguage));

        let win_opts = parse_args(&["window", "-d", "500", "-c"]).unwrap();
        assert_eq!(win_opts.command, Command::Window);
        assert_eq!(win_opts.delay_ms, 500);
        assert!(win_opts.clipboard);

        assert_eq!(
            parse_args(&["ai", "status"]).unwrap().command,
            Command::Ai(AiCliAction::Status)
        );
        assert_eq!(
            parse_args(&["ai", "install"]).unwrap().command,
            Command::Ai(AiCliAction::Install(None))
        );
        assert_eq!(
            parse_args(&["ai", "install", "lite"]).unwrap().command,
            Command::Ai(AiCliAction::Install(Some(AiProfile::Lite)))
        );
        assert_eq!(
            parse_args(&["ai", "install", "multilingual"]).unwrap().command,
            Command::Ai(AiCliAction::Install(Some(AiProfile::Multilingual)))
        );
        assert_eq!(
            parse_args(&["ai", "install", "birefnet-general-lite"])
                .unwrap()
                .command,
            Command::Ai(AiCliAction::InstallBgModel(BgEnginePref::BiRefNetLite))
        );
        assert_eq!(
            parse_args(&["ai", "install", "isnet-anime"])
                .unwrap()
                .command,
            Command::Ai(AiCliAction::InstallBgModel(BgEnginePref::IsNetAnime))
        );
        assert_eq!(
            parse_args(&["ai", "install", "rmbg-2.0"]).unwrap().command,
            Command::Ai(AiCliAction::InstallBgModel(BgEnginePref::Rmbg20))
        );
        assert_eq!(
            parse_args(&["ai", "remove"]).unwrap().command,
            Command::Ai(AiCliAction::Remove)
        );
    }
}

