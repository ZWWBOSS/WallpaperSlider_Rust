use rand::seq::SliceRandom;
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::compositor::compose_wallpaper;
use crate::context::active_pool;
use crate::fullscreen::is_fullscreen_active;
use crate::logging;
use crate::scanner::scan_directories;
use crate::settings::{AppSettings, MultiMonitorMode, RotationMode, WallpaperStyle};
use crate::state::{file_name, lock, AppState};
use crate::svg::resolve_wallpaper_path;
use crate::wallpaper::{create_backend, MonitorInfo, WallpaperBackend};

const HISTORY_LIMIT: usize = 50;
const MAX_ATTEMPTS: usize = 8;
const FULLSCREEN_RECHECK_SECS: u64 = 15;

fn use_composite_mode(
    settings: &AppSettings,
    backend: &dyn WallpaperBackend,
    monitor_count: usize,
) -> bool {
    monitor_count > 1 && (settings.force_composite || !backend.supports_per_monitor_native())
}

/// Refresh active monitor metadata and populate missing current wallpaper entries
/// from the OS so the UI displays current wallpaper names right after startup.
pub fn refresh_monitors(state: &AppState, backend: &dyn WallpaperBackend) -> Vec<MonitorInfo> {
    let monitors = match backend.list_monitors() {
        Ok(list) => list,
        Err(err) => {
            logging::error(format!("列出显示器失败: {err}"));
            *lock(&state.last_error) = Some(err);
            state.bump_version();
            return lock(&state.monitors).clone();
        }
    };

    let active_ids: HashSet<String> = monitors.iter().map(|m| m.id.clone()).collect();
    let mut changed = {
        let mut guard = lock(&state.monitors);
        let diff = *guard != monitors;
        *guard = monitors.clone();
        diff
    };

    {
        let mut current = lock(&state.current_wallpapers);
        let before_len = current.len();
        current.retain(|id, _| active_ids.contains(id));
        if current.len() != before_len {
            changed = true;
        }
        for monitor in &monitors {
            if !current.contains_key(&monitor.id) {
                if let Ok(path) = backend.get_wallpaper(&monitor.id) {
                    if !path.is_empty() {
                        current.insert(monitor.id.clone(), path);
                        changed = true;
                    }
                }
            }
        }
    }

    if changed {
        state.bump_version();
    }
    monitors
}

/// Apply the current wallpaper style immediately and persist settings.
pub fn apply_style_now(
    state: &AppState,
    backend: &dyn WallpaperBackend,
    style: WallpaperStyle,
) -> Result<(), String> {
    let updated = {
        let mut settings = lock(&state.settings);
        settings.wallpaper_style = style;
        settings.clone()
    };
    let _ = crate::settings::save_settings(&updated);

    let monitors = refresh_monitors(state, backend);
    let current = lock(&state.current_wallpapers).clone();

    if use_composite_mode(&updated, backend, monitors.len()) {
        if !current.is_empty() {
            let composite = compose_wallpaper(&monitors, &current, style)?;
            backend.set_composite_wallpaper(&composite)?;
        }
    } else if let Err(err) = backend.set_style(style) {
        if monitors.len() > 1 && !current.is_empty() {
            logging::error(format!("原生设置显示方式失败 ({err})，改用多屏合成模式"));
            let composite = compose_wallpaper(&monitors, &current, style)?;
            backend.set_composite_wallpaper(&composite)?;
        } else {
            return Err(err);
        }
    }

    *lock(&state.last_error) = None;
    state.bump_version();
    state.notify_scheduler();
    logging::info(format!("壁纸显示方式已切换: {}", style.display_name_zh()));
    Ok(())
}

/// Advance wallpapers for all active monitors.
/// Returns `true` when at least one monitor's wallpaper was updated.
pub fn advance_all(state: &AppState, backend: &dyn WallpaperBackend, from_manual: bool) -> bool {
    let monitors = refresh_monitors(state, backend);
    if monitors.is_empty() {
        let msg = "未检测到可用的显示器".to_string();
        logging::error(&msg);
        *lock(&state.last_error) = Some(msg);
        state.bump_version();
        return false;
    }

    let settings = lock(&state.settings).clone();

    if from_manual {
        if let Some(snapshot) = pop_valid_snapshot(state) {
            return apply_snapshot(state, backend, &monitors, &snapshot, false, true);
        }
    }

    let composite = use_composite_mode(&settings, backend, monitors.len());

    // Keep OS wallpaper style in sync before setting images in native mode.
    if !composite {
        if let Err(err) = backend.set_style(settings.wallpaper_style) {
            logging::error(format!("应用壁纸显示方式失败: {err}"));
        }
    }

    let base_pool = active_pool(&settings, chrono::Local::now());
    let prev_snapshot = lock(&state.current_wallpapers).clone();

    let use_single_wallpaper = settings.multi_monitor_mode == MultiMonitorMode::Synchronized
        || settings.wallpaper_style == WallpaperStyle::Span;

    let applied = if use_single_wallpaper {
        advance_synchronized(state, backend, &monitors, &settings, &base_pool, composite)
    } else if composite {
        advance_independent_composite(state, backend, &monitors, &settings, &base_pool)
    } else {
        advance_independent(state, backend, &monitors, &settings, &base_pool)
    };

    if let Some(new_map) = applied {
        if !prev_snapshot.is_empty() {
            push_history(state, prev_snapshot);
        }
        lock(&state.redo).clear();
        {
            let mut current = lock(&state.current_wallpapers);
            for (k, v) in new_map {
                current.insert(k, v);
            }
        }
        *lock(&state.last_error) = None;
        *lock(&state.last_change) = Instant::now();
        state.bump_version();
        state.notify_scheduler();
        true
    } else {
        *lock(&state.last_change) = Instant::now();
        state.bump_version();
        state.notify_scheduler();
        false
    }
}

