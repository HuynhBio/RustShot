//! Floating Minimal Settings Bar layout, state machine, and SDF vector renderer (`theme-setting.md`).
//!
//! Pure `#![no_std]` + `alloc`, zero OS dependencies, 100% HiDPI-scalable.

use alloc::string::String;

use crate::ai::{BgEnginePref, OcrEnginePref};
use crate::ini::{AppConfig, DefaultCaptureMode, Language};
use crate::raster::{
    blend_pixel, draw_capsule_aa, draw_circle_fill_aa, draw_circle_ring_aa,
    draw_rounded_rect_fill_aa, draw_rounded_rect_stroke_aa,
};
use crate::{theme, Rect};

/// Logical bar dimensions at `dpi_scale = 1.0`.
pub const BAR_LOGICAL_W: u32 = 480;
pub const COMPACT_LOGICAL_W: u32 = 326;
pub const BAR_LOGICAL_H: u32 = 52;
pub const BAR_FULL_LOGICAL_H: u32 = 416;

/// Layout variant: full 5-group Settings Bar (`--setting`) or 3-group Compact Mode Bar (`gui`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarVariant {
    #[default]
    FullSettings,
    CompactMode,
}

const COL_BAR_BORDER: u32 = 0xFF32_363F;
const COL_DIVIDER: u32 = 0xFF2D_313A;
const COL_SEG_BG: u32 = 0xFF11_1317;
const COL_PILL_BG: u32 = 0xFF1E_2128;
const COL_PILL_HOVER: u32 = 0xFF28_2C34;
const COL_CANCEL_BG: u32 = 0xFF23_262F;
const COL_CANCEL_HOVER: u32 = 0xFF2E_323D;
const COL_LISTEN_BG: u32 = 0x1FEA_580C;
const COL_ICON_MUTED: u32 = 0xFF9C_A3AF;

/// Hotkey slot index inside Group 4.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeySlot {
    Region = 0,
    Fullscreen = 1,
    Window = 2,
}

/// Interactive hit target on the Minimal Settings Bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsHit {
    Drag,
    ModeRegion,
    ModeFullscreen,
    ModeWindow,
    Language,
    SaveDir,
    Hotkey(HotkeySlot),
    AiEnabled,
    AiBgEngine,
    AiOcrEngine,
    OpenShortcuts,
    Cancel,
    Save,
}

/// Result returned when an action closes the Settings Bar or requests a native dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsOutcome {
    Save,
    Cancel,
    PickSaveDir,
    OpenShortcuts,
}

/// Text label descriptor for native GDI / FreeType rendering in `shot-platform`.
#[derive(Clone, Copy, Debug)]
pub struct SettingsLabel<'a> {
    pub rect: Rect,
    pub text: &'a str,
    pub color: u32,
    pub bold: bool,
    pub centered: bool,
}

/// Pure `#![no_std]` state machine for both the Full Settings Bar and Compact Mode Bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsBarState {
    pub variant: BarVariant,
    pub hovered: Option<SettingsHit>,
    pub listening: Option<HotkeySlot>,
}

