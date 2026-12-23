use chrono::{Datelike, Timelike};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::settings::AppSettings;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Profile {
    Work,
    Personal,
}

/// Resolve the active wallpaper folder for the given time.
/// Missing profile folders fall back to `settings.folder_path`.
pub fn active_pool(settings: &AppSettings, now: chrono::DateTime<chrono::Local>) -> String {
    if !settings.context_rules_enabled {
        return settings.folder_path.clone();
    }

    let profile = active_profile(settings, now);
    match profile {
        Profile::Work => settings.work_folder.as_ref(),
        Profile::Personal => settings.personal_folder.as_ref(),
    }
    .filter(|folder| !folder.as_os_str().is_empty())
    .cloned()
    .unwrap_or_else(|| PathBuf::from(&settings.folder_path))
    .to_string_lossy()
    .into_owned()
}

pub fn active_profile(settings: &AppSettings, now: chrono::DateTime<chrono::Local>) -> Profile {
    if let Some(profile) = settings.force_mode {
        return profile;
    }
    let weekday = now.weekday().num_days_from_monday() as usize;
    let hour = now.hour() as u8;
    let start = settings.work_start_hour.min(23);
    let end = settings.work_end_hour.min(23);
    let in_hours = if start <= end {
        hour >= start && hour < end
    } else {
        hour >= start || hour < end
    };
    if settings.context_rules_enabled
        && settings.work_days.get(weekday).copied().unwrap_or(false)
        && in_hours
    {
        Profile::Work
    } else {
        Profile::Personal
    }
}

pub fn profile_label_zh(profile: Option<Profile>) -> &'static str {
    match profile {
        Some(Profile::Work) => "工作",
        Some(Profile::Personal) => "个人",
        None => "自动",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};

    fn sample_settings() -> AppSettings {
        AppSettings {
            folder_path: "default".into(),
            context_rules_enabled: true,
            work_folder: Some(PathBuf::from("work")),
            personal_folder: Some(PathBuf::from("personal")),
            ..AppSettings::default()
        }
    }

    #[test]
    fn selects_work_profile_during_work_hours() {
        // 2026-09-07 is a Monday
        let now = Local.with_ymd_and_hms(2026, 9, 7, 10, 0, 0).unwrap();
        assert_eq!(active_pool(&sample_settings(), now), "work");
        assert_eq!(active_profile(&sample_settings(), now), Profile::Work);
    }

    #[test]
    fn selects_personal_profile_outside_work_hours() {
        let now = Local.with_ymd_and_hms(2026, 9, 7, 20, 0, 0).unwrap();
        assert_eq!(active_pool(&sample_settings(), now), "personal");
        assert_eq!(active_profile(&sample_settings(), now), Profile::Personal);
    }

    #[test]
    fn force_mode_overrides_schedule() {
        let mut s = sample_settings();
        s.force_mode = Some(Profile::Personal);
        let monday_morning = Local.with_ymd_and_hms(2026, 9, 7, 10, 0, 0).unwrap();
        assert_eq!(active_pool(&s, monday_morning), "personal");
    }

    #[test]
    fn falls_back_to_main_folder_when_profile_folder_missing() {
        let mut s = sample_settings();
        s.work_folder = None;
        let monday_morning = Local.with_ymd_and_hms(2026, 9, 7, 10, 0, 0).unwrap();
        assert_eq!(active_pool(&s, monday_morning), "default");
    }

    #[test]
    fn returns_main_folder_when_context_rules_disabled() {
        let mut s = sample_settings();
        s.context_rules_enabled = false;
        let monday_morning = Local.with_ymd_and_hms(2026, 9, 7, 10, 0, 0).unwrap();
        assert_eq!(active_pool(&s, monday_morning), "default");
    }
}