/// Switch wallpaper for a single specified monitor without touching other monitors.
pub fn advance_single_monitor(
    state: &AppState,
    backend: &dyn WallpaperBackend,
    monitor_id: &str,
) -> bool {
    let monitors = refresh_monitors(state, backend);
    let Some(monitor) = monitors.iter().find(|m| m.id == monitor_id).cloned() else {
        return false;
    };

    let settings = lock(&state.settings).clone();
    let composite = use_composite_mode(&settings, backend, monitors.len());

    if !composite {
        if let Err(err) = backend.set_style(settings.wallpaper_style) {
            logging::error(format!("应用壁纸显示方式失败: {err}"));
        }
    }

    let base_pool = active_pool(&settings, chrono::Local::now());
    let folder = resolve_monitor_folder(&settings, &monitor.id, &base_pool);
    if folder.is_empty() {
        let msg = format!("显示器 {} 未配置壁纸目录", monitor.index);
        logging::error(&msg);
        *lock(&state.last_error) = Some(msg);
        state.bump_version();
        return false;
    }

    let images = scan_directories(&folder, settings.include_subfolders);
    if images.is_empty() {
        let msg = format!("目录中未找到支持的图片: {folder}");
        logging::error(&msg);
        *lock(&state.last_error) = Some(msg);
        state.bump_version();
        return false;
    }

    let prev_snapshot = lock(&state.current_wallpapers).clone();
    let other_monitor_images: HashSet<String> = prev_snapshot
        .iter()
        .filter(|(id, _)| id.as_str() != monitor_id)
        .map(|(_, path)| path.clone())
        .collect();
    let current_on_this = prev_snapshot.get(monitor_id).cloned();

    let chosen = if composite {
        apply_one_for_monitor_composite(
            state,
            backend,
            &monitors,
            &monitor,
            &folder,
            &images,
            settings.mode,
            settings.wallpaper_style,
            &prev_snapshot,
            &other_monitor_images,
            current_on_this.as_deref(),
        )
    } else {
        apply_one_for_monitor(
            state,
            backend,
            &monitor,
            &folder,
            &images,
            settings.mode,
            &other_monitor_images,
            current_on_this.as_deref(),
        )
    };

    let Some(chosen) = chosen else {
        let msg = format!("显示器 {} 应用壁纸失败 (目录: {folder})", monitor.index);
        logging::error(&msg);
        *lock(&state.last_error) = Some(msg);
        state.bump_version();
        return false;
    };

    if !prev_snapshot.is_empty() {
        push_history(state, prev_snapshot);
    }
    lock(&state.redo).clear();
    lock(&state.current_wallpapers).insert(monitor_id.to_string(), chosen.clone());
    *lock(&state.last_error) = None;
    *lock(&state.last_change) = Instant::now();
    state.bump_version();
    state.notify_scheduler();
    logging::info(format!(
        "显示器 {} 已切换壁纸: {}",
        monitor.index,
        file_name(&chosen)
    ));
    true
}

/// Restore the most recent multi-monitor wallpaper snapshot from history.
pub fn restore_previous(state: &AppState, backend: &dyn WallpaperBackend) -> bool {
    let monitors = refresh_monitors(state, backend);
    let Some(snapshot) = pop_valid_snapshot_from(&state.history) else {
        return false;
    };
    apply_snapshot(state, backend, &monitors, &snapshot, true, false)
}