impl SettingsBarState {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            variant: BarVariant::FullSettings,
            hovered: None,
            listening: None,
        }
    }

    #[must_use]
    pub const fn compact() -> Self {
        Self {
            variant: BarVariant::CompactMode,
            hovered: None,
            listening: None,
        }
    }

    #[must_use]
    pub const fn for_variant(variant: BarVariant) -> Self {
        Self {
            variant,
            hovered: None,
            listening: None,
        }
    }

    /// Computes physical pixel `(width, height)` for a given `dpi_scale` and `variant`.
    #[must_use]
    pub fn physical_size_for(variant: BarVariant, dpi_scale: f32) -> (u32, u32) {
        let s = dpi_scale.clamp(1.0, 4.0);
        let (lw, lh) = match variant {
            BarVariant::FullSettings => (BAR_LOGICAL_W, BAR_FULL_LOGICAL_H),
            BarVariant::CompactMode => (COMPACT_LOGICAL_W, BAR_LOGICAL_H),
        };
        ((lw as f32 * s + 0.5) as u32, (lh as f32 * s + 0.5) as u32)
    }

    /// Computes physical pixel `(width, height)` for the full Settings Bar.
    #[must_use]
    pub fn physical_size(dpi_scale: f32) -> (u32, u32) {
        Self::physical_size_for(BarVariant::FullSettings, dpi_scale)
    }

    /// Hit-tests physical pixel `(px, py)` against all interactive controls for `variant`.
    #[must_use]
    pub fn hit_test_for(variant: BarVariant, px: i32, py: i32, dpi_scale: f32) -> SettingsHit {
        let s = dpi_scale.clamp(1.0, 4.0);
        let lx = (px as f32) / s;
        let ly = (py as f32) / s;

        let list: &[ControlRect] = match variant {
            BarVariant::FullSettings => &CONTROL_RECTS,
            BarVariant::CompactMode => &COMPACT_CONTROL_RECTS,
        };
        for &(hit, r) in list {
            if lx >= r.0 && ly >= r.1 && lx < r.0 + r.2 && ly < r.1 + r.3 {
                return hit;
            }
        }
        SettingsHit::Drag
    }

    /// Hit-tests physical pixel `(px, py)` for the full Settings Bar.
    #[must_use]
    pub fn hit_test(px: i32, py: i32, dpi_scale: f32) -> SettingsHit {
        Self::hit_test_for(BarVariant::FullSettings, px, py, dpi_scale)
    }

    /// Updates hover state; returns `true` if a repaint is needed.
    pub fn handle_mouse_move(&mut self, px: i32, py: i32, dpi_scale: f32) -> bool {
        let hit = Self::hit_test_for(self.variant, px, py, dpi_scale);
        let next = if hit == SettingsHit::Drag {
            None
        } else {
            Some(hit)
        };
        if next != self.hovered {
            self.hovered = next;
            true
        } else {
            false
        }
    }

    /// Cycles or directly selects capture mode (`step = -1` Left, `+1` Right, or `1`/`2`/`3` key).
    pub fn step_mode(&mut self, cfg: &mut AppConfig, delta: i32) {
        let idx = match cfg.default_mode {
            DefaultCaptureMode::Region => 0i32,
            DefaultCaptureMode::Fullscreen => 1,
            DefaultCaptureMode::Window => 2,
        };
        let next = (idx + delta).rem_euclid(3);
        cfg.default_mode = match next {
            1 => DefaultCaptureMode::Fullscreen,
            2 => DefaultCaptureMode::Window,
            _ => DefaultCaptureMode::Region,
        };
    }

    /// Selects capture mode directly from `1` (Region), `2` (Fullscreen), `3` (Window).
    pub fn select_mode_digit(&mut self, cfg: &mut AppConfig, digit: u8) -> bool {
        let next = match digit {
            1 => DefaultCaptureMode::Region,
            2 => DefaultCaptureMode::Fullscreen,
            3 => DefaultCaptureMode::Window,
            _ => return false,
        };
        cfg.default_mode = next;
        true
    }

    /// Clears hover state when pointer leaves the window; returns `true` if repaint needed.
    pub fn handle_mouse_leave(&mut self) -> bool {
        if self.hovered.is_some() {
            self.hovered = None;
            true
        } else {
            false
        }
    }

    /// Handles left click at physical `(px, py)`. Returns `Some(outcome)` if the bar should close.
    pub fn handle_click(
        &mut self,
        cfg: &mut AppConfig,
        px: i32,
        py: i32,
        dpi_scale: f32,
    ) -> Option<SettingsOutcome> {
        let hit = Self::hit_test_for(self.variant, px, py, dpi_scale);
        match hit {
            SettingsHit::ModeRegion => {
                self.listening = None;
                cfg.default_mode = DefaultCaptureMode::Region;
                None
            }
            SettingsHit::ModeFullscreen => {
                self.listening = None;
                cfg.default_mode = DefaultCaptureMode::Fullscreen;
                None
            }
            SettingsHit::ModeWindow => {
                self.listening = None;
                cfg.default_mode = DefaultCaptureMode::Window;
                None
            }
            SettingsHit::Language => {
                self.listening = None;
                cfg.language = match cfg.language {
                    Language::En => Language::Vi,
                    Language::Vi => Language::En,
                };
                None
            }
            SettingsHit::SaveDir => {
                self.listening = None;
                Some(SettingsOutcome::PickSaveDir)
            }
            SettingsHit::Hotkey(slot) => {
                self.listening = if self.listening == Some(slot) {
                    None
                } else {
                    Some(slot)
                };
                None
            }
            SettingsHit::AiEnabled => {
                self.listening = None;
                cfg.ai.enabled = !cfg.ai.enabled;
                None
            }
            SettingsHit::AiBgEngine => {
                self.listening = None;
                cfg.ai.bg_engine = cfg.ai.bg_engine.cycle();
                None
            }
            SettingsHit::AiOcrEngine => {
                self.listening = None;
                cfg.ai.ocr_engine = cfg.ai.ocr_engine.cycle();
                None
            }
            SettingsHit::OpenShortcuts => {
                self.listening = None;
                Some(SettingsOutcome::OpenShortcuts)
            }
            SettingsHit::Cancel => {
                self.listening = None;
                Some(SettingsOutcome::Cancel)
            }
            SettingsHit::Save => {
                self.listening = None;
                Some(SettingsOutcome::Save)
            }
            SettingsHit::Drag => {
                self.listening = None;
                None
            }
        }
    }

    /// Handles Escape key: cancels hotkey recording if active, otherwise closes without saving.
    pub fn handle_escape(&mut self) -> Option<SettingsOutcome> {
        if self.listening.take().is_some() {
            None
        } else {
            Some(SettingsOutcome::Cancel)
        }
    }

    /// Handles Enter key: saves and closes when not recording a hotkey.
    pub fn handle_enter(&mut self) -> Option<SettingsOutcome> {
        if self.listening.is_some() {
            None
        } else {
            Some(SettingsOutcome::Save)
        }
    }

    /// Assigns a recorded hotkey string (e.g. `"Ctrl+Shift+S"`) to the active listening slot.
    /// Returns `true` if a slot was listening and updated.
    pub fn record_hotkey(&mut self, cfg: &mut AppConfig, combo: &str) -> bool {
        let Some(slot) = self.listening.take() else {
            return false;
        };
        if combo.is_empty() {
            return true;
        }
        let target = match slot {
            HotkeySlot::Region => &mut cfg.hotkey_region,
            HotkeySlot::Fullscreen => &mut cfg.hotkey_full,
            HotkeySlot::Window => &mut cfg.hotkey_window,
        };
        target.clear();
        target.push_str(combo);
        true
    }

    /// Formats a modifier + key name combination into an existing buffer without `core::fmt`.
    pub fn format_hotkey_into(
        out: &mut String,
        ctrl: bool,
        alt: bool,
        shift: bool,
        key_name: &str,
    ) {
        out.clear();
        if ctrl {
            out.push_str("Ctrl+");
        }
        if alt {
            out.push_str("Alt+");
        }
        if shift {
            out.push_str("Shift+");
        }
        out.push_str(key_name);
    }

    /// Formats a modifier + key name combination without `core::fmt`.
    #[must_use]
    pub fn format_hotkey(ctrl: bool, alt: bool, shift: bool, key_name: &str) -> String {
        let mut s = String::with_capacity(24);
        Self::format_hotkey_into(&mut s, ctrl, alt, shift, key_name);
        s
    }

    /// Returns all text labels for the active variant in physical pixels (zero heap allocations).
    #[must_use]
    pub fn text_labels<'a>(&self, cfg: &'a AppConfig, dpi_scale: f32) -> [SettingsLabel<'a>; 23] {
        let s = dpi_scale.clamp(1.0, 4.0);
        let to_rect = |x: f32, y: f32, w: f32, h: f32| {
            Rect::new(
                (x * s + 0.5) as i32,
                (y * s + 0.5) as i32,
                (w * s + 0.5) as u32,
                (h * s + 0.5) as u32,
            )
        };
        let empty = SettingsLabel {
            rect: Rect::default(),
            text: "",
            color: 0,
            bold: false,
            centered: true,
        };

        let press_str = match cfg.language {
            Language::En => "Press key...",
            Language::Vi => "Nhấn phím...",
        };
        let cancel_str = match cfg.language {
            Language::En => "Cancel",
            Language::Vi => "Hủy",
        };
        let save_str = match cfg.language {
            Language::En => "Save",
            Language::Vi => "Lưu",
        };

        let cancel_col = if self.hovered == Some(SettingsHit::Cancel) {
            theme::WHITE
        } else {
            theme::ICON_DEFAULT
        };

        if self.variant == BarVariant::CompactMode {
            let mut out = [empty; 23];
            out[0] = SettingsLabel {
                rect: to_rect(192.0, 10.0, 66.0, 32.0),
                text: cancel_str,
                color: cancel_col,
                bold: false,
                centered: true,
            };
            out[1] = SettingsLabel {
                rect: to_rect(266.0, 10.0, 48.0, 32.0),
                text: "OK",
                color: theme::WHITE,
                bold: true,
                centered: true,
            };
            return out;
        }

        let (
            title_str,
            sec_general,
            lbl_mode,
            lbl_lang,
            lbl_dir,
            sec_hotkeys,
            sec_ai,
            lbl_bg,
            lbl_ocr,
            mode_reg,
            mode_full,
            mode_win,
            lang_val,
        ) = match cfg.language {
            Language::En => (
                "RustShot Settings",
                "GENERAL",
                "Capture mode",
                "Language",
                "Save folder",
                "CAPTURE HOTKEYS",
                "BACKGROUND & AI OCR",
                "Remove BG",
                "AI OCR",
                "Region",
                "Full",
                "Window",
                "English (EN)",
            ),
            Language::Vi => (
                "Cài đặt RustShot",
                "CHUNG",
                "Chế độ chụp",
                "Ngôn ngữ",
                "Thư mục lưu",
                "PHÍM TẮT CHỤP",
                "TÁCH NỀN & AI OCR",
                "Tách nền",
                "Quét chữ OCR",
                "Vùng",
                "Toàn",
                "Cửa sổ",
                "Tiếng Việt (VI)",
            ),
        };

        let dir_str = short_dir_label(&cfg.save_dir, cfg.language);

        let hk_label = |slot: HotkeySlot, current: &'a str| -> (&'a str, u32) {
            if self.listening == Some(slot) {
                (press_str, theme::ACCENT_ORANGE)
            } else {
                (current, theme::ICON_DEFAULT)
            }
        };

        let (r_txt, r_col) = hk_label(HotkeySlot::Region, &cfg.hotkey_region);
        let (f_txt, f_col) = hk_label(HotkeySlot::Fullscreen, &cfg.hotkey_full);
        let (w_txt, w_col) = hk_label(HotkeySlot::Window, &cfg.hotkey_window);

        let mode_col = |mode: DefaultCaptureMode, hit: SettingsHit| {
            if cfg.default_mode == mode {
                theme::ACCENT_ORANGE
            } else if self.hovered == Some(hit) {
                theme::WHITE
            } else {
                theme::ICON_DEFAULT
            }
        };

        let ai_toggle_lbl = match (cfg.language, cfg.ai.enabled) {
            (Language::Vi, true) => "BẬT",
            (Language::Vi, false) => "TẮT",
            (Language::En, true) => "ON",
            (Language::En, false) => "OFF",
        };
        let ai_bg_lbl = match (cfg.language, cfg.ai.bg_engine) {
            (Language::Vi, BgEnginePref::RgbSoftThreshold) => "RGB Ngưỡng mềm",
            (Language::Vi, BgEnginePref::CbCrChromaKey) => "CbCr Chroma Key",
            (Language::Vi, BgEnginePref::MultiCueV3) => "Đa tiêu chí V3",
            (Language::En, BgEnginePref::RgbSoftThreshold) => "RGB Soft Threshold",
            (Language::En, BgEnginePref::CbCrChromaKey) => "CbCr Chroma Key",
            (Language::En, BgEnginePref::MultiCueV3) => "Multi-Cue V3",
        };
        let ai_ocr_lbl = match (cfg.language, cfg.ai.ocr_engine) {
            (Language::Vi, OcrEnginePref::Auto) => "Tự động (VI/EN)",
            (Language::Vi, OcrEnginePref::ViEn) => "ONNX Việt / Anh",
            (Language::Vi, OcrEnginePref::MultilingualCjk) => "Đa ngôn ngữ CJK",
            (Language::Vi, OcrEnginePref::OsNative) => "Hệ điều hành",
            (Language::En, OcrEnginePref::Auto) => "Auto (ONNX/OS)",
            (Language::En, OcrEnginePref::ViEn) => "ONNX VI / EN",
            (Language::En, OcrEnginePref::MultilingualCjk) => "Multi + CJK",
            (Language::En, OcrEnginePref::OsNative) => "OS Native",
        };

        [
            // Header title
            SettingsLabel {
                rect: to_rect(48.0, 10.0, 300.0, 28.0),
                text: title_str,
                color: theme::WHITE,
                bold: true,
                centered: false,
            },
            // Section 1: General
            SettingsLabel {
                rect: to_rect(20.0, 54.0, 200.0, 16.0),
                text: sec_general,
                color: COL_ICON_MUTED,
                bold: true,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(20.0, 74.0, 164.0, 32.0),
                text: lbl_mode,
                color: theme::ICON_DEFAULT,
                bold: false,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(218.0, 76.0, 62.0, 28.0),
                text: mode_reg,
                color: mode_col(DefaultCaptureMode::Region, SettingsHit::ModeRegion),
                bold: cfg.default_mode == DefaultCaptureMode::Region,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(307.0, 76.0, 62.0, 28.0),
                text: mode_full,
                color: mode_col(DefaultCaptureMode::Fullscreen, SettingsHit::ModeFullscreen),
                bold: cfg.default_mode == DefaultCaptureMode::Fullscreen,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(396.0, 76.0, 62.0, 28.0),
                text: mode_win,
                color: mode_col(DefaultCaptureMode::Window, SettingsHit::ModeWindow),
                bold: cfg.default_mode == DefaultCaptureMode::Window,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(20.0, 112.0, 164.0, 32.0),
                text: lbl_lang,
                color: theme::ICON_DEFAULT,
                bold: false,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(222.0, 112.0, 210.0, 32.0),
                text: lang_val,
                color: if self.hovered == Some(SettingsHit::Language) {
                    theme::WHITE
                } else {
                    theme::ICON_DEFAULT
                },
                bold: false,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(20.0, 150.0, 164.0, 32.0),
                text: lbl_dir,
                color: theme::ICON_DEFAULT,
                bold: false,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(222.0, 150.0, 228.0, 32.0),
                text: dir_str,
                color: if self.hovered == Some(SettingsHit::SaveDir) {
                    theme::WHITE
                } else {
                    theme::ICON_DEFAULT
                },
                bold: false,
                centered: false,
            },
            // Section 2: Capture Hotkeys
            SettingsLabel {
                rect: to_rect(20.0, 198.0, 240.0, 16.0),
                text: sec_hotkeys,
                color: COL_ICON_MUTED,
                bold: true,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(44.0, 218.0, 114.0, 32.0),
                text: r_txt,
                color: r_col,
                bold: false,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(194.0, 218.0, 112.0, 32.0),
                text: f_txt,
                color: f_col,
                bold: false,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(342.0, 218.0, 114.0, 32.0),
                text: w_txt,
                color: w_col,
                bold: false,
                centered: false,
            },
            // Section 3: Background Removal & AI OCR
            SettingsLabel {
                rect: to_rect(20.0, 268.0, 280.0, 16.0),
                text: sec_ai,
                color: COL_ICON_MUTED,
                bold: true,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(20.0, 288.0, 164.0, 32.0),
                text: lbl_bg,
                color: theme::ICON_DEFAULT,
                bold: false,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(202.0, 288.0, 248.0, 32.0),
                text: ai_bg_lbl,
                color: if self.hovered == Some(SettingsHit::AiBgEngine) {
                    theme::WHITE
                } else {
                    theme::ICON_DEFAULT
                },
                bold: false,
                centered: true,
            },
            SettingsLabel {
                rect: to_rect(20.0, 326.0, 164.0, 32.0),
                text: lbl_ocr,
                color: theme::ICON_DEFAULT,
                bold: false,
                centered: false,
            },
            SettingsLabel {
                rect: to_rect(192.0, 326.0, 78.0, 32.0),
                text: ai_toggle_lbl,
                color: if cfg.ai.enabled {
                    theme::ACCENT_ORANGE
                } else if self.hovered == Some(SettingsHit::AiEnabled) {
                    theme::WHITE
                } else {
                    COL_ICON_MUTED
                },
                bold: cfg.ai.enabled,
                centered: true,
            },
            SettingsLabel {
                rect: to_rect(278.0, 326.0, 182.0, 32.0),
                text: ai_ocr_lbl,
                color: if !cfg.ai.enabled {
                    COL_ICON_MUTED
                } else if self.hovered == Some(SettingsHit::AiOcrEngine) {
                    theme::WHITE
                } else {
                    theme::ICON_DEFAULT
                },
                bold: false,
                centered: true,
            },
            // Footer buttons
            SettingsLabel {
                rect: to_rect(20.0, 376.0, 178.0, 30.0),
                text: match cfg.language {
                    Language::En => "Shortcuts (37)...",
                    Language::Vi => "Cài đặt phím tắt...",
                },
                color: if self.hovered == Some(SettingsHit::OpenShortcuts) {
                    theme::ACCENT_ORANGE
                } else {
                    theme::ICON_DEFAULT
                },
                bold: false,
                centered: true,
            },
            SettingsLabel {
                rect: to_rect(296.0, 376.0, 78.0, 30.0),
                text: cancel_str,
                color: cancel_col,
                bold: false,
                centered: true,
            },
            SettingsLabel {
                rect: to_rect(382.0, 376.0, 78.0, 30.0),
                text: save_str,
                color: theme::WHITE,
                bold: true,
                centered: true,
            },
        ]
    }
}

