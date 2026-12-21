//! App maps: a few hundred bytes of exact labels, menus and shortcuts per app.
//! Built-in maps ship in the binary; users can add or override them in
//! `~/.config/parachute/maps/*.json` (same format).
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct AppMap {
    pub apps: Vec<String>,
    pub map: String,
}

macro_rules! builtin {
    ($($f:literal),* $(,)?) => { &[$(include_str!(concat!("../../maps/", $f, ".json"))),*] };
}

const BUILTIN: &[&str] = builtin!(
    "Alacritty",
    "com.android.chrome",
    "com.android.settings",
    "com.google.android.apps.messaging",
    "com.google.android.deskclock",
    "com.google.android.dialer",
    "firefox",
    "gedit",
    "gnome-calculator",
    "gnome-control-center",
    "gnome-text-editor",
    "google-chrome",
    "libreoffice",
    "obsidian",
    "org.gnome.Nautilus",
    "spotify",
    "walker",
);

pub fn all() -> Vec<AppMap> {
    let mut maps: Vec<AppMap> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let dir = std::path::PathBuf::from(home).join(".config/parachute/maps");
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if let Ok(text) = std::fs::read_to_string(e.path())
                    && let Ok(m) = serde_json::from_str::<AppMap>(&text)
                {
                    maps.push(m);
                }
            }
        }
    }
    maps.extend(
        BUILTIN
            .iter()
            .filter_map(|t| serde_json::from_str::<AppMap>(t).ok()),
    );
    maps
}

/// The map for an app id (case-insensitive, user maps first).
pub fn for_app(app: &str) -> Option<String> {
    let a = app.to_lowercase();
    all()
        .into_iter()
        .find(|m| m.apps.iter().any(|x| x.to_lowercase() == a))
        .map(|m| m.map)
}

#[cfg(test)]
mod tests {
    #[test]
    fn builtin_maps_parse() {
        assert_eq!(
            super::BUILTIN.len(),
            super::all()
                .iter()
                .filter(|_| true)
                .count()
                .min(super::BUILTIN.len())
        );
        for t in super::BUILTIN {
            serde_json::from_str::<super::AppMap>(t).expect("map parses");
        }
        assert!(super::for_app("gnome-text-editor").is_some());
    }
}
