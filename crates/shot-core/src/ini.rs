//! Ultra-lightweight `.ini` configuration parser, timestamp filename formatter,
//! and zero-dependency Imgur JSON response link extractor (`#![no_std]` + `alloc`).

use alloc::string::String;

use crate::ai::{AiConfig, AiProfile, BgEnginePref, OcrEnginePref};
use crate::annotation::FontFamily;
use crate::fmt_ascii::{format_u64, parse_u32_ascii};
use crate::shortcuts::{ShortcutAction, ShortcutMap};
use crate::toolbar::WHEEL_COLORS;

/// Default capture mode when launching `RustShot` without an explicit subcommand.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DefaultCaptureMode {
    #[default]
    Region,
    Fullscreen,
    Window,
}

impl DefaultCaptureMode {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("full") || s.eq_ignore_ascii_case("fullscreen") {
            Some(Self::Fullscreen)
        } else if s.eq_ignore_ascii_case("window") || s.eq_ignore_ascii_case("active") {
            Some(Self::Window)
        } else if s.eq_ignore_ascii_case("region") || s.eq_ignore_ascii_case("gui") {
            Some(Self::Region)
        } else {
            None
        }
    }

    #[inline]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Fullscreen => "full",
            Self::Window => "window",
        }
    }
}

/// UI language setting (`en` = English, `vi` = Vietnamese).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    En,
    Vi,
}

impl Language {
    /// Parses language identifier (`en`, `english`, `vi`, `vietnamese`, `vi-VN`, etc.).
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("vi")
            || s.eq_ignore_ascii_case("vn")
            || s.eq_ignore_ascii_case("vietnamese")
            || s.eq_ignore_ascii_case("vi-vn")
            || s.eq_ignore_ascii_case("vi_vn")
        {
            Some(Self::Vi)
        } else if s.eq_ignore_ascii_case("en")
            || s.eq_ignore_ascii_case("english")
            || s.eq_ignore_ascii_case("en-us")
            || s.eq_ignore_ascii_case("en_us")
        {
            Some(Self::En)
        } else {
            None
        }
    }
}

/// Parsed `rustshot.ini` application settings (supports Portable mode).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppConfig {
    pub portable: bool,
    pub language: Language,
    pub default_mode: DefaultCaptureMode,
    pub hotkey_region: String,
    pub hotkey_full: String,
    pub hotkey_window: String,
    pub default_color: u32,
    pub default_thickness: u8,
    pub default_font_size: u16,
    pub default_font: FontFamily,
    pub dim_alpha: u8,
    pub accept_on_select: bool,
    pub save_dir: String,
    pub imgur_client_id: String,
    /// Bitmask of hidden `ToolbarButton` indices.
    pub hidden_buttons_mask: u32,
    /// When `true`, pressing `Enter` uploads to Imgur instead of saving locally.
    pub enter_uploads: bool,
    /// Complete customizable keyboard shortcuts for all 30 application actions.
    pub shortcuts: ShortcutMap,
    /// CPU AI Remove Background & OCR preferences (`[AI]` section).
    pub ai: AiConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            portable: false,
            language: Language::En,
            default_mode: DefaultCaptureMode::Region,
            hotkey_region: String::from("PrintScreen"),
            hotkey_full: String::from("Ctrl+PrintScreen"),
            hotkey_window: String::from("Alt+PrintScreen"),
            default_color: WHEEL_COLORS[0],
            default_thickness: 3,
            default_font_size: 24,
            default_font: FontFamily::Sans,
            dim_alpha: 128,
            accept_on_select: false,
            save_dir: String::new(),
            imgur_client_id: String::new(),
            hidden_buttons_mask: 0,
            enter_uploads: false,
            shortcuts: ShortcutMap::new(),
            ai: AiConfig::default(),
        }
    }
}

impl AppConfig {
    /// Keeps legacy `hotkey_*` fields synchronized with `shortcuts` after editing in Shortcuts UI.
    pub fn sync_hotkeys_from_shortcuts(&mut self) {
        self.hotkey_region.clear();
        self.hotkey_region
            .push_str(self.shortcuts.get(ShortcutAction::CaptureRegion));
        self.hotkey_full.clear();
        self.hotkey_full
            .push_str(self.shortcuts.get(ShortcutAction::CaptureFullscreen));
        self.hotkey_window.clear();
        self.hotkey_window
            .push_str(self.shortcuts.get(ShortcutAction::CaptureWindow));
    }

