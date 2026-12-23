use std::path::Path;

use crate::settings::WallpaperStyle;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub id: String,
    pub index: usize,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub is_primary: bool,
}

impl MonitorInfo {
    pub fn label(&self) -> String {
        if self.is_primary {
            format!("显示器 {} · {}×{} (主屏)", self.index, self.width, self.height)
        } else {
            format!("显示器 {} · {}×{}", self.index, self.width, self.height)
        }
    }
}

/// Abstraction over the OS wallpaper API so scheduling logic can be unit-tested.
pub trait WallpaperBackend {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, String>;
    fn get_wallpaper(&self, monitor_id: &str) -> Result<String, String>;
    fn set_wallpaper_for_monitor(&self, monitor_id: &str, path: &str) -> Result<(), String>;
    fn set_wallpaper_all(&self, path: &str) -> Result<(), String>;
    fn get_style(&self) -> Result<WallpaperStyle, String>;
    fn set_style(&self, style: WallpaperStyle) -> Result<(), String>;
}

/// Create the platform wallpaper backend for the current thread.
#[cfg(target_os = "windows")]
pub fn create_backend() -> Result<WindowsWallpaperBackend, String> {
    WindowsWallpaperBackend::new()
}

#[cfg(not(target_os = "windows"))]
pub fn create_backend() -> Result<NoopWallpaperBackend, String> {
    Ok(NoopWallpaperBackend)
}

