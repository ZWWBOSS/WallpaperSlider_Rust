/// Render the app icon (stylized dual-monitor on a rounded badge) at an
/// arbitrary pixel size. The design is authored in a 32×32 reference space and
/// scaled, so it stays crisp at 16 / 32 / 48 / 256 px. Returns row-major RGBA.
pub fn render_icon(size: u32) -> Vec<u8> {
    let n = size.max(1) as usize;
    let mut buf = vec![0u8; n * n * 4];
    // Scale factor relative to the 32px authoring space.
    let s = size.max(1) as f64 / 32.0;

    for py in 0..n {
        for px in 0..n {
            let xf = px as f64;
            let yf = py as f64;
            let mut color: Option<[u8; 4]> = None;

            // Rounded dark-blue badge background with a vertical gradient.
            let bx0 = 1.0 * s;
            let bx1 = 31.0 * s;
            let by0 = 1.0 * s;
            let by1 = 31.0 * s;
            if xf >= bx0 && xf < bx1 && yf >= by0 && yf < by1 {
                let clo = 6.0 * s;
                let chi = 25.0 * s;
                let dx = if xf < clo {
                    clo - xf
                } else if xf > chi {
                    xf - chi
                } else {
                    0.0
                };
                let dy = if yf < clo {
                    clo - yf
                } else if yf > chi {
                    yf - chi
                } else {
                    0.0
                };
                let rad = 5.0 * s;
                if dx * dx + dy * dy <= rad * rad {
                    let t = yf / (31.0 * s);
                    let r = (24.0 + t * 18.0) as u8;
                    let g = (42.0 + t * 30.0) as u8;
                    let b = (78.0 + t * 40.0) as u8;
                    color = Some([r, g, b, 255]);
                }
            }

            // Left monitor screen (cool cyan-blue, horizontal gradient).
            let lx0 = 4.0 * s;
            let lx1 = 16.0 * s;
            let ly0 = 9.0 * s;
            let ly1 = 20.0 * s;
            if xf >= lx0 && xf < lx1 && yf >= ly0 && yf < ly1 {
                let border = xf < 5.0 * s || xf >= 15.0 * s || yf < 10.0 * s || yf >= 19.0 * s;
                if border {
                    color = Some([225, 238, 255, 255]);
                } else {
                    let t = (xf - lx0) / (lx1 - lx0);
                    let r = (56.0 + t * 30.0) as u8;
                    let g = (178.0 - t * 20.0) as u8;
                    color = Some([r, g, 248, 255]);
                }
            }

            // Right monitor screen (warm sunset, vertical gradient).
            let rx0 = 17.0 * s;
            let rx1 = 28.0 * s;
            let ry0 = 9.0 * s;
            let ry1 = 20.0 * s;
            if xf >= rx0 && xf < rx1 && yf >= ry0 && yf < ry1 {
                let border = xf < 18.0 * s || xf >= 27.0 * s || yf < 10.0 * s || yf >= 19.0 * s;
                if border {
                    color = Some([255, 240, 225, 255]);
                } else {
                    let t = (yf - ry0) / (ry1 - ry0);
                    let g = (186.0 - t * 72.0) as u8;
                    let b = (92.0 + t * 36.0) as u8;
                    color = Some([250, g, b, 255]);
                }
            }

            // Monitor stands (neck + base), solid light gray-blue.
            let stand = in_rect(xf, yf, 8.0, 12.0, 20.0, 22.0, s)
                || in_rect(xf, yf, 6.0, 14.0, 22.0, 23.0, s)
                || in_rect(xf, yf, 20.0, 24.0, 20.0, 22.0, s)
                || in_rect(xf, yf, 18.0, 26.0, 22.0, 23.0, s);
            if stand {
                color = Some([210, 224, 245, 255]);
            }

            if let Some(c) = color {
                let i = (py * n + px) * 4;
                buf[i..i + 4].copy_from_slice(&c);
            }
        }
    }

    buf
}

/// True when point (xf, yf) lies in the design-space rectangle
/// [x0, x1) × [y0, y1) scaled by `s`.
#[inline]
fn in_rect(xf: f64, yf: f64, x0: f64, x1: f64, y0: f64, y1: f64, s: f64) -> bool {
    xf >= x0 * s && xf < x1 * s && yf >= y0 * s && yf < y1 * s
}

/// Generate a crisp 32×32 RGBA stylized dual-monitor icon in memory.
pub fn create_app_icon_rgba() -> (Vec<u8>, u32, u32) {
    let size = 32;
    (render_icon(size), size, size)
}

#[derive(Debug, Clone)]
pub enum TrayAction {
    ShowWindow,
    NextAll,
    PrevAll,
    TogglePause,
    SetStyle(crate::settings::WallpaperStyle),
    SetForceProfile(Option<crate::context::Profile>),
    Quit,
}

