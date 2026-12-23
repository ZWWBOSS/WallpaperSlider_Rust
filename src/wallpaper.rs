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
    /// Whether the OS backend natively supports distinct per-monitor wallpapers
    /// via `IDesktopWallpaper`. Returns `false` when `explorer.exe` is replaced
    /// by a third-party shell or COM enumeration fails.
    fn supports_per_monitor_native(&self) -> bool {
        true
    }
    /// Apply a pre-composited virtual-desktop BMP using tiled desktop origin.
    fn set_composite_wallpaper(&self, path: &str) -> Result<(), String> {
        self.set_wallpaper_all(path)
    }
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
    use crate::logging;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, DISPLAY_DEVICEW, HDC, HMONITOR,
        MONITORINFO, MONITORINFOEXW,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        DesktopWallpaper, IDesktopWallpaper, DESKTOP_WALLPAPER_POSITION, DWPOS_CENTER, DWPOS_FILL,
        DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH, DWPOS_TILE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SendNotifyMessageW, SystemParametersInfoW, HWND_BROADCAST, SPIF_UPDATEINIFILE,
        SPI_SETDESKWALLPAPER, WM_SETTINGCHANGE,
    };

    const MONITORINFOF_PRIMARY_FLAG: u32 = 1;
    const EDD_GET_DEVICE_INTERFACE_NAME_FLAG: u32 = 0x0000_0001;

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

    struct Win32Display {
        device_name: String,
        device_id: String,
        left: i32,
        top: i32,
        width: u32,
        height: u32,
        is_primary: bool,
    }

    pub struct WindowsWallpaperBackend {
        _com: ComGuard,
        wallpaper: Option<IDesktopWallpaper>,
    }

    impl WindowsWallpaperBackend {
        pub fn new() -> Result<Self, String> {
            let com = ComGuard::init()?;
            let wallpaper = match unsafe {
                CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL)
            } {
                Ok(wp) => Some(wp),
                Err(e) => {
                    logging::error(format!(
                        "创建 IDesktopWallpaper COM 对象失败（将使用 Win32 回退模式）: {e}"
                    ));
                    None
                }
            };
            Ok(Self {
                _com: com,
                wallpaper,
            })
        }
    }

    impl WallpaperBackend for WindowsWallpaperBackend {
        fn list_monitors(&self) -> Result<Vec<MonitorInfo>, String> {
            let win32_displays = enumerate_win32_displays();
            logging::info(format!(
                "EnumDisplayMonitors 检测到 {} 台活动显示器",
                win32_displays.len()
            ));

            let mut com_raw_paths: Vec<String> = Vec::new();
            let mut com_monitors: Vec<MonitorInfo> = Vec::new();

            if let Some(wp) = &self.wallpaper {
                match unsafe { wp.GetMonitorDevicePathCount() } {
                    Ok(count) => {
                        logging::info(format!(
                            "IDesktopWallpaper::GetMonitorDevicePathCount() = {count}"
                        ));
                        for i in 0..count {
                            let raw_id: PWSTR = match unsafe { wp.GetMonitorDevicePathAt(i) } {
                                Ok(p) => p,
                                Err(err) => {
                                    logging::error(format!(
                                        "GetMonitorDevicePathAt({i}) 失败: {err}"
                                    ));
                                    continue;
                                }
                            };
                            let id = pwstr_to_string(raw_id);
                            unsafe { CoTaskMemFree(Some(raw_id.0 as *const _)) };

                            if id.is_empty() {
                                logging::info(format!("显示器路径[{i}] 为空，跳过"));
                                continue;
                            }

                            com_raw_paths.push(id.clone());

                            let id_w = to_wide(&id);
                            match unsafe { wp.GetMonitorRECT(PCWSTR(id_w.as_ptr())) } {
                                Ok(rect) => {
                                    let w = rect.right - rect.left;
                                    let h = rect.bottom - rect.top;
                                    logging::info(format!(
                                        "显示器[{i}] id={id} rect=({},{},{},{}) size={w}x{h}",
                                        rect.left, rect.top, rect.right, rect.bottom
                                    ));
                                    if w > 0 && h > 0 {
                                        com_monitors.push(MonitorInfo {
                                            id,
                                            index: 0,
                                            width: w as u32,
                                            height: h as u32,
                                            left: rect.left,
                                            top: rect.top,
                                            is_primary: rect.left == 0 && rect.top == 0,
                                        });
                                    }
                                }
                                Err(err) => {
                                    logging::error(format!(
                                        "GetMonitorRECT({id}) 失败: {err}"
                                    ));
                                }
                            }
                        }
                    }
                    Err(err) => {
                        logging::error(format!(
                            "IDesktopWallpaper::GetMonitorDevicePathCount 失败: {err}"
                        ));
                    }
                }
            }

            // Use IDesktopWallpaper results directly when they match or exceed Win32 display count.
            let mut result = if !com_monitors.is_empty()
                && com_monitors.len() >= win32_displays.len()
            {
                com_monitors
            } else if !win32_displays.is_empty() {
                logging::info(format!(
                    "使用 EnumDisplayMonitors 回退枚举（COM={} / Win32={} / raw_paths={}）",
                    com_monitors.len(),
                    win32_displays.len(),
                    com_raw_paths.len()
                ));
                win32_displays
                    .into_iter()
                    .enumerate()
                    .map(|(idx, d)| {
                        // Prefer matching IDesktopWallpaper raw path (case-insensitive) by DeviceID.
                        let matched_com = if !d.device_id.is_empty() {
                            com_raw_paths
                                .iter()
                                .find(|p| p.eq_ignore_ascii_case(&d.device_id))
                                .cloned()
                        } else {
                            None
                        };
                        let id = matched_com
                            .or_else(|| {
                                if !d.device_id.is_empty() {
                                    Some(d.device_id.clone())
                                } else {
                                    None
                                }
                            })
                            .or_else(|| com_raw_paths.get(idx).cloned())
                            .unwrap_or_else(|| d.device_name.clone());
                        logging::info(format!(
                            "回退显示器[{idx}] dev={} id={id} {}x{} primary={}",
                            d.device_name, d.width, d.height, d.is_primary
                        ));
                        MonitorInfo {
                            id,
                            index: 0,
                            width: d.width,
                            height: d.height,
                            left: d.left,
                            top: d.top,
                            is_primary: d.is_primary,
                        }
                    })
                    .collect()
            } else {
                com_monitors
            };

            // Sort deterministically left-to-right, top-to-bottom.
            result.sort_by_key(|m| (m.left, m.top));
            for (idx, m) in result.iter_mut().enumerate() {
                m.index = idx + 1;
            }
            if !result.is_empty() && !result.iter().any(|m| m.is_primary) {
                result[0].is_primary = true;
            }

            Ok(result)
        }

        fn get_wallpaper(&self, monitor_id: &str) -> Result<String, String> {
            let Some(wp) = &self.wallpaper else {
                return Ok(String::new());
            };
            let id_w = to_wide(monitor_id);
            let raw: PWSTR = unsafe { wp.GetWallpaper(PCWSTR(id_w.as_ptr())) }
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

            let is_gdi_fallback = monitor_id.starts_with(r"\\.\DISPLAY");

            if let Some(wp) = &self.wallpaper {
                let id_w = to_wide(monitor_id);
                let path_w = to_wide(&abs_path);
                match unsafe { wp.SetWallpaper(PCWSTR(id_w.as_ptr()), PCWSTR(path_w.as_ptr())) } {
                    Ok(()) => return Ok(()),
                    Err(err) if is_gdi_fallback => {
                        logging::error(format!(
                            "IDesktopWallpaper::SetWallpaper 对回退 ID ({monitor_id}) 失败: {err}，尝试 SystemParametersInfoW"
                        ));
                        return set_wallpaper_spi(&abs_path);
                    }
                    Err(err) => {
                        return Err(format!("设置显示器壁纸失败 ({abs_path}): {err}"));
                    }
                }
            }

            set_wallpaper_spi(&abs_path)
        }

        fn set_wallpaper_all(&self, path: &str) -> Result<(), String> {
            let clean_path = normalize_wallpaper_path(path);
            let abs_path = std::fs::canonicalize(&clean_path)
                .map(|p| normalize_wallpaper_path(&p.to_string_lossy()))
                .unwrap_or(clean_path);

            if let Some(wp) = &self.wallpaper {
                let path_w = to_wide(&abs_path);
                if unsafe { wp.SetWallpaper(PCWSTR::null(), PCWSTR(path_w.as_ptr())) }.is_ok() {
                    return Ok(());
                }
            }

            set_wallpaper_spi(&abs_path)
        }

        fn get_style(&self) -> Result<WallpaperStyle, String> {
            let Some(wp) = &self.wallpaper else {
                return Ok(WallpaperStyle::Fill);
            };
            let pos = unsafe { wp.GetPosition() }
                .map_err(|e| format!("获取壁纸显示方式失败: {e}"))?;
            Ok(from_dwpos(pos))
        }

        fn set_style(&self, style: WallpaperStyle) -> Result<(), String> {
            let Some(wp) = &self.wallpaper else {
                return Err("IDesktopWallpaper 不可用，无法设置显示方式".into());
            };
            unsafe { wp.SetPosition(to_dwpos(style)) }
                .map_err(|e| format!("设置壁纸显示方式失败 ({}): {e}", style.display_name_zh()))
        }

        fn supports_per_monitor_native(&self) -> bool {
            let Some(wp) = &self.wallpaper else {
                return false;
            };
            let Ok(count) = (unsafe { wp.GetMonitorDevicePathCount() }) else {
                return false;
            };
            if count == 0 {
                return false;
            }
            for i in 0..count {
                let Ok(raw_id) = (unsafe { wp.GetMonitorDevicePathAt(i) }) else {
                    continue;
                };
                let id = pwstr_to_string(raw_id);
                unsafe { CoTaskMemFree(Some(raw_id.0 as *const _)) };
                if id.is_empty() {
                    continue;
                }
                let id_w = to_wide(&id);
                if let Ok(rect) = unsafe { wp.GetMonitorRECT(PCWSTR(id_w.as_ptr())) } {
                    if rect.right > rect.left && rect.bottom > rect.top {
                        return true;
                    }
                }
            }
            false
        }

        fn set_composite_wallpaper(&self, path: &str) -> Result<(), String> {
            let clean_path = normalize_wallpaper_path(path);
            let abs_path = std::fs::canonicalize(&clean_path)
                .map(|p| normalize_wallpaper_path(&p.to_string_lossy()))
                .unwrap_or(clean_path);

            set_desktop_span_mode(&abs_path)?;

            // When IDesktopWallpaper COM is available (e.g. rustyfiles shell_desktop_cover),
            // sync Position::Span and the composite path to COM as well so COM readers see
            // the exact spanned image immediately.
            if let Some(wp) = &self.wallpaper {
                let path_w = to_wide(&abs_path);
                let _ = unsafe { wp.SetPosition(DWPOS_SPAN) };
                let _ = unsafe { wp.SetWallpaper(PCWSTR::null(), PCWSTR(path_w.as_ptr())) };
            }

            set_wallpaper_spi(&abs_path)?;
            logging::info(format!(
                "已通过多屏跨区合成模式 (Span 22/0) 应用壁纸: {abs_path}"
            ));
            Ok(())
        }
    }

    /// Configure `HKCU\Control Panel\Desktop` for `Span` mode (`WallpaperStyle=22`,
    /// `TileWallpaper=0`, `WallPaper=<abs_path>`) so Windows Explorer and third-party
    /// shells (such as `gelenmedya/rustyfiles`) map each region of the composite BMP
    /// to its exact monitor rectangle from `(min_x, min_y)`.
    fn set_desktop_span_mode(abs_path: &str) -> Result<(), String> {
        use windows::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
            REG_SZ,
        };

        let subkey = to_wide(r"Control Panel\Desktop");
        let mut hkey = HKEY::default();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if status.is_err() {
            return Err(format!("打开 Desktop 注册表项失败: {status:?}"));
        }

        let set_str = |name: &str, value: &str| -> Result<(), String> {
            let name_w = to_wide(name);
            let val_w = to_wide(value);
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    val_w.as_ptr() as *const u8,
                    val_w.len() * std::mem::size_of::<u16>(),
                )
            };
            let s = unsafe {
                RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_SZ, Some(bytes))
            };
            if s.is_ok() {
                Ok(())
            } else {
                Err(format!("写入 Desktop\\{name} 失败: {s:?}"))
            }
        };

        let r1 = set_str("WallpaperStyle", "22");
        let r2 = set_str("TileWallpaper", "0");
        let r3 = set_str("WallPaper", abs_path);
        let _ = unsafe { RegCloseKey(hkey) };
        r1?;
        r2?;
        r3?;
        Ok(())
    }

    fn set_wallpaper_spi(abs_path: &str) -> Result<(), String> {
        let mut path_w = to_wide(abs_path);
        // Deliberately omit SPIF_SENDWININICHANGE to avoid blocking on hung windows.
        let res = unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                Some(path_w.as_mut_ptr() as *mut _),
                SPIF_UPDATEINIFILE,
            )
        };
        if let Err(err) = res {
            return Err(format!("SystemParametersInfoW 失败 ({abs_path}): {err}"));
        }
        let _ = unsafe {
            SendNotifyMessageW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(SPI_SETDESKWALLPAPER.0 as usize),
                LPARAM(0),
            )
        };
        Ok(())
    }

    fn enumerate_win32_displays() -> Vec<Win32Display> {
        let mut out: Vec<Win32Display> = Vec::new();
        let data_ptr = (&mut out as *mut Vec<Win32Display>) as isize;
        let _ = unsafe {
            EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(enum_monitor_proc),
                LPARAM(data_ptr),
            )
        };
        out
    }

    unsafe extern "system" fn enum_monitor_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _lprect: *mut RECT,
        dwdata: LPARAM,
    ) -> BOOL {
        let list = &mut *(dwdata.0 as *mut Vec<Win32Display>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;

        if GetMonitorInfoW(hmonitor, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            let rc = mi.monitorInfo.rcMonitor;
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w > 0 && h > 0 {
                let device_name = utf16_array_to_string(&mi.szDevice);
                let is_primary = (mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0;

                // Resolve the monitor device interface ID (same format as IDesktopWallpaper).
                let dev_name_w = to_wide(&device_name);
                let mut dd = DISPLAY_DEVICEW::default();
                dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
                let device_id = if EnumDisplayDevicesW(
                    PCWSTR(dev_name_w.as_ptr()),
                    0,
                    &mut dd,
                    EDD_GET_DEVICE_INTERFACE_NAME_FLAG,
                )
                .as_bool()
                {
                    utf16_array_to_string(&dd.DeviceID)
                } else {
                    String::new()
                };

                list.push(Win32Display {
                    device_name,
                    device_id,
                    left: rc.left,
                    top: rc.top,
                    width: w as u32,
                    height: h as u32,
                    is_primary,
                });
            }
        }
        BOOL(1)
    }

    fn utf16_array_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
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