/// Returns the last path segment of `save_dir` (e.g. `"Captures"`), or `"output (Default)"` / `"output (Mặc định)"`.
fn short_dir_label(path: &str, lang: Language) -> &str {
    let trimmed = path.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return match lang {
            Language::En => "output (Default)",
            Language::Vi => "output (Mặc định)",
        };
    }
    match trimmed.rfind(['\\', '/']) {
        Some(idx) if idx + 1 < trimmed.len() => &trimmed[idx + 1..],
        _ => trimmed,
    }
}

type ControlRect = (SettingsHit, (f32, f32, f32, f32));

// Logical control rectangles `(x, y, w, h)` at `dpi_scale = 1.0` (`480×416` Settings card).
const CONTROL_RECTS: [ControlRect; 14] = [
    (SettingsHit::ModeRegion, (194.0, 76.0, 86.0, 28.0)),
    (SettingsHit::ModeFullscreen, (283.0, 76.0, 86.0, 28.0)),
    (SettingsHit::ModeWindow, (372.0, 76.0, 86.0, 28.0)),
    (SettingsHit::Language, (192.0, 112.0, 268.0, 32.0)),
    (SettingsHit::SaveDir, (192.0, 150.0, 268.0, 32.0)),
    (SettingsHit::Hotkey(HotkeySlot::Region), (20.0, 218.0, 142.0, 32.0)),
    (SettingsHit::Hotkey(HotkeySlot::Fullscreen), (170.0, 218.0, 140.0, 32.0)),
    (SettingsHit::Hotkey(HotkeySlot::Window), (318.0, 218.0, 142.0, 32.0)),
    (SettingsHit::AiBgEngine, (192.0, 288.0, 268.0, 32.0)),
    (SettingsHit::AiEnabled, (192.0, 326.0, 78.0, 32.0)),
    (SettingsHit::AiOcrEngine, (278.0, 326.0, 182.0, 32.0)),
    (SettingsHit::OpenShortcuts, (20.0, 376.0, 178.0, 30.0)),
    (SettingsHit::Cancel, (296.0, 376.0, 78.0, 30.0)),
    (SettingsHit::Save, (382.0, 376.0, 78.0, 30.0)),
];

