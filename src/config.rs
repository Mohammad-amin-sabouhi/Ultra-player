//! User settings and XDG paths.
//!
//! Settings live in a small JSON file so startup does not touch the database.
//! Writes are atomic: a temporary file is renamed over the old one.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Current layout of the artwork cache. Bump it when the file name rule changes.
pub const ARTWORK_REV: u32 = 2;

/// Number of equalizer bands exposed by the UI.
pub const EQ_BANDS: usize = 10;
/// Centre frequencies of the bands, for display only.
pub const EQ_FREQUENCIES: [&str; EQ_BANDS] = [
    "32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupBehavior {
    /// Start with an empty queue.
    Nothing,
    /// Restore the saved queue and current track, paused.
    RestoreQueue,
}

/// Persistent user settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub volume: f64,
    pub muted: bool,
    pub startup_behavior: StartupBehavior,
    pub remember_playback_state: bool,
    pub equalizer_enabled: bool,
    pub equalizer_preset: String,
    /// Gain per band in dB, band 0 is the lowest frequency.
    pub equalizer_gains: Vec<f64>,
    pub sort_order: String,
    /// Layout version of the artwork cache. A mismatch clears the cache once.
    pub artwork_version: u32,
    /// GStreamer sink factory name; empty means automatic.
    pub audio_sink: String,
    pub window_width: i32,
    pub window_height: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            volume: 0.8,
            muted: false,
            startup_behavior: StartupBehavior::RestoreQueue,
            remember_playback_state: true,
            equalizer_enabled: false,
            equalizer_preset: "Flat".to_string(),
            equalizer_gains: vec![0.0; EQ_BANDS],
            sort_order: "title".to_string(),
            artwork_version: ARTWORK_REV,
            audio_sink: String::new(),
            window_width: 1000,
            window_height: 680,
        }
    }
}

impl Settings {
    /// Gains padded or cut to exactly [`EQ_BANDS`] entries and clamped to a sane range.
    pub fn equalizer_bands(&self) -> [f64; EQ_BANDS] {
        let mut out = [0.0; EQ_BANDS];
        for (i, value) in self.equalizer_gains.iter().take(EQ_BANDS).enumerate() {
            out[i] = value.clamp(-12.0, 12.0);
        }
        out
    }

    /// Keep all values inside the ranges the UI and the engine expect.
    pub fn sanitize(&mut self) {
        self.volume = if self.volume.is_finite() {
            self.volume.clamp(0.0, 1.0)
        } else {
            0.8
        };
        self.equalizer_gains = self.equalizer_bands().to_vec();
        if self.window_width < 640 {
            self.window_width = 640;
        }
        if self.window_height < 420 {
            self.window_height = 420;
        }
        if !["title", "artist", "album", "year", "duration", "added"]
            .contains(&self.sort_order.as_str())
        {
            self.sort_order = "title".to_string();
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(Error::Io(e)),
        };
        match serde_json::from_str::<Settings>(&text) {
            Ok(mut settings) => {
                settings.sanitize();
                Ok(settings)
            }
            Err(_) => {
                // A broken file must not stop the player. Keep a copy for the user.
                let mut backup = path.as_os_str().to_owned();
                backup.push(".broken");
                let _ = std::fs::rename(path, PathBuf::from(backup));
                Ok(Self::default())
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut copy = self.clone();
        copy.sanitize();
        let text = serde_json::to_string_pretty(&copy)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// All paths the application writes to, following the XDG base directory spec.
#[derive(Clone, Debug)]
pub struct Paths {
    pub config_file: PathBuf,
    pub database: PathBuf,
    pub artwork_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> Self {
        let config_home = xdg_dir("XDG_CONFIG_HOME", ".config");
        let data_home = xdg_dir("XDG_DATA_HOME", ".local/share");
        let cache_home = xdg_dir("XDG_CACHE_HOME", ".cache");
        Self {
            config_file: config_home.join("ultra-player").join("config.json"),
            database: data_home.join("ultra-player").join("library.db"),
            artwork_dir: cache_home.join("ultra-player").join("artwork"),
        }
    }

    /// Create every parent directory the application needs.
    pub fn ensure(&self) -> Result<()> {
        for dir in [
            self.config_file.parent(),
            self.database.parent(),
            Some(self.artwork_dir.as_path()),
        ]
        .into_iter()
        .flatten()
        {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

/// The user's music folder, from `user-dirs.dirs` or `~/Music`.
pub fn music_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let config = xdg_dir("XDG_CONFIG_HOME", ".config").join("user-dirs.dirs");
    if let Ok(text) = std::fs::read_to_string(&config) {
        for line in text.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix("XDG_MUSIC_DIR=") else {
                continue;
            };
            let value = rest.trim().trim_matches('"');
            if let Some(relative) = value.strip_prefix("$HOME/") {
                let path = home.join(relative);
                if path.is_dir() {
                    return Some(path);
                }
            } else if value == "$HOME" {
                return Some(home.clone());
            } else if value.starts_with('/') {
                let path = PathBuf::from(value);
                if path.is_dir() {
                    return Some(path);
                }
            }
        }
    }
    let fallback = home.join("Music");
    fallback.is_dir().then_some(fallback)
}

fn xdg_dir(variable: &str, fallback: &str) -> PathBuf {
    if let Some(value) = std::env::var_os(variable) {
        let path = PathBuf::from(value);
        if path.is_absolute() {
            return path;
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(fallback)
}
