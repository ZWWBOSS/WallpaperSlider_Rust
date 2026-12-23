use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2, ViewportCommand};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::autostart;
use crate::context::{active_profile, profile_label_zh, Profile};
use crate::logging;
use crate::scheduler::{
    advance_all, advance_single_monitor, apply_style_now, refresh_monitors, restore_previous,
};
use crate::settings::{save_settings, MultiMonitorMode, RotationMode, WallpaperStyle};
use crate::state::{file_name, lock, AppState};
use crate::tray::{TrayAction, TrayManager};
use crate::wallpaper::{create_backend, open_file, open_in_explorer};

const INTERVAL_PRESETS: &[(u32, &str)] = &[
    (1, "1 分钟"),
    (5, "5 分钟"),
    (10, "10 分钟"),
    (15, "15 分钟"),
    (30, "30 分钟"),
    (60, "1 小时"),
    (120, "2 小时"),
    (360, "6 小时"),
    (720, "12 小时"),
    (1440, "24 小时"),
];

const WEEKDAY_LABELS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

pub struct WallpaperApp {
    state: Arc<AppState>,
    tray: Option<TrayManager>,
    allow_exit: bool,
    status_toast: Option<(String, std::time::Instant)>,
    advanced_open: bool,
    custom_interval_input: String,
    dark_mode: bool,
}

