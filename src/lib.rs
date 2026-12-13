//! Ultra Player: a small, fast GTK4 music player.
//!
//! The crate is split into a library and a thin binary, so the pieces can be
//! tested without a display.

pub mod config;
pub mod db;
pub mod error;
pub mod library;
pub mod model;
pub mod mpris;
pub mod player;
pub mod style;
pub mod tray;
pub mod ui;

/// Application id used for the window, the settings and the MPRIS name.
pub const APP_ID: &str = "io.github.ultraplayer.UltraPlayer";
/// Human readable application name.
pub const APP_NAME: &str = "Ultra Player";
/// Version from `Cargo.toml`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
