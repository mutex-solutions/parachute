//! Colours: the design tokens, resolved from the live Omarchy theme
//! (`~/.local/state/omarchy/current/theme/colors.toml`) or from our own "Dusk" fallback.
//! Pure functions; `load` and `watch_paths` are the only parts that touch the disk.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// sRGB, each channel 0..1.
pub type Rgb = [f32; 3];

/// Every colour a painter may use.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub name: String,
    pub light: bool,
    pub surface: Rgb,
    pub on_surface: Rgb,
    pub smoke: [Rgb; 4],
    pub ok: Rgb,
    pub warn: Rgb,
    pub err: Rgb,
    /// Font family for the pill (the Omarchy monospace font), if known.
    pub font: Option<String>,
}

const OK: Rgb = [0.373, 0.827, 0.553];
const WARN: Rgb = [0.949, 0.722, 0.294];
const ERR: Rgb = [1.0, 0.42, 0.478];

impl Theme {
    /// Our own palette, used when no Omarchy theme is found.
    pub fn dusk(light: bool) -> Self {
        let h = |s| hex(s).unwrap_or([0.5; 3]);
        if light {
            Self {
                name: "dusk-light".into(),
                light: true,
                surface: h("#f6f5fa"),
                on_surface: h("#1b1b22"),
                smoke: [h("#5b46e0"), h("#d6408a"), h("#0e9bb8"), h("#d9822b")],
                ok: h("#1f9d57"),
                warn: h("#b97400"),
                err: h("#c7253e"),
                font: None,
            }
        } else {
            Self {
                name: "dusk".into(),
                light: false,
                surface: h("#16161e"),
                on_surface: h("#e6e6f0"),
                smoke: [h("#8e7bff"), h("#ff79b0"), h("#53d6f0"), h("#ffb86b")],
                ok: OK,
                warn: WARN,
                err: ERR,
                font: None,
            }
        }
    }

    /// Resolve the tokens from the text of an Omarchy `colors.toml`.
    /// `light_marker` is true when the theme ships a `light.mode` file.
    pub fn from_colors_toml(name: &str, text: &str, light_marker: bool) -> Self {
        let kv = parse_flat_toml(text);
        let get = |keys: &[&str]| keys.iter().find_map(|k| kv.get(*k).and_then(|v| hex(v)));
        let Some(surface) = get(&["background", "color0"]) else {
            return Self::dusk(light_marker);
        };
        let light = light_marker
            || kv.get("mode").is_some_and(|m| m.eq_ignore_ascii_case("light"))
            || luminance(surface) > 0.5;
        let fallback = Self::dusk(light);
        let mut on_surface =
            get(&["bright_foreground", "foreground", "color7"]).unwrap_or(fallback.on_surface);
        // Contrast rule: text on the body must reach 7:1.
        let toward = if light { [0.0; 3] } else { [1.0; 3] };
        let mut tries = 0;
        while contrast(on_surface, surface) < 7.0 && tries < 20 {
            on_surface = mix(on_surface, toward, 0.15);
            tries += 1;
        }
        let accent = get(&["accent", "color4", "blue"]).unwrap_or(fallback.smoke[0]);
        let mut smoke = vec![accent];
        let wanted = [
            get(&["magenta", "color5"]),
            get(&["cyan", "color6"]),
            get(&["blue", "color4"]),
        ];
        let spares = [
            get(&["bright_magenta", "color13"]),
            get(&["bright_cyan", "color14"]),
            get(&["bright_blue", "color12"]),
        ];
        // Red, yellow and green are never smoke: they mean stop, wait and done.
        let mut spares = spares.into_iter().flatten();
        let fits = |c: Rgb, have: &[Rgb]| {
            saturation(c) >= 0.12 && have.iter().all(|h| distance(*h, c) > 24.0 / 255.0)
        };
        for w in wanted {
            let mut pick = w.filter(|c| fits(*c, &smoke));
            while pick.is_none() {
                match spares.next() {
                    Some(s) if fits(s, &smoke) => pick = Some(s),
                    Some(_) => {}
                    None => break,
                }
            }
            // Still short: rotate the accent's hue.
            let turns = [40.0, -40.0, 80.0];
            let pick = pick.unwrap_or_else(|| rotate_hue(accent, turns[(smoke.len() - 1).min(2)]));
            smoke.push(pick);
        }
        if light {
            for c in &mut smoke {
                *c = shade(*c, 1.15, 0.82);
            }
        }
        let hue_in = |c: Option<Rgb>, lo: f32, hi: f32| {
            c.filter(|c| (lo..=hi).contains(&hsv(*c).0) && saturation(*c) > 0.2)
        };
        Self {
            name: name.to_string(),
            light,
            surface,
            on_surface,
            smoke: [smoke[0], smoke[1], smoke[2], smoke[3]],
            ok: hue_in(get(&["green", "color2"]), 70.0, 190.0).unwrap_or(fallback.ok),
            // A greenish yellow is turned to amber: waiting must not look like a highlight.
            warn: hue_in(get(&["yellow", "color3"]), 25.0, 70.0)
                .map(|c| {
                    let h = hsv(c).0;
                    if h > 48.0 { rotate_hue(c, 42.0 - h) } else { c }
                })
                .unwrap_or(fallback.warn),
            err: get(&["red", "color1"])
                .filter(|c| {
                    let h = hsv(*c).0;
                    !(25.0..=320.0).contains(&h)
                })
                .unwrap_or(fallback.err),
            font: None,
        }
    }

