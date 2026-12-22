//! The current Omarchy theme: its palette, light or dark, name and font, so Parachute's
//! bar item, Settings window and pill look native in every theme and follow switches live.
//!
//! Omarchy keeps the active theme in `~/.local/state/omarchy/current/theme/colors.toml`
//! (4.x) or `~/.config/omarchy/current/theme/colors.toml` (3.x). The fallbacks follow
//! Omarchy's own `omarchy-theme-color` resolver (accent = color4, muted = color8, ...).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// An sRGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Parse `#rrggbb` (or `rrggbb`, or `#rgb`).
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.trim().trim_start_matches('#');
        let p = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
        match h.len() {
            6 | 8 => Some(Self(p(0)?, p(2)?, p(4)?)),
            3 => {
                let d = |i: usize| u8::from_str_radix(h.get(i..i + 1)?, 16).ok().map(|v| v * 17);
                Some(Self(d(0)?, d(1)?, d(2)?))
            }
            _ => None,
        }
    }
    /// `#rrggbb`.
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
    /// `rgba(r, g, b, a)` for CSS.
    pub fn rgba(self, alpha: f32) -> String {
        format!("rgba({}, {}, {}, {alpha:.2})", self.0, self.1, self.2)
    }
    /// Blend towards `other`: 0.0 is `self`, 1.0 is `other`.
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let m =
            |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t.clamp(0.0, 1.0)).round() as u8;
        Rgb(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }
    /// The largest difference in one channel, 0 to 255.
    pub fn distance(self, o: Rgb) -> u8 {
        self.0
            .abs_diff(o.0)
            .max(self.1.abs_diff(o.1))
            .max(self.2.abs_diff(o.2))
    }
    /// HSV saturation, 0.0 (grey) to 1.0.
    pub fn saturation(self) -> f32 {
        let (max, min) = (self.0.max(self.1).max(self.2), self.0.min(self.1).min(self.2));
        if max == 0 {
            0.0
        } else {
            f32::from(max - min) / f32::from(max)
        }
    }
    /// Turn the hue by `degrees`, keeping brightness and saturation.
    pub fn rotate_hue(self, degrees: f32) -> Rgb {
        let (r, g, b) = (
            f32::from(self.0) / 255.0,
            f32::from(self.1) / 255.0,
            f32::from(self.2) / 255.0,
        );
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let h = if d == 0.0 {
            0.0
        } else if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        let h = (h + degrees).rem_euclid(360.0);
        let s = if max == 0.0 { 0.0 } else { d / max };
        let c = max * s;
        let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
        let (r1, g1, b1) = match (h / 60.0) as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = max - c;
        let to = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        Rgb(to(r1), to(g1), to(b1))
    }
    /// Perceived brightness, 0.0 (black) to 1.0 (white).
    pub fn luma(self) -> f32 {
        (0.2126 * f32::from(self.0) + 0.7152 * f32::from(self.1) + 0.0722 * f32::from(self.2)) / 255.0
    }
}

/// The colours Parachute uses, resolved from a theme.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// The theme's name (`tokyo-night`), or `parachute` for the built-in look.
    pub name: String,
    pub dark: bool,
    pub background: Rgb,
    pub foreground: Rgb,
    pub accent: Rgb,
    /// Dimmed text.
    pub muted: Rgb,
    pub selection: Rgb,
    pub red: Rgb,
    pub green: Rgb,
    pub yellow: Rgb,
    pub blue: Rgb,
    pub magenta: Rgb,
    pub cyan: Rgb,
    pub orange: Rgb,
    /// The desktop's font family, when Omarchy tells us.
    pub font: Option<String>,
    /// True when the colours come from an Omarchy theme, false for the built-in look.
    pub from_omarchy: bool,
}

impl Theme {
    /// Parachute's own look, used off Omarchy or when `look.follow_theme` is off.
    pub fn builtin(dark: bool) -> Self {
        let c = |s: &str| Rgb::parse(s).unwrap_or(Rgb(128, 128, 128));
        if dark {
            Self {
                name: "parachute".into(),
                dark: true,
                background: c("#16161e"),
                foreground: c("#e6e6f0"),
                accent: c("#8e7bff"),
                muted: c("#7c8199"),
                selection: c("#2b2e42"),
                red: c("#ff6b7a"),
                green: c("#5fd38d"),
                yellow: c("#f2b84b"),
                blue: c("#6fb1ff"),
                magenta: c("#ff79b0"),
                cyan: c("#53d6f0"),
                orange: c("#ffb86b"),
                font: None,
                from_omarchy: false,
            }
        } else {
            Self {
                name: "parachute".into(),
                dark: false,
                background: c("#f6f6fa"),
                foreground: c("#1c1d26"),
                accent: c("#5b46e0"),
                muted: c("#7a7d90"),
                selection: c("#dcdff2"),
                red: c("#d23c50"),
                green: c("#1f9d63"),
                yellow: c("#b98300"),
                blue: c("#2f7bd6"),
                magenta: c("#d6408a"),
                cyan: c("#0e9bb8"),
                orange: c("#d9822b"),
                font: None,
                from_omarchy: false,
            }
        }
    }