fn advance_synchronized(
    state: &AppState,
    backend: &dyn WallpaperBackend,
    monitors: &[MonitorInfo],
    settings: &AppSettings,
    base_pool: &str,
    composite: bool,
) -> Option<HashMap<String, String>> {
    if base_pool.is_empty() {
        *lock(&state.last_error) = Some("请先选择壁纸目录".into());
        return None;
    }

    let images = scan_directories(base_pool, settings.include_subfolders);
    if images.is_empty() {
        let msg = format!("壁纸目录中未找到图片: {base_pool}");
        logging::error(&msg);
        *lock(&state.last_error) = Some(msg);
        return None;
    }

    let usable = usable_images(state, &images);
    let current_any = monitors
        .first()
        .and_then(|m| lock(&state.current_wallpapers).get(&m.id).cloned());
    let (target_w, target_h) = monitors
        .iter()
        .map(|m| (m.width, m.height))
        .max_by_key(|(w, h)| (*w as u64) * (*h as u64))
        .unwrap_or((1920, 1080));

    let mut tried = HashSet::new();
    for _ in 0..MAX_ATTEMPTS {
        let exclude = HashSet::new();
        let Some(candidate) = pick_next_image(
            state,
            base_pool,
            &usable,
            settings.mode,
            &exclude,
            &tried,
            current_any.as_deref(),
        ) else {
            break;
        };
        tried.insert(candidate.clone());

        let mut map = HashMap::new();
        for m in monitors {
            map.insert(m.id.clone(), candidate.clone());
        }

        if composite && settings.wallpaper_style == WallpaperStyle::Span {
            match compose_wallpaper(monitors, &map, WallpaperStyle::Span)
                .and_then(|p| backend.set_composite_wallpaper(&p))
            {
                Ok(()) => {
                    logging::info(format!("全部屏幕已跨区合成壁纸: {}", file_name(&candidate)));
                    return Some(map);
                }
                Err(err) => {
                    logging::error(format!("应用跨区合成壁纸失败 {candidate}: {err}"));
                    mark_failed(state, &candidate);
                    continue;
                }
            }
        }

        let resolved = match resolve_wallpaper_path(&candidate, target_w, target_h) {
            Ok(p) => p,
            Err(err) => {
                logging::error(format!("处理壁纸失败 {candidate}: {err}"));
                mark_failed(state, &candidate);
                continue;
            }
        };

        if let Err(err) = backend.set_wallpaper_all(&resolved) {
            logging::error(format!("应用同步壁纸失败 {candidate}: {err}"));
            mark_failed(state, &candidate);
            continue;
        }

        logging::info(format!("全部屏幕已切换壁纸: {}", file_name(&candidate)));
        return Some(map);
    }

    let msg = format!(
        "无法从 {base_pool} 应用任何壁纸 (已尝试 {} 张)",
        tried.len()
    );
    logging::error(&msg);
    *lock(&state.last_error) = Some(msg);
    None
}

fn advance_independent(
    state: &AppState,
    backend: &dyn WallpaperBackend,
    monitors: &[MonitorInfo],
    settings: &AppSettings,
    base_pool: &str,
) -> Option<HashMap<String, String>> {
    let mut picked_this_tick: HashSet<String> = HashSet::new();
    let mut applied_map: HashMap<String, String> = HashMap::new();
    let prev_map = lock(&state.current_wallpapers).clone();
    let mut last_err: Option<String> = None;

    for monitor in monitors {
        let folder = resolve_monitor_folder(settings, &monitor.id, base_pool);
        if folder.is_empty() {
            last_err = Some("请先选择壁纸目录".into());
            continue;
        }

        let images = scan_directories(&folder, settings.include_subfolders);
        if images.is_empty() {
            let msg = format!("显示器 {} 的目录中未找到图片: {folder}", monitor.index);
            logging::error(&msg);
            last_err = Some(msg);
            continue;
        }

        let current_on_this = prev_map.get(&monitor.id).map(String::as_str);
        if let Some(chosen) = apply_one_for_monitor(
            state,
            backend,
            monitor,
            &folder,
            &images,
            settings.mode,
            &picked_this_tick,
            current_on_this,
        ) {
            logging::info(format!(
                "显示器 {} 已切换壁纸: {}",
                monitor.index,
                file_name(&chosen)
            ));
            picked_this_tick.insert(chosen.clone());
            applied_map.insert(monitor.id.clone(), chosen);
        } else {
            let msg = format!("显示器 {} 无法应用目录 {folder} 中的壁纸", monitor.index);
            logging::error(&msg);
            last_err = Some(msg);
        }
    }

    if applied_map.is_empty() {
        if let Some(err) = last_err {
            *lock(&state.last_error) = Some(err);
        }
        None
    } else {
        Some(applied_map)
    }
}

/// Pick distinct wallpapers for every monitor, composite them into a single
/// virtual-desktop BMP aligned with Windows' tiled origin, and apply via SPI.
fn advance_independent_composite(
    state: &AppState,
    backend: &dyn WallpaperBackend,
    monitors: &[MonitorInfo],
    settings: &AppSettings,
    base_pool: &str,
) -> Option<HashMap<String, String>> {
    let mut picked_this_tick: HashSet<String> = HashSet::new();
    let mut assignments: HashMap<String, String> = HashMap::new();
    let prev_map = lock(&state.current_wallpapers).clone();
    let mut last_err: Option<String> = None;

    for monitor in monitors {
        let folder = resolve_monitor_folder(settings, &monitor.id, base_pool);
        if folder.is_empty() {
            last_err = Some("请先选择壁纸目录".into());
            continue;
        }

        let images = scan_directories(&folder, settings.include_subfolders);
        if images.is_empty() {
            let msg = format!("显示器 {} 的目录中未找到图片: {folder}", monitor.index);
            logging::error(&msg);
            last_err = Some(msg);
            continue;
        }

        let usable = usable_images(state, &images);
        let current_on_this = prev_map.get(&monitor.id).map(String::as_str);
        let tried = HashSet::new();
        if let Some(candidate) = pick_next_image(
            state,
            &folder,
            &usable,
            settings.mode,
            &picked_this_tick,
            &tried,
            current_on_this,
        ) {
            picked_this_tick.insert(candidate.clone());
            assignments.insert(monitor.id.clone(), candidate);
        } else {
            last_err = Some(format!("显示器 {} 没有可用的壁纸图片", monitor.index));
        }
    }

    if assignments.is_empty() {
        if let Some(err) = last_err {
            *lock(&state.last_error) = Some(err);
        }
        return None;
    }

    let composite_path = match compose_wallpaper(monitors, &assignments, settings.wallpaper_style) {
        Ok(p) => p,
        Err(err) => {
            logging::error(&err);
            *lock(&state.last_error) = Some(err);
            return None;
        }
    };

    if let Err(err) = backend.set_composite_wallpaper(&composite_path) {
        logging::error(&err);
        *lock(&state.last_error) = Some(err);
        return None;
    }

    for monitor in monitors {
        if let Some(chosen) = assignments.get(&monitor.id) {
            logging::info(format!(
                "显示器 {} (合成模式) 已切换壁纸: {}",
                monitor.index,
                file_name(chosen)
            ));
        }
    }

    Some(assignments)
}

