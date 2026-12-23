/// Generate a crisp 32×32 RGBA stylized dual-monitor icon in memory.
pub fn create_app_icon_rgba() -> (Vec<u8>, u32, u32) {
    let w: u32 = 32;
    let h: u32 = 32;
    let mut buf = vec![0u8; (w * h * 4) as usize];

    let set_px = |buf: &mut [u8], x: u32, y: u32, rgba: [u8; 4]| {
        if x < w && y < h {
            let i = ((y * w + x) * 4) as usize;
            buf[i..i + 4].copy_from_slice(&rgba);
        }
    };

    // Rounded dark-blue background badge
    for y in 1..31 {
        for x in 1..31 {
            let dx = if x < 6 {
                6 - x
            } else if x > 25 {
                x - 25
            } else {
                0
            };
            let dy = if y < 6 {
                6 - y
            } else if y > 25 {
                y - 25
            } else {
                0
            };
            if dx * dx + dy * dy <= 25 {
                let t = y as f32 / 31.0;
                let r = (24.0 + t * 18.0) as u8;
                let g = (42.0 + t * 30.0) as u8;
                let b = (78.0 + t * 40.0) as u8;
                set_px(&mut buf, x, y, [r, g, b, 255]);
            }
        }
    }

    // Left monitor (cool cyan-blue gradient)
    for y in 9..20 {
        for x in 4..16 {
            let is_border = x == 4 || x == 15 || y == 9 || y == 19;
            if is_border {
                set_px(&mut buf, x, y, [225, 238, 255, 255]);
            } else {
                let t = (x - 4) as f32 / 11.0;
                let r = (56.0 + t * 30.0) as u8;
                let g = (178.0 - t * 20.0) as u8;
                let b = 248u8;
                set_px(&mut buf, x, y, [r, g, b, 255]);
            }
        }
    }
    // Left monitor stand
    for x in 8..12 {
        set_px(&mut buf, x, 20, [210, 224, 245, 255]);
        set_px(&mut buf, x, 21, [210, 224, 245, 255]);
    }
    for x in 6..14 {
        set_px(&mut buf, x, 22, [210, 224, 245, 255]);
    }

    // Right monitor (warm sunset gradient)
    for y in 9..20 {
        for x in 17..28 {
            let is_border = x == 17 || x == 27 || y == 9 || y == 19;
            if is_border {
                set_px(&mut buf, x, y, [255, 240, 225, 255]);
            } else {
                let t = (y - 9) as f32 / 10.0;
                let r = 250u8;
                let g = (186.0 - t * 72.0) as u8;
                let b = (92.0 + t * 36.0) as u8;
                set_px(&mut buf, x, y, [r, g, b, 255]);
            }
        }
    }
    // Right monitor stand
    for x in 20..24 {
        set_px(&mut buf, x, 20, [210, 224, 245, 255]);
        set_px(&mut buf, x, 21, [210, 224, 245, 255]);
    }
    for x in 18..26 {
        set_px(&mut buf, x, 22, [210, 224, 245, 255]);
    }

    (buf, w, h)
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
    use std::sync::mpsc::{self, Receiver};
    use std::sync::Arc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    use crate::context::{profile_label_zh, Profile};
    use crate::settings::WallpaperStyle;
    use crate::state::{file_name, lock, AppState};

    pub struct TrayManager {
        tray: TrayIcon,
        status_items: Vec<MenuItem>,
        pause_item: MenuItem,
        rx: Receiver<TrayAction>,
        last_version: u64,
    }

    impl TrayManager {
        pub fn new(
            state: &AppState,
            wake_ui: Arc<dyn Fn(bool) + Send + Sync>,
        ) -> Result<Self, String> {
            let (tx, rx) = mpsc::channel::<TrayAction>();

            let (rgba, w, h) = create_app_icon_rgba();
            let icon = Icon::from_rgba(rgba, w, h)
                .map_err(|e| format!("创建托盘图标失败: {e}"))?;

            // Up to 4 disabled monitor status lines at the top of the tray menu.
            let mut status_items = Vec::new();
            for i in 0..4 {
                let item = MenuItem::with_id(
                    format!("status_{i}"),
                    if i == 0 {
                        "当前壁纸: 加载中..."
                    } else {
                        ""
                    },
                    false,
                    None,
                );
                status_items.push(item);
            }

            let menu = Menu::new();
            for item in &status_items {
                let _ = menu.append(item);
            }
            let _ = menu.append(&PredefinedMenuItem::separator());

            let next_item = MenuItem::with_id("next", "下一张壁纸 (全部)", true, None);
            let prev_item = MenuItem::with_id("prev", "上一张壁纸 (全部)", true, None);
            let pause_item = MenuItem::with_id("toggle_pause", "暂停轮播", true, None);
            let _ = menu.append(&next_item);
            let _ = menu.append(&prev_item);
            let _ = menu.append(&pause_item);

            let style_submenu = Submenu::new("壁纸显示方式", true);
            for style in WallpaperStyle::all() {
                let item = MenuItem::with_id(style.id(), style.display_name_zh(), true, None);
                let _ = style_submenu.append(&item);
            }
            let _ = menu.append(&style_submenu);

            let profile_submenu = Submenu::new("情景模式", true);
            let _ = profile_submenu.append(&MenuItem::with_id("profile_auto", "自动", true, None));
            let _ =
                profile_submenu.append(&MenuItem::with_id("profile_work", "强制: 工作", true, None));
            let _ = profile_submenu
                .append(&MenuItem::with_id("profile_personal", "强制: 个人", true, None));
            let _ = menu.append(&profile_submenu);

            let _ = menu.append(&PredefinedMenuItem::separator());
            let show_item = MenuItem::with_id("show", "打开主界面", true, None);
            let quit_item = MenuItem::with_id("quit", "退出", true, None);
            let _ = menu.append(&show_item);
            let _ = menu.append(&quit_item);

            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("WallpaperSlider")
                .with_icon(icon)
                .with_menu_on_left_click(false)
                .build()
                .map_err(|e| format!("初始化系统托盘失败: {e}"))?;

            let tx_menu = tx.clone();
            let wake_menu = Arc::clone(&wake_ui);
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                let id = event.id.0.as_str();
                let action = match id {
                    "show" => Some(TrayAction::ShowWindow),
                    "next" => Some(TrayAction::NextAll),
                    "prev" => Some(TrayAction::PrevAll),
                    "toggle_pause" => Some(TrayAction::TogglePause),
                    "profile_auto" => Some(TrayAction::SetForceProfile(None)),
                    "profile_work" => Some(TrayAction::SetForceProfile(Some(Profile::Work))),
                    "profile_personal" => Some(TrayAction::SetForceProfile(Some(Profile::Personal))),
                    "quit" => Some(TrayAction::Quit),
                    other => WallpaperStyle::from_id(other).map(TrayAction::SetStyle),
                };
                if let Some(act) = action {
                    let should_show = matches!(act, TrayAction::ShowWindow);
                    let _ = tx_menu.send(act);
                    wake_menu(should_show);
                }
            }));

            let tx_icon = tx;
            let wake_icon = wake_ui;
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    let _ = tx_icon.send(TrayAction::ShowWindow);
                    wake_icon(true);
                }
            }));

            let mut mgr = Self {
                tray,
                status_items,
                pause_item,
                rx,
                last_version: 0,
            };
            mgr.refresh_if_needed(state);
            Ok(mgr)
        }

        pub fn poll_actions(&self) -> Vec<TrayAction> {
            let mut out = Vec::new();
            while let Ok(action) = self.rx.try_recv() {
                out.push(action);
            }
            out
        }

        pub fn refresh_if_needed(&mut self, state: &AppState) {
            let ver = state.version();
            if ver == self.last_version {
                return;
            }
            self.last_version = ver;

            let paused = *lock(&state.is_paused);
            let fs_paused = *lock(&state.is_fullscreen_paused);
            let settings = lock(&state.settings).clone();
            let monitors = lock(&state.monitors).clone();
            let current = lock(&state.current_wallpapers).clone();

            self.pause_item
                .set_text(if paused { "继续轮播" } else { "暂停轮播" });

            for (i, item) in self.status_items.iter().enumerate() {
                if let Some(mon) = monitors.get(i) {
                    let name = current
                        .get(&mon.id)
                        .map(|p| file_name(p))
                        .unwrap_or_else(|| "未设置".into());
                    item.set_text(format!("屏幕 {}: {}", mon.index, name));
                } else if i == 0 && monitors.is_empty() {
                    item.set_text("未检测到显示器");
                } else {
                    item.set_text("—");
                }
            }

            let status_text = if paused {
                "已暂停"
            } else if fs_paused {
                "全屏暂停"
            } else {
                "运行中"
            };
            let profile_text = if settings.context_rules_enabled {
                profile_label_zh(Some(crate::context::active_profile(
                    &settings,
                    chrono::Local::now(),
                )))
            } else {
                "标准"
            };
            let tooltip_lines: Vec<String> = monitors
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

            let mut tooltip = format!("WallpaperSlider — {status_text} ({profile_text})");
            if !tooltip_lines.is_empty() {
                tooltip.push('\n');
                tooltip.push_str(&tooltip_lines.join(" | "));
            }
            // Windows Shell_NotifyIconW caps tooltip at 128 UTF-16 chars.
            let truncated: String = tooltip.chars().take(120).collect();
            let _ = self.tray.set_tooltip(Some(truncated));
        }
    }
}

#[cfg(target_os = "windows")]
pub use win_tray::TrayManager;

#[cfg(not(target_os = "windows"))]
pub struct TrayManager;

#[cfg(not(target_os = "windows"))]
impl TrayManager {
    pub fn new(
        _state: &crate::state::AppState,
        _wake_ui: std::sync::Arc<dyn Fn(bool) + Send + Sync>,
    ) -> Result<Self, String> {
        Ok(Self)
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        Vec::new()
    }

    pub fn refresh_if_needed(&mut self, _state: &crate::state::AppState) {}
}