    /// Resolve a theme from the text of a `colors.toml`.
    pub fn from_colors_toml(text: &str, name: &str, light_marker: bool) -> Self {
        let raw = parse_colors(text);
        let get = |names: &[&str]| names.iter().find_map(|n| raw.get(*n).and_then(|v| Rgb::parse(v)));
        let background = get(&["background", "bg", "color0"]).unwrap_or(Rgb(0x14, 0x15, 0x1c));
        let foreground = get(&["foreground", "fg", "color7"]).unwrap_or(Rgb(0xec, 0xee, 0xf6));
        let mode = raw
            .get("mode")
            .or_else(|| raw.get("theme_type"))
            .map(String::as_str);
        let dark = match mode {
            Some("light") => false,
            Some("dark") => true,
            _ if light_marker => false,
            _ => background.luma() < 0.5,
        };
        let base = Self::builtin(dark);
        let blue = get(&["blue", "color4"]).unwrap_or(base.blue);
        Self {
            name: name.to_string(),
            dark,
            background,
            foreground,
            accent: get(&["accent"]).unwrap_or(blue),
            muted: get(&["muted", "color8", "dark_foreground"]).unwrap_or(foreground.mix(background, 0.45)),
            selection: get(&["selection", "selection_background"])
                .unwrap_or(background.mix(foreground, 0.18)),
            red: get(&["red", "color1"]).unwrap_or(base.red),
            green: get(&["green", "color2"]).unwrap_or(base.green),
            yellow: get(&["yellow", "color3"]).unwrap_or(base.yellow),
            blue,
            magenta: get(&["magenta", "purple", "color5"]).unwrap_or(base.magenta),
            cyan: get(&["cyan", "color6"]).unwrap_or(base.cyan),
            orange: get(&["orange"]).unwrap_or_else(|| {
                get(&["yellow", "color3"])
                    .unwrap_or(base.yellow)
                    .mix(get(&["red", "color1"]).unwrap_or(base.red), 0.45)
            }),
            font: None,
            from_omarchy: true,
        }
    }

    /// The current Omarchy theme, or `None` off Omarchy.
    pub fn omarchy() -> Option<Self> {
        // PARACHUTE_THEME_DIR names a theme directory (one holding colors.toml) to use
        // instead of the active theme: for previews and screenshots without switching.
        if let Some(dir) = std::env::var_os("PARACHUTE_THEME_DIR").filter(|d| !d.is_empty()) {
            let dir = PathBuf::from(dir);
            let text = std::fs::read_to_string(dir.join("colors.toml")).ok()?;
            let name = dir
                .file_name()
                .map_or("theme".into(), |n| n.to_string_lossy().to_string());
            let mut t = Self::from_colors_toml(&text, &name, dir.join("light.mode").exists());
            t.font = omarchy_font();
            return Some(t);
        }
        let dir = current_dir()?;
        let text = std::fs::read_to_string(dir.join("theme/colors.toml")).ok()?;
        let name = std::fs::read_to_string(dir.join("theme.name"))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "omarchy".into());
        let mut t = Self::from_colors_toml(&text, &name, dir.join("theme/light.mode").exists());
        t.font = omarchy_font();
        Some(t)
    }

    /// The theme to draw with: the Omarchy theme when `follow` is on and there is one, else
    /// the built-in look.
    pub fn current(follow: bool) -> Self {
        follow
            .then(Self::omarchy)
            .flatten()
            .unwrap_or_else(|| Self::builtin(true))
    }

    /// The four colours of Parachute's smoky gradient ("Drift"), by the design tokens:
    /// accent, magenta, cyan, blue. A colour too close to an earlier one, or too grey, is
    /// replaced by the next spare theme colour (orange first: one warm spark among cool
    /// smoke); when those run out, by the accent with its hue turned.
    pub fn smoke(&self) -> [Rgb; 4] {
        if !self.from_omarchy {
            return self.dusk();
        }
        let mut out = vec![self.accent];
        let mut spares = vec![self.orange, self.green, self.yellow, self.red].into_iter();
        for wanted in [self.magenta, self.cyan, self.blue] {
            let fits =
                |c: Rgb, have: &[Rgb]| c.saturation() >= 0.12 && have.iter().all(|h| h.distance(c) > 24);
            let mut pick = Some(wanted).filter(|c| fits(*c, &out));
            while pick.is_none() {
                match spares.next() {
                    Some(c) => pick = Some(c).filter(|c| fits(*c, &out)),
                    None => break,
                }
            }
            let turned = [40.0, -40.0, 80.0][(out.len() - 1).min(2)];
            out.push(pick.unwrap_or_else(|| self.accent.rotate_hue(turned)));
        }
        [out[0], out[1], out[2], out[3]]
    }

    /// "Dusk", Parachute's own smoke: violet, rose, aqua, peach.
    fn dusk(&self) -> [Rgb; 4] {
        let c = |s: &str| Rgb::parse(s).unwrap_or(self.accent);
        if self.dark {
            [c("#8e7bff"), c("#ff79b0"), c("#53d6f0"), c("#ffb86b")]
        } else {
            [c("#5b46e0"), c("#d6408a"), c("#0e9bb8"), c("#d9822b")]
        }
    }
}