#[allow(clippy::too_many_arguments)]
fn apply_one_for_monitor_composite(
    state: &AppState,
    backend: &dyn WallpaperBackend,
    monitors: &[MonitorInfo],
    monitor: &MonitorInfo,
    folder: &str,
    images: &[String],
    mode: RotationMode,
    style: WallpaperStyle,
    prev_snapshot: &HashMap<String, String>,
    avoid_others: &HashSet<String>,
    current_on_this: Option<&str>,
) -> Option<String> {
    let usable = usable_images(state, images);
    let mut tried: HashSet<String> = HashSet::new();

    for _ in 0..MAX_ATTEMPTS {
        let Some(candidate) = pick_next_image(
            state,
            folder,
            &usable,
            mode,
            avoid_others,
            &tried,
            current_on_this,
        ) else {
            break;
        };
        tried.insert(candidate.clone());

        let mut next_map = prev_snapshot.clone();
        next_map.insert(monitor.id.clone(), candidate.clone());

        let composite_path = match compose_wallpaper(monitors, &next_map, style) {
            Ok(p) => p,
            Err(err) => {
                logging::error(format!("合成单屏壁纸失败 ({candidate}): {err}"));
                mark_failed(state, &candidate);
                continue;
            }
        };

        if let Err(err) = backend.set_composite_wallpaper(&composite_path) {
            logging::error(format!("应用单屏合成壁纸失败 ({candidate}): {err}"));
            return None;
        }

        return Some(candidate);
    }

    None
}

#[allow(clippy::too_many_arguments)]
fn apply_one_for_monitor(
    state: &AppState,
    backend: &dyn WallpaperBackend,
    monitor: &MonitorInfo,
    folder: &str,
    images: &[String],
    mode: RotationMode,
    avoid_others: &HashSet<String>,
    current_on_this: Option<&str>,
) -> Option<String> {
    let usable = usable_images(state, images);
    let mut tried: HashSet<String> = HashSet::new();

    for _ in 0..MAX_ATTEMPTS {
        let Some(candidate) = pick_next_image(
            state,
            folder,
            &usable,
            mode,
            avoid_others,
            &tried,
            current_on_this,
        ) else {
            break;
        };
        tried.insert(candidate.clone());

        let resolved = match resolve_wallpaper_path(&candidate, monitor.width, monitor.height) {
            Ok(p) => p,
            Err(err) => {
                logging::error(format!("处理壁纸失败 {candidate}: {err}"));
                mark_failed(state, &candidate);
                continue;
            }
        };

        if let Err(err) = backend.set_wallpaper_for_monitor(&monitor.id, &resolved) {
            logging::error(format!(
                "显示器 {} 设置壁纸失败 {candidate}: {err}",
                monitor.index
            ));
            mark_failed(state, &candidate);
            continue;
        }

        return Some(candidate);
    }

    None
}