#[cfg(target_os = "windows")]
mod win_tray {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HINSTANCE, HWND, POINT};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW, NOTIFY_ICON_DATA_FLAGS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, LoadImageW,
        PostMessageW, SetForegroundWindow, SetMenuDefaultItem, TrackPopupMenu, HICON, HMENU,
        IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, MENU_ITEM_FLAGS, MF_CHECKED,
        MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD,
        TPM_RIGHTBUTTON, WM_APP, WM_NULL,
    };

    use crate::context::{active_profile, profile_label_zh, Profile};
    use crate::settings::WallpaperStyle;
    use crate::state::{file_name, lock, AppState};

    pub const WM_TRAYICON: u32 = WM_APP + 1;
    pub const WM_APP_STATE_UPDATED: u32 = WM_APP + 2;

    const TRAY_ICON_ID: u32 = 1001;

    // Context menu command IDs (1..=N; TrackPopupMenu returns 0 on cancel).
    const CMD_SHOW: u32 = 2001;
    const CMD_NEXT: u32 = 2002;
    const CMD_PREV: u32 = 2003;
    const CMD_TOGGLE_PAUSE: u32 = 2004;
    const CMD_QUIT: u32 = 2005;

    const CMD_STYLE_BASE: u32 = 2100;
    const CMD_PROFILE_AUTO: u32 = 2200;
    const CMD_PROFILE_WORK: u32 = 2201;
    const CMD_PROFILE_PERSONAL: u32 = 2202;

    pub fn load_app_icon() -> HICON {
        unsafe {
            if let Ok(hmod) = GetModuleHandleW(PCWSTR::null()) {
                let hinst: HINSTANCE = hmod.into();
                // Resource ID 1 is the icon embedded by winres in build.rs.
                if let Ok(handle) = LoadImageW(
                    hinst,
                    PCWSTR(1usize as *const u16),
                    IMAGE_ICON,
                    0,
                    0,
                    LR_DEFAULTSIZE | LR_SHARED,
                ) {
                    if !handle.is_invalid() {
                        return HICON(handle.0);
                    }
                }
            }
            LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
        }
    }

    pub struct WinTray {
        hwnd: HWND,
        hicon: HICON,
        added: bool,
    }

    impl WinTray {
        pub fn new(hwnd: HWND) -> Self {
            Self {
                hwnd,
                hicon: load_app_icon(),
                added: false,
            }
        }

        pub fn add(&mut self, state: &AppState) -> bool {
            let nid = self.build_nid(state);
            let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
            self.added = ok;
            ok
        }

        pub fn update_tooltip(&self, state: &AppState) {
            if !self.added {
                return;
            }
            let nid = self.build_nid(state);
            let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
        }

        pub fn remove(&mut self) {
            if !self.added {
                return;
            }
            let mut nid = NOTIFYICONDATAW::default();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_ICON_ID;
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            self.added = false;
        }

        /// Display the native Win32 tray context menu synchronously using `TPM_RETURNCMD`.
        /// Works reliably whether the main window is hidden or visible.
        pub fn show_context_menu(&self, state: &AppState) -> Option<TrayAction> {
            let menu = unsafe { CreatePopupMenu() }.ok()?;

            let paused = *lock(&state.is_paused);
            let settings = lock(&state.settings).clone();
            let monitors = lock(&state.monitors).clone();
            let current = lock(&state.current_wallpapers).clone();

            // Monitor status lines (disabled info entries).
            if monitors.is_empty() {
                append_item(menu, MF_STRING | MF_GRAYED, 0, "未检测到显示器");
            } else {
                for mon in monitors.iter().take(4) {
                    let name = current
                        .get(&mon.id)
                        .map(|p| file_name(p))
                        .unwrap_or_else(|| "未设置".into());
                    let label = format!("屏幕 {}: {name}", mon.index);
                    append_item(menu, MF_STRING | MF_GRAYED, 0, &label);
                }
            }

            append_sep(menu);
            append_item(menu, MF_STRING, CMD_NEXT as usize, "下一张壁纸 (全部)");
            append_item(menu, MF_STRING, CMD_PREV as usize, "上一张壁纸 (全部)");
            append_item(
                menu,
                MF_STRING,
                CMD_TOGGLE_PAUSE as usize,
                if paused { "继续轮播" } else { "暂停轮播" },
            );

            // Wallpaper display style submenu.
            if let Ok(style_menu) = unsafe { CreatePopupMenu() } {
                for (idx, style) in WallpaperStyle::all().iter().enumerate() {
                    let flags = if settings.wallpaper_style == *style {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    };
                    append_item(
                        style_menu,
                        flags,
                        (CMD_STYLE_BASE + idx as u32) as usize,
                        style.display_name_zh(),
                    );
                }
                append_submenu(menu, style_menu, "壁纸显示方式");
            }

            // Context profile submenu.
            if let Ok(profile_menu) = unsafe { CreatePopupMenu() } {
                let current_force = settings.force_mode;
                append_item(
                    profile_menu,
                    if current_force.is_none() {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    },
                    CMD_PROFILE_AUTO as usize,
                    "自动",
                );
                append_item(
                    profile_menu,
                    if current_force == Some(Profile::Work) {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    },
                    CMD_PROFILE_WORK as usize,
                    "强制: 工作",
                );
                append_item(
                    profile_menu,
                    if current_force == Some(Profile::Personal) {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    },
                    CMD_PROFILE_PERSONAL as usize,
                    "强制: 个人",
                );
                append_submenu(menu, profile_menu, "情景模式");
            }

            append_sep(menu);
            append_item(menu, MF_STRING, CMD_SHOW as usize, "打开主界面");
            let _ = unsafe { SetMenuDefaultItem(menu, CMD_SHOW, 0) };
            append_item(menu, MF_STRING, CMD_QUIT as usize, "退出");

            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let _ = unsafe { SetForegroundWindow(self.hwnd) };

            let cmd = unsafe {
                TrackPopupMenu(
                    menu,
                    TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                    pt.x,
                    pt.y,
                    0,
                    self.hwnd,
                    None,
                )
            };

            // Required Win32 idiom so clicking outside closes the menu cleanly.
            let _ = unsafe { PostMessageW(self.hwnd, WM_NULL, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0)) };
            let _ = unsafe { DestroyMenu(menu) };

            let id = cmd.0 as u32;
            match id {
                0 => None,
                CMD_SHOW => Some(TrayAction::ShowWindow),
                CMD_NEXT => Some(TrayAction::NextAll),
                CMD_PREV => Some(TrayAction::PrevAll),
                CMD_TOGGLE_PAUSE => Some(TrayAction::TogglePause),
                CMD_PROFILE_AUTO => Some(TrayAction::SetForceProfile(None)),
                CMD_PROFILE_WORK => Some(TrayAction::SetForceProfile(Some(Profile::Work))),
                CMD_PROFILE_PERSONAL => Some(TrayAction::SetForceProfile(Some(Profile::Personal))),
                CMD_QUIT => Some(TrayAction::Quit),
                other => {
                    let styles = WallpaperStyle::all();
                    if other >= CMD_STYLE_BASE && (other - CMD_STYLE_BASE) < styles.len() as u32 {
                        Some(TrayAction::SetStyle(styles[(other - CMD_STYLE_BASE) as usize]))
                    } else {
                        None
                    }
                }
            }
        }

        fn build_nid(&self, state: &AppState) -> NOTIFYICONDATAW {
            let mut nid = NOTIFYICONDATAW::default();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NOTIFY_ICON_DATA_FLAGS(NIF_ICON.0 | NIF_MESSAGE.0 | NIF_TIP.0);
            nid.uCallbackMessage = WM_TRAYICON;
            nid.hIcon = self.hicon;

            let tip = build_tooltip(state);
            let wide: Vec<u16> = OsStr::new(&tip).encode_wide().collect();
            let copy_len = wide.len().min(nid.szTip.len() - 1);
            nid.szTip[..copy_len].copy_from_slice(&wide[..copy_len]);
            nid.szTip[copy_len] = 0;

            nid
        }
    }

    impl Drop for WinTray {
        fn drop(&mut self) {
            self.remove();
        }
    }

    fn build_tooltip(state: &AppState) -> String {
        let paused = *lock(&state.is_paused);
        let fs_paused = *lock(&state.is_fullscreen_paused);
        let settings = lock(&state.settings).clone();
        let monitors = lock(&state.monitors).clone();
        let current = lock(&state.current_wallpapers).clone();

        let status = if paused {
            "已暂停"
        } else if fs_paused {
            "全屏暂停"
        } else {
            "运行中"
        };
        let profile = if settings.context_rules_enabled {
            profile_label_zh(Some(active_profile(&settings, chrono::Local::now())))
        } else {
            "标准"
        };

        let mut tip = format!("WallpaperSlider — {status} ({profile})");
        let names: Vec<String> = monitors
            .iter()
            .take(2)
            .map(|m| {
                let name = current
                    .get(&m.id)
                    .map(|p| file_name(p))
                    .unwrap_or_else(|| "未设置".into());
                format!("屏{}: {name}", m.index)
            })
            .collect();
        if !names.is_empty() {
            tip.push('\n');
            tip.push_str(&names.join(" | "));
        }
        tip
    }

    fn append_item(menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
        let w = to_wide(text);
        let _ = unsafe { AppendMenuW(menu, flags, id, PCWSTR(w.as_ptr())) };
    }

    fn append_sep(menu: HMENU) {
        let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
    }

    fn append_submenu(parent: HMENU, child: HMENU, text: &str) {
        let w = to_wide(text);
        let _ = unsafe { AppendMenuW(parent, MF_POPUP, child.0 as usize, PCWSTR(w.as_ptr())) };
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
}

#[cfg(target_os = "windows")]
pub use win_tray::{load_app_icon, WinTray, WM_APP_STATE_UPDATED, WM_TRAYICON};