impl WallpaperApp {
    pub fn new(cc: &eframe::CreationContext<'_>, state: Arc<AppState>) -> Self {
        configure_fonts(&cc.egui_ctx);

        let dark_mode = lock(&state.settings).dark_mode.unwrap_or(true);
        apply_visuals(&cc.egui_ctx, dark_mode);

        let custom_interval_input = lock(&state.settings).interval_minutes.to_string();

        // Populate monitors & current wallpapers immediately off the UI thread.
        let init_state = Arc::clone(&state);
        let init_ctx = cc.egui_ctx.clone();
        spawn_worker("init-monitors", move || {
            if let Ok(backend) = create_backend() {
                refresh_monitors(&init_state, &backend);
                init_ctx.request_repaint();
            }
        });

        let wake_ctx = cc.egui_ctx.clone();
        let wake_ui: Arc<dyn Fn(bool) + Send + Sync> = Arc::new(move |show_window| {
            if show_window {
                wake_ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                wake_ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                wake_ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            wake_ctx.request_repaint();
        });

        let tray = match TrayManager::new(&state, wake_ui) {
            Ok(t) => Some(t),
            Err(err) => {
                logging::error(format!("托盘创建失败: {err}"));
                None
            }
        };

        Self {
            state,
            tray,
            allow_exit: false,
            status_toast: None,
            advanced_open: false,
            custom_interval_input,
            dark_mode,
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), std::time::Instant::now()));
    }

    fn persist_settings(&mut self) {
        let snapshot = lock(&self.state.settings).clone();
        if let Err(err) = save_settings(&snapshot) {
            logging::error(&err);
            *lock(&self.state.last_error) = Some(err);
        } else {
            self.show_toast("设置已保存");
        }
        self.state.bump_version();
    }

    fn handle_tray_actions(&mut self, ctx: &egui::Context) {
        let actions: Vec<TrayAction> = self
            .tray
            .as_ref()
            .map(TrayManager::poll_actions)
            .unwrap_or_default();

        for action in actions {
            match action {
                TrayAction::ShowWindow => {
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                TrayAction::NextAll => self.trigger_next_all(ctx),
                TrayAction::PrevAll => self.trigger_prev_all(ctx),
                TrayAction::TogglePause => self.toggle_pause(),
                TrayAction::SetStyle(style) => self.trigger_set_style(style, ctx),
                TrayAction::SetForceProfile(profile) => self.set_force_profile(profile),
                TrayAction::Quit => {
                    logging::info("用户从托盘退出程序");
                    self.allow_exit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

    fn toggle_pause(&mut self) {
        let paused = {
            let mut flag = lock(&self.state.is_paused);
            *flag = !*flag;
            *flag
        };
        logging::info(if paused { "手动暂停轮播" } else { "手动恢复轮播" });
        self.state.bump_version();
    }

    fn trigger_next_all(&self, ctx: &egui::Context) {
        let state = Arc::clone(&self.state);
        let ctx = ctx.clone();
        spawn_worker("next-all", move || {
            match create_backend() {
                Ok(backend) => {
                    advance_all(&state, &backend, true);
                }
                Err(err) => {
                    logging::error(&err);
                    *lock(&state.last_error) = Some(err);
                    state.bump_version();
                }
            }
            ctx.request_repaint();
        });
    }

    fn trigger_prev_all(&self, ctx: &egui::Context) {
        let state = Arc::clone(&self.state);
        let ctx = ctx.clone();
        spawn_worker("prev-all", move || {
            match create_backend() {
                Ok(backend) => {
                    restore_previous(&state, &backend);
                }
                Err(err) => {
                    logging::error(&err);
                    *lock(&state.last_error) = Some(err);
                    state.bump_version();
                }
            }
            ctx.request_repaint();
        });
    }

    fn trigger_single_monitor(&self, monitor_id: String, ctx: &egui::Context) {
        let state = Arc::clone(&self.state);
        let ctx = ctx.clone();
        spawn_worker("next-single", move || {
            match create_backend() {
                Ok(backend) => {
                    advance_single_monitor(&state, &backend, &monitor_id);
                }
                Err(err) => {
                    logging::error(&err);
                    *lock(&state.last_error) = Some(err);
                    state.bump_version();
                }
            }
            ctx.request_repaint();
        });
    }

    fn trigger_refresh_monitors(&self, ctx: &egui::Context) {
        let state = Arc::clone(&self.state);
        let ctx = ctx.clone();
        spawn_worker("refresh-monitors", move || {
            if let Ok(backend) = create_backend() {
                refresh_monitors(&state, &backend);
            }
            ctx.request_repaint();
        });
    }

    fn trigger_set_style(&mut self, style: WallpaperStyle, ctx: &egui::Context) {
        let state = Arc::clone(&self.state);
        let ctx = ctx.clone();
        spawn_worker("set-style", move || {
            match create_backend() {
                Ok(backend) => {
                    if let Err(err) = apply_style_now(&state, &backend, style) {
                        logging::error(&err);
                        *lock(&state.last_error) = Some(err);
                        state.bump_version();
                    }
                }
                Err(err) => {
                    logging::error(&err);
                    *lock(&state.last_error) = Some(err);
                    state.bump_version();
                }
            }
            ctx.request_repaint();
        });
        self.show_toast(format!("已切换显示方式: {}", style.short_name_zh()));
    }

    fn set_force_profile(&mut self, mode: Option<Profile>) {
        lock(&self.state.settings).force_mode = mode;
        self.state.clear_rotation_caches();
        self.persist_settings();
        logging::info(format!("情景模式切换为: {}", profile_label_zh(mode)));
    }
}

impl eframe::App for WallpaperApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Intercept window close button to hide to system tray instead of exiting.
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_exit {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }

        self.handle_tray_actions(ctx);
        if let Some(tray) = self.tray.as_mut() {
            tray.refresh_if_needed(&self.state);
        }

        // Update countdown every second while visible.
        ctx.request_repaint_after(Duration::from_secs(1));

        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::same(14)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.render_header(ui, ctx);
                    ui.add_space(10.0);

                    self.render_error_banner(ui);

                    self.render_monitors_card(ui, ctx);
                    ui.add_space(10.0);

                    self.render_folder_and_style_card(ui, ctx);
                    ui.add_space(10.0);

                    self.render_advanced_card(ui, ctx);
                });
            });
    }
}

