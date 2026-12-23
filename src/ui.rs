#[cfg(target_os = "windows")]
mod win_ui {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::thread;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        COLOR_WINDOW, CreateFontW, DeleteObject, GetSysColor, GetSysColorBrush, SetBkColor,
        SetBkMode,
        SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
        FF_DONTCARE, FW_BOLD, FW_NORMAL, HBRUSH, HDC, HFONT, OPAQUE, OUT_DEFAULT_PRECIS,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    use windows::Win32::UI::Controls::{
        InitCommonControlsEx, INITCOMMONCONTROLSEX, INITCOMMONCONTROLSEX_ICC, ICC_STANDARD_CLASSES,
        ICC_WIN95_CLASSES,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, KillTimer,
        LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
        SendMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowTextW,
        ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT,
        GWLP_USERDATA, HMENU, IDC_ARROW, MSG, SW_HIDE, SW_RESTORE, SW_SHOW, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLORSTATIC, WM_DESTROY,
        WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_SETFONT, WM_TIMER, WNDCLASSEXW, WS_BORDER, WS_CAPTION,
        WS_CHILD, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
    };

    // Classic Win32 control messages & styles (stable since Win95).
    const BM_GETCHECK: u32 = 0x00F0;
    const BM_SETCHECK: u32 = 0x00F1;
    const BS_PUSHBUTTON: u32 = 0x0000;
    const BS_AUTOCHECKBOX: u32 = 0x0003;
    const BS_GROUPBOX: u32 = 0x0007;
    const CB_ADDSTRING: u32 = 0x0143;
    const CB_GETCURSEL: u32 = 0x0147;
    const CB_SETCURSEL: u32 = 0x014E;
    const CBS_DROPDOWNLIST: u32 = 0x0003;
    const CBN_SELCHANGE: u32 = 1;
    const EN_KILLFOCUS: u32 = 0x0200;
    const ES_AUTOHSCROLL: u32 = 0x0080;
    const ES_NUMBER: u32 = 0x2000;

    use crate::autostart;
    use crate::context::{active_profile, profile_label_zh, Profile};
    use crate::logging;
    use crate::scheduler::{
        advance_all, advance_single_monitor, apply_style_now, refresh_monitors, restore_previous,
        spawn_scheduler,
    };
    use crate::settings::{save_settings, MultiMonitorMode, RotationMode, WallpaperStyle};
    use crate::state::{file_name, lock, AppState};
    use crate::tray::{load_app_icon, TrayAction, WinTray, WM_APP_STATE_UPDATED, WM_TRAYICON};
    use crate::wallpaper::{create_backend, open_file, open_in_explorer};

    const MAX_MONITOR_SLOTS: usize = 4;
    const TIMER_UI_REFRESH: usize = 1;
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

    // Control IDs
    const ID_STATUS_LABEL: usize = 101;
    const ID_COUNTDOWN_LABEL: usize = 102;
    const ID_BTN_PREV: usize = 103;
    const ID_BTN_NEXT: usize = 104;
    const ID_BTN_PAUSE: usize = 105;
    const ID_BTN_REFRESH_MON: usize = 106;

    const ID_EDIT_MAIN_FOLDER: usize = 201;
    const ID_BTN_MAIN_BROWSE: usize = 202;
    const ID_CHK_RECURSIVE: usize = 203;
    const ID_COMBO_MULTI_MODE: usize = 204;
    const ID_COMBO_STYLE: usize = 205;
    const ID_COMBO_ROT_MODE: usize = 206;
    const ID_COMBO_INTERVAL: usize = 207;
    const ID_EDIT_INTERVAL_CUSTOM: usize = 208;
    const ID_CHK_FORCE_COMPOSITE: usize = 209;

    const ID_CHK_FULLSCREEN: usize = 301;
    const ID_CHK_AUTOSTART: usize = 302;
    const ID_BTN_OPEN_LOG: usize = 303;
    const ID_CHK_CONTEXT: usize = 304;
    const ID_COMBO_FORCE_PROFILE: usize = 305;
    const ID_EDIT_WORK_FOLDER: usize = 306;
    const ID_BTN_WORK_BROWSE: usize = 307;
    const ID_EDIT_PERSONAL_FOLDER: usize = 308;
    const ID_BTN_PERSONAL_BROWSE: usize = 309;

    const ID_ERROR_LABEL: usize = 401;
    const ID_SPAN_HINT: usize = 402;

    // Monitor slot ID bases (0..MAX_MONITOR_SLOTS)
    const ID_MON_TITLE_BASE: usize = 500;
    const ID_MON_WALLPAPER_BASE: usize = 510;
    const ID_MON_FOLDER_BASE: usize = 520;
    const ID_MON_BTN_NEXT_BASE: usize = 530;
    const ID_MON_BTN_LOCATE_BASE: usize = 540;
    const ID_MON_BTN_FOLDER_BASE: usize = 550;
    const ID_MON_BTN_CLEAR_BASE: usize = 560;
    const ID_MON_EMPTY_LABEL: usize = 590;

    // BST_CHECKED = 1, BST_UNCHECKED = 0
    const BST_CHECKED: usize = 1;
    const BST_UNCHECKED: usize = 0;

    #[derive(Clone, Copy)]
    struct SendHwnd(isize);

    impl SendHwnd {
        fn notify(&self) {
            if self.0 != 0 {
                let hwnd = HWND(self.0 as *mut core::ffi::c_void);
                let _ = unsafe {
                    PostMessageW(hwnd, WM_APP_STATE_UPDATED, WPARAM(0), LPARAM(0))
                };
            }
        }
    }

    struct MonitorSlotControls {
        title: HWND,
        wallpaper: HWND,
        folder: HWND,
        btn_next: HWND,
        btn_locate: HWND,
        btn_folder: HWND,
        btn_clear: HWND,
    }