    /// Secondary text.
    pub fn on_surface_2(&self) -> (Rgb, f32) {
        (self.on_surface, 0.72)
    }

    /// The palette of a status colour: `[status, mix(status, smoke0), status lightened, smoke2]`.
    pub fn status_smoke(&self, status: Rgb) -> [Rgb; 4] {
        [
            status,
            mix(status, self.smoke[0], 0.25),
            mix(status, [1.0; 3], 0.25),
            // Only a hint of the theme: a question must read as amber all round, not as work.
            mix(status, self.smoke[2], 0.2),
        ]
    }

    /// Body alpha: translucent when the compositor blurs behind us.
    pub fn surface_alpha(&self, blur: bool) -> f32 {
        match (blur, self.light) {
            (true, false) => 0.82,
            (true, true) => 0.92,
            (false, _) => 0.94,
        }
    }

    /// Blend two themes (theme switches cross-fade).
    pub fn blend(&self, to: &Theme, t: f32) -> Theme {
        if t >= 1.0 {
            return to.clone();
        }
        let mut out = to.clone();
        out.surface = mix(self.surface, to.surface, t);
        out.on_surface = mix(self.on_surface, to.on_surface, t);
        for i in 0..4 {
            out.smoke[i] = mix(self.smoke[i], to.smoke[i], t);
        }
        out.ok = mix(self.ok, to.ok, t);
        out.warn = mix(self.warn, to.warn, t);
        out.err = mix(self.err, to.err, t);
        out
    }
}

/// Omarchy's state directory for the current theme, new location first.
pub fn omarchy_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    vec![
        home.join(".local/state/omarchy/current"),
        home.join(".config/omarchy/current"),
    ]
}

/// Read the live theme. Falls back to Dusk.
pub fn load() -> Theme {
    for dir in omarchy_dirs() {
        if let Some(t) = load_from(&dir) {
            return t;
        }
    }
    Theme::dusk(false)
}

/// The colours the settings ask for: the live theme, or Dusk with `look.follow_theme` off.
pub fn current() -> Theme {
    if follows(std::env::var("PARACHUTE_FOLLOW_THEME").ok().as_deref()) {
        load()
    } else {
        Theme::dusk(false)
    }
}

fn follows(setting: Option<&str>) -> bool {
    setting
        .and_then(parachute_config::store::parse_bool)
        .unwrap_or(true)
}