impl WallpaperApp {
    fn render_header(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let paused = *lock(&self.state.is_paused);
        let fs_paused = *lock(&self.state.is_fullscreen_paused);
        let settings = lock(&self.state.settings).clone();
        let interval_secs = (settings.interval_minutes.max(1) as u64) * 60;
        let elapsed = lock(&self.state.last_change).elapsed().as_secs();
        let remaining = interval_secs.saturating_sub(elapsed);

        card_frame(ui).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.heading(RichText::new("WallpaperSlider").strong().size(20.0));
                        let (badge_text, badge_color) = if paused {
                            ("已暂停", Color32::from_rgb(217, 119, 6))
                        } else if fs_paused {
                            ("全屏暂停", Color32::from_rgb(147, 51, 234))
                        } else {
                            ("运行中", Color32::from_rgb(22, 163, 74))
                        };
                        status_pill(ui, badge_text, badge_color);

                        if settings.context_rules_enabled {
                            let profile = active_profile(&settings, chrono::Local::now());
                            status_pill(
                                ui,
                                profile_label_zh(Some(profile)),
                                Color32::from_rgb(37, 99, 235),
                            );
                        }
                    });

                    let subtitle = if paused {
                        "自动轮播已暂停，仍可手动切换".to_string()
                    } else if fs_paused {
                        "检测到全屏应用，等待退出后继续".to_string()
                    } else {
                        let mins = remaining / 60;
                        let secs = remaining % 60;
                        format!("下次切换倒计时: {mins:02}:{secs:02}")
                    };
                    ui.label(RichText::new(subtitle).size(12.5).weak());
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let theme_label = if self.dark_mode { "☀" } else { "🌙" };
                    if ui
                        .button(theme_label)
                        .on_hover_text("切换深色 / 浅色主题")
                        .clicked()
                    {
                        self.dark_mode = !self.dark_mode;
                        apply_visuals(ctx, self.dark_mode);
                        lock(&self.state.settings).dark_mode = Some(self.dark_mode);
                        self.persist_settings();
                    }

                    if ui.button(if paused { "▶ 继续" } else { "⏸ 暂停" }).clicked() {
                        self.toggle_pause();
                    }
                    if ui.button("⏭ 下一张").clicked() {
                        self.trigger_next_all(ctx);
                    }
                    if ui.button("⏮ 上一张").clicked() {
                        self.trigger_prev_all(ctx);
                    }
                });
            });

            if let Some((msg, at)) = &self.status_toast {
                if at.elapsed() < Duration::from_secs(3) {
                    ui.add_space(4.0);
                    ui.label(RichText::new(msg).size(12.0).color(Color32::from_rgb(56, 189, 248)));
                } else {
                    self.status_toast = None;
                }
            }
        });
    }

    fn render_error_banner(&mut self, ui: &mut egui::Ui) {
        let err = lock(&self.state.last_error).clone();
        if let Some(msg) = err {
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(220, 38, 38, 35))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(220, 38, 38)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("⚠ {msg}"))
                                .color(Color32::from_rgb(252, 165, 165)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("关闭").clicked() {
                                *lock(&self.state.last_error) = None;
                            }
                        });
                    });
                });
            ui.add_space(8.0);
        }
    }

    fn render_monitors_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let monitors = lock(&self.state.monitors).clone();
        let current_map = lock(&self.state.current_wallpapers).clone();
        let mut settings_dirty = false;

        card_frame(ui).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("当前壁纸与多屏管理 ({} 台显示器)", monitors.len()))
                        .strong()
                        .size(14.5),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("刷新显示器").clicked() {
                        self.trigger_refresh_monitors(ctx);
                    }
                });
            });
            ui.add_space(6.0);

            if monitors.is_empty() {
                ui.label(RichText::new("尚未检测到显示器，请点击「刷新显示器」。").weak());
                return;
            }

            for mon in &monitors {
                let current_path = current_map.get(&mon.id).cloned().unwrap_or_default();
                let display_name = if current_path.is_empty() {
                    "暂无记录（点击「下一张」开始）".to_string()
                } else {
                    file_name(&current_path)
                };

                let custom_folder = lock(&self.state.settings)
                    .monitor_folders
                    .get(&mon.id)
                    .cloned()
                    .unwrap_or_default();

                egui::Frame::NONE
                    .fill(if self.dark_mode {
                        Color32::from_rgb(38, 43, 54)
                    } else {
                        Color32::from_rgb(241, 245, 249)
                    })
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(mon.label()).strong());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("定位文件")
                                        .on_hover_text("在资源管理器中选中当前壁纸")
                                        .clicked()
                                        && !current_path.is_empty()
                                    {
                                        open_in_explorer(&current_path);
                                    }
                                    if ui.small_button("换一张").clicked() {
                                        self.trigger_single_monitor(mon.id.clone(), ctx);
                                    }
                                },
                            );
                        });

                        ui.add_space(3.0);
                        let name_label = ui.label(
                            RichText::new(format!("当前壁纸：{display_name}"))
                                .size(13.5)
                                .color(if self.dark_mode {
                                    Color32::from_rgb(125, 211, 252)
                                } else {
                                    Color32::from_rgb(3, 105, 161)
                                }),
                        );
                        if !current_path.is_empty() {
                            name_label.on_hover_text(&current_path);
                        }

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("独立目录:").size(12.0).weak());
                            let folder_text = if custom_folder.is_empty() {
                                "使用主目录 / 情景目录".to_string()
                            } else {
                                custom_folder.clone()
                            };
                            ui.add(
                                egui::Label::new(RichText::new(folder_text).size(12.0).weak())
                                    .truncate(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if !custom_folder.is_empty()
                                        && ui.small_button("清除").clicked()
                                    {
                                        lock(&self.state.settings).monitor_folders.remove(&mon.id);
                                        settings_dirty = true;
                                    }
                                    if ui.small_button("选择...").clicked() {
                                        if let Some(picked) = pick_folder() {
                                            lock(&self.state.settings)
                                                .monitor_folders
                                                .insert(mon.id.clone(), picked);
                                            settings_dirty = true;
                                        }
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(6.0);
            }
        });

        if settings_dirty {
            self.state.clear_rotation_caches();
            self.persist_settings();
        }
    }

    fn render_folder_and_style_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut settings = lock(&self.state.settings).clone();
        let mut changed = false;
        let mut cache_reset = false;
        let mut style_changed: Option<WallpaperStyle> = None;

        card_frame(ui).show(ui, |ui| {
            ui.label(RichText::new("壁纸目录与显示设置").strong().size(14.5));
            ui.add_space(6.0);

            // Main folder row
            ui.horizontal(|ui| {
                ui.label("主壁纸目录:");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut settings.folder_path)
                        .desired_width(ui.available_width() - 80.0)
                        .hint_text("例如 D:\\Wallpapers"),
                );
                if resp.lost_focus() {
                    changed = true;
                    cache_reset = true;
                }
                if ui.button("浏览...").clicked() {
                    if let Some(picked) = pick_folder() {
                        settings.folder_path = picked;
                        changed = true;
                        cache_reset = true;
                    }
                }
            });

            if ui
                .checkbox(&mut settings.include_subfolders, "扫描子文件夹")
                .changed()
            {
                changed = true;
                cache_reset = true;
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            egui::Grid::new("display_settings_grid")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    // Multi-monitor mode
                    ui.label("多屏模式:");
                    ui.horizontal(|ui| {
                        for mode in [MultiMonitorMode::Independent, MultiMonitorMode::Synchronized] {
                            if ui
                                .selectable_value(
                                    &mut settings.multi_monitor_mode,
                                    mode,
                                    mode.display_name_zh(),
                                )
                                .clicked()
                            {
                                changed = true;
                            }
                        }
                    });
                    ui.end_row();

                    // Wallpaper display style
                    ui.label("显示方式:");
                    egui::ComboBox::from_id_salt("wallpaper_style_combo")
                        .selected_text(settings.wallpaper_style.display_name_zh())
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            for style in WallpaperStyle::all() {
                                if ui
                                    .selectable_value(
                                        &mut settings.wallpaper_style,
                                        *style,
                                        style.display_name_zh(),
                                    )
                                    .clicked()
                                {
                                    style_changed = Some(*style);
                                }
                            }
                        });
                    ui.end_row();

                    // Rotation order
                    ui.label("轮播顺序:");
                    ui.horizontal(|ui| {
                        for mode in [RotationMode::Random, RotationMode::Sequential] {
                            if ui
                                .selectable_value(&mut settings.mode, mode, mode.display_name_zh())
                                .clicked()
                            {
                                changed = true;
                            }
                        }
                    });
                    ui.end_row();

                    // Interval
                    ui.label("轮播间隔:");
                    ui.horizontal(|ui| {
                        let current_label = INTERVAL_PRESETS
                            .iter()
                            .find(|(m, _)| *m == settings.interval_minutes)
                            .map(|(_, label)| (*label).to_string())
                            .unwrap_or_else(|| format!("{} 分钟", settings.interval_minutes));
                        egui::ComboBox::from_id_salt("interval_combo")
                            .selected_text(current_label)
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                for (mins, label) in INTERVAL_PRESETS {
                                    if ui
                                        .selectable_value(
                                            &mut settings.interval_minutes,
                                            *mins,
                                            *label,
                                        )
                                        .clicked()
                                    {
                                        self.custom_interval_input = mins.to_string();
                                        changed = true;
                                    }
                                }
                            });

                        ui.label("自定义(分):");
                        let custom_resp = ui.add(
                            egui::TextEdit::singleline(&mut self.custom_interval_input)
                                .desired_width(56.0),
                        );
                        if custom_resp.lost_focus() {
                            if let Ok(v) = self.custom_interval_input.trim().parse::<u32>() {
                                let clamped = v.clamp(1, 10080);
                                settings.interval_minutes = clamped;
                                self.custom_interval_input = clamped.to_string();
                                changed = true;
                            } else {
                                self.custom_interval_input = settings.interval_minutes.to_string();
                            }
                        }
                    });
                    ui.end_row();
                });

            if settings.wallpaper_style == WallpaperStyle::Span {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("提示：选择「跨区 (Span)」时，单张宽幅壁纸会自动横跨所有屏幕。")
                        .size(12.0)
                        .weak(),
                );
            }
        });

        if changed {
            *lock(&self.state.settings) = settings;
            if cache_reset {
                self.state.clear_rotation_caches();
            }
            self.persist_settings();
        }
        if let Some(style) = style_changed {
            self.trigger_set_style(style, ctx);
        }
    }

    fn render_advanced_card(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        let mut settings = lock(&self.state.settings).clone();
        let mut changed = false;
        let mut cache_reset = false;

        card_frame(ui).show(ui, |ui| {
            let toggle_text = if self.advanced_open {
                "▼ 高级选项与情景规则"
            } else {
                "▶ 高级选项与情景规则"
            };
            if ui
                .button(RichText::new(toggle_text).strong().size(13.5))
                .clicked()
            {
                self.advanced_open = !self.advanced_open;
            }

            if !self.advanced_open {
                return;
            }
            ui.add_space(6.0);

            if ui
                .checkbox(
                    &mut settings.pause_on_fullscreen,
                    "全屏应用时自动暂停（游戏 / 视频 / 演示模式）",
                )
                .changed()
            {
                changed = true;
            }

            if ui.checkbox(&mut settings.autostart, "开机自启动").changed() {
                match autostart::set_autostart(settings.autostart) {
                    Ok(()) => changed = true,
                    Err(err) => {
                        settings.autostart = !settings.autostart;
                        *lock(&self.state.last_error) = Some(err);
                    }
                }
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            if ui
                .checkbox(
                    &mut settings.context_rules_enabled,
                    "启用情景规则（工作 / 个人时段自动切换目录）",
                )
                .changed()
            {
                changed = true;
                cache_reset = true;
            }

            if settings.context_rules_enabled {
                egui::Grid::new("context_rules_grid")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("工作目录:");
                        ui.horizontal(|ui| {
                            let mut text = settings
                                .work_folder
                                .as_ref()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            if ui
                                .add(egui::TextEdit::singleline(&mut text).desired_width(280.0))
                                .lost_focus()
                            {
                                settings.work_folder =
                                    if text.trim().is_empty() { None } else { Some(PathBuf::from(text)) };
                                changed = true;
                                cache_reset = true;
                            }
                            if ui.small_button("浏览...").clicked() {
                                if let Some(p) = pick_folder() {
                                    settings.work_folder = Some(PathBuf::from(p));
                                    changed = true;
                                    cache_reset = true;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label("个人目录:");
                        ui.horizontal(|ui| {
                            let mut text = settings
                                .personal_folder
                                .as_ref()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            if ui
                                .add(egui::TextEdit::singleline(&mut text).desired_width(280.0))
                                .lost_focus()
                            {
                                settings.personal_folder =
                                    if text.trim().is_empty() { None } else { Some(PathBuf::from(text)) };
                                changed = true;
                                cache_reset = true;
                            }
                            if ui.small_button("浏览...").clicked() {
                                if let Some(p) = pick_folder() {
                                    settings.personal_folder = Some(PathBuf::from(p));
                                    changed = true;
                                    cache_reset = true;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label("工作日:");
                        ui.horizontal(|ui| {
                            for (i, label) in WEEKDAY_LABELS.iter().enumerate() {
                                if ui
                                    .selectable_label(settings.work_days[i], format!("周{label}"))
                                    .clicked()
                                {
                                    settings.work_days[i] = !settings.work_days[i];
                                    changed = true;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label("工作时段:");
                        ui.horizontal(|ui| {
                            let mut start = settings.work_start_hour as i32;
                            let mut end = settings.work_end_hour as i32;
                            if ui
                                .add(egui::DragValue::new(&mut start).range(0..=23).suffix(":00"))
                                .changed()
                            {
                                settings.work_start_hour = start as u8;
                                changed = true;
                            }
                            ui.label("至");
                            if ui
                                .add(egui::DragValue::new(&mut end).range(0..=23).suffix(":00"))
                                .changed()
                            {
                                settings.work_end_hour = end as u8;
                                changed = true;
                            }
                        });
                        ui.end_row();

                        ui.label("模式覆盖:");
                        ui.horizontal(|ui| {
                            for opt in [None, Some(Profile::Work), Some(Profile::Personal)] {
                                if ui
                                    .selectable_value(
                                        &mut settings.force_mode,
                                        opt,
                                        profile_label_zh(opt),
                                    )
                                    .clicked()
                                {
                                    changed = true;
                                    cache_reset = true;
                                }
                            }
                        });
                        ui.end_row();
                    });
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.small_button("打开日志文件").clicked() {
                    open_file(&logging::log_file_path());
                }
                ui.label(
                    RichText::new(logging::log_file_path().to_string_lossy().into_owned())
                        .size(11.0)
                        .weak(),
                );
            });
        });

        if changed {
            *lock(&self.state.settings) = settings;
            if cache_reset {
                self.state.clear_rotation_caches();
            }
            self.persist_settings();
        }
    }
}

fn card_frame(ui: &egui::Ui) -> egui::Frame {
    let dark = ui.visuals().dark_mode;
    egui::Frame::NONE
        .fill(if dark {
            Color32::from_rgb(28, 32, 41)
        } else {
            Color32::from_rgb(255, 255, 255)
        })
        .stroke(Stroke::new(
            1.0_f32,
            if dark {
                Color32::from_rgb(51, 58, 72)
            } else {
                Color32::from_rgb(226, 232, 240)
            },
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
}

fn status_pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::NONE
        .fill(Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 45))
        .stroke(Stroke::new(1.0_f32, color))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(color));
        });
}

fn apply_visuals(ctx: &egui::Context, dark: bool) {
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    if dark {
        visuals.panel_fill = Color32::from_rgb(19, 22, 29);
    } else {
        visuals.panel_fill = Color32::from_rgb(245, 247, 250);
    }
    ctx.set_visuals(visuals);
}

fn configure_fonts(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyh.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ];

    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "cjk".into(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "cjk".into());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("cjk".into());
            ctx.set_fonts(fonts);
            break;
        }
    }
}

fn pick_folder() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        rfd::FileDialog::new()
            .pick_folder()
            .map(|p| p.to_string_lossy().into_owned())
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

fn spawn_worker(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(err) = thread::Builder::new()
        .name(format!("wallpaperslider-{name}"))
        .spawn(f)
    {
        logging::error(format!("创建后台线程 {name} 失败: {err}"));
    }
}

pub fn window_icon() -> Option<egui::IconData> {
    let (rgba, width, height) = crate::tray::create_app_icon_rgba();
    Some(egui::IconData {
        rgba,
        width,
        height,
    })
}

pub fn default_window_size() -> Vec2 {
    Vec2::new(660.0, 680.0)
}
