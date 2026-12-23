use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;

use crate::settings::AppSettings;
use crate::wallpaper::MonitorInfo;

pub struct AppState {
    pub settings: Mutex<AppSettings>,
    pub monitors: Mutex<Vec<MonitorInfo>>,
    /// Maps `monitor_id` -> currently displayed original wallpaper file path.
    pub current_wallpapers: Mutex<HashMap<String, String>>,
    pub is_paused: Mutex<bool>,
    pub is_fullscreen_paused: Mutex<bool>,
    /// Multi-monitor snapshots for Previous/Undo (bounded to HISTORY_LIMIT).
    pub history: Mutex<Vec<HashMap<String, String>>>,
    /// Multi-monitor snapshots popped by Previous; replayed by manual Next.
    pub redo: Mutex<Vec<HashMap<String, String>>>,
    /// Per-folder shuffle bags for no-repeat random selection.
    pub shuffle_bags: Mutex<HashMap<String, Vec<String>>>,
    /// Per-folder cursor for sequential selection.
    pub sequential_cursors: Mutex<HashMap<String, usize>>,
    /// Images that failed to apply in the current session.
    pub failed_images: Mutex<Vec<String>>,
    pub last_change: Mutex<Instant>,
    pub last_error: Mutex<Option<String>>,
    /// Monotonically incremented whenever visible state changes.
    pub state_version: AtomicU64,
    /// Event-driven wakeup signal for the scheduler thread (0% idle CPU).
    pub scheduler_wake: (Mutex<()>, Condvar),
}

impl AppState {
    pub fn new(settings: AppSettings) -> Self {
        Self {
            settings: Mutex::new(settings),
            monitors: Mutex::new(Vec::new()),
            current_wallpapers: Mutex::new(HashMap::new()),
            is_paused: Mutex::new(false),
            is_fullscreen_paused: Mutex::new(false),
            history: Mutex::new(Vec::new()),
            redo: Mutex::new(Vec::new()),
            shuffle_bags: Mutex::new(HashMap::new()),
            sequential_cursors: Mutex::new(HashMap::new()),
            failed_images: Mutex::new(Vec::new()),
            last_change: Mutex::new(Instant::now()),
            last_error: Mutex::new(None),
            state_version: AtomicU64::new(1),
            scheduler_wake: (Mutex::new(()), Condvar::new()),
        }
    }

    pub fn bump_version(&self) {
        self.state_version.fetch_add(1, Ordering::Relaxed);
    }

    pub fn version(&self) -> u64 {
        self.state_version.load(Ordering::Relaxed)
    }

    /// Wake the sleeping scheduler thread immediately when settings or pause state change.
    pub fn notify_scheduler(&self) {
        let (_guard, cvar) = &self.scheduler_wake;
        cvar.notify_all();
    }

    pub fn clear_rotation_caches(&self) {
        lock(&self.history).clear();
        lock(&self.redo).clear();
        lock(&self.shuffle_bags).clear();
        lock(&self.sequential_cursors).clear();
        lock(&self.failed_images).clear();
        self.bump_version();
        self.notify_scheduler();
    }
}

/// Lock a mutex, recovering its inner data even if a previous holder panicked.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Extract the display file name from a full file path.
pub fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string())
}