    /// Keeps `shortcuts` capture entries synchronized when edited from the Settings Bar.
    pub fn sync_shortcuts_from_hotkeys(&mut self) {
        self.shortcuts
            .set(ShortcutAction::CaptureRegion, &self.hotkey_region);
        self.shortcuts
            .set(ShortcutAction::CaptureFullscreen, &self.hotkey_full);
        self.shortcuts
            .set(ShortcutAction::CaptureWindow, &self.hotkey_window);
    }
    /// Parses `rustshot.ini` text without regex or serde.
    #[must_use]
    pub fn parse(input: &str) -> Self {
        let mut cfg = Self::default();
        for raw_line in input.lines() {
            let line = trim_ascii(raw_line);
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with(';')
                || line.starts_with('[')
            {
                continue;
            }
            let Some(eq_idx) = line.find('=') else {
                continue;
            };
            let key = trim_ascii(&line[..eq_idx]);
            let val = trim_ascii(&line[eq_idx + 1..]);
            if !key.is_empty() {
                let _ = cfg.apply_kv(key, val);
            }
        }
        cfg
    }

    /// Applies a single `key = val` setting (including all 36 shortcut keys).
    /// Returns `true` if `key` is recognized and `val` parsed cleanly.
    pub fn apply_kv(&mut self, key: &str, val: &str) -> bool {
        match key {
            "portable" => match parse_bool(val) {
                Some(b) => {
                    self.portable = b;
                    true
                }
                None => false,
            },
            "language" | "lang" => match Language::parse(val) {
                Some(lang) => {
                    self.language = lang;
                    true
                }
                None => false,
            },
            "default_mode" | "capture_mode" => match DefaultCaptureMode::parse(val) {
                Some(m) => {
                    self.default_mode = m;
                    true
                }
                None => false,
            },
            "hotkey_region" => {
                self.hotkey_region.clear();
                self.hotkey_region.push_str(val);
                self.shortcuts.set(ShortcutAction::CaptureRegion, val);
                true
            }
            "hotkey_full" | "hotkey_fullscreen" => {
                self.hotkey_full.clear();
                self.hotkey_full.push_str(val);
                self.shortcuts.set(ShortcutAction::CaptureFullscreen, val);
                true
            }
            "hotkey_window" => {
                self.hotkey_window.clear();
                self.hotkey_window.push_str(val);
                self.shortcuts.set(ShortcutAction::CaptureWindow, val);
                true
            }
            "default_color" | "color" => match parse_hex_color(val) {
                Some(c) => {
                    self.default_color = c;
                    true
                }
                None => false,
            },
            "default_thickness" | "thickness" => match parse_u32_ascii(val.as_bytes()) {
                Some(n) => {
                    self.default_thickness = n.clamp(1, 24) as u8;
                    true
                }
                None => false,
            },
            "default_font_size" | "font_size" => match parse_u32_ascii(val.as_bytes()) {
                Some(n) => {
                    self.default_font_size = n.clamp(12, 96) as u16;
                    true
                }
                None => false,
            },
            "default_font" | "font" => match FontFamily::parse(val) {
                Some(f) => {
                    self.default_font = f;
                    true
                }
                None => false,
            },
            "dim_alpha" | "opacity" => match parse_u32_ascii(val.as_bytes()) {
                Some(n) => {
                    self.dim_alpha = n.min(255) as u8;
                    true
                }
                None => false,
            },
            "accept_on_select" => match parse_bool(val) {
                Some(b) => {
                    self.accept_on_select = b;
                    true
                }
                None => false,
            },
            "save_dir" => {
                self.save_dir.clear();
                self.save_dir.push_str(val);
                true
            }
            "imgur_client_id" => {
                self.imgur_client_id.clear();
                self.imgur_client_id.push_str(val);
                true
            }
            "hide_buttons" => {
                self.hidden_buttons_mask = parse_hidden_buttons(val);
                true
            }
            "enter_uploads" => match parse_bool(val) {
                Some(b) => {
                    self.enter_uploads = b;
                    true
                }
                None => false,
            },
            "ai_enabled" => match parse_bool(val) {
                Some(b) => {
                    self.ai.enabled = b;
                    true
                }
                None => false,
            },
            "ai_profile" => match AiProfile::parse(val) {
                Some(p) => {
                    self.ai.profile = p;
                    true
                }
                None => false,
            },
            "bg_engine" => match BgEnginePref::parse(val) {
                Some(b) => {
                    self.ai.bg_engine = b;
                    true
                }
                None => false,
            },
            "ocr_engine" => match OcrEnginePref::parse(val) {
                Some(o) => {
                    self.ai.ocr_engine = o;
                    true
                }
                None => false,
            },
            "models_dir" => {
                self.ai.models_dir.clear();
                self.ai.models_dir.push_str(val);
                true
            }
            _ => self.shortcuts.apply_ini_kv(key, val),
        }
    }