// Compact 3-group Mode Bar rectangles (`326×52` logical px, `theme-gui.md`).
const COMPACT_CONTROL_RECTS: [ControlRect; 5] = [
    (SettingsHit::ModeRegion, (67.0, 12.0, 30.0, 28.0)),
    (SettingsHit::ModeFullscreen, (99.0, 12.0, 30.0, 28.0)),
    (SettingsHit::ModeWindow, (131.0, 12.0, 30.0, 28.0)),
    (SettingsHit::Cancel, (192.0, 10.0, 66.0, 32.0)),
    (SettingsHit::Save, (266.0, 10.0, 48.0, 32.0)),
];

/// Renders the complete Floating Minimal Settings Bar (background, borders, dividers, logo,
/// segmented mode icons, language icon, hotkey icons, and action buttons) into BGRA `buf`.
pub fn render_settings_bar(
    buf: &mut [u32],
    w: u32,
    h: u32,
    cfg: &AppConfig,
    state: &SettingsBarState,
    dpi_scale: f32,
) {
    let band = Rect::new(0, 0, w, h);
    if buf.len() < (w as usize) * (h as usize) {
        return;
    }
    let s = dpi_scale.clamp(1.0, 4.0);

    // Clear with opaque bar surface color so clipped rounded corners never show fringes.
    buf.fill(0xFF18_1A1F);

    // Outer 1px border (`radius = 12px`).
    draw_rounded_rect_stroke_aa(
        buf,
        band,
        0.5,
        0.5,
        w as f32 - 1.0,
        h as f32 - 1.0,
        12.0 * s,
        0.6 * s,
        COL_BAR_BORDER,
    );

    let is_compact = state.variant == BarVariant::CompactMode;

    if is_compact {
        // Compact Mode Picker Bar (`326×52`): Logo | 3 Mode Icons | Cancel & OK
        draw_brand_logo(buf, band, 25.0 * s, 26.0 * s, 12.0 * s);
        for &div_x in &[50.0f32, 178.0] {
            let dx = (div_x * s + 0.5) as i32;
            let y0 = (15.0 * s + 0.5) as i32;
            let y1 = (37.0 * s + 0.5) as i32;
            for y in y0..y1 {
                if dx >= 0 && (dx as u32) < w && y >= 0 && (y as u32) < h {
                    let idx = (y as usize) * (w as usize) + (dx as usize);
                    buf[idx] = blend_pixel(buf[idx], COL_DIVIDER);
                }
            }
        }
        draw_rounded_rect_fill_aa(buf, band, 63.0 * s, 10.0 * s, 102.0 * s, 32.0 * s, 8.0 * s, COL_SEG_BG);
        draw_rounded_rect_stroke_aa(
            buf,
            band,
            63.0 * s,
            10.0 * s,
            102.0 * s,
            32.0 * s,
            8.0 * s,
            0.5 * s,
            COL_DIVIDER,
        );
        for (hit, mode, bx) in [
            (SettingsHit::ModeRegion, DefaultCaptureMode::Region, 67.0f32),
            (SettingsHit::ModeFullscreen, DefaultCaptureMode::Fullscreen, 99.0),
            (SettingsHit::ModeWindow, DefaultCaptureMode::Window, 131.0),
        ] {
            let is_active = cfg.default_mode == mode;
            let is_hover = state.hovered == Some(hit);
            if is_active {
                draw_rounded_rect_fill_aa(buf, band, bx * s, 12.0 * s, 30.0 * s, 28.0 * s, 6.0 * s, theme::ACTIVE_TINT);
            } else if is_hover {
                draw_rounded_rect_fill_aa(buf, band, bx * s, 12.0 * s, 30.0 * s, 28.0 * s, 6.0 * s, COL_PILL_HOVER);
            }
            let icon_col = if is_active {
                theme::ACCENT_ORANGE
            } else if is_hover {
                theme::WHITE
            } else {
                COL_ICON_MUTED
            };
            draw_mode_icon(buf, band, (bx + 7.0) * s, 18.0 * s, 16.0 * s, mode, icon_col);
        }
        let cancel_bg = if state.hovered == Some(SettingsHit::Cancel) {
            COL_CANCEL_HOVER
        } else {
            COL_CANCEL_BG
        };
        draw_rounded_rect_fill_aa(buf, band, 192.0 * s, 10.0 * s, 66.0 * s, 32.0 * s, 8.0 * s, cancel_bg);
        draw_rounded_rect_stroke_aa(buf, band, 192.0 * s, 10.0 * s, 66.0 * s, 32.0 * s, 8.0 * s, 0.5 * s, COL_BAR_BORDER);
        let save_bg = if state.hovered == Some(SettingsHit::Save) {
            theme::ACCENT_HOVER
        } else {
            theme::ACCENT_ORANGE
        };
        draw_rounded_rect_fill_aa(buf, band, 266.0 * s, 10.0 * s, 48.0 * s, 32.0 * s, 8.0 * s, save_bg);
        return;
    }

    // --- Full Settings Card (`480×416` logical px) ---
    // Header brand logo
    draw_brand_logo(buf, band, 28.0 * s, 24.0 * s, 11.0 * s);

    // Subtle section dividers (header, hotkeys, AI, footer).
    for &div_y_f in &[46.0f32, 190.0, 260.0, 368.0] {
        let div_y = (div_y_f * s + 0.5) as i32;
        if div_y >= 0 && (div_y as u32) < h {
            let x0 = (18.0 * s) as usize;
            let x1 = ((w as f32 - 18.0 * s) as usize).min(w as usize);
            let row_off = (div_y as usize) * (w as usize);
            for x in x0..x1 {
                buf[row_off + x] = blend_pixel(buf[row_off + x], COL_DIVIDER);
            }
        }
    }

    // Section 1, Row 1: Segmented Capture Mode (`192..460, y=74..106`).
    draw_rounded_rect_fill_aa(buf, band, 192.0 * s, 74.0 * s, 268.0 * s, 32.0 * s, 8.0 * s, COL_SEG_BG);
    draw_rounded_rect_stroke_aa(buf, band, 192.0 * s, 74.0 * s, 268.0 * s, 32.0 * s, 8.0 * s, 0.5 * s, COL_DIVIDER);
    for (hit, mode, bx) in [
        (SettingsHit::ModeRegion, DefaultCaptureMode::Region, 194.0f32),
        (SettingsHit::ModeFullscreen, DefaultCaptureMode::Fullscreen, 283.0),
        (SettingsHit::ModeWindow, DefaultCaptureMode::Window, 372.0),
    ] {
        let is_active = cfg.default_mode == mode;
        let is_hover = state.hovered == Some(hit);
        if is_active {
            draw_rounded_rect_fill_aa(buf, band, bx * s, 76.0 * s, 86.0 * s, 28.0 * s, 6.0 * s, theme::ACTIVE_TINT);
            draw_rounded_rect_stroke_aa(buf, band, bx * s, 76.0 * s, 86.0 * s, 28.0 * s, 6.0 * s, 0.5 * s, theme::ACCENT_ORANGE);
        } else if is_hover {
            draw_rounded_rect_fill_aa(buf, band, bx * s, 76.0 * s, 86.0 * s, 28.0 * s, 6.0 * s, COL_PILL_HOVER);
        }
        let icon_col = if is_active {
            theme::ACCENT_ORANGE
        } else if is_hover {
            theme::WHITE
        } else {
            COL_ICON_MUTED
        };
        draw_mode_icon(buf, band, (bx + 7.0) * s, 83.5 * s, 13.0 * s, mode, icon_col);
    }

    // Section 1, Row 2: Language pill (`192..460, y=112..144`).
    let lang_bg = if state.hovered == Some(SettingsHit::Language) {
        COL_PILL_HOVER
    } else {
        COL_PILL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 192.0 * s, 112.0 * s, 268.0 * s, 32.0 * s, 8.0 * s, lang_bg);
    draw_rounded_rect_stroke_aa(buf, band, 192.0 * s, 112.0 * s, 268.0 * s, 32.0 * s, 8.0 * s, 0.5 * s, COL_BAR_BORDER);
    draw_globe_icon(buf, band, 207.0 * s, 128.0 * s, 6.2 * s, COL_ICON_MUTED);
    let hw_chev = 0.65 * s;
    draw_capsule_aa(buf, band, 441.0 * s, 126.5 * s, 444.5 * s, 130.0 * s, hw_chev, COL_ICON_MUTED);
    draw_capsule_aa(buf, band, 448.0 * s, 126.5 * s, 444.5 * s, 130.0 * s, hw_chev, COL_ICON_MUTED);

    // Section 1, Row 3: Default Save Folder pill (`192..460, y=150..182`).
    let dir_hover = state.hovered == Some(SettingsHit::SaveDir);
    let dir_bg = if dir_hover { COL_PILL_HOVER } else { COL_PILL_BG };
    draw_rounded_rect_fill_aa(buf, band, 192.0 * s, 150.0 * s, 268.0 * s, 32.0 * s, 8.0 * s, dir_bg);
    draw_rounded_rect_stroke_aa(buf, band, 192.0 * s, 150.0 * s, 268.0 * s, 32.0 * s, 8.0 * s, 0.5 * s, COL_BAR_BORDER);
    draw_folder_icon(
        buf,
        band,
        201.0 * s,
        159.0 * s,
        14.0 * s,
        if dir_hover { theme::ACCENT_ORANGE } else { COL_ICON_MUTED },
    );

    // Section 2: 3 Equal-Width Capture Hotkey Pills (`y=218..250`).
    for (slot, mode, px, pw) in [
        (HotkeySlot::Region, DefaultCaptureMode::Region, 20.0f32, 142.0f32),
        (HotkeySlot::Fullscreen, DefaultCaptureMode::Fullscreen, 170.0, 140.0),
        (HotkeySlot::Window, DefaultCaptureMode::Window, 318.0, 142.0),
    ] {
        let is_listen = state.listening == Some(slot);
        let is_hover = state.hovered == Some(SettingsHit::Hotkey(slot));
        let bg = if is_listen {
            COL_LISTEN_BG
        } else if is_hover {
            COL_PILL_HOVER
        } else {
            COL_PILL_BG
        };
        let border = if is_listen {
            theme::ACCENT_ORANGE
        } else {
            COL_BAR_BORDER
        };
        draw_rounded_rect_fill_aa(buf, band, px * s, 218.0 * s, pw * s, 32.0 * s, 8.0 * s, bg);
        draw_rounded_rect_stroke_aa(
            buf,
            band,
            px * s,
            218.0 * s,
            pw * s,
            32.0 * s,
            8.0 * s,
            if is_listen { 0.75 * s } else { 0.5 * s },
            border,
        );
        let icon_col = if is_listen {
            theme::ACCENT_ORANGE
        } else {
            COL_ICON_MUTED
        };
        draw_mode_icon(buf, band, (px + 8.0) * s, 227.5 * s, 13.0 * s, mode, icon_col);
    }

    // Section 3: Background Removal & AI OCR pills (`y=288..320`, `y=326..358`).
    for &(hit, rx, ry, rw) in &[
        (SettingsHit::AiBgEngine, 192.0f32, 288.0f32, 268.0f32),
        (SettingsHit::AiEnabled, 192.0, 326.0, 78.0),
        (SettingsHit::AiOcrEngine, 278.0, 326.0, 182.0),
    ] {
        let is_hover = state.hovered == Some(hit);
        let is_toggle_on = hit == SettingsHit::AiEnabled && cfg.ai.enabled;
        let bg = if is_toggle_on {
            theme::ACTIVE_TINT
        } else if is_hover {
            COL_PILL_HOVER
        } else {
            COL_PILL_BG
        };
        let border = if is_toggle_on {
            theme::ACCENT_ORANGE
        } else {
            COL_BAR_BORDER
        };
        draw_rounded_rect_fill_aa(buf, band, rx * s, ry * s, rw * s, 32.0 * s, 8.0 * s, bg);
        draw_rounded_rect_stroke_aa(buf, band, rx * s, ry * s, rw * s, 32.0 * s, 8.0 * s, 0.5 * s, border);
    }

    // Footer Action Buttons (`Shortcuts...` on left, `Cancel` + `Save` CTA on right).
    let sc_hover = state.hovered == Some(SettingsHit::OpenShortcuts);
    let sc_bg = if sc_hover { COL_PILL_HOVER } else { COL_PILL_BG };
    let sc_border = if sc_hover { theme::ACCENT_ORANGE } else { COL_BAR_BORDER };
    draw_rounded_rect_fill_aa(buf, band, 20.0 * s, 376.0 * s, 178.0 * s, 30.0 * s, 8.0 * s, sc_bg);
    draw_rounded_rect_stroke_aa(buf, band, 20.0 * s, 376.0 * s, 178.0 * s, 30.0 * s, 8.0 * s, 0.5 * s, sc_border);

    let cancel_bg = if state.hovered == Some(SettingsHit::Cancel) {
        COL_CANCEL_HOVER
    } else {
        COL_CANCEL_BG
    };
    draw_rounded_rect_fill_aa(buf, band, 296.0 * s, 376.0 * s, 78.0 * s, 30.0 * s, 8.0 * s, cancel_bg);
    draw_rounded_rect_stroke_aa(buf, band, 296.0 * s, 376.0 * s, 78.0 * s, 30.0 * s, 8.0 * s, 0.5 * s, COL_BAR_BORDER);

    let save_bg = if state.hovered == Some(SettingsHit::Save) {
        theme::ACCENT_HOVER
    } else {
        theme::ACCENT_ORANGE
    };
    draw_rounded_rect_fill_aa(buf, band, 382.0 * s, 376.0 * s, 78.0 * s, 30.0 * s, 8.0 * s, save_bg);
}