    struct AppWindow {
        state: Arc<AppState>,
        hwnd: HWND,
        tray: WinTray,
        taskbar_created_msg: u32,
        font_normal: HFONT,
        font_bold: HFONT,
        font_title: HFONT,
        allow_exit: bool,
        updating_controls: bool,

        status_label: HWND,
        countdown_label: HWND,
        btn_pause: HWND,
        mon_group: HWND,
        mon_empty_label: HWND,
        mon_slots: Vec<MonitorSlotControls>,
        edit_main_folder: HWND,
        chk_recursive: HWND,
        chk_force_composite: HWND,
        combo_multi_mode: HWND,
        combo_style: HWND,
        combo_rot_mode: HWND,
        combo_interval: HWND,
        edit_interval_custom: HWND,
        span_hint: HWND,
        chk_fullscreen: HWND,
        chk_autostart: HWND,
        chk_context: HWND,
        combo_force_profile: HWND,
        edit_work_folder: HWND,
        edit_personal_folder: HWND,
        error_label: HWND,
        wallpaper_hwnds: Vec<HWND>,
    }

    pub fn run_app(state: Arc<AppState>) {
        unsafe {
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: INITCOMMONCONTROLSEX_ICC(ICC_STANDARD_CLASSES.0 | ICC_WIN95_CLASSES.0),
            };
            let _ = InitCommonControlsEx(&icc);

            let hmod = match GetModuleHandleW(PCWSTR::null()) {
                Ok(m) => m,
                Err(e) => {
                    logging::error(format!("GetModuleHandleW 失败: {e}"));
                    return;
                }
            };
            let hinst: HINSTANCE = hmod.into();
            let class_name = to_wide("WallpaperSliderMainWindow");
            let icon = load_app_icon();

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst,
                hIcon: icon,
                hIconSm: icon,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH((COLOR_WINDOW.0 as usize + 1) as *mut core::ffi::c_void),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let title = to_wide("WallpaperSlider — 多屏壁纸轮播");
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                680,
                730,
                HWND::default(),
                HMENU::default(),
                hinst,
                None,
            ) {
                Ok(h) => h,
                Err(e) => {
                    logging::error(format!("CreateWindowExW 失败: {e}"));
                    return;
                }
            };

            let dpi = GetDpiForWindow(hwnd).max(96);
            let scale = |v: i32| ((v as f32) * (dpi as f32) / 96.0).round() as i32;