    /// Reads the current serialized value for any INI key (including shortcuts).
    #[must_use]
    pub fn get_kv(&self, key: &str) -> Option<String> {
        let canonical = match key {
            "lang" => "language",
            "capture_mode" => "default_mode",
            "hotkey_full" => "hotkey_fullscreen",
            "color" => "default_color",
            "thickness" => "default_thickness",
            "font_size" => "default_font_size",
            "font" => "default_font",
            "opacity" => "dim_alpha",
            other => other,
        };
        let ini = self.to_ini_string();
        for raw_line in ini.lines() {
            let line = trim_ascii(raw_line);
            if let Some(eq_idx) = line.find('=') {
                let k = trim_ascii(&line[..eq_idx]);
                if k == canonical {
                    return Some(String::from(trim_ascii(&line[eq_idx + 1..])));
                }
            }
        }
        None
    }

    /// Serializes `AppConfig` back to `rustshot.ini` text without `core::fmt`.
    #[must_use]
    pub fn to_ini_string(&self) -> String {
        let mut out = String::with_capacity(1400);
        out.push_str("[General]\n");
        out.push_str("portable = ");
        out.push_str(if self.portable { "true\n" } else { "false\n" });
        out.push_str("language = ");
        out.push_str(match self.language {
            Language::En => "en\n",
            Language::Vi => "vi\n",
        });
        out.push_str("default_mode = ");
        out.push_str(self.default_mode.as_str());
        out.push('\n');
        out.push_str("default_color = #");
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        for shift in [20u32, 16, 12, 8, 4, 0] {
            out.push(HEX[((self.default_color >> shift) & 0xF) as usize] as char);
        }
        out.push('\n');
        let mut nb = [0u8; 20];
        out.push_str("default_thickness = ");
        if let Ok(s) = core::str::from_utf8(format_u64(self.default_thickness as u64, &mut nb)) {
            out.push_str(s);
        }
        out.push('\n');
        out.push_str("default_font_size = ");
        if let Ok(s) = core::str::from_utf8(format_u64(self.default_font_size as u64, &mut nb)) {
            out.push_str(s);
        }
        out.push('\n');
        out.push_str("default_font = ");
        out.push_str(match self.default_font {
            FontFamily::Sans => "sans\n",
            FontFamily::Serif => "serif\n",
            FontFamily::Mono => "mono\n",
        });
        out.push_str("dim_alpha = ");
        if let Ok(s) = core::str::from_utf8(format_u64(self.dim_alpha as u64, &mut nb)) {
            out.push_str(s);
        }
        out.push('\n');
        out.push_str("accept_on_select = ");
        out.push_str(if self.accept_on_select {
            "true\n"
        } else {
            "false\n"
        });
        out.push_str("enter_uploads = ");
        out.push_str(if self.enter_uploads {
            "true\n"
        } else {
            "false\n"
        });
        if !self.save_dir.is_empty() {
            out.push_str("save_dir = ");
            out.push_str(&self.save_dir);
            out.push('\n');
        }
        if !self.imgur_client_id.is_empty() {
            out.push_str("imgur_client_id = ");
            out.push_str(&self.imgur_client_id);
            out.push('\n');
        }
        out.push_str("\n[Hotkeys]\n");
        out.push_str("hotkey_region = ");
        out.push_str(&self.hotkey_region);
        out.push('\n');
        out.push_str("hotkey_fullscreen = ");
        out.push_str(&self.hotkey_full);
        out.push('\n');
        out.push_str("hotkey_window = ");
        out.push_str(&self.hotkey_window);
        out.push('\n');
        out.push_str("\n[Shortcuts]\n");
        for action in ShortcutAction::ALL.iter().skip(3) {
            out.push_str(action.ini_key());
            out.push_str(" = ");
            out.push_str(self.shortcuts.get(*action));
            out.push('\n');
        }
        out.push_str("\n[AI]\n");
        out.push_str("ai_enabled = ");
        out.push_str(if self.ai.enabled { "true\n" } else { "false\n" });
        out.push_str("ai_profile = ");
        out.push_str(self.ai.profile.as_str());
        out.push('\n');
        out.push_str("bg_engine = ");
        out.push_str(self.ai.bg_engine.as_str());
        out.push('\n');
        out.push_str("ocr_engine = ");
        out.push_str(self.ai.ocr_engine.as_str());
        out.push('\n');
        if !self.ai.models_dir.is_empty() {
            out.push_str("models_dir = ");
            out.push_str(&self.ai.models_dir);
            out.push('\n');
        }
        out
    }
}