/// Draws the RustShot brand mark (precision gear ring + 6 orange aperture blades).
fn draw_brand_logo(buf: &mut [u32], band: Rect, cx: f32, cy: f32, r: f32) {
    // Outer metallic slate gear ring + 8 subtle gear teeth.
    let gear_col = 0xFFD1_D5DB;
    draw_circle_ring_aa(buf, band, cx, cy, r * 0.78, r * 0.13, gear_col);
    const TEETH: [(f32, f32); 8] = [
        (1.0, 0.0),
        (0.707, 0.707),
        (0.0, 1.0),
        (-0.707, 0.707),
        (-1.0, 0.0),
        (-0.707, -0.707),
        (0.0, -1.0),
        (0.707, -0.707),
    ];
    for &(dx, dy) in &TEETH {
        draw_capsule_aa(
            buf,
            band,
            cx + dx * r * 0.78,
            cy + dy * r * 0.78,
            cx + dx * r * 0.98,
            cy + dy * r * 0.98,
            r * 0.12,
            gear_col,
        );
    }
    // 6 Rust Orange shutter blades around inner aperture.
    const BLADES: [(f32, f32, f32, f32); 6] = [
        (0.22, -0.42, 0.62, -0.10),
        (0.46, -0.02, 0.36, 0.48),
        (0.24, 0.40, -0.26, 0.56),
        (-0.22, 0.42, -0.62, 0.10),
        (-0.46, 0.02, -0.36, -0.48),
        (-0.24, -0.40, 0.26, -0.56),
    ];
    for &(x0, y0, x1, y1) in &BLADES {
        draw_capsule_aa(
            buf,
            band,
            cx + x0 * r,
            cy + y0 * r,
            cx + x1 * r,
            cy + y1 * r,
            r * 0.11,
            theme::ACCENT_ORANGE,
        );
    }
    draw_circle_fill_aa(buf, band, cx, cy, r * 0.18, theme::ACCENT_ORANGE);
}

