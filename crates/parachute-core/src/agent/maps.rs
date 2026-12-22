//! App maps: a few hundred bytes of exact labels, menus and shortcuts per app.
//! Built-in maps ship in the binary; users can add or override them in
//! `~/.config/parachute/maps/*.json` (same format).
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct AppMap {
    pub apps: Vec<String>,
    /// "android" or "linux" when the map is for one platform only.
    #[serde(default)]
    pub platform: Option<String>,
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
    "com.google.android.documentsui",
    "firefox",
    "folio",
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

/// Maps for apps the task names by one of their names (whole words, case ignored), other than
/// `current`, for this platform; at most two. Shown before the first segment so the model knows
/// the app's first screen (or its deep link) and can keep going after opening it.
pub fn for_task(task: &str, platform: &str, current: Option<&str>) -> Vec<(String, String)> {
    let words: Vec<String> = task
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '.' && c != '-')
        .map(|w| w.trim_matches(|c| c == '.' || c == '-').to_string())
        .filter(|w| !w.is_empty())
        .collect();
    let names = |name: &str| {
        let parts: Vec<String> = name.to_lowercase().split_whitespace().map(String::from).collect();
        !parts.is_empty() && words.windows(parts.len()).any(|w| w == parts.as_slice())
    };
    let current = current.map(str::to_lowercase);
    let mut out = Vec::new();
    for m in all() {
        if m.platform.as_deref().is_some_and(|p| p != platform)
            || m.apps.iter().any(|a| Some(a.to_lowercase()) == current)
        {
            continue;
        }
        if let Some(name) = m.apps.iter().find(|a| names(a))
            && !out.iter().any(|(_, map): &(String, String)| *map == m.map)
        {
            out.push((name.clone(), m.map));
        }
        if out.len() == 2 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_maps_for_the_apps_a_task_names() {
        let names = |task, platform, current| {
            super::for_task(task, platform, current)
                .into_iter()
                .map(|(n, _)| n)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("Open the Phone app and dial 5551234", "android", None),
            ["Phone"]
        );
        assert_eq!(
            names("Open Settings and turn on Dark theme.", "android", None),
            ["Settings"]
        );
        assert_eq!(names("Open Settings", "linux", None), ["Settings"]);
        assert_eq!(names("Open Settings", "linux", None).len(), 1);
        assert!(names("Open Settings", "android", Some("com.android.settings")).is_empty());
        assert!(names("Open the Phones folder", "android", None).is_empty());
        assert_eq!(
            names("Switch to the Chromium window", "linux", None),
            ["chromium"]
        );
    }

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