fn trim_ascii(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    &s[start..end]
}

fn parse_bool(s: &str) -> Option<bool> {
    if s.eq_ignore_ascii_case("true") || s == "1" || s.eq_ignore_ascii_case("yes") {
        Some(true)
    } else if s.eq_ignore_ascii_case("false") || s == "0" || s.eq_ignore_ascii_case("no") {
        Some(false)
    } else {
        None
    }
}

pub fn parse_hex_color(s: &str) -> Option<u32> {
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    let mut val: u32 = 0;
    for b in hex.bytes() {
        let digit = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a' + 10) as u32,
            b'A'..=b'F' => (b - b'A' + 10) as u32,
            _ => return None,
        };
        val = (val << 4) | digit;
    }
    if hex.len() == 6 {
        Some(0xFF00_0000 | val)
    } else {
        Some(val)
    }
}

fn parse_hidden_buttons(val: &str) -> u32 {
    use crate::toolbar::ToolbarButton;
    let mut mask = 0u32;
    for part in val.split(',') {
        let name = trim_ascii(part);
        let btn = match name {
            "pencil" => Some(ToolbarButton::Pencil),
            "line" => Some(ToolbarButton::Line),
            "arrow" => Some(ToolbarButton::Arrow),
            "dimension" => Some(ToolbarButton::Dimension),
            "marker" => Some(ToolbarButton::Marker),
            "rect" => Some(ToolbarButton::RectOutline),
            "rect_filled" => Some(ToolbarButton::RectFilled),
            "circle" => Some(ToolbarButton::Circle),
            "circle_filled" => Some(ToolbarButton::CircleFilled),
            "counter" => Some(ToolbarButton::Counter),
            "pixelate" | "blur" => Some(ToolbarButton::Pixelate),
            "text" => Some(ToolbarButton::Text),
            "eraser" => Some(ToolbarButton::Eraser),
            "color" | "color_swatch" => Some(ToolbarButton::ColorSwatch),
            "undo" => Some(ToolbarButton::Undo),
            "redo" => Some(ToolbarButton::Redo),
            "remove_bg" => Some(ToolbarButton::RemoveBg),
            "ocr" => Some(ToolbarButton::Ocr),
            "record" => Some(ToolbarButton::Record),
            "scroll" => Some(ToolbarButton::Scroll),
            "pin" => Some(ToolbarButton::Pin),
            "copy" => Some(ToolbarButton::Copy),
            "save_as" => Some(ToolbarButton::SaveAs),
            "save" => Some(ToolbarButton::Save),
            "cancel" | "close" => Some(ToolbarButton::Cancel),
            _ => None,
        };
        if let Some(b) = btn {
            mask |= 1u32 << (b as u32);
        }
    }
    mask
}

/// Formats an auto-generated filename `rustshot_YYYYMMDD_HHMMSS.<ext>` without `core::fmt`.
#[must_use]
pub fn format_timestamp_filename_ext(
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    min: u8,
    sec: u8,
    ext: &str,
) -> String {
    let mut s = String::with_capacity(28 + ext.len());
    s.push_str("rustshot_");
    push_digits(&mut s, year as u32, 4);
    push_digits(&mut s, month as u32, 2);
    push_digits(&mut s, day as u32, 2);
    s.push('_');
    push_digits(&mut s, hour as u32, 2);
    push_digits(&mut s, min as u32, 2);
    push_digits(&mut s, sec as u32, 2);
    s.push('.');
    s.push_str(ext);
    s
}