/// Draws a Lucide-style folder icon (`14×14`) for the Default Save Directory pill.
fn draw_folder_icon(buf: &mut [u32], band: Rect, ox: f32, oy: f32, size: f32, col: u32) {
    let sc = size / 16.0;
    let hw = 0.75 * sc;
    const SEGS: [[u8; 4]; 6] = [
        [20, 35, 65, 35],
        [65, 35, 80, 52],
        [80, 52, 140, 52],
        [140, 52, 140, 128],
        [140, 128, 20, 128],
        [20, 128, 20, 35],
    ];
    for &[x0, y0, x1, y1] in &SEGS {
        draw_capsule_aa(
            buf,
            band,
            ox + (x0 as f32) * 0.1 * sc,
            oy + (y0 as f32) * 0.1 * sc,
            ox + (x1 as f32) * 0.1 * sc,
            oy + (y1 as f32) * 0.1 * sc,
            hw,
            col,
        );
    }
}

/// Draws a globe icon for the Compact Language Pill.
fn draw_globe_icon(buf: &mut [u32], band: Rect, cx: f32, cy: f32, r: f32, col: u32) {
    let hw = (r * 0.11).max(0.55);
    draw_circle_ring_aa(buf, band, cx, cy, r, hw, col);
    draw_capsule_aa(buf, band, cx - r * 0.9, cy, cx + r * 0.9, cy, hw * 0.85, col);
    draw_capsule_aa(buf, band, cx, cy - r * 0.95, cx, cy + r * 0.95, hw * 0.85, col);
    draw_rounded_rect_stroke_aa(
        buf,
        band,
        cx - r * 0.45,
        cy - r * 0.95,
        r * 0.9,
        r * 1.9,
        r * 0.45,
        hw * 0.8,
        col,
    );
}