/// The directory holding the active theme (`.../omarchy/current`), when there is one.
pub fn current_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let state = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".local/state"), PathBuf::from);
    [
        state.join("omarchy/current"),
        home.join(".config/omarchy/current"),
    ]
    .into_iter()
    .find(|d| d.join("theme/colors.toml").is_file())
}

/// A value that changes when the user switches theme: poll it to follow switches live.
pub fn stamp() -> u64 {
    let Some(dir) = current_dir() else { return 0 };
    let mtime = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64)
    };
    mtime(&dir.join("theme.name"))
        ^ mtime(&dir.join("theme.generation"))
        ^ mtime(&dir.join("theme/colors.toml"))
}

/// The font Omarchy is set to (`omarchy-font-current`), when the command exists.
fn omarchy_font() -> Option<String> {
    let out = std::process::Command::new("omarchy-font-current").output().ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !name.is_empty()).then_some(name)
}

/// `key = "value"` lines of a `colors.toml`, as Omarchy's own parser reads them.
fn parse_colors(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim().trim_matches(['"', '\'']);
        if k.is_empty() || k.starts_with('#') {
            continue;
        }
        let v = v.trim();
        let v = match v.chars().next() {
            Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or(""),
            _ => v.split('#').next().unwrap_or("").trim(),
        };
        out.insert(k.to_string(), v.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRACULA: &str = "accent = \"#bd93f9\"\nselection = \"#44475a\"\n\nbackground = \"#282a36\"\nforeground = \"#f8f8f2\"\ncolor1 = \"#ff5555\"\ncolor4 = \"#bd93f9\"\ncolor5 = \"#ff79c6\"\ncolor6 = \"#8be9fd\"\ncolor8 = \"#6272a4\"\n";

    #[test]
    fn resolves_like_omarchy() {
        let t = Theme::from_colors_toml(DRACULA, "dracula", false);
        assert!(t.dark);
        assert_eq!(t.accent.hex(), "#bd93f9");
        assert_eq!(t.muted.hex(), "#6272a4");
        assert_eq!(t.red.hex(), "#ff5555");
        assert_eq!(t.magenta.hex(), "#ff79c6");
        // Dracula: accent, magenta, cyan; blue repeats the accent, so a warm spare steps in.
        let smoke = t.smoke();
        assert_eq!(smoke[0], t.accent);
        assert_eq!(smoke[1].hex(), "#ff79c6");
        assert_eq!(smoke[2].hex(), "#8be9fd");
        assert!(smoke[3].distance(t.accent) > 24);
        assert_eq!(Theme::builtin(true).smoke()[3].hex(), "#ffb86b");
    }

    #[test]
    fn light_themes_are_detected() {
        let t = Theme::from_colors_toml(
            "background = \"#fafafa\"\nforeground = '#222222' # ink\n",
            "white",
            false,
        );
        assert!(!t.dark);
        assert_eq!(t.foreground.hex(), "#222222");
        assert!(!Theme::from_colors_toml("mode = \"light\"\nbackground = \"#000000\"", "x", false).dark);
    }

    #[test]
    fn colours() {
        assert_eq!(Rgb::parse("#fff"), Some(Rgb(255, 255, 255)));
        assert_eq!(Rgb::parse("zz"), None);
        assert_eq!(Rgb(0, 0, 0).mix(Rgb(255, 255, 255), 0.5), Rgb(128, 128, 128));
        assert_eq!(Rgb(255, 0, 0).rotate_hue(120.0), Rgb(0, 255, 0));
        assert!(Rgb(120, 120, 124).saturation() < 0.12);
    }
}