fn apply_snapshot(
    state: &AppState,
    backend: &dyn WallpaperBackend,
    monitors: &[MonitorInfo],
    snapshot: &HashMap<String, String>,
    is_undo: bool,
    keep_timer_reset: bool,
) -> bool {
    let current_before = lock(&state.current_wallpapers).clone();
    let settings = lock(&state.settings).clone();
    let composite = use_composite_mode(&settings, backend, monitors.len());

    let mut applied_any = false;
    let mut updated_map = HashMap::new();

    if composite {
        let filtered: HashMap<String, String> = snapshot
            .iter()
            .filter(|(_, p)| Path::new(p).exists())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !filtered.is_empty() {
            match compose_wallpaper(monitors, &filtered, settings.wallpaper_style)
                .and_then(|p| backend.set_composite_wallpaper(&p))
            {
                Ok(()) => {
                    applied_any = true;
                    updated_map = filtered;
                }
                Err(err) => {
                    logging::error(format!("恢复历史快照(合成模式)失败: {err}"));
                    *lock(&state.last_error) = Some(err);
                }
            }
        }
    } else {
        let monitor_map: HashMap<&str, &MonitorInfo> =
            monitors.iter().map(|m| (m.id.as_str(), m)).collect();

        for (monitor_id, path) in snapshot {
            if !Path::new(path).exists() {
                continue;
            }
            let (w, h) = monitor_map
                .get(monitor_id.as_str())
                .map(|m| (m.width, m.height))
                .unwrap_or((1920, 1080));
            let Ok(resolved) = resolve_wallpaper_path(path, w, h) else {
                continue;
            };
            if backend.set_wallpaper_for_monitor(monitor_id, &resolved).is_ok() {
                applied_any = true;
                updated_map.insert(monitor_id.clone(), path.clone());
            }
        }
    }

    if applied_any {
        if is_undo && !current_before.is_empty() {
            lock(&state.redo).push(current_before);
        } else if !is_undo && !current_before.is_empty() && keep_timer_reset {
            push_history(state, current_before);
        }
        {
            let mut current = lock(&state.current_wallpapers);
            for (k, v) in updated_map {
                current.insert(k, v);
            }
        }
        *lock(&state.last_error) = None;
        *lock(&state.last_change) = Instant::now();
        state.bump_version();
        state.notify_scheduler();
        logging::info(if is_undo {
            "已恢复上一组壁纸"
        } else {
            "已重做下一组壁纸"
        });
    }
    applied_any
}

fn resolve_monitor_folder(settings: &AppSettings, monitor_id: &str, base_pool: &str) -> String {
    settings
        .monitor_folders
        .get(monitor_id)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| base_pool.to_string())
}

fn usable_images(state: &AppState, images: &[String]) -> Vec<String> {
    let failed = lock(&state.failed_images);
    if failed.is_empty() {
        return images.to_vec();
    }
    let usable: Vec<String> = images
        .iter()
        .filter(|img| !failed.iter().any(|f| f == *img))
        .cloned()
        .collect();
    if usable.is_empty() {
        images.to_vec()
    } else {
        usable
    }
}

fn mark_failed(state: &AppState, path: &str) {
    let mut failed = lock(&state.failed_images);
    if !failed.iter().any(|f| f == path) {
        failed.push(path.to_string());
    }
}

fn pick_next_image(
    state: &AppState,
    folder: &str,
    images: &[String],
    mode: RotationMode,
    avoid_others: &HashSet<String>,
    tried: &HashSet<String>,
    current_on_this: Option<&str>,
) -> Option<String> {
    match mode {
        RotationMode::Random => pick_from_shuffle_bag(
            state,
            folder,
            images,
            avoid_others,
            tried,
            current_on_this,
        ),
        RotationMode::Sequential => {
            pick_sequential(state, folder, images, avoid_others, tried)
        }
    }
}

fn pick_from_shuffle_bag(
    state: &AppState,
    folder: &str,
    images: &[String],
    avoid_others: &HashSet<String>,
    tried: &HashSet<String>,
    current_on_this: Option<&str>,
) -> Option<String> {
    let mut bags = lock(&state.shuffle_bags);
    let bag = bags.entry(folder.to_string()).or_default();
    let image_set: HashSet<&str> = images.iter().map(String::as_str).collect();
    // Prune stale paths that no longer exist in the scanned folder.
    bag.retain(|p| image_set.contains(p.as_str()));

    for _ in 0..2 {
        if bag.is_empty() {
            let mut fresh: Vec<String> = images
                .iter()
                .filter(|p| !tried.contains(*p))
                .cloned()
                .collect();
            if fresh.len() > 1 {
                if let Some(cur) = current_on_this {
                    fresh.retain(|p| p != cur);
                }
            }
            fresh.shuffle(&mut rand::thread_rng());
            *bag = fresh;
        }

        // First look from the end of the bag for an image not already shown on another monitor.
        if let Some(pos) = bag.iter().rposition(|candidate| {
            Path::new(candidate).exists()
                && !tried.contains(candidate)
                && !avoid_others.contains(candidate)
        }) {
            return Some(bag.remove(pos));
        }
    }

    // If all remaining images in the bag are currently shown on other monitors,
    // allow picking a non-tried image from the folder that avoids other monitors first.
    if let Some(fallback) = images
        .iter()
        .find(|p| Path::new(p).exists() && !tried.contains(*p) && !avoid_others.contains(*p))
    {
        return Some(fallback.clone());
    }

    // Last resort when there are fewer unique images than monitors.
    images
        .iter()
        .find(|p| Path::new(p).exists() && !tried.contains(*p))
        .cloned()
}

fn pick_sequential(
    state: &AppState,
    folder: &str,
    images: &[String],
    avoid_others: &HashSet<String>,
    tried: &HashSet<String>,
) -> Option<String> {
    if images.is_empty() {
        return None;
    }
    let mut cursors = lock(&state.sequential_cursors);
    let cursor = cursors.entry(folder.to_string()).or_insert(0);
    let len = images.len();

    // First pass: respect avoid_others so multiple monitors get distinct images.
    for offset in 0..len {
        let idx = (*cursor + offset) % len;
        let candidate = &images[idx];
        if Path::new(candidate).exists()
            && !tried.contains(candidate)
            && !avoid_others.contains(candidate)
        {
            *cursor = (idx + 1) % len;
            return Some(candidate.clone());
        }
    }

    // Fallback when fewer images than monitors exist.
    for offset in 0..len {
        let idx = (*cursor + offset) % len;
        let candidate = &images[idx];
        if Path::new(candidate).exists() && !tried.contains(candidate) {
            *cursor = (idx + 1) % len;
            return Some(candidate.clone());
        }
    }

    None
}