/// Draws a `16×16` (or `13×13`) Lucide-style mode icon: Region (4 L-corners), Fullscreen (monitor), Window (titlebar + 3 dots).
fn draw_mode_icon(
    buf: &mut [u32],
    band: Rect,
    ox: f32,
    oy: f32,
    size: f32,
    mode: DefaultCaptureMode,
    col: u32,
) {
    let sc = size / 16.0;
    let hw = 0.75 * sc;
    let segs = |b: &mut [u32], list: &[[u8; 4]]| {
        for &[x0, y0, x1, y1] in list {
            draw_capsule_aa(
                b,
                band,
                ox + (x0 as f32) * 0.1 * sc,
                oy + (y0 as f32) * 0.1 * sc,
                ox + (x1 as f32) * 0.1 * sc,
                oy + (y1 as f32) * 0.1 * sc,
                hw,
                col,
            );
        }
    };
    match mode {
        DefaultCaptureMode::Region => {
            const CORNERS: [[u8; 4]; 8] = [
                [25, 60, 25, 25],
                [25, 25, 60, 25],
                [100, 25, 135, 25],
                [135, 25, 135, 60],
                [25, 100, 25, 135],
                [25, 135, 60, 135],
                [100, 135, 135, 135],
                [135, 135, 135, 100],
            ];
            segs(buf, &CORNERS);
        }
        DefaultCaptureMode::Fullscreen => {
            draw_rounded_rect_stroke_aa(
                buf,
                band,
                ox + 2.0 * sc,
                oy + 2.5 * sc,
                12.0 * sc,
                8.5 * sc,
                1.5 * sc,
                hw,
                col,
            );
            const STAND: [[u8; 4]; 2] = [[80, 112, 80, 135], [52, 135, 108, 135]];
            segs(buf, &STAND);
        }
        DefaultCaptureMode::Window => {
            draw_rounded_rect_stroke_aa(
                buf,
                band,
                ox + 2.0 * sc,
                oy + 2.5 * sc,
                12.0 * sc,
                11.0 * sc,
                1.6 * sc,
                hw,
                col,
            );
            draw_capsule_aa(
                buf,
                band,
                ox + 2.2 * sc,
                oy + 6.0 * sc,
                ox + 13.8 * sc,
                oy + 6.0 * sc,
                hw * 0.85,
                col,
            );
            for dx in [4.3f32, 6.4, 8.5] {
                draw_circle_fill_aa(buf, band, ox + dx * sc, oy + 4.3 * sc, 0.7 * sc, col);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn settings_bar_hit_test_mode_lang_hotkey_and_save() {
        let mut cfg = AppConfig::default();
        let mut st = SettingsBarState::new();

        // Header / empty space returns Drag
        assert_eq!(SettingsBarState::hit_test(20, 20, 1.0), SettingsHit::Drag);

        // Click Fullscreen segment -> updates cfg.default_mode
        assert_eq!(st.handle_click(&mut cfg, 320, 90, 1.0), None);
        assert_eq!(cfg.default_mode, DefaultCaptureMode::Fullscreen);

        // Click Language pill -> toggles EN <-> VI
        assert_eq!(st.handle_click(&mut cfg, 250, 128, 1.0), None);
        assert_eq!(cfg.language, Language::Vi);

        // Click Save Folder pill -> returns PickSaveDir outcome
        assert_eq!(
            st.handle_click(&mut cfg, 250, 166, 1.0),
            Some(SettingsOutcome::PickSaveDir)
        );

        // Click Hotkey Window pill -> enters Listening, then records combo
        assert_eq!(st.handle_click(&mut cfg, 380, 234, 1.0), None);
        assert_eq!(st.listening, Some(HotkeySlot::Window));
        let combo = SettingsBarState::format_hotkey(true, false, true, "W");
        assert!(st.record_hotkey(&mut cfg, &combo));
        assert_eq!(cfg.hotkey_window, "Ctrl+Shift+W");
        assert_eq!(st.listening, None);

        // Escape while listening cancels recording without closing
        st.handle_click(&mut cfg, 80, 234, 1.0);
        assert_eq!(st.listening, Some(HotkeySlot::Region));
        assert_eq!(st.handle_escape(), None);
        assert_eq!(st.listening, None);

        // Click BG engine, AI OCR toggle, and OCR engine pills
        assert!(!cfg.ai.enabled);
        st.handle_click(&mut cfg, 250, 304, 1.0);
        assert_eq!(cfg.ai.bg_engine, BgEnginePref::CbCrChromaKey);
        st.handle_click(&mut cfg, 220, 342, 1.0);
        assert!(cfg.ai.enabled);
        st.handle_click(&mut cfg, 350, 342, 1.0);
        assert_eq!(cfg.ai.ocr_engine, OcrEnginePref::ViEn);

        // Click Shortcuts footer button -> returns OpenShortcuts outcome
        assert_eq!(
            st.handle_click(&mut cfg, 100, 390, 1.0),
            Some(SettingsOutcome::OpenShortcuts)
        );

        // Click Save footer CTA -> returns Save outcome
        assert_eq!(
            st.handle_click(&mut cfg, 420, 390, 1.0),
            Some(SettingsOutcome::Save)
        );
    }

    #[test]
    fn settings_bar_renders_cleanly_at_1x_and_150_percent_dpi() {
        let cfg = AppConfig::default();
        let st = SettingsBarState::new();
        for scale in [1.0f32, 1.5] {
            let (w, h) = SettingsBarState::physical_size(scale);
            let mut buf = vec![0u32; (w as usize) * (h as usize)];
            render_settings_bar(&mut buf, w, h, &cfg, &st, scale);
            assert!(buf.iter().any(|&p| (p & 0x00FF_FFFF) == (theme::ACCENT_ORANGE & 0x00FF_FFFF)));
        }
    }

    #[test]
    fn compact_mode_bar_geometry_shortcuts_and_render() {
        let mut cfg = AppConfig::default();
        let mut st = SettingsBarState::compact();
        assert_eq!(
            SettingsBarState::physical_size_for(BarVariant::CompactMode, 1.0),
            (326, 52)
        );
        assert_eq!(
            SettingsBarState::hit_test_for(BarVariant::CompactMode, 25, 26, 1.0),
            SettingsHit::Drag
        );
        // Arrow stepping and digit shortcuts
        st.step_mode(&mut cfg, 1);
        assert_eq!(cfg.default_mode, DefaultCaptureMode::Fullscreen);
        st.step_mode(&mut cfg, 1);
        assert_eq!(cfg.default_mode, DefaultCaptureMode::Window);
        st.step_mode(&mut cfg, -1);
        assert_eq!(cfg.default_mode, DefaultCaptureMode::Fullscreen);
        assert!(st.select_mode_digit(&mut cfg, 3));
        assert_eq!(cfg.default_mode, DefaultCaptureMode::Window);

        // Click OK -> returns Save outcome
        assert_eq!(
            st.handle_click(&mut cfg, 285, 26, 1.0),
            Some(SettingsOutcome::Save)
        );

        let (w, h) = SettingsBarState::physical_size_for(BarVariant::CompactMode, 1.0);
        let mut buf = vec![0u32; (w as usize) * (h as usize)];
        render_settings_bar(&mut buf, w, h, &cfg, &st, 1.0);
        assert!(buf.iter().any(|&p| (p & 0x00FF_FFFF) == (theme::ACCENT_ORANGE & 0x00FF_FFFF)));
    }
}
