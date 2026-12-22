//! Parachute's settings.
//!
//! One documented file, `~/.config/parachute/config.toml`, plus `secrets.toml` (mode 0600)
//! for API keys. The Settings window, `parachute config get|set` and the user all edit the
//! same files. Environment variables still override them, and the older env file
//! (`~/.config/parachute/env`) is still read.
//!
//! - [`schema`]: every key, its type, default, valid values and environment variable.
//! - [`store`]: load, validate, edit (keeping comments) and save; the environment the
//!   files stand for.
//! - [`speech`]: the dictation tools and voices already on this computer.
//! - [`launch`]: `launch.json`, the launch overrides.
//! - [`keys`], [`mics`]: key combinations and microphones as people read them.
//! - [`theme`]: the current Omarchy theme, for a native look.

pub mod keys;
pub mod launch;
pub mod legacy;
pub mod mics;
pub mod schema;
pub mod speech;
pub mod store;
pub mod theme;

pub use schema::{KEYS, Key, Kind, SECTIONS, Section};
pub use store::{Config, Paths, Source};
pub use theme::{Rgb, Theme};

/// A value that changes whenever `config.toml` or `secrets.toml` is written. Poll it (it is
/// two `stat` calls) to reload settings live.
pub fn stamp(paths: &Paths) -> u64 {
    let mtime = |p: &std::path::Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64)
    };
    mtime(&paths.config) ^ mtime(&paths.secrets).rotate_left(1)
}