fn push_history(state: &AppState, snapshot: HashMap<String, String>) {
    let mut history = lock(&state.history);
    history.push(snapshot);
    if history.len() > HISTORY_LIMIT {
        let excess = history.len() - HISTORY_LIMIT;
        history.drain(..excess);
    }
}

fn pop_valid_snapshot(state: &AppState) -> Option<HashMap<String, String>> {
    pop_valid_snapshot_from(&state.redo)
}

fn pop_valid_snapshot_from(
    stack: &std::sync::Mutex<Vec<HashMap<String, String>>>,
) -> Option<HashMap<String, String>> {
    let mut entries = lock(stack);
    while let Some(snapshot) = entries.pop() {
        if snapshot.values().any(|p| Path::new(p).exists()) {
            return Some(snapshot);
        }
    }
    None
}

/// Start the event-driven background rotation thread (~0% CPU while idle).
/// Blocks on `state.scheduler_wake` until either the exact rotation deadline
/// elapses or settings/pause state changes.
pub fn spawn_scheduler(state: Arc<AppState>, on_update: Arc<dyn Fn() + Send + Sync>) {
    let _ = thread::Builder::new()
        .name("wallpaperslider-scheduler".into())
        .spawn(move || loop {
            let wait_time = catch_unwind(AssertUnwindSafe(|| {
                scheduler_step(&state, on_update.as_ref())
            }))
            .unwrap_or_else(|_| {
                logging::error("调度器发生 panic（详见上方 PANIC 日志）");
                Some(Duration::from_secs(FULLSCREEN_RECHECK_SECS))
            });

            let (wake_lock, cvar) = &state.scheduler_wake;
            let guard = wake_lock.lock().unwrap_or_else(|p| p.into_inner());
            match wait_time {
                Some(dur) => {
                    let _guard = cvar.wait_timeout(guard, dur);
                }
                None => {
                    let _guard = cvar.wait(guard);
                }
            }
        });
}