/// Formats an auto-generated filename `rustshot_YYYYMMDD_HHMMSS.png` without `core::fmt`.
#[must_use]
pub fn format_timestamp_filename(
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    min: u8,
    sec: u8,
) -> String {
    format_timestamp_filename_ext(year, month, day, hour, min, sec, "png")
}

fn push_digits(out: &mut String, val: u32, width: usize) {
    let mut div = 1u32;
    for _ in 1..width {
        div *= 10;
    }
    let mut rem = val;
    for _ in 0..width {
        let d = ((rem / div) % 10) as u8;
        out.push((b'0' + d) as char);
        rem %= div;
        div /= 10;
    }
}

/// Extracts `"link":"https://..."` from an Imgur JSON response without a JSON crate.
#[must_use]
pub fn extract_imgur_link(json: &[u8]) -> Option<String> {
    let needle = b"\"link\":\"";
    let start = json
        .windows(needle.len())
        .position(|w| w == needle)?
        + needle.len();
    let rest = &json[start..];
    let mut out = String::new();
    let mut i = 0usize;
    while i < rest.len() {
        let b = rest[i];
        if b == b'"' {
            return if out.is_empty() { None } else { Some(out) };
        }
        if b == b'\\' && i + 1 < rest.len() {
            let next = rest[i + 1];
            if next == b'/' || next == b'\\' || next == b'"' {
                out.push(next as char);
                i += 2;
                continue;
            }
        }
        out.push(b as char);
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_ini_with_comments_and_sections() {
        let src = "\
# RustShot Portable Config
[General]
portable = true
language = vi
default_color = #007AFF
default_thickness = 6
dim_alpha = 160
accept_on_select = yes
save_dir = C:\\Captures
imgur_client_id = abc123
hide_buttons = pin, blur, cancel
";
        let cfg = AppConfig::parse(src);
        assert!(cfg.portable);
        assert_eq!(cfg.language, Language::Vi);
        assert_eq!(cfg.default_color, 0xFF00_7AFF);
        assert_eq!(cfg.default_thickness, 6);
        assert_eq!(cfg.dim_alpha, 160);
        assert!(cfg.accept_on_select);
        assert_eq!(cfg.save_dir, "C:\\Captures");
        assert_eq!(cfg.imgur_client_id, "abc123");
        assert_eq!(
            cfg.hidden_buttons_mask,
            (1 << (crate::toolbar::ToolbarButton::Pin as u32))
                | (1 << (crate::toolbar::ToolbarButton::Pixelate as u32))
                | (1 << (crate::toolbar::ToolbarButton::Cancel as u32))
        );

        // Roundtrip serialization preserves mode, language, and hotkeys.
        let mut custom = AppConfig {
            language: Language::Vi,
            default_mode: DefaultCaptureMode::Window,
            hotkey_region: String::from("Ctrl+Shift+A"),
            hotkey_full: String::from("Ctrl+Shift+F"),
            hotkey_window: String::from("Ctrl+Shift+W"),
            ..AppConfig::default()
        };
        custom.sync_shortcuts_from_hotkeys();
        custom.shortcuts.set(ShortcutAction::Save, "Ctrl+Shift+S");
        custom.ai.enabled = true;
        custom.ai.profile = AiProfile::Multilingual;
        custom.ai.bg_engine = BgEnginePref::CbCrChromaKey;
        custom.ai.ocr_engine = OcrEnginePref::MultilingualCjk;
        custom.ai.models_dir = String::from("C:\\Models");
        let serialized = custom.to_ini_string();
        assert_eq!(AppConfig::parse(&serialized), custom);
    }

    #[test]
    fn formats_timestamp_filename_cleanly() {
        assert_eq!(
            format_timestamp_filename(2027, 1, 5, 9, 4, 32),
            "rustshot_20270105_090432.png"
        );
    }

    #[test]
    fn extracts_escaped_imgur_link_from_json() {
        let body = br#"{"data":{"id":"AbC12","link":"https:\/\/i.imgur.com\/AbC12.png"},"success":true}"#;
        assert_eq!(
            extract_imgur_link(body).as_deref(),
            Some("https://i.imgur.com/AbC12.png")
        );
        assert_eq!(extract_imgur_link(br#"{"success":false}"#), None);
    }
}