/// `look.reduce_motion`, in every way a switch can be written.
pub fn reduce_motion() -> bool {
    switched_on(std::env::var("PARACHUTE_REDUCE_MOTION").ok().as_deref())
}

fn switched_on(setting: Option<&str>) -> bool {
    setting
        .and_then(parachute_config::store::parse_bool)
        .unwrap_or(false)
}

/// Read the theme under one Omarchy `current` directory.
pub fn load_from(current: &Path) -> Option<Theme> {
    let theme = current.join("theme");
    let text = std::fs::read_to_string(theme.join("colors.toml")).ok()?;
    let name = std::fs::read_to_string(current.join("theme.name"))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "omarchy".into());
    Some(Theme::from_colors_toml(
        &name,
        &text,
        theme.join("light.mode").exists(),
    ))
}

/// `key = "value"` lines of a flat TOML file; section headers and comments are skipped.
pub fn parse_flat_toml(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        let v = match v.strip_prefix('"') {
            Some(rest) => rest.split('"').next().unwrap_or(""),
            None => v.split('#').next().unwrap_or("").trim(),
        };
        out.insert(k.trim().to_string(), v.to_string());
    }
    out
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub fn hex(s: &str) -> Option<Rgb> {
    let s = s.trim().trim_start_matches('#');
    let full: String = match s.len() {
        3 => s.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => s[..6].to_string(),
        _ => return None,
    };
    let n = u32::from_str_radix(&full, 16).ok()?;
    Some([
        ((n >> 16) & 255) as f32 / 255.0,
        ((n >> 8) & 255) as f32 / 255.0,
        (n & 255) as f32 / 255.0,
    ])
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance.
pub fn luminance(c: Rgb) -> f32 {
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}

/// WCAG contrast ratio, 1..21.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Largest channel difference, 0..1.
fn distance(a: Rgb, b: Rgb) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
}

/// Hue in degrees, saturation and value.
pub fn hsv(c: Rgb) -> (f32, f32, f32) {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if max == c[0] {
        60.0 * ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        60.0 * ((c[2] - c[0]) / d + 2.0)
    } else {
        60.0 * ((c[0] - c[1]) / d + 4.0)
    };
    (h, if max <= 0.0 { 0.0 } else { d / max }, max)
}

fn from_hsv(h: f32, s: f32, v: f32) -> Rgb {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m]
}

fn saturation(c: Rgb) -> f32 {
    hsv(c).1
}

fn rotate_hue(c: Rgb, degrees: f32) -> Rgb {
    let (h, s, v) = hsv(c);
    from_hsv(h + degrees, s.max(0.45), v)
}

