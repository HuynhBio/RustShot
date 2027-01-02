//! Zero-dependency manual CLI argument parser (no `clap`, no `core::fmt`).
//!
//! Covers 100% of RustShot features via 3 layers:
//! 1. Primary actions (`-s`, `-g`, `--record`, `--scroll`, `--ocr`, `--pin`, `--settings`, `--config`, `--ai`)
//! 2. Shared output, capture, BG-remove, recording FX, and drawing modifiers
//! 3. Full INI & shortcut scripting via `--config <list|get|set|reset>`

use shot_core::filter::{BgRemoveMode, NonAiBgAlgo};
use shot_core::fmt_ascii::parse_u32_ascii;
use shot_core::ini::parse_hex_color;
use shot_core::mouse_fx::{CursorShape, MouseFxConfig};
use shot_core::rec_ui::RecordFormat;
use shot_core::{AiProfile, Language, StrokeStyle, TextPosition, ToolKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiCliAction {
    Status,
    Install(Option<AiProfile>),
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigCliAction {
    List,
    Get(String),
    Set { key: String, val: String },
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OcrCliMode {
    Copy,
    Preview,
    Stdout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Default,
    Gui,
    Region,
    Full,
    Screen { index: usize },
    Window,
    Record,
    Scroll,
    Ocr(OcrCliMode),
    PinFile(String),
    Settings,
    Shortcuts,
    Config(ConfigCliAction),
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
    pub pin: bool,
    pub upload: bool,
    pub open_external: bool,
    pub accept_on_select: bool,
    pub last_region: bool,
    pub language: Option<Language>,
    // Background removal options
    pub bg_remove: BgRemoveMode,
    pub bg_algo: Option<NonAiBgAlgo>,
    pub bg_tol: Option<u8>,
    // Recording & mouse FX options
    pub record_format: Option<RecordFormat>,
    pub record_fps: Option<u32>,
    pub record_audio: bool,
    pub record_mic: bool,
    pub mouse_fx: MouseFxConfig,
    pub record_draw: bool,
    // Initial drawing tool overrides
    pub initial_tool: Option<ToolKind>,
    pub initial_color: Option<u32>,
    pub initial_size: Option<u8>,
    pub initial_stroke: Option<StrokeStyle>,
    pub initial_caption_pos: Option<TextPosition>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliError {
    MissingValue,
    InvalidNumber,
    InvalidLanguage,
    InvalidMode,
    InvalidProfile,
    InvalidValue,
    UnknownArg,
}

impl CliError {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::MissingValue => b"error: missing value for option\n",
            Self::InvalidNumber => b"error: invalid numeric argument\n",
            Self::InvalidLanguage => b"error: invalid language (use `en` or `vi`)\n",
            Self::InvalidMode => {
                b"error: invalid screenshot mode (use `region`, `full`, `window`, or `screen`)\n"
            }
            Self::InvalidProfile => {
                b"error: invalid AI profile (use `lite`, `standard`, or `multilingual`)\n"
            }
            Self::InvalidValue => b"error: invalid option value (use -h for help)\n",
            Self::UnknownArg => b"error: unknown argument (use -h for help)\n",
        }
    }
}

pub const VERSION_BYTES: &[u8] = b"RustShot 0.1.0\n";

pub const USAGE_EN_BYTES: &[u8] = b"\
RustShot 0.1.0
Usage: RustShot [ACTION] [OPTIONS]

Actions (default: follows `default_mode` in rustshot.ini):
  -s, --screenshot <mode>   Capture: region | full | window | screen
  -g, --gui                 Open the compact Mode Picker bar
      --record [mp4|gif]    Select a region and start screen recording
      --scroll              Select a region and start scrolling capture
      --ocr [mode]          OCR scan: copy (default) | preview | stdout
      --pin [file.png]      Pin an existing PNG, or pin the captured result
      --settings [shortcut] Open Settings (or Keyboard Shortcuts with `shortcut`)
      --config <cmd>        Edit rustshot.ini: list | get <k> | set <k=v> | reset
      --ai <cmd>            Manage AI OCR: status | install | remove

Output & Capture Options:
  -o, --output <file>       Save output file to path
  -m, --monitor <index>     Monitor index for `-s screen` (0-based, default: 0)
  -c, --clipboard           Copy PNG to clipboard
  -r, --raw                 Write raw PNG bytes to stdout
      --upload              Upload captured PNG to Imgur
      --open                Open saved PNG in default external viewer
  -d, --delay <ms>          Delay before capture in milliseconds
      --auto                Save/copy immediately on mouse release
      --last                Restore the previous selection rectangle
      --bg-remove <mode>    Remove BG: off | transparent | white
      --bg-algo <algo>      BG algorithm: rgb | cbcr | v3
      --bg-tol <8..120>     BG removal color tolerance
      --profile <name>      AI profile for `--ai install`: lite | standard | multilingual
  -l, --lang <en|vi>        Set UI language (English or Vietnamese)

Recording Options (`--record`):
      --fps <5..60>         Target recording framerate
      --audio / --no-audio  Enable or disable system audio (default: off)
      --mic / --no-mic      Enable or disable microphone (default: off)
      --fx <list>           Mouse FX: spotlight,cursor,ripple,hud,sound,magnifier | all | none
      --cursor-shape <s >   Large cursor shape: arrow | hand
      --cursor-color <0..5> Large cursor color preset index
      --draw                Enable live on-screen drawing toolbar on start

Drawing Defaults (`-s region` / `--record --draw`):
      --tool <name>         pencil|line|arrow|dimension|marker|rect|rect-filled|
                            circle|circle-filled|pixelate|blur-brush|counter|text|eraser
      --color <#RRGGBB>     Initial tool color
      --size <1..96>        Initial stroke thickness, font size, or eraser radius
      --stroke <style>      Stroke style: solid | dashed | dotted | dashdot
      --caption-pos <pos>   Caption position: top | mid | bot | start | end

  -v, --version             Show version information
  -h, --help                Show this help message
";

pub const USAGE_VI_BYTES: &[u8] = "\
RustShot 0.1.0
Cách dùng: RustShot [HÀNH_ĐỘNG] [TÙY_CHỌN]

Hành động chính (mặc định: theo `default_mode` trong rustshot.ini):
  -s, --screenshot <chế_độ> Chụp ảnh: region | full | window | screen
  -g, --gui                 Mở thanh chọn chế độ chụp nhanh
      --record [mp4|gif]    Chọn vùng và quay màn hình (mặc định: mp4)
      --scroll              Chọn vùng và chụp cuộn trang dài
      --ocr [chế_độ]        Quét chữ OCR: copy (mặc định) | preview | stdout
      --pin [file.png]      Ghim ảnh có sẵn hoặc ghim ngay ảnh vừa chụp
      --settings [shortcut] Mở Cài đặt (thêm `shortcut` để mở 36 phím tắt)
      --config <lệnh>       Chỉnh rustshot.ini: list | get <k> | set <k=v> | reset
      --ai <lệnh>           Quản lý AI OCR: status | install | remove

Tùy chọn đầu ra & chụp:
  -o, --output <file>       Đường dẫn lưu tệp đầu ra
  -m, --monitor <số>        Chỉ số màn hình cho `-s screen` (từ 0)
  -c, --clipboard           Sao chép ảnh PNG vào Clipboard
  -r, --raw                 Xuất byte PNG thô ra stdout
      --upload              Tải ảnh chụp thẳng lên Imgur
      --open                Mở ảnh sau khi lưu bằng ứng dụng mặc định
  -d, --delay <ms>          Trễ trước khi chụp (mili-giây)
      --auto                Tự lưu/sao chép ngay khi thả chuột chọn vùng
      --last                Khôi phục vùng chọn lần gần nhất
      --bg-remove <chế_độ>  Tách nền: off | transparent | white
      --bg-algo <thuật_toán>Thuật toán tách nền: rgb | cbcr | v3
      --bg-tol <8..120>     Độ nhạy tách nền
      --profile <gói>       Gói AI cho `--ai install`: lite | standard | multilingual
  -l, --lang <en|vi>        Ngôn ngữ giao diện (en: Anh, vi: Việt)

Tùy chọn quay màn hình (`--record`):
      --fps <5..60>         Khung hình/giây khi quay
      --audio / --no-audio  Bật / tắt âm thanh máy tính (mặc định: tắt)
      --mic / --no-mic      Bật / tắt micro (mặc định: tắt)
      --fx <danh_sách>      Hiệu ứng chuột: spotlight,cursor,ripple,hud,sound,magnifier | all | none
      --cursor-shape <kiểu> Con trỏ to: arrow | hand
      --cursor-color <0..5> Màu con trỏ to (0..5)
      --draw                Mở sẵn thanh vẽ trực tiếp khi bắt đầu quay

Công cụ vẽ khởi đầu (`-s region` / `--record --draw`):
      --tool <tên>          pencil|line|arrow|dimension|marker|rect|rect-filled|
                            circle|circle-filled|pixelate|blur-brush|counter|text|eraser
      --color <#RRGGBB>     Màu vẽ ban đầu
      --size <1..96>        Độ dày nét / cỡ chữ / bán kính cục tẩy
      --stroke <kiểu>       Kiểu nét: solid | dashed | dotted | dashdot
      --caption-pos <vị_trí>Vị trí chữ chú thích: top | mid | bot | start | end

  -v, --version             Hiển thị phiên bản ứng dụng
  -h, --help                Hiển thị hướng dẫn này
"
.as_bytes();

#[inline]
pub const fn usage_bytes(lang: Language) -> &'static [u8] {
    match lang {
        Language::En => USAGE_EN_BYTES,
        Language::Vi => USAGE_VI_BYTES,
    }
}

fn parse_tool_kind(s: &str) -> Option<ToolKind> {
    if s.eq_ignore_ascii_case("pencil") || s.eq_ignore_ascii_case("pen") {
        Some(ToolKind::Pencil)
    } else if s.eq_ignore_ascii_case("line") {
        Some(ToolKind::Line)
    } else if s.eq_ignore_ascii_case("arrow") {
        Some(ToolKind::Arrow)
    } else if s.eq_ignore_ascii_case("dimension") || s.eq_ignore_ascii_case("dim") {
        Some(ToolKind::Dimension)
    } else if s.eq_ignore_ascii_case("marker") || s.eq_ignore_ascii_case("highlight") {
        Some(ToolKind::Marker)
    } else if s.eq_ignore_ascii_case("rect") || s.eq_ignore_ascii_case("rect-outline") {
        Some(ToolKind::RectOutline)
    } else if s.eq_ignore_ascii_case("rect-filled") || s.eq_ignore_ascii_case("rect_filled") {
        Some(ToolKind::RectFilled)
    } else if s.eq_ignore_ascii_case("circle") || s.eq_ignore_ascii_case("ellipse") {
        Some(ToolKind::Circle)
    } else if s.eq_ignore_ascii_case("circle-filled") || s.eq_ignore_ascii_case("circle_filled") {
        Some(ToolKind::CircleFilled)
    } else if s.eq_ignore_ascii_case("blur-brush") || s.eq_ignore_ascii_case("blur_brush") {
        Some(ToolKind::Blur)
    } else if s.eq_ignore_ascii_case("blur") || s.eq_ignore_ascii_case("pixelate") {
        Some(ToolKind::Pixelate)
    } else if s.eq_ignore_ascii_case("counter") || s.eq_ignore_ascii_case("number") {
        Some(ToolKind::Counter)
    } else if s.eq_ignore_ascii_case("text") {
        Some(ToolKind::Text)
    } else if s.eq_ignore_ascii_case("eraser") {
        Some(ToolKind::Eraser)
    } else {
        None
    }
}

fn parse_stroke_style(s: &str) -> Option<StrokeStyle> {
    if s.eq_ignore_ascii_case("solid") {
        Some(StrokeStyle::Solid)
    } else if s.eq_ignore_ascii_case("dashed") || s.eq_ignore_ascii_case("dash") {
        Some(StrokeStyle::Dashed)
    } else if s.eq_ignore_ascii_case("dotted") || s.eq_ignore_ascii_case("dot") {
        Some(StrokeStyle::Dotted)
    } else if s.eq_ignore_ascii_case("dashdot") || s.eq_ignore_ascii_case("dash-dot") {
        Some(StrokeStyle::DashDot)
    } else {
        None
    }
}

fn parse_caption_pos(s: &str) -> Option<TextPosition> {
    if s.eq_ignore_ascii_case("top") {
        Some(TextPosition::Top)
    } else if s.eq_ignore_ascii_case("mid") || s.eq_ignore_ascii_case("center") {
        Some(TextPosition::Center)
    } else if s.eq_ignore_ascii_case("bot") || s.eq_ignore_ascii_case("bottom") {
        Some(TextPosition::Bottom)
    } else if s.eq_ignore_ascii_case("start")
        || s.eq_ignore_ascii_case("sta")
        || s.eq_ignore_ascii_case("left")
        || s.eq_ignore_ascii_case("lft")
    {
        Some(TextPosition::Start)
    } else if s.eq_ignore_ascii_case("end")
        || s.eq_ignore_ascii_case("right")
        || s.eq_ignore_ascii_case("rgt")
    {
        Some(TextPosition::End)
    } else {
        None
    }
}

fn apply_mouse_fx_list(fx: &mut MouseFxConfig, list: &str) -> Result<(), CliError> {
    for raw in list.split(',') {
        let tok = raw.trim();
        if tok.is_empty() {
            continue;
        }
        if tok.eq_ignore_ascii_case("all") {
            fx.spotlight = true;
            fx.large_cursor = true;
            fx.click_ripple = true;
            fx.mouse_hud = true;
            fx.click_sound = true;
            fx.magnifier = true;
        } else if tok.eq_ignore_ascii_case("none") || tok.eq_ignore_ascii_case("off") {
            fx.spotlight = false;
            fx.large_cursor = false;
            fx.click_ripple = false;
            fx.mouse_hud = false;
            fx.click_sound = false;
            fx.magnifier = false;
        } else if tok.eq_ignore_ascii_case("spotlight") {
            fx.spotlight = true;
        } else if tok.eq_ignore_ascii_case("cursor") || tok.eq_ignore_ascii_case("large-cursor") {
            fx.large_cursor = true;
        } else if tok.eq_ignore_ascii_case("ripple") {
            fx.click_ripple = true;
        } else if tok.eq_ignore_ascii_case("hud") {
            fx.mouse_hud = true;
        } else if tok.eq_ignore_ascii_case("sound") {
            fx.click_sound = true;
        } else if tok.eq_ignore_ascii_case("magnifier") || tok.eq_ignore_ascii_case("zoom") {
            fx.magnifier = true;
        } else {
            return Err(CliError::InvalidValue);
        }
    }
    Ok(())
}

/// Parses CLI arguments (excluding `argv[0]`).
pub fn parse_args<S: AsRef<str>>(args: &[S]) -> Result<CliOptions, CliError> {
    let mut command: Option<Command> = None;
    let mut path: Option<String> = None;
    let mut monitor_idx: Option<usize> = None;
    let mut ai_profile: Option<AiProfile> = None;
    let mut delay_ms: u32 = 0;
    let mut clipboard = false;
    let mut raw_stdout = false;
    let mut pin = false;
    let mut upload = false;
    let mut open_external = false;
    let mut accept_on_select = false;
    let mut last_region = false;
    let mut language: Option<Language> = None;
    let mut bg_remove = BgRemoveMode::Off;
    let mut bg_algo: Option<NonAiBgAlgo> = None;
    let mut bg_tol: Option<u8> = None;
    let mut record_format: Option<RecordFormat> = None;
    let mut record_fps: Option<u32> = None;
    let mut record_audio = false;
    let mut record_mic = false;
    let mut mouse_fx = MouseFxConfig::new();
    let mut record_draw = false;
    let mut initial_tool: Option<ToolKind> = None;
    let mut initial_color: Option<u32> = None;
    let mut initial_size: Option<u8> = None;
    let mut initial_stroke: Option<StrokeStyle> = None;
    let mut initial_caption_pos: Option<TextPosition> = None;
    let mut show_help = false;
    let mut show_version = false;

    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_ref();
        match arg {
            "-h" | "--help" => show_help = true,
            "-v" | "--version" => show_version = true,
            "-s" | "--screenshot" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                let cmd = if val.eq_ignore_ascii_case("region") {
                    Command::Region
                } else if val.eq_ignore_ascii_case("full")
                    || val.eq_ignore_ascii_case("fullscreen")
                {
                    Command::Full
                } else if val.eq_ignore_ascii_case("window") {
                    Command::Window
                } else if val.eq_ignore_ascii_case("screen") {
                    Command::Screen {
                        index: monitor_idx.unwrap_or(0),
                    }
                } else {
                    return Err(CliError::InvalidMode);
                };
                command = Some(cmd);
                i += 1;
            }
            "-g" | "--gui" => command = Some(Command::Gui),
            "--record" => {
                command = Some(Command::Record);
                if let Some(next) = args.get(i + 1) {
                    let sub = next.as_ref();
                    if sub.eq_ignore_ascii_case("mp4") {
                        record_format = Some(RecordFormat::Mp4);
                        i += 1;
                    } else if sub.eq_ignore_ascii_case("gif") {
                        record_format = Some(RecordFormat::Gif);
                        i += 1;
                    }
                }
            }
            "--scroll" => {
                command = Some(Command::Scroll);
                if let Some(next) = args.get(i + 1) {
                    let sub = next.as_ref();
                    if sub.eq_ignore_ascii_case("auto") || sub.eq_ignore_ascii_case("manual") {
                        i += 1;
                    }
                }
            }
            "--ocr" => {
                let mut mode = OcrCliMode::Copy;
                if let Some(next) = args.get(i + 1) {
                    let sub = next.as_ref();
                    if sub.eq_ignore_ascii_case("copy") {
                        mode = OcrCliMode::Copy;
                        i += 1;
                    } else if sub.eq_ignore_ascii_case("preview") {
                        mode = OcrCliMode::Preview;
                        i += 1;
                    } else if sub.eq_ignore_ascii_case("stdout") {
                        mode = OcrCliMode::Stdout;
                        i += 1;
                    }
                }
                command = Some(Command::Ocr(mode));
            }
            "--pin" => {
                if let Some(next) = args.get(i + 1) {
                    let s = next.as_ref();
                    if !s.starts_with('-') && command.is_none() {
                        command = Some(Command::PinFile(s.to_owned()));
                        i += 1;
                    } else {
                        pin = true;
                    }
                } else {
                    pin = true;
                }
            }
            "--settings" => {
                if let Some(next) = args.get(i + 1) {
                    let sub = next.as_ref();
                    if sub.eq_ignore_ascii_case("shortcut") {
                        command = Some(Command::Shortcuts);
                        i += 1;
                    } else if sub.eq_ignore_ascii_case("general") {
                        command = Some(Command::Settings);
                        i += 1;
                    } else {
                        command = Some(Command::Settings);
                    }
                } else {
                    command = Some(Command::Settings);
                }
            }
            "--config" => {
                let sub = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                i += 1;
                let act = if sub.eq_ignore_ascii_case("list") {
                    ConfigCliAction::List
                } else if sub.eq_ignore_ascii_case("reset") {
                    ConfigCliAction::Reset
                } else if sub.eq_ignore_ascii_case("get") {
                    let key = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                    i += 1;
                    ConfigCliAction::Get(key.to_owned())
                } else if sub.eq_ignore_ascii_case("set") {
                    let pair = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                    i += 1;
                    let Some(eq) = pair.find('=') else {
                        return Err(CliError::InvalidValue);
                    };
                    let key = pair[..eq].trim();
                    let val = pair[eq + 1..].trim();
                    if key.is_empty() {
                        return Err(CliError::InvalidValue);
                    }
                    ConfigCliAction::Set {
                        key: key.to_owned(),
                        val: val.to_owned(),
                    }
                } else {
                    return Err(CliError::InvalidValue);
                };
                command = Some(Command::Config(act));
            }
            "--ai" => {
                let sub = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                let act = if sub.eq_ignore_ascii_case("status") {
                    AiCliAction::Status
                } else if sub.eq_ignore_ascii_case("install") {
                    AiCliAction::Install(None)
                } else if sub.eq_ignore_ascii_case("remove") {
                    AiCliAction::Remove
                } else {
                    return Err(CliError::UnknownArg);
                };
                command = Some(Command::Ai(act));
                i += 1;
            }
            "--profile" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                ai_profile = Some(AiProfile::parse(val).ok_or(CliError::InvalidProfile)?);
                i += 1;
            }
            "-o" | "--output" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                path = Some(val.as_ref().to_owned());
                i += 1;
            }
            "-m" | "--monitor" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                let idx = parse_u32_ascii(val.as_ref().as_bytes())
                    .ok_or(CliError::InvalidNumber)? as usize;
                monitor_idx = Some(idx);
                i += 1;
            }
            "-d" | "--delay" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                delay_ms =
                    parse_u32_ascii(val.as_ref().as_bytes()).ok_or(CliError::InvalidNumber)?;
                i += 1;
            }
            "-c" | "--clipboard" => clipboard = true,
            "-r" | "--raw" => raw_stdout = true,
            "--upload" => upload = true,
            "--open" => open_external = true,
            "--auto" => accept_on_select = true,
            "--last" => last_region = true,
            "-l" | "--lang" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                language = Some(Language::parse(val.as_ref()).ok_or(CliError::InvalidLanguage)?);
                i += 1;
            }
            "--bg-remove" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                bg_remove = if val.eq_ignore_ascii_case("off") {
                    BgRemoveMode::Off
                } else if val.eq_ignore_ascii_case("transparent") || val.eq_ignore_ascii_case("alpha") {
                    BgRemoveMode::Transparent
                } else if val.eq_ignore_ascii_case("white") {
                    BgRemoveMode::White
                } else {
                    return Err(CliError::InvalidValue);
                };
                i += 1;
            }
            "--bg-algo" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                bg_algo = Some(if val.eq_ignore_ascii_case("rgb") {
                    NonAiBgAlgo::RgbSoftThreshold
                } else if val.eq_ignore_ascii_case("cbcr") {
                    NonAiBgAlgo::CbCrChromaKey
                } else if val.eq_ignore_ascii_case("v3") {
                    NonAiBgAlgo::MultiCueV3
                } else {
                    return Err(CliError::InvalidValue);
                });
                i += 1;
            }
            "--bg-tol" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                let n = parse_u32_ascii(val.as_bytes()).ok_or(CliError::InvalidNumber)?;
                bg_tol = Some(n.clamp(8, 120) as u8);
                i += 1;
            }
            "--fps" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                let n = parse_u32_ascii(val.as_bytes()).ok_or(CliError::InvalidNumber)?;
                record_fps = Some(n.clamp(5, 60));
                i += 1;
            }
            "--audio" => record_audio = true,
            "--no-audio" => record_audio = false,
            "--mic" => record_mic = true,
            "--no-mic" => record_mic = false,
            "--fx" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                apply_mouse_fx_list(&mut mouse_fx, val)?;
                i += 1;
            }
            "--cursor-shape" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                mouse_fx.cursor_shape = if val.eq_ignore_ascii_case("arrow") {
                    CursorShape::Arrow
                } else if val.eq_ignore_ascii_case("hand") {
                    CursorShape::Hand
                } else {
                    return Err(CliError::InvalidValue);
                };
                i += 1;
            }
            "--cursor-color" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                let n = parse_u32_ascii(val.as_bytes()).ok_or(CliError::InvalidNumber)?;
                mouse_fx.cursor_color_idx = (n.min(5)) as u8;
                i += 1;
            }
            "--draw" => record_draw = true,
            "--tool" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                initial_tool = Some(parse_tool_kind(val).ok_or(CliError::InvalidValue)?);
                i += 1;
            }
            "--color" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                initial_color = Some(parse_hex_color(val).ok_or(CliError::InvalidValue)?);
                i += 1;
            }
            "--size" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                let n = parse_u32_ascii(val.as_bytes()).ok_or(CliError::InvalidNumber)?;
                initial_size = Some(n.clamp(1, 96) as u8);
                i += 1;
            }
            "--stroke" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                initial_stroke = Some(parse_stroke_style(val).ok_or(CliError::InvalidValue)?);
                i += 1;
            }
            "--caption-pos" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?.as_ref();
                initial_caption_pos = Some(parse_caption_pos(val).ok_or(CliError::InvalidValue)?);
                i += 1;
            }
            _ => return Err(CliError::UnknownArg),
        }
        i += 1;
    }

    let resolved_cmd = if show_help {
        Command::Help
    } else if show_version {
        Command::Version
    } else {
        match command {
            Some(Command::Screen { .. }) => Command::Screen {
                index: monitor_idx.unwrap_or(0),
            },
            Some(Command::Ai(AiCliAction::Install(_))) => {
                Command::Ai(AiCliAction::Install(ai_profile))
            }
            Some(other) => other,
            None => {
                if let Some(idx) = monitor_idx {
                    Command::Screen { index: idx }
                } else {
                    Command::Default
                }
            }
        }
    };

    Ok(CliOptions {
        command: resolved_cmd,
        path,
        delay_ms,
        clipboard,
        raw_stdout,
        pin,
        upload,
        open_external,
        accept_on_select,
        last_region,
        language,
        bg_remove,
        bg_algo,
        bg_tol,
        record_format,
        record_fps,
        record_audio,
        record_mic,
        mouse_fx,
        record_draw,
        initial_tool,
        initial_color,
        initial_size,
        initial_stroke,
        initial_caption_pos,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_mode_flags() {
        let empty: [&str; 0] = [];
        let opts = parse_args(&empty).unwrap();
        assert_eq!(opts.command, Command::Default);
        assert_eq!(opts.path, None);
        assert_eq!(opts.delay_ms, 0);

        assert_eq!(parse_args(&["--settings"]).unwrap().command, Command::Settings);
        assert_eq!(parse_args(&["--settings", "shortcut"]).unwrap().command, Command::Shortcuts);
        assert_eq!(parse_args(&["-g"]).unwrap().command, Command::Gui);
        assert_eq!(parse_args(&["--scroll"]).unwrap().command, Command::Scroll);
        assert_eq!(parse_args(&["--ocr"]).unwrap().command, Command::Ocr(OcrCliMode::Copy));
        assert_eq!(
            parse_args(&["--ocr", "stdout"]).unwrap().command,
            Command::Ocr(OcrCliMode::Stdout)
        );
        assert_eq!(
            parse_args(&["--ocr", "preview"]).unwrap().command,
            Command::Ocr(OcrCliMode::Preview)
        );
        assert_eq!(
            parse_args(&["--pin", "ref.png"]).unwrap().command,
            Command::PinFile(String::from("ref.png"))
        );

        assert_eq!(parse_args(&["--shortcut"]), Err(CliError::UnknownArg));
        assert_eq!(parse_args(&["gui"]), Err(CliError::UnknownArg));
    }

    #[test]
    fn parses_config_bg_remove_and_output_modifiers() {
        assert_eq!(
            parse_args(&["--config", "list"]).unwrap().command,
            Command::Config(ConfigCliAction::List)
        );
        assert_eq!(
            parse_args(&["--config", "get", "language"]).unwrap().command,
            Command::Config(ConfigCliAction::Get(String::from("language")))
        );
        assert_eq!(
            parse_args(&["--config", "set", "key_save=Ctrl+Alt+S"])
                .unwrap()
                .command,
            Command::Config(ConfigCliAction::Set {
                key: String::from("key_save"),
                val: String::from("Ctrl+Alt+S"),
            })
        );
        assert_eq!(
            parse_args(&["--config", "reset"]).unwrap().command,
            Command::Config(ConfigCliAction::Reset)
        );

        let bg = parse_args(&[
            "-s",
            "window",
            "--bg-remove",
            "transparent",
            "--bg-algo",
            "cbcr",
            "--bg-tol",
            "42",
            "--pin",
            "--upload",
            "--open",
        ])
        .unwrap();
        assert_eq!(bg.command, Command::Window);
        assert_eq!(bg.bg_remove, BgRemoveMode::Transparent);
        assert_eq!(bg.bg_algo, Some(NonAiBgAlgo::CbCrChromaKey));
        assert_eq!(bg.bg_tol, Some(42));
        assert!(bg.pin);
        assert!(bg.upload);
        assert!(bg.open_external);
    }

    #[test]
    fn parses_record_fx_and_initial_draw_defaults() {
        let rec = parse_args(&[
            "--record",
            "mp4",
            "--fps",
            "60",
            "--audio",
            "--mic",
            "--fx",
            "spotlight,sound,magnifier",
            "--cursor-shape",
            "hand",
            "--cursor-color",
            "3",
            "--draw",
            "--tool",
            "arrow",
            "--color",
            "#3B82F6",
            "--size",
            "6",
            "--stroke",
            "dashdot",
            "--caption-pos",
            "bot",
            "-o",
            "demo.mp4",
        ])
        .unwrap();
        assert_eq!(rec.command, Command::Record);
        assert_eq!(rec.record_format, Some(RecordFormat::Mp4));
        assert_eq!(rec.record_fps, Some(60));
        assert!(rec.record_audio && rec.record_mic);
        assert!(rec.mouse_fx.spotlight && rec.mouse_fx.click_sound && rec.mouse_fx.magnifier);
        assert!(!rec.mouse_fx.mouse_hud);
        assert_eq!(rec.mouse_fx.cursor_shape, CursorShape::Hand);
        assert_eq!(rec.mouse_fx.cursor_color_idx, 3);
        assert!(rec.record_draw);
        assert_eq!(rec.initial_tool, Some(ToolKind::Arrow));
        assert_eq!(rec.initial_color, Some(0xFF3B_82F6));
        assert_eq!(rec.initial_size, Some(6));
        assert_eq!(rec.initial_stroke, Some(StrokeStyle::DashDot));
        assert_eq!(rec.initial_caption_pos, Some(TextPosition::Bottom));
        assert_eq!(rec.path.as_deref(), Some("demo.mp4"));
    }

    #[test]
    fn parses_screen_and_ai_flags() {
        let opts = parse_args(&["-s", "screen", "-m", "1", "-r"]).unwrap();
        assert_eq!(opts.command, Command::Screen { index: 1 });
        assert!(opts.raw_stdout);

        assert_eq!(
            parse_args(&["--ai", "install", "--profile", "lite"])
                .unwrap()
                .command,
            Command::Ai(AiCliAction::Install(Some(AiProfile::Lite)))
        );
        assert_eq!(parse_args(&["--profile", "xl"]), Err(CliError::InvalidProfile));
        assert_eq!(parse_args(&["-s", "bogus"]), Err(CliError::InvalidMode));
    }
}