/// Run one scheduler check and return the duration to sleep (`None` = sleep until woken).
fn scheduler_step(state: &AppState, on_update: &dyn Fn()) -> Option<Duration> {
    if *lock(&state.is_paused) {
        return None;
    }

    let settings = lock(&state.settings).clone();
    let has_any_folder = !active_pool(&settings, chrono::Local::now()).is_empty()
        || settings.monitor_folders.values().any(|v| !v.trim().is_empty());
    if !has_any_folder {
        return None;
    }

    let interval = Duration::from_secs((settings.interval_minutes.max(1) as u64) * 60);
    let elapsed = lock(&state.last_change).elapsed();
    if elapsed < interval {
        return Some(interval.saturating_sub(elapsed));
    }

    let fullscreen = settings.pause_on_fullscreen && is_fullscreen_active();
    let prev_fs = {
        let mut fs_flag = lock(&state.is_fullscreen_paused);
        let prev = *fs_flag;
        *fs_flag = fullscreen;
        prev
    };
    if prev_fs != fullscreen {
        logging::info(if fullscreen {
            "检测到全屏应用，已自动暂停轮播"
        } else {
            "全屏应用已退出，已恢复轮播"
        });
        state.bump_version();
        on_update();
    }
    if fullscreen {
        return Some(Duration::from_secs(FULLSCREEN_RECHECK_SECS));
    }

    match create_backend() {
        Ok(backend) => {
            advance_all(state, &backend, false);
            on_update();
        }
        Err(err) => {
            logging::error(format!("创建壁纸后端失败: {err}"));
            *lock(&state.last_error) = Some(err);
            *lock(&state.last_change) = Instant::now();
            state.bump_version();
            on_update();
        }
    }

    let next_interval = Duration::from_secs((lock(&state.settings).interval_minutes.max(1) as u64) * 60);
    Some(next_interval)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage};
    use std::fs;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct FakeBackend {
        monitors: Vec<MonitorInfo>,
        applied: Mutex<HashMap<String, String>>,
        all_calls: Mutex<Vec<String>>,
        composite_calls: Mutex<Vec<String>>,
        style: Mutex<WallpaperStyle>,
        native_per_monitor: bool,
    }

    impl FakeBackend {
        fn new(count: usize) -> Self {
            Self::with_native(count, true)
        }

        fn with_native(count: usize, native_per_monitor: bool) -> Self {
            let monitors = (0..count)
                .map(|i| MonitorInfo {
                    id: format!("MON-{}", i + 1),
                    index: i + 1,
                    width: 160,
                    height: 90,
                    left: (i as i32) * 160,
                    top: 0,
                    is_primary: i == 0,
                })
                .collect();
            Self {
                monitors,
                applied: Mutex::new(HashMap::new()),
                all_calls: Mutex::new(Vec::new()),
                composite_calls: Mutex::new(Vec::new()),
                style: Mutex::new(WallpaperStyle::Fill),
                native_per_monitor,
            }
        }

        fn current(&self, id: &str) -> Option<String> {
            self.applied.lock().unwrap().get(id).cloned()
        }
    }

    impl WallpaperBackend for FakeBackend {
        fn list_monitors(&self) -> Result<Vec<MonitorInfo>, String> {
            Ok(self.monitors.clone())
        }

        fn get_wallpaper(&self, monitor_id: &str) -> Result<String, String> {
            Ok(self.current(monitor_id).unwrap_or_default())
        }

        fn set_wallpaper_for_monitor(&self, monitor_id: &str, path: &str) -> Result<(), String> {
            self.applied
                .lock()
                .unwrap()
                .insert(monitor_id.to_string(), path.to_string());
            Ok(())
        }

        fn set_wallpaper_all(&self, path: &str) -> Result<(), String> {
            self.all_calls.lock().unwrap().push(path.to_string());
            let mut applied = self.applied.lock().unwrap();
            for m in &self.monitors {
                applied.insert(m.id.clone(), path.to_string());
            }
            Ok(())
        }

        fn get_style(&self) -> Result<WallpaperStyle, String> {
            Ok(*self.style.lock().unwrap())
        }

        fn set_style(&self, style: WallpaperStyle) -> Result<(), String> {
            *self.style.lock().unwrap() = style;
            Ok(())
        }

        fn supports_per_monitor_native(&self) -> bool {
            self.native_per_monitor
        }

        fn set_composite_wallpaper(&self, path: &str) -> Result<(), String> {
            self.composite_calls.lock().unwrap().push(path.to_string());
            Ok(())
        }
    }

    fn make_temp_folder(name: &str, count: usize) -> (std::path::PathBuf, Vec<String>) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ws_sched_{name}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        for i in 1..=count {
            let p = dir.join(format!("img_{i}.png"));
            let img = RgbImage::from_pixel(16, 9, Rgb([(i * 50) as u8, 100, 180]));
            img.save_with_format(&p, ImageFormat::Png).unwrap();
            files.push(p.to_string_lossy().into_owned());
        }
        (dir, files)
    }

    #[test]
    fn dual_monitor_independent_assigns_distinct_wallpapers() {
        let (dir, _files) = make_temp_folder("dual", 4);
        let settings = AppSettings {
            folder_path: dir.to_string_lossy().into_owned(),
            multi_monitor_mode: MultiMonitorMode::Independent,
            mode: RotationMode::Random,
            ..AppSettings::default()
        };
        let state = AppState::new(settings);
        let backend = FakeBackend::new(2);

        assert!(advance_all(&state, &backend, false));
        let m1 = backend.current("MON-1").unwrap();
        let m2 = backend.current("MON-2").unwrap();
        assert_ne!(m1, m2, "dual monitors must show distinct wallpapers");

        assert!(advance_all(&state, &backend, false));
        let m1_next = backend.current("MON-1").unwrap();
        let m2_next = backend.current("MON-2").unwrap();
        assert_ne!(m1_next, m2_next);
        let seen: HashSet<String> = [m1, m2, m1_next, m2_next].into_iter().collect();
        assert_eq!(seen.len(), 4, "shuffle bag should show all 4 images before repeating");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn triple_monitor_independent_assigns_three_distinct_wallpapers() {
        let (dir, _files) = make_temp_folder("triple", 3);
        let settings = AppSettings {
            folder_path: dir.to_string_lossy().into_owned(),
            multi_monitor_mode: MultiMonitorMode::Independent,
            mode: RotationMode::Sequential,
            ..AppSettings::default()
        };
        let state = AppState::new(settings);
        let backend = FakeBackend::new(3);

        assert!(advance_all(&state, &backend, false));
        let unique: HashSet<String> = [
            backend.current("MON-1").unwrap(),
            backend.current("MON-2").unwrap(),
            backend.current("MON-3").unwrap(),
        ]
        .into_iter()
        .collect();
        assert_eq!(unique.len(), 3);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn per_monitor_folder_override_is_respected() {
        let (dir_main, _) = make_temp_folder("main", 2);
        let (dir_mon2, _) = make_temp_folder("mon2", 2);
        let mut monitor_folders = HashMap::new();
        monitor_folders.insert("MON-2".into(), dir_mon2.to_string_lossy().into_owned());

        let settings = AppSettings {
            folder_path: dir_main.to_string_lossy().into_owned(),
            monitor_folders,
            multi_monitor_mode: MultiMonitorMode::Independent,
            ..AppSettings::default()
        };
        let state = AppState::new(settings);
        let backend = FakeBackend::new(2);

        assert!(advance_all(&state, &backend, false));
        let m1 = backend.current("MON-1").unwrap();
        let m2 = backend.current("MON-2").unwrap();
        assert!(m1.starts_with(dir_main.to_str().unwrap()));
        assert!(m2.starts_with(dir_mon2.to_str().unwrap()));

        let _ = fs::remove_dir_all(&dir_main);
        let _ = fs::remove_dir_all(&dir_mon2);
    }

    #[test]
    fn synchronized_and_span_modes_apply_same_wallpaper_to_all() {
        let (dir, _) = make_temp_folder("sync", 3);
        let settings = AppSettings {
            folder_path: dir.to_string_lossy().into_owned(),
            multi_monitor_mode: MultiMonitorMode::Synchronized,
            ..AppSettings::default()
        };
        let state = AppState::new(settings);
        let backend = FakeBackend::new(3);

        assert!(advance_all(&state, &backend, false));
        assert_eq!(backend.all_calls.lock().unwrap().len(), 1);
        let m1 = backend.current("MON-1").unwrap();
        assert_eq!(m1, backend.current("MON-2").unwrap());
        assert_eq!(m1, backend.current("MON-3").unwrap());

        {
            let mut s = lock(&state.settings);
            s.multi_monitor_mode = MultiMonitorMode::Independent;
            s.wallpaper_style = WallpaperStyle::Span;
        }
        assert!(advance_all(&state, &backend, false));
        assert_eq!(backend.all_calls.lock().unwrap().len(), 2);
        assert_eq!(*backend.style.lock().unwrap(), WallpaperStyle::Span);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_undo_and_redo_restore_exact_multi_monitor_snapshots() {
        let (dir, _) = make_temp_folder("history", 4);
        let settings = AppSettings {
            folder_path: dir.to_string_lossy().into_owned(),
            multi_monitor_mode: MultiMonitorMode::Independent,
            mode: RotationMode::Sequential,
            ..AppSettings::default()
        };
        let state = AppState::new(settings);
        let backend = FakeBackend::new(2);

        assert!(advance_all(&state, &backend, false));
        let first_m1 = backend.current("MON-1").unwrap();
        let first_m2 = backend.current("MON-2").unwrap();

        assert!(advance_all(&state, &backend, false));
        let second_m1 = backend.current("MON-1").unwrap();
        let second_m2 = backend.current("MON-2").unwrap();
        assert_ne!((&first_m1, &first_m2), (&second_m1, &second_m2));

        assert!(restore_previous(&state, &backend));
        assert_eq!(backend.current("MON-1").unwrap(), first_m1);
        assert_eq!(backend.current("MON-2").unwrap(), first_m2);

        assert!(advance_all(&state, &backend, true));
        assert_eq!(backend.current("MON-1").unwrap(), second_m1);
        assert_eq!(backend.current("MON-2").unwrap(), second_m2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_monitor_advance_changes_only_targeted_monitor() {
        let (dir, _) = make_temp_folder("single", 4);
        let settings = AppSettings {
            folder_path: dir.to_string_lossy().into_owned(),
            multi_monitor_mode: MultiMonitorMode::Independent,
            mode: RotationMode::Sequential,
            ..AppSettings::default()
        };
        let state = AppState::new(settings);
        let backend = FakeBackend::new(2);

        assert!(advance_all(&state, &backend, false));
        let before_m1 = backend.current("MON-1").unwrap();
        let before_m2 = backend.current("MON-2").unwrap();

        assert!(advance_single_monitor(&state, &backend, "MON-2"));
        assert_eq!(backend.current("MON-1").unwrap(), before_m1);
        let after_m2 = backend.current("MON-2").unwrap();
        assert_ne!(after_m2, before_m2);
        assert_ne!(after_m2, before_m1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn composite_mode_handles_all_operations_when_native_unavailable() {
        let (dir, _) = make_temp_folder("composite", 4);
        let settings = AppSettings {
            folder_path: dir.to_string_lossy().into_owned(),
            multi_monitor_mode: MultiMonitorMode::Independent,
            mode: RotationMode::Sequential,
            ..AppSettings::default()
        };
        let state = AppState::new(settings);
        let backend = FakeBackend::with_native(2, false);

        assert!(advance_all(&state, &backend, false));
        assert_eq!(backend.composite_calls.lock().unwrap().len(), 1);
        let first_m1 = lock(&state.current_wallpapers).get("MON-1").cloned().unwrap();
        let first_m2 = lock(&state.current_wallpapers).get("MON-2").cloned().unwrap();
        assert_ne!(first_m1, first_m2);

        // Single monitor switch keeps MON-1 unchanged and re-composites both.
        assert!(advance_single_monitor(&state, &backend, "MON-2"));
        assert_eq!(backend.composite_calls.lock().unwrap().len(), 2);
        assert_eq!(
            lock(&state.current_wallpapers).get("MON-1").cloned().unwrap(),
            first_m1
        );
        let new_m2 = lock(&state.current_wallpapers).get("MON-2").cloned().unwrap();
        assert_ne!(new_m2, first_m2);

        // Style change re-composites existing assignments.
        apply_style_now(&state, &backend, WallpaperStyle::Fit).unwrap();
        assert_eq!(backend.composite_calls.lock().unwrap().len(), 3);

        // Undo restores exact prior snapshot via composite.
        assert!(restore_previous(&state, &backend));
        assert_eq!(backend.composite_calls.lock().unwrap().len(), 4);
        assert_eq!(
            lock(&state.current_wallpapers).get("MON-2").cloned().unwrap(),
            first_m2
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