/// Multiply saturation and value.
fn shade(c: Rgb, sat: f32, val: f32) -> Rgb {
    let (h, s, v) = hsv(c);
    from_hsv(h, (s * sat).min(1.0), (v * val).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRACULA: &str = r##"accent = "#bd93f9"
selection = "#44475a"

background = "#282a36"
foreground = "#f8f8f2"

color0 = "#282a36"
color1 = "#ff5555"
color2 = "#50fa7b"
color3 = "#f1fa8c"
color4 = "#bd93f9"
color5 = "#ff79c6"
color6 = "#8be9fd"
color7 = "#f8f8f2"
color13 = "#ff92df"
color14 = "#a4ffff"
"##;

    #[test]
    fn dracula_maps_to_tokens() {
        let t = Theme::from_colors_toml("dracula", DRACULA, false);
        assert!(!t.light);
        assert_eq!(t.surface, hex("#282a36").unwrap());
        assert_eq!(t.on_surface, hex("#f8f8f2").unwrap());
        assert_eq!(t.smoke[0], hex("#bd93f9").unwrap());
        assert_eq!(t.smoke[1], hex("#ff79c6").unwrap());
        assert_eq!(t.smoke[2], hex("#8be9fd").unwrap());
        // color4 repeats the accent, so the next spare is used.
        assert_eq!(t.smoke[3], hex("#ff92df").unwrap());
        assert_eq!(t.ok, hex("#50fa7b").unwrap());
        // Dracula's yellow leans green; the warning colour is its amber.
        let (h, ..) = hsv(t.warn);
        assert!((40.0..=44.0).contains(&h), "{h}");
        assert_eq!(t.err, hex("#ff5555").unwrap());
    }

    #[test]
    fn light_themes_are_detected_and_text_keeps_contrast() {
        let latte = "background = \"#eff1f5\"\nforeground = \"#8c8fa1\"\naccent = \"#1e66f5\"\ncolor5 = \"#ea76cb\"\ncolor6 = \"#179299\"\ncolor4 = \"#8839ef\"\n";
        let t = Theme::from_colors_toml("latte", latte, false);
        assert!(t.light);
        assert!(contrast(t.on_surface, t.surface) >= 7.0);
        // Over a black window behind the glass the words still read at 4.5:1.
        let k = t.surface_alpha(true);
        let worst = t.surface.map(|c| c * k);
        assert!(contrast(t.on_surface, worst) >= 4.5);
    }

    #[test]
    fn grey_and_duplicate_smoke_colours_are_replaced() {
        // matte-black style: blue equals the accent, cyan is grey, yellow is red.
        let text = "background = \"#121212\"\nforeground = \"#bebebe\"\naccent = \"#e68e0d\"\ncolor4 = \"#e68e0d\"\ncolor5 = \"#D35F5F\"\ncolor6 = \"#bebebe\"\ncolor3 = \"#b91c1c\"\ncolor2 = \"#FFC107\"\ncolor1 = \"#D35F5F\"\n";
        let t = Theme::from_colors_toml("matte", text, false);
        for (i, a) in t.smoke.iter().enumerate() {
            assert!(saturation(*a) >= 0.12, "smoke {i} is grey");
            for b in &t.smoke[..i] {
                assert!(distance(*a, *b) > 24.0 / 255.0, "smoke {i} repeats");
            }
        }
        // A red "yellow" is not a warning colour; a yellow "green" is not an ok colour.
        assert_eq!(t.warn, WARN);
        assert_eq!(t.ok, OK);
    }

    #[test]
    fn no_background_means_fallback() {
        assert_eq!(
            Theme::from_colors_toml("x", "nothing here", false),
            Theme::dusk(false)
        );
        assert_eq!(Theme::from_colors_toml("x", "", true), Theme::dusk(true));
    }

    #[test]
    fn hex_and_toml_parsing() {
        assert_eq!(hex("#fff"), Some([1.0; 3]));
        assert_eq!(hex("#00000080"), Some([0.0; 3]));
        assert_eq!(hex("nope"), None);
        let kv = parse_flat_toml("[bar]\n# c\nsize = 26 # px\nname = \"a b\"\n");
        assert_eq!(kv["size"], "26");
        assert_eq!(kv["name"], "a b");
    }

    #[test]
    fn contrast_of_black_on_white_is_21() {
        assert!((contrast([0.0; 3], [1.0; 3]) - 21.0).abs() < 0.01);
    }

    #[test]
    fn blend_ends_match() {
        let (a, b) = (Theme::dusk(false), Theme::dusk(true));
        assert_eq!(a.blend(&b, 1.0), b);
        assert_eq!(a.blend(&b, 0.0).surface, a.surface);
    }

    #[test]
    fn the_look_settings_are_read_in_every_spelling() {
        for on in ["1", "on", "true", " Yes "] {
            assert!(switched_on(Some(on)) && follows(Some(on)), "{on}");
        }
        for off in ["0", "off", "false"] {
            assert!(!switched_on(Some(off)) && !follows(Some(off)), "{off}");
        }
        assert!(!switched_on(None) && follows(None));
    }
}