            // Resize client area accurately for DPI.
            let win_w = scale(680);
            let win_h = scale(730);
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                win_w,
                win_h,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
            );

            let font_normal = make_font(scale(-13), FW_NORMAL.0 as i32);
            let font_bold = make_font(scale(-13), FW_BOLD.0 as i32);
            let font_title = make_font(scale(-18), FW_BOLD.0 as i32);

            let mut tray = WinTray::new(hwnd);
            if !tray.add(&state) {
                logging::error("Shell_NotifyIconW(NIM_ADD) 失败，托盘图标未创建");
            }

            let taskbar_created_msg = RegisterWindowMessageW(PCWSTR(to_wide("TaskbarCreated").as_ptr()));

            // Layout constants
            let pad = scale(14);
            let inner_w = win_w - scale(16) - pad * 2;
            let mut y = scale(12);

            // --- Header ---
            let app_title = create_label(hwnd, hinst, "WallpaperSlider", pad, y, scale(170), scale(26), 0, font_title);
            let _ = app_title;
            let status_label = create_label(
                hwnd,
                hinst,
                "运行中",
                pad + scale(168),
                y + scale(5),
                scale(150),
                scale(20),
                ID_STATUS_LABEL,
                font_bold,
            );

            let btn_w = scale(76);
            let btn_h = scale(28);
            let right_edge = pad + inner_w;
            let btn_pause = create_button(hwnd, hinst, "暂停", right_edge - btn_w, y, btn_w, btn_h, ID_BTN_PAUSE, font_normal);
            let _ = create_button(hwnd, hinst, "下一张", right_edge - btn_w * 2 - scale(6), y, btn_w, btn_h, ID_BTN_NEXT, font_normal);
            let _ = create_button(hwnd, hinst, "上一张", right_edge - btn_w * 3 - scale(12), y, btn_w, btn_h, ID_BTN_PREV, font_normal);

            y += scale(28);
            let countdown_label = create_label(
                hwnd,
                hinst,
                "下次切换倒计时: --:--",
                pad,
                y,
                scale(360),
                scale(18),
                ID_COUNTDOWN_LABEL,
                font_normal,
            );
            y += scale(26);

            // --- Monitor GroupBox ---
            let mon_group_h = scale(256);
            let mon_group = create_groupbox(hwnd, hinst, "当前壁纸与多屏管理", pad, y, inner_w, mon_group_h, font_bold);
            let _ = create_button(
                hwnd,
                hinst,
                "刷新显示器",
                pad + inner_w - scale(96),
                y + scale(16),
                scale(86),
                scale(24),
                ID_BTN_REFRESH_MON,
                font_normal,
            );

            let mon_empty_label = create_label(
                hwnd,
                hinst,
                "正在检测显示器...",
                pad + scale(14),
                y + scale(50),
                inner_w - scale(28),
                scale(22),
                ID_MON_EMPTY_LABEL,
                font_normal,
            );

            let mut mon_slots = Vec::with_capacity(MAX_MONITOR_SLOTS);
            let mut wallpaper_hwnds = Vec::with_capacity(MAX_MONITOR_SLOTS);
            let slot_start_y = y + scale(44);
            let slot_h = scale(52);
            for i in 0..MAX_MONITOR_SLOTS {
                let sy = slot_start_y + (i as i32) * slot_h;
                let sx = pad + scale(12);
                let sw = inner_w - scale(24);

                let title = create_label(hwnd, hinst, "", sx, sy, sw - scale(280), scale(18), ID_MON_TITLE_BASE + i, font_bold);
                let btn_clear = create_button(hwnd, hinst, "清除", sx + sw - scale(50), sy, scale(50), scale(22), ID_MON_BTN_CLEAR_BASE + i, font_normal);
                let btn_folder = create_button(hwnd, hinst, "目录...", sx + sw - scale(110), sy, scale(56), scale(22), ID_MON_BTN_FOLDER_BASE + i, font_normal);
                let btn_locate = create_button(hwnd, hinst, "定位", sx + sw - scale(166), sy, scale(52), scale(22), ID_MON_BTN_LOCATE_BASE + i, font_normal);
                let btn_next = create_button(hwnd, hinst, "换一张", sx + sw - scale(228), sy, scale(58), scale(22), ID_MON_BTN_NEXT_BASE + i, font_normal);

                let wallpaper = create_label(hwnd, hinst, "", sx, sy + scale(20), sw, scale(18), ID_MON_WALLPAPER_BASE + i, font_normal);
                let folder = create_label(hwnd, hinst, "", sx, sy + scale(36), sw, scale(16), ID_MON_FOLDER_BASE + i, font_normal);

                wallpaper_hwnds.push(wallpaper);
                mon_slots.push(MonitorSlotControls {
                    title,
                    wallpaper,
                    folder,
                    btn_next,
                    btn_locate,
                    btn_folder,
                    btn_clear,
                });
            }
            y += mon_group_h + scale(10);

            // --- Folder & Display Settings GroupBox ---
            let cfg_group_h = scale(180);
            let _ = create_groupbox(hwnd, hinst, "壁纸目录与显示设置", pad, y, inner_w, cfg_group_h, font_bold);
            let lx = pad + scale(14);
            let cy = y + scale(24);
            let _ = create_label(hwnd, hinst, "主壁纸目录:", lx, cy + scale(3), scale(82), scale(20), 0, font_normal);
            let edit_main_folder = create_edit(hwnd, hinst, lx + scale(86), cy, inner_w - scale(188), scale(24), ID_EDIT_MAIN_FOLDER, false, font_normal);
            let _ = create_button(hwnd, hinst, "浏览...", pad + inner_w - scale(82), cy, scale(68), scale(24), ID_BTN_MAIN_BROWSE, font_normal);

            let chk_recursive = create_checkbox(hwnd, hinst, "扫描子文件夹", lx + scale(86), cy + scale(28), scale(140), scale(20), ID_CHK_RECURSIVE, font_normal);
            let chk_force_composite = create_checkbox(hwnd, hinst, "第三方桌面兼容模式 (合成多屏大图)", lx + scale(236), cy + scale(28), scale(310), scale(20), ID_CHK_FORCE_COMPOSITE, font_normal);

            let row2 = cy + scale(54);
            let _ = create_label(hwnd, hinst, "多屏模式:", lx, row2 + scale(3), scale(78), scale(20), 0, font_normal);
            let combo_multi_mode = create_combobox(hwnd, hinst, lx + scale(86), row2, scale(200), scale(120), ID_COMBO_MULTI_MODE, font_normal);
            combo_add(combo_multi_mode, MultiMonitorMode::Independent.display_name_zh());
            combo_add(combo_multi_mode, MultiMonitorMode::Synchronized.display_name_zh());

            let _ = create_label(hwnd, hinst, "显示方式:", lx + scale(304), row2 + scale(3), scale(72), scale(20), 0, font_normal);
            let combo_style = create_combobox(hwnd, hinst, lx + scale(376), row2, scale(170), scale(180), ID_COMBO_STYLE, font_normal);
            for st in WallpaperStyle::all() {
                combo_add(combo_style, st.display_name_zh());
            }

            let row3 = row2 + scale(32);
            let _ = create_label(hwnd, hinst, "轮播顺序:", lx, row3 + scale(3), scale(78), scale(20), 0, font_normal);
            let combo_rot_mode = create_combobox(hwnd, hinst, lx + scale(86), row3, scale(140), scale(120), ID_COMBO_ROT_MODE, font_normal);
            combo_add(combo_rot_mode, RotationMode::Random.display_name_zh());
            combo_add(combo_rot_mode, RotationMode::Sequential.display_name_zh());

            let _ = create_label(hwnd, hinst, "轮播间隔:", lx + scale(244), row3 + scale(3), scale(68), scale(20), 0, font_normal);
            let combo_interval = create_combobox(hwnd, hinst, lx + scale(314), row3, scale(104), scale(220), ID_COMBO_INTERVAL, font_normal);
            for (_, label) in INTERVAL_PRESETS {
                combo_add(combo_interval, label);
            }
            let _ = create_label(hwnd, hinst, "自定义(分):", lx + scale(428), row3 + scale(3), scale(76), scale(20), 0, font_normal);
            let edit_interval_custom = create_edit(hwnd, hinst, lx + scale(502), row3, scale(52), scale(23), ID_EDIT_INTERVAL_CUSTOM, true, font_normal);

            let span_hint = create_label(
                hwnd,
                hinst,
                "提示：选择「跨区 (Span)」时，单张宽幅壁纸会自动横跨所有屏幕。",
                lx,
                row3 + scale(32),
                inner_w - scale(28),
                scale(18),
                ID_SPAN_HINT,
                font_normal,
            );
            y += cfg_group_h + scale(10);

            // --- Advanced & Context Rules GroupBox ---
            let adv_group_h = scale(152);
            let _ = create_groupbox(hwnd, hinst, "高级选项与情景规则", pad, y, inner_w, adv_group_h, font_bold);
            let ay = y + scale(24);
            let chk_fullscreen = create_checkbox(hwnd, hinst, "全屏应用时自动暂停（游戏/视频/演示）", lx, ay, scale(310), scale(20), ID_CHK_FULLSCREEN, font_normal);
            let chk_autostart = create_checkbox(hwnd, hinst, "开机自启动", lx + scale(322), ay, scale(120), scale(20), ID_CHK_AUTOSTART, font_normal);
            let _ = create_button(hwnd, hinst, "打开日志", pad + inner_w - scale(92), ay - scale(2), scale(78), scale(24), ID_BTN_OPEN_LOG, font_normal);

            let ay2 = ay + scale(30);
            let chk_context = create_checkbox(hwnd, hinst, "启用情景规则（工作 / 个人时段切换目录）", lx, ay2, scale(310), scale(20), ID_CHK_CONTEXT, font_normal);
            let _ = create_label(hwnd, hinst, "模式覆盖:", lx + scale(322), ay2 + scale(2), scale(66), scale(20), 0, font_normal);
            let combo_force_profile = create_combobox(hwnd, hinst, lx + scale(390), ay2 - scale(1), scale(140), scale(120), ID_COMBO_FORCE_PROFILE, font_normal);
            combo_add(combo_force_profile, "自动");
            combo_add(combo_force_profile, "强制: 工作");
            combo_add(combo_force_profile, "强制: 个人");

            let ay3 = ay2 + scale(30);
            let _ = create_label(hwnd, hinst, "工作目录:", lx, ay3 + scale(3), scale(72), scale(20), 0, font_normal);
            let edit_work_folder = create_edit(hwnd, hinst, lx + scale(76), ay3, inner_w - scale(178), scale(23), ID_EDIT_WORK_FOLDER, false, font_normal);
            let _ = create_button(hwnd, hinst, "浏览...", pad + inner_w - scale(82), ay3, scale(68), scale(23), ID_BTN_WORK_BROWSE, font_normal);

            let ay4 = ay3 + scale(30);
            let _ = create_label(hwnd, hinst, "个人目录:", lx, ay4 + scale(3), scale(72), scale(20), 0, font_normal);
            let edit_personal_folder = create_edit(hwnd, hinst, lx + scale(76), ay4, inner_w - scale(178), scale(23), ID_EDIT_PERSONAL_FOLDER, false, font_normal);
            let _ = create_button(hwnd, hinst, "浏览...", pad + inner_w - scale(82), ay4, scale(68), scale(23), ID_BTN_PERSONAL_BROWSE, font_normal);

            y += adv_group_h + scale(8);

            // --- Error Banner Label ---
            let error_label = create_label(hwnd, hinst, "", pad, y, inner_w, scale(32), ID_ERROR_LABEL, font_normal);

            let mut app = Box::new(AppWindow {
                state: Arc::clone(&state),
                hwnd,
                tray,
                taskbar_created_msg,
                font_normal,
                font_bold,
                font_title,
                allow_exit: false,
                updating_controls: false,
                status_label,
                countdown_label,
                btn_pause,
                mon_group,
                mon_empty_label,
                mon_slots,
                edit_main_folder,
                chk_recursive,
                chk_force_composite,
                combo_multi_mode,
                combo_style,
                combo_rot_mode,
                combo_interval,
                edit_interval_custom,
                span_hint,
                chk_fullscreen,
                chk_autostart,
                chk_context,
                combo_force_profile,
                edit_work_folder,
                edit_personal_folder,
                error_label,
                wallpaper_hwnds,
            });

            app.sync_controls_from_state();

            let raw_ptr = Box::into_raw(app);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);

            // Show window and start UI countdown timer (killed when hidden to tray).
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetTimer(hwnd, TIMER_UI_REFRESH, 1000, None);

            let send_hwnd = SendHwnd(hwnd.0 as isize);

            // Spawn event-driven scheduler (0% idle CPU).
            let sched_state = Arc::clone(&state);
            let on_update: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                send_hwnd.notify();
            });
            spawn_scheduler(sched_state, on_update);

            // Populate monitors and current wallpapers off the UI thread immediately.
            let init_state = Arc::clone(&state);
            spawn_worker("init-monitors", move || {
                match create_backend() {
                    Ok(backend) => {
                        refresh_monitors(&init_state, &backend);
                    }
                    Err(err) => {
                        logging::error(format!("初始化壁纸后端失败: {err}"));
                        *lock(&init_state.last_error) = Some(err);
                        init_state.bump_version();
                    }
                }
                send_hwnd.notify();
            });

            // Standard Win32 message loop — 0% CPU while idle.
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).into() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            // Clean up heap-allocated AppWindow state on exit.
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppWindow;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = Box::from_raw(ptr);
            }
        }
    }

    impl AppWindow {
        fn sync_controls_from_state(&mut self) {
            self.updating_controls = true;

            let settings = lock(&self.state.settings).clone();
            set_text(self.edit_main_folder, &settings.folder_path);
            set_checked(self.chk_recursive, settings.include_subfolders);
            set_checked(self.chk_force_composite, settings.force_composite);

            let multi_idx = match settings.multi_monitor_mode {
                MultiMonitorMode::Independent => 0,
                MultiMonitorMode::Synchronized => 1,
            };
            combo_select(self.combo_multi_mode, multi_idx);

            let style_idx = WallpaperStyle::all()
                .iter()
                .position(|s| *s == settings.wallpaper_style)
                .unwrap_or(0);
            combo_select(self.combo_style, style_idx);

            let rot_idx = match settings.mode {
                RotationMode::Random => 0,
                RotationMode::Sequential => 1,
            };
            combo_select(self.combo_rot_mode, rot_idx);

            if let Some(pos) = INTERVAL_PRESETS
                .iter()
                .position(|(m, _)| *m == settings.interval_minutes)
            {
                combo_select(self.combo_interval, pos);
            }
            set_text(self.edit_interval_custom, &settings.interval_minutes.to_string());

            unsafe {
                let _ = ShowWindow(
                    self.span_hint,
                    if settings.wallpaper_style == WallpaperStyle::Span {
                        SW_SHOW
                    } else {
                        SW_HIDE
                    },
                );
            }

            set_checked(self.chk_fullscreen, settings.pause_on_fullscreen);
            set_checked(self.chk_autostart, settings.autostart);
            set_checked(self.chk_context, settings.context_rules_enabled);

            let force_idx = match settings.force_mode {
                None => 0,
                Some(Profile::Work) => 1,
                Some(Profile::Personal) => 2,
            };
            combo_select(self.combo_force_profile, force_idx);

            set_text(
                self.edit_work_folder,
                settings
                    .work_folder
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .as_deref()
                    .unwrap_or(""),
            );
            set_text(
                self.edit_personal_folder,
                settings
                    .personal_folder
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .as_deref()
                    .unwrap_or(""),
            );

            self.refresh_dynamic_views();
            self.updating_controls = false;
        }

        fn refresh_dynamic_views(&self) {
            let paused = *lock(&self.state.is_paused);
            let fs_paused = *lock(&self.state.is_fullscreen_paused);
            let settings = lock(&self.state.settings).clone();
            let monitors = lock(&self.state.monitors).clone();
            let current = lock(&self.state.current_wallpapers).clone();
            let err = lock(&self.state.last_error).clone();

            let mut status = if paused {
                "● 已暂停".to_string()
            } else if fs_paused {
                "● 全屏暂停".to_string()
            } else {
                "● 运行中".to_string()
            };
            if settings.context_rules_enabled {
                let p = active_profile(&settings, chrono::Local::now());
                status.push_str(&format!(" · {}", profile_label_zh(Some(p))));
            }
            set_text(self.status_label, &status);
            set_text(self.btn_pause, if paused { "继续" } else { "暂停" });

            let countdown = if paused {
                "自动轮播已暂停（仍可手动切换）".to_string()
            } else if fs_paused {
                "检测到全屏应用，等待退出后继续".to_string()
            } else {
                let interval_secs = (settings.interval_minutes.max(1) as u64) * 60;
                let elapsed = lock(&self.state.last_change).elapsed().as_secs();
                let remaining = interval_secs.saturating_sub(elapsed);
                format!(
                    "下次切换倒计时: {:02}:{:02}",
                    remaining / 60,
                    remaining % 60
                )
            };
            set_text(self.countdown_label, &countdown);

            set_text(
                self.mon_group,
                &format!("当前壁纸与多屏管理 ({} 台显示器)", monitors.len()),
            );

            if monitors.is_empty() {
                set_text(self.mon_empty_label, "未检测到显示器，请点击右上角「刷新显示器」或查看日志。");
                unsafe {
                    let _ = ShowWindow(self.mon_empty_label, SW_SHOW);
                }
            } else {
                unsafe {
                    let _ = ShowWindow(self.mon_empty_label, SW_HIDE);
                }
            }

            for (i, slot) in self.mon_slots.iter().enumerate() {
                if let Some(mon) = monitors.get(i) {
                    set_text(slot.title, &mon.label());
                    let cur_path = current.get(&mon.id).cloned().unwrap_or_default();
                    let cur_name = if cur_path.is_empty() {
                        "暂无记录（点击「下一张」开始）".to_string()
                    } else {
                        file_name(&cur_path)
                    };
                    set_text(slot.wallpaper, &format!("当前壁纸：{cur_name}"));

                    let custom = settings
                        .monitor_folders
                        .get(&mon.id)
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty());
                    let folder_str = match custom {
                        Some(f) => format!("独立目录：{f}"),
                        None => "独立目录：使用主目录 / 情景目录".to_string(),
                    };
                    set_text(slot.folder, &folder_str);

                    show_slot(slot, true, custom.is_some());
                } else {
                    show_slot(slot, false, false);
                }
            }

            match err {
                Some(msg) => set_text(self.error_label, &format!("⚠ {msg}")),
                None => set_text(self.error_label, ""),
            }

            self.tray.update_tooltip(&self.state);
        }

        fn show_and_focus(&self) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
                let _ = ShowWindow(self.hwnd, SW_SHOW);
                let _ = SetForegroundWindow(self.hwnd);
                let _ = SetTimer(self.hwnd, TIMER_UI_REFRESH, 1000, None);
            }
            self.refresh_dynamic_views();
        }

        fn hide_to_tray(&self) {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_UI_REFRESH);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            trim_working_set();
        }

        fn handle_tray_action(&mut self, action: TrayAction) {
            match action {
                TrayAction::ShowWindow => self.show_and_focus(),
                TrayAction::NextAll => self.trigger_next_all(),
                TrayAction::PrevAll => self.trigger_prev_all(),
                TrayAction::TogglePause => self.toggle_pause(),
                TrayAction::SetStyle(style) => self.trigger_set_style(style),
                TrayAction::SetForceProfile(profile) => {
                    lock(&self.state.settings).force_mode = profile;
                    self.state.clear_rotation_caches();
                    self.persist_settings();
                    self.sync_controls_from_state();
                }
                TrayAction::Quit => {
                    logging::info("用户从托盘退出程序");
                    self.allow_exit = true;
                    self.tray.remove();
                    unsafe {
                        let _ = DestroyWindow(self.hwnd);
                    }
                }
            }
        }

        fn toggle_pause(&self) {
            let paused = {
                let mut flag = lock(&self.state.is_paused);
                *flag = !*flag;
                *flag
            };
            logging::info(if paused { "手动暂停轮播" } else { "手动恢复轮播" });
            self.state.bump_version();
            self.state.notify_scheduler();
            self.refresh_dynamic_views();
        }

        fn persist_settings(&self) {
            let snapshot = lock(&self.state.settings).clone();
            if let Err(err) = save_settings(&snapshot) {
                logging::error(&err);
                *lock(&self.state.last_error) = Some(err);
            }
            self.state.bump_version();
            self.state.notify_scheduler();
        }

        fn send_hwnd(&self) -> SendHwnd {
            SendHwnd(self.hwnd.0 as isize)
        }

        fn trigger_next_all(&self) {
            let state = Arc::clone(&self.state);
            let notify = self.send_hwnd();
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
                notify.notify();
            });
        }

        fn trigger_prev_all(&self) {
            let state = Arc::clone(&self.state);
            let notify = self.send_hwnd();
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
                notify.notify();
            });
        }

        fn trigger_single_monitor(&self, monitor_id: String) {
            let state = Arc::clone(&self.state);
            let notify = self.send_hwnd();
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
                notify.notify();
            });
        }

        fn trigger_refresh_monitors(&self) {
            let state = Arc::clone(&self.state);
            let notify = self.send_hwnd();
            spawn_worker("refresh-monitors", move || {
                match create_backend() {
                    Ok(backend) => {
                        refresh_monitors(&state, &backend);
                    }
                    Err(err) => {
                        logging::error(&err);
                        *lock(&state.last_error) = Some(err);
                        state.bump_version();
                    }
                }
                notify.notify();
            });
        }

        fn trigger_set_style(&self, style: WallpaperStyle) {
            let state = Arc::clone(&self.state);
            let notify = self.send_hwnd();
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
                notify.notify();
            });
        }

        fn handle_command(&mut self, id: usize, notif: u32) {
            if self.updating_controls {
                return;
            }

            match id {
                ID_BTN_PREV => self.trigger_prev_all(),
                ID_BTN_NEXT => self.trigger_next_all(),
                ID_BTN_PAUSE => self.toggle_pause(),
                ID_BTN_REFRESH_MON => self.trigger_refresh_monitors(),
                ID_BTN_MAIN_BROWSE => {
                    if let Some(p) = pick_folder() {
                        lock(&self.state.settings).folder_path = p;
                        self.state.clear_rotation_caches();
                        self.persist_settings();
                        self.sync_controls_from_state();
                    }
                }
                ID_EDIT_MAIN_FOLDER if notif == EN_KILLFOCUS => {
                    let text = get_text(self.edit_main_folder);
                    let changed = {
                        let mut s = lock(&self.state.settings);
                        if s.folder_path != text {
                            s.folder_path = text;
                            true
                        } else {
                            false
                        }
                    };
                    if changed {
                        self.state.clear_rotation_caches();
                        self.persist_settings();
                    }
                }
                ID_CHK_RECURSIVE => {
                    lock(&self.state.settings).include_subfolders = is_checked(self.chk_recursive);
                    self.state.clear_rotation_caches();
                    self.persist_settings();
                }
                ID_CHK_FORCE_COMPOSITE => {
                    let enabled = is_checked(self.chk_force_composite);
                    let current_style = {
                        let mut s = lock(&self.state.settings);
                        s.force_composite = enabled;
                        s.wallpaper_style
                    };
                    self.persist_settings();
                    if enabled && !lock(&self.state.current_wallpapers).is_empty() {
                        self.trigger_set_style(current_style);
                    }
                }
                ID_COMBO_MULTI_MODE if notif == CBN_SELCHANGE => {
                    let idx = combo_get_sel(self.combo_multi_mode);
                    lock(&self.state.settings).multi_monitor_mode = if idx == 1 {
                        MultiMonitorMode::Synchronized
                    } else {
                        MultiMonitorMode::Independent
                    };
                    self.persist_settings();
                }
                ID_COMBO_STYLE if notif == CBN_SELCHANGE => {
                    let idx = combo_get_sel(self.combo_style);
                    if let Some(&style) = WallpaperStyle::all().get(idx) {
                        self.trigger_set_style(style);
                        unsafe {
                            let _ = ShowWindow(
                                self.span_hint,
                                if style == WallpaperStyle::Span {
                                    SW_SHOW
                                } else {
                                    SW_HIDE
                                },
                            );
                        }
                    }
                }
                ID_COMBO_ROT_MODE if notif == CBN_SELCHANGE => {
                    let idx = combo_get_sel(self.combo_rot_mode);
                    lock(&self.state.settings).mode = if idx == 1 {
                        RotationMode::Sequential
                    } else {
                        RotationMode::Random
                    };
                    self.persist_settings();
                }
                ID_COMBO_INTERVAL if notif == CBN_SELCHANGE => {
                    let idx = combo_get_sel(self.combo_interval);
                    if let Some(&(mins, _)) = INTERVAL_PRESETS.get(idx) {
                        lock(&self.state.settings).interval_minutes = mins;
                        self.persist_settings();
                        self.sync_controls_from_state();
                    }
                }
                ID_EDIT_INTERVAL_CUSTOM if notif == EN_KILLFOCUS => {
                    let raw = get_text(self.edit_interval_custom);
                    if let Ok(v) = raw.trim().parse::<u32>() {
                        let clamped = v.clamp(1, 10080);
                        lock(&self.state.settings).interval_minutes = clamped;
                        self.persist_settings();
                    }
                    self.sync_controls_from_state();
                }
                ID_CHK_FULLSCREEN => {
                    lock(&self.state.settings).pause_on_fullscreen = is_checked(self.chk_fullscreen);
                    self.persist_settings();
                }
                ID_CHK_AUTOSTART => {
                    let want = is_checked(self.chk_autostart);
                    match autostart::set_autostart(want) {
                        Ok(()) => {
                            lock(&self.state.settings).autostart = want;
                            self.persist_settings();
                        }
                        Err(err) => {
                            *lock(&self.state.last_error) = Some(err);
                            self.sync_controls_from_state();
                        }
                    }
                }
                ID_BTN_OPEN_LOG => {
                    open_file(&logging::log_file_path());
                }
                ID_CHK_CONTEXT => {
                    lock(&self.state.settings).context_rules_enabled = is_checked(self.chk_context);
                    self.state.clear_rotation_caches();
                    self.persist_settings();
                    self.refresh_dynamic_views();
                }
                ID_COMBO_FORCE_PROFILE if notif == CBN_SELCHANGE => {
                    let idx = combo_get_sel(self.combo_force_profile);
                    lock(&self.state.settings).force_mode = match idx {
                        1 => Some(Profile::Work),
                        2 => Some(Profile::Personal),
                        _ => None,
                    };
                    self.state.clear_rotation_caches();
                    self.persist_settings();
                    self.refresh_dynamic_views();
                }
                ID_BTN_WORK_BROWSE => {
                    if let Some(p) = pick_folder() {
                        lock(&self.state.settings).work_folder = Some(PathBuf::from(p));
                        self.state.clear_rotation_caches();
                        self.persist_settings();
                        self.sync_controls_from_state();
                    }
                }
                ID_EDIT_WORK_FOLDER if notif == EN_KILLFOCUS => {
                    let t = get_text(self.edit_work_folder);
                    lock(&self.state.settings).work_folder =
                        if t.trim().is_empty() { None } else { Some(PathBuf::from(t)) };
                    self.state.clear_rotation_caches();
                    self.persist_settings();
                }
                ID_BTN_PERSONAL_BROWSE => {
                    if let Some(p) = pick_folder() {
                        lock(&self.state.settings).personal_folder = Some(PathBuf::from(p));
                        self.state.clear_rotation_caches();
                        self.persist_settings();
                        self.sync_controls_from_state();
                    }
                }
                ID_EDIT_PERSONAL_FOLDER if notif == EN_KILLFOCUS => {
                    let t = get_text(self.edit_personal_folder);
                    lock(&self.state.settings).personal_folder =
                        if t.trim().is_empty() { None } else { Some(PathBuf::from(t)) };
                    self.state.clear_rotation_caches();
                    self.persist_settings();
                }
                other if (ID_MON_BTN_NEXT_BASE..ID_MON_BTN_NEXT_BASE + MAX_MONITOR_SLOTS).contains(&other) => {
                    let idx = other - ID_MON_BTN_NEXT_BASE;
                    if let Some(mon) = lock(&self.state.monitors).get(idx).cloned() {
                        self.trigger_single_monitor(mon.id);
                    }
                }
                other if (ID_MON_BTN_LOCATE_BASE..ID_MON_BTN_LOCATE_BASE + MAX_MONITOR_SLOTS).contains(&other) => {
                    let idx = other - ID_MON_BTN_LOCATE_BASE;
                    if let Some(mon) = lock(&self.state.monitors).get(idx).cloned() {
                        if let Some(path) = lock(&self.state.current_wallpapers).get(&mon.id).cloned() {
                            if !path.is_empty() {
                                open_in_explorer(&path);
                            }
                        }
                    }
                }
                other if (ID_MON_BTN_FOLDER_BASE..ID_MON_BTN_FOLDER_BASE + MAX_MONITOR_SLOTS).contains(&other) => {
                    let idx = other - ID_MON_BTN_FOLDER_BASE;
                    if let Some(mon) = lock(&self.state.monitors).get(idx).cloned() {
                        if let Some(p) = pick_folder() {
                            lock(&self.state.settings).monitor_folders.insert(mon.id, p);
                            self.state.clear_rotation_caches();
                            self.persist_settings();
                            self.refresh_dynamic_views();
                        }
                    }
                }
                other if (ID_MON_BTN_CLEAR_BASE..ID_MON_BTN_CLEAR_BASE + MAX_MONITOR_SLOTS).contains(&other) => {
                    let idx = other - ID_MON_BTN_CLEAR_BASE;
                    if let Some(mon) = lock(&self.state.monitors).get(idx).cloned() {
                        lock(&self.state.settings).monitor_folders.remove(&mon.id);
                        self.state.clear_rotation_caches();
                        self.persist_settings();
                        self.refresh_dynamic_views();
                    }
                }
                _ => {}
            }
        }
    }

    impl Drop for AppWindow {
        fn drop(&mut self) {
            self.tray.remove();
            unsafe {
                let _ = DeleteObject(self.font_normal);
                let _ = DeleteObject(self.font_bold);
                let _ = DeleteObject(self.font_title);
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppWindow;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let app = &mut *ptr;

        if app.taskbar_created_msg != 0 && msg == app.taskbar_created_msg {
            app.tray.add(&app.state);
            return LRESULT(0);
        }

        match msg {
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                let notif = ((wparam.0 >> 16) & 0xFFFF) as u32;
                app.handle_command(id, notif);
                LRESULT(0)
            }
            WM_TRAYICON => {
                let code = (lparam.0 & 0xFFFF) as u32;
                match code {
                    WM_LBUTTONDBLCLK => app.show_and_focus(),
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        if let Some(action) = app.tray.show_context_menu(&app.state) {
                            app.handle_tray_action(action);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_APP_STATE_UPDATED => {
                if IsWindowVisible(hwnd).as_bool() {
                    app.sync_controls_from_state();
                } else {
                    app.tray.update_tooltip(&app.state);
                    trim_working_set();
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == TIMER_UI_REFRESH && IsWindowVisible(hwnd).as_bool() {
                    app.refresh_dynamic_views();
                }
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC => {
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                let ctrl = HWND(lparam.0 as *mut core::ffi::c_void);
                SetBkMode(hdc, OPAQUE);
                SetBkColor(hdc, COLORREF(GetSysColor(COLOR_WINDOW)));
                if ctrl == app.error_label {
                    SetTextColor(hdc, COLORREF(0x0026_26DC)); // Red (BGR)
                } else if app.wallpaper_hwnds.contains(&ctrl) {
                    SetTextColor(hdc, COLORREF(0x00A1_6903)); // Deep blue (BGR)
                } else {
                    SetTextColor(hdc, COLORREF(0x0022_2222));
                }
                let brush = GetSysColorBrush(COLOR_WINDOW);
                LRESULT(brush.0 as isize)
            }
            WM_CLOSE => {
                if app.allow_exit {
                    let _ = DestroyWindow(hwnd);
                } else {
                    app.hide_to_tray();
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = KillTimer(hwnd, TIMER_UI_REFRESH);
                app.tray.remove();
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn show_slot(slot: &MonitorSlotControls, visible: bool, has_custom_folder: bool) {
        let cmd = if visible { SW_SHOW } else { SW_HIDE };
        let clear_cmd = if visible && has_custom_folder {
            SW_SHOW
        } else {
            SW_HIDE
        };
        unsafe {
            let _ = ShowWindow(slot.title, cmd);
            let _ = ShowWindow(slot.wallpaper, cmd);
            let _ = ShowWindow(slot.folder, cmd);
            let _ = ShowWindow(slot.btn_next, cmd);
            let _ = ShowWindow(slot.btn_locate, cmd);
            let _ = ShowWindow(slot.btn_folder, cmd);
            let _ = ShowWindow(slot.btn_clear, clear_cmd);
        }
    }

    fn trim_working_set() {
        let _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
    }

    fn make_font(height: i32, weight: i32) -> HFONT {
        let face = to_wide("Microsoft YaHei UI");
        unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                PCWSTR(face.as_ptr()),
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_label(
        parent: HWND,
        hinst: HINSTANCE,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        font: HFONT,
    ) -> HWND {
        create_ctrl(
            parent,
            hinst,
            "STATIC",
            text,
            WS_CHILD | WS_VISIBLE,
            WINDOW_EX_STYLE(0),
            x,
            y,
            w,
            h,
            id,
            font,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create_button(
        parent: HWND,
        hinst: HINSTANCE,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        font: HFONT,
    ) -> HWND {
        create_ctrl(
            parent,
            hinst,
            "BUTTON",
            text,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            WINDOW_EX_STYLE(0),
            x,
            y,
            w,
            h,
            id,
            font,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create_checkbox(
        parent: HWND,
        hinst: HINSTANCE,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        font: HFONT,
    ) -> HWND {
        create_ctrl(
            parent,
            hinst,
            "BUTTON",
            text,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            WINDOW_EX_STYLE(0),
            x,
            y,
            w,
            h,
            id,
            font,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create_groupbox(
        parent: HWND,
        hinst: HINSTANCE,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        font: HFONT,
    ) -> HWND {
        create_ctrl(
            parent,
            hinst,
            "BUTTON",
            text,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32),
            WINDOW_EX_STYLE(0),
            x,
            y,
            w,
            h,
            0,
            font,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create_edit(
        parent: HWND,
        hinst: HINSTANCE,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        number_only: bool,
        font: HFONT,
    ) -> HWND {
        let mut style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        if number_only {
            style |= WINDOW_STYLE(ES_NUMBER as u32);
        }
        create_ctrl(parent, hinst, "EDIT", "", style, WINDOW_EX_STYLE(0), x, y, w, h, id, font)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_combobox(
        parent: HWND,
        hinst: HINSTANCE,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        font: HFONT,
    ) -> HWND {
        let style = WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL
            | WINDOW_STYLE(CBS_DROPDOWNLIST as u32);
        create_ctrl(parent, hinst, "COMBOBOX", "", style, WINDOW_EX_STYLE(0), x, y, w, h, id, font)
    }

    #[allow(clippy::too_many_arguments)]
    fn create_ctrl(
        parent: HWND,
        hinst: HINSTANCE,
        class: &str,
        text: &str,
        style: WINDOW_STYLE,
        ex_style: WINDOW_EX_STYLE,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: usize,
        font: HFONT,
    ) -> HWND {
        let cls = to_wide(class);
        let txt = to_wide(text);
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(cls.as_ptr()),
                PCWSTR(txt.as_ptr()),
                style,
                x,
                y,
                w,
                h,
                parent,
                HMENU(id as *mut core::ffi::c_void),
                hinst,
                None,
            )
        }
        .unwrap_or_default();
        if !hwnd.0.is_null() {
            unsafe {
                let _ = SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            }
        }
        hwnd
    }

    fn set_text(hwnd: HWND, text: &str) {
        let w = to_wide(text);
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
        }
    }

    fn get_text(hwnd: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let read = GetWindowTextW(hwnd, &mut buf);
            String::from_utf16_lossy(&buf[..read as usize])
        }
    }

    fn set_checked(hwnd: HWND, checked: bool) {
        unsafe {
            let _ = SendMessageW(
                hwnd,
                BM_SETCHECK,
                WPARAM(if checked { BST_CHECKED } else { BST_UNCHECKED }),
                LPARAM(0),
            );
        }
    }

    fn is_checked(hwnd: HWND) -> bool {
        unsafe { SendMessageW(hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 as usize == BST_CHECKED }
    }

    fn combo_add(hwnd: HWND, text: &str) {
        let w = to_wide(text);
        unsafe {
            let _ = SendMessageW(hwnd, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
        }
    }

    fn combo_select(hwnd: HWND, idx: usize) {
        unsafe {
            let _ = SendMessageW(hwnd, CB_SETCURSEL, WPARAM(idx), LPARAM(0));
        }
    }

    fn combo_get_sel(hwnd: HWND) -> usize {
        let r = unsafe { SendMessageW(hwnd, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
        if r < 0 { 0 } else { r as usize }
    }

    fn pick_folder() -> Option<String> {
        rfd::FileDialog::new()
            .pick_folder()
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn spawn_worker(name: &str, f: impl FnOnce() + Send + 'static) {
        if let Err(err) = thread::Builder::new()
            .name(format!("wallpaperslider-{name}"))
            .spawn(f)
        {
            logging::error(format!("创建后台线程 {name} 失败: {err}"));
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
}

#[cfg(target_os = "windows")]
pub use win_ui::run_app;

#[cfg(not(target_os = "windows"))]
pub fn run_app(_state: std::sync::Arc<crate::state::AppState>) {
    println!("WallpaperSlider native GUI is Windows-only.");
}