/// Strip Windows extended-length path prefix (`\\?\`) which `IDesktopWallpaper` may reject.
pub fn normalize_wallpaper_path(path: &str) -> String {
    let trimmed = path.strip_prefix(r"\\?\").unwrap_or(path);
    if let Some(unc) = trimmed.strip_prefix(r"UNC\") {
        format!(r"\\{unc}")
    } else {
        trimmed.to_string()
    }
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        DesktopWallpaper, IDesktopWallpaper, DESKTOP_WALLPAPER_POSITION, DWPOS_CENTER, DWPOS_FILL,
        DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH, DWPOS_TILE,
    };

    struct ComGuard {
        initialized: bool,
    }

    impl ComGuard {
        fn init() -> Result<Self, String> {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            // S_OK (0) or S_FALSE (1) mean COM is initialized on this thread and must be uninitialized.
            // RPC_E_CHANGED_MODE (0x80010106) means COM is already initialized with another mode.
            if hr.is_ok() {
                Ok(Self { initialized: true })
            } else if hr.0 == 0x80010106_u32 as i32 {
                Ok(Self { initialized: false })
            } else {
                Err(format!("COM 初始化失败: {hr:?}"))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.initialized {
                unsafe { CoUninitialize() };
            }
        }
    }

    pub struct WindowsWallpaperBackend {
        _com: ComGuard,
        wallpaper: IDesktopWallpaper,
    }

    impl WindowsWallpaperBackend {
        pub fn new() -> Result<Self, String> {
            let com = ComGuard::init()?;
            let wallpaper: IDesktopWallpaper =
                unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
                    .map_err(|e| format!("创建 IDesktopWallpaper COM 对象失败: {e}"))?;
            Ok(Self {
                _com: com,
                wallpaper,
            })
        }
    }

    impl WallpaperBackend for WindowsWallpaperBackend {
        fn list_monitors(&self) -> Result<Vec<MonitorInfo>, String> {
            let count = unsafe { self.wallpaper.GetMonitorDevicePathCount() }
                .map_err(|e| format!("获取显示器数量失败: {e}"))?;

            let mut monitors = Vec::new();
            for i in 0..count {
                let raw_id: PWSTR = match unsafe { self.wallpaper.GetMonitorDevicePathAt(i) } {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                let id = pwstr_to_string(raw_id);
                unsafe { CoTaskMemFree(Some(raw_id.0 as *const _)) };

                if id.is_empty() {
                    continue;
                }

                let id_w = to_wide(&id);
                let rect = match unsafe { self.wallpaper.GetMonitorRECT(PCWSTR(id_w.as_ptr())) } {
                    Ok(r) => r,
                    Err(_) => continue,
                };

                let w = rect.right - rect.left;
                let h = rect.bottom - rect.top;
                // Disconnected monitors report an empty RECT (0,0,0,0).
                if w <= 0 || h <= 0 {
                    continue;
                }

                monitors.push(MonitorInfo {
                    id,
                    index: 0,
                    width: w as u32,
                    height: h as u32,
                    left: rect.left,
                    top: rect.top,
                    is_primary: rect.left == 0 && rect.top == 0,
                });
            }

            // Sort deterministically left-to-right, top-to-bottom.
            monitors.sort_by_key(|m| (m.left, m.top));
            for (idx, m) in monitors.iter_mut().enumerate() {
                m.index = idx + 1;
            }
            if !monitors.is_empty() && !monitors.iter().any(|m| m.is_primary) {
                monitors[0].is_primary = true;
            }

            Ok(monitors)
        }

        fn get_wallpaper(&self, monitor_id: &str) -> Result<String, String> {
            let id_w = to_wide(monitor_id);
            let raw: PWSTR = unsafe { self.wallpaper.GetWallpaper(PCWSTR(id_w.as_ptr())) }
                .map_err(|e| format!("读取壁纸路径失败: {e}"))?;
            let path = pwstr_to_string(raw);
            unsafe { CoTaskMemFree(Some(raw.0 as *const _)) };
            Ok(normalize_wallpaper_path(&path))
        }

        fn set_wallpaper_for_monitor(&self, monitor_id: &str, path: &str) -> Result<(), String> {
            let clean_path = normalize_wallpaper_path(path);
            let abs_path = std::fs::canonicalize(&clean_path)
                .map(|p| normalize_wallpaper_path(&p.to_string_lossy()))
                .unwrap_or(clean_path);
            let id_w = to_wide(monitor_id);
            let path_w = to_wide(&abs_path);
            unsafe {
                self.wallpaper
                    .SetWallpaper(PCWSTR(id_w.as_ptr()), PCWSTR(path_w.as_ptr()))
            }
            .map_err(|e| format!("设置显示器壁纸失败 ({abs_path}): {e}"))
        }

        fn set_wallpaper_all(&self, path: &str) -> Result<(), String> {
            let clean_path = normalize_wallpaper_path(path);
            let abs_path = std::fs::canonicalize(&clean_path)
                .map(|p| normalize_wallpaper_path(&p.to_string_lossy()))
                .unwrap_or(clean_path);
            let path_w = to_wide(&abs_path);
            unsafe {
                self.wallpaper
                    .SetWallpaper(PCWSTR::null(), PCWSTR(path_w.as_ptr()))
            }
            .map_err(|e| format!("设置全部屏幕壁纸失败 ({abs_path}): {e}"))
        }

        fn get_style(&self) -> Result<WallpaperStyle, String> {
            let pos = unsafe { self.wallpaper.GetPosition() }
                .map_err(|e| format!("获取壁纸显示方式失败: {e}"))?;
            Ok(from_dwpos(pos))
        }

        fn set_style(&self, style: WallpaperStyle) -> Result<(), String> {
            unsafe { self.wallpaper.SetPosition(to_dwpos(style)) }
                .map_err(|e| format!("设置壁纸显示方式失败 ({}): {e}", style.display_name_zh()))
        }
    }

    fn to_dwpos(style: WallpaperStyle) -> DESKTOP_WALLPAPER_POSITION {
        match style {
            WallpaperStyle::Fill => DWPOS_FILL,
            WallpaperStyle::Fit => DWPOS_FIT,
            WallpaperStyle::Stretch => DWPOS_STRETCH,
            WallpaperStyle::Tile => DWPOS_TILE,
            WallpaperStyle::Center => DWPOS_CENTER,
            WallpaperStyle::Span => DWPOS_SPAN,
        }
    }

    fn from_dwpos(pos: DESKTOP_WALLPAPER_POSITION) -> WallpaperStyle {
        match pos {
            DWPOS_FILL => WallpaperStyle::Fill,
            DWPOS_FIT => WallpaperStyle::Fit,
            DWPOS_STRETCH => WallpaperStyle::Stretch,
            DWPOS_TILE => WallpaperStyle::Tile,
            DWPOS_CENTER => WallpaperStyle::Center,
            DWPOS_SPAN => WallpaperStyle::Span,
            _ => WallpaperStyle::Fill,
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn pwstr_to_string(ptr: PWSTR) -> String {
        if ptr.0.is_null() {
            return String::new();
        }
        unsafe { ptr.to_string().unwrap_or_default() }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsWallpaperBackend;

/// Fallback backend used when building/checking on non-Windows hosts.
#[cfg(not(target_os = "windows"))]
pub struct NoopWallpaperBackend;

#[cfg(not(target_os = "windows"))]
impl WallpaperBackend for NoopWallpaperBackend {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, String> {
        Ok(vec![
            MonitorInfo {
                id: "mock-monitor-1".into(),
                index: 1,
                width: 2560,
                height: 1440,
                left: 0,
                top: 0,
                is_primary: true,
            },
            MonitorInfo {
                id: "mock-monitor-2".into(),
                index: 2,
                width: 1920,
                height: 1080,
                left: 2560,
                top: 0,
                is_primary: false,
            },
        ])
    }

    fn get_wallpaper(&self, _monitor_id: &str) -> Result<String, String> {
        Ok(String::new())
    }

    fn set_wallpaper_for_monitor(&self, monitor_id: &str, path: &str) -> Result<(), String> {
        println!("[mock] monitor={monitor_id} wallpaper={path}");
        Ok(())
    }

    fn set_wallpaper_all(&self, path: &str) -> Result<(), String> {
        println!("[mock] all monitors wallpaper={path}");
        Ok(())
    }

    fn get_style(&self) -> Result<WallpaperStyle, String> {
        Ok(WallpaperStyle::Fill)
    }

    fn set_style(&self, style: WallpaperStyle) -> Result<(), String> {
        println!("[mock] style={}", style.display_name_zh());
        Ok(())
    }
}

pub fn open_in_explorer(path: &str) {
    #[cfg(target_os = "windows")]
    {
        let clean = normalize_wallpaper_path(path);
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{clean}"))
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        println!("[mock] open_in_explorer: {path}");
    }
}

pub fn open_file(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        println!("[mock] open_file: {}", path.display());
    }
}
