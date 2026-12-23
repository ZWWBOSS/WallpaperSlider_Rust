use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use crate::context::Profile;

/// Windows desktop wallpaper display style, mapped to `DESKTOP_WALLPAPER_POSITION`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum WallpaperStyle {
    #[default]
    Fill,
    Fit,
    Stretch,
    Tile,
    Center,
    Span,
}

impl WallpaperStyle {
    pub const fn all() -> &'static [WallpaperStyle] {
        &[
            Self::Fill,
            Self::Fit,
            Self::Stretch,
            Self::Tile,
            Self::Center,
            Self::Span,
        ]
    }

    pub const fn display_name_zh(self) -> &'static str {
        match self {
            Self::Fill => "填充 (Fill)",
            Self::Fit => "适应 (Fit)",
            Self::Stretch => "拉伸 (Stretch)",
            Self::Tile => "平铺 (Tile)",
            Self::Center => "居中 (Center)",
            Self::Span => "跨区 (Span)",
        }
    }

    pub const fn short_name_zh(self) -> &'static str {
        match self {
            Self::Fill => "填充",
            Self::Fit => "适应",
            Self::Stretch => "拉伸",
            Self::Tile => "平铺",
            Self::Center => "居中",
            Self::Span => "跨区",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Fill => "style_fill",
            Self::Fit => "style_fit",
            Self::Stretch => "style_stretch",
            Self::Tile => "style_tile",
            Self::Center => "style_center",
            Self::Span => "style_span",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "style_fill" => Some(Self::Fill),
            "style_fit" => Some(Self::Fit),
            "style_stretch" => Some(Self::Stretch),
            "style_tile" => Some(Self::Tile),
            "style_center" => Some(Self::Center),
            "style_span" => Some(Self::Span),
            _ => None,
        }
    }
}

/// Multi-monitor wallpaper assignment strategy.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum MultiMonitorMode {
    /// Each monitor shows a distinct wallpaper independently.
    #[default]
    Independent,
    /// All monitors show the same wallpaper.
    Synchronized,
}

impl MultiMonitorMode {
    pub const fn display_name_zh(self) -> &'static str {
        match self {
            Self::Independent => "每屏不同壁纸 (独立)",
            Self::Synchronized => "所有屏幕相同壁纸 (同步)",
        }
    }
}

/// Order in which wallpapers are selected from a folder.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum RotationMode {
    #[default]
    Random,
    Sequential,
}

impl RotationMode {
    pub const fn display_name_zh(self) -> &'static str {
        match self {
            Self::Random => "随机不重复",
            Self::Sequential => "顺序轮播",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub folder_path: String,
    #[serde(default)]
    pub include_subfolders: bool,
    #[serde(default = "default_interval")]
    pub interval_minutes: u32,
    #[serde(default)]
    pub mode: RotationMode,
    #[serde(default)]
    pub wallpaper_style: WallpaperStyle,
    #[serde(default)]
    pub multi_monitor_mode: MultiMonitorMode,
    /// Optional per-monitor folder override keyed by monitor device ID.
    /// Empty or missing entries fall back to the active main/profile folder.
    #[serde(default)]
    pub monitor_folders: HashMap<String, String>,
    /// Force multi-monitor composite wallpaper mode (single tiled BMP via SPI_SETDESKWALLPAPER).
    /// Useful when a third-party Windows shell replaces explorer.exe or ignores IDesktopWallpaper.
    #[serde(default)]
    pub force_composite: bool,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub dark_mode: Option<bool>,
    #[serde(default = "default_true")]
    pub pause_on_fullscreen: bool,
    #[serde(default)]
    pub context_rules_enabled: bool,
    #[serde(default)]
    pub work_folder: Option<PathBuf>,
    #[serde(default)]
    pub personal_folder: Option<PathBuf>,
    #[serde(default = "default_work_days")]
    pub work_days: [bool; 7],
    #[serde(default = "default_work_start")]
    pub work_start_hour: u8,
    #[serde(default = "default_work_end")]
    pub work_end_hour: u8,
    #[serde(default)]
    pub force_mode: Option<Profile>,
}

fn default_interval() -> u32 {
    15
}

fn default_true() -> bool {
    true
}

fn default_work_days() -> [bool; 7] {
    [true, true, true, true, true, false, false]
}

fn default_work_start() -> u8 {
    9
}

fn default_work_end() -> u8 {
    18
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            folder_path: String::new(),
            include_subfolders: false,
            interval_minutes: default_interval(),
            mode: RotationMode::default(),
            wallpaper_style: WallpaperStyle::default(),
            multi_monitor_mode: MultiMonitorMode::default(),
            monitor_folders: HashMap::new(),
            force_composite: false,
            autostart: false,
            dark_mode: None,
            pause_on_fullscreen: true,
            context_rules_enabled: false,
            work_folder: None,
            personal_folder: None,
            work_days: default_work_days(),
            work_start_hour: default_work_start(),
            work_end_hour: default_work_end(),
            force_mode: None,
        }
    }
}

pub fn settings_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("WallpaperSlider")
        .join("settings.json")
}

pub fn load_settings() -> AppSettings {
    let path = settings_path();
    if path.exists() {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(settings) = serde_json::from_str::<AppSettings>(&content) {
                return settings;
            }
        }
    }
    AppSettings::default()
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let content =
        serde_json::to_string_pretty(settings).map_err(|e| format!("序列化配置失败: {e}"))?;
    fs::write(&path, content).map_err(|e| format!("保存配置失败: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_default_settings() {
        let s = AppSettings::default();
        let json = serde_json::to_string(&s).unwrap();
        let parsed: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.interval_minutes, 15);
        assert_eq!(parsed.wallpaper_style, WallpaperStyle::Fill);
        assert_eq!(parsed.multi_monitor_mode, MultiMonitorMode::Independent);
        assert_eq!(parsed.mode, RotationMode::Random);
        assert!(parsed.pause_on_fullscreen);
        assert!(parsed.monitor_folders.is_empty());
    }

    #[test]
    fn deserializes_minimal_json_with_defaults() {
        let json = r#"{"folder_path": "C:\\Wallpapers"}"#;
        let parsed: AppSettings = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.folder_path, "C:\\Wallpapers");
        assert_eq!(parsed.interval_minutes, 15);
        assert_eq!(parsed.wallpaper_style, WallpaperStyle::Fill);
        assert_eq!(parsed.multi_monitor_mode, MultiMonitorMode::Independent);
        assert_eq!(parsed.work_days, [true, true, true, true, true, false, false]);
    }

    #[test]
    fn style_id_round_trip() {
        for style in WallpaperStyle::all() {
            assert_eq!(WallpaperStyle::from_id(style.id()), Some(*style));
        }
        assert_eq!(WallpaperStyle::from_id("unknown"), None);
    }
}
