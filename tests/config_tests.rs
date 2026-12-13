//! Settings: defaults, round trip, repair of bad values.

#[path = "common/mod.rs"]
mod common;

use std::fs;

use ultra_player::config::{Paths, Settings, StartupBehavior, Theme};

#[test]
fn defaults_are_sane() {
    let settings = Settings::default();
    assert_eq!(settings.theme, Theme::Dark);
    assert!((0.0..=1.0).contains(&settings.volume));
    assert_eq!(settings.equalizer_bands().len(), 10);
    assert!(settings.remember_playback_state);
}

#[test]
fn save_and_load_round_trip() {
    let dir = common::TempDir(common::temp_dir("config"));
    let path = dir.0.join("config.json");
    let mut settings = Settings::default();
    settings.volume = 0.42;
    settings.theme = Theme::Light;
    settings.startup_behavior = StartupBehavior::RestoreQueue;
    settings.equalizer_enabled = true;
    settings.equalizer_preset = "Jazz".to_string();
    settings.equalizer_gains = vec![1.0, 2.0, 3.0, 4.0, 5.0, -1.0, -2.0, -3.0, -4.0, -5.0];
    settings.save(&path).expect("save");

    let loaded = Settings::load(&path).expect("load");
    assert_eq!(loaded.theme, Theme::Light);
    assert_eq!(loaded.startup_behavior, StartupBehavior::RestoreQueue);
    assert!((loaded.volume - 0.42).abs() < 1e-9);
    assert_eq!(loaded.equalizer_preset, "Jazz");
    assert_eq!(loaded.equalizer_bands()[5], -1.0);
}

#[test]
fn missing_file_gives_defaults() {
    let dir = common::TempDir(common::temp_dir("config-missing"));
    let settings = Settings::load(&dir.0.join("nope.json")).unwrap();
    assert_eq!(settings.theme, Theme::Dark);
}

#[test]
fn broken_file_is_kept_aside() {
    let dir = common::TempDir(common::temp_dir("config-broken"));
    let path = dir.0.join("config.json");
    fs::write(&path, b"{ not json").unwrap();
    let settings = Settings::load(&path).expect("load broken");
    assert_eq!(settings.theme, Theme::Dark);
    let backup = dir.0.join("config.json.broken");
    assert!(backup.exists());
    assert!(!path.exists());
}

#[test]
fn sanitize_repairs_bad_values() {
    let mut settings = Settings::default();
    settings.volume = 7.5;
    settings.equalizer_gains = vec![99.0, -99.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    settings.sort_order = "nonsense".to_string();
    settings.window_width = 10;
    settings.sanitize();
    assert!((0.0..=1.0).contains(&settings.volume));
    assert_eq!(settings.equalizer_gains.len(), 10);
    assert_eq!(settings.equalizer_gains[0], 12.0);
    assert_eq!(settings.equalizer_gains[1], -12.0);
    assert_eq!(settings.sort_order, "title");
    assert_eq!(settings.window_width, 640);
}

#[test]
fn paths_follow_xdg_and_are_created() {
    let dir = common::TempDir(common::temp_dir("paths"));
    std::env::set_var("XDG_CONFIG_HOME", dir.0.join("config"));
    std::env::set_var("XDG_DATA_HOME", dir.0.join("data"));
    std::env::set_var("XDG_CACHE_HOME", dir.0.join("cache"));
    let paths = Paths::resolve();
    paths.ensure().unwrap();
    assert!(paths.config_file.parent().unwrap().exists());
    assert!(paths.config_file.ends_with("ultra-player/config.json"));
    assert!(paths.artwork_dir.exists());
    assert!(paths.artwork_dir.ends_with("ultra-player/artwork"));
    assert!(paths.database.parent().unwrap().exists());
    assert_eq!(paths.database.extension().unwrap(), "db");
}
