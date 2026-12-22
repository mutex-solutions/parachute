//! `parachute bar`: the top-bar item. Prints what Waybar's custom modules read (one JSON
//! object: `text`, `alt`, `class`, `tooltip`); the Omarchy shell plugin reads the same
//! lines. With `--watch` it stays and prints a line on every change.

use super::state::{self, State, Status};
use parachute_config::{Config, Rgb, Theme};
use std::io::Write;

/// The parachute glyph of Nerd Fonts (nf-md-parachute), which Omarchy's bar font has.
pub const GLYPH: &str = "\u{f0cb4}";

/// How the line is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// Waybar JSON; the glyph is coloured with the theme through Pango markup.
    Waybar,
    /// JSON without markup, plus the colour as its own field: for the Omarchy shell plugin.
    Json,
    /// Just the state word.
    Plain,
}

/// WCAG relative luminance of a colour.
fn luminance(c: Rgb) -> f32 {
    let lin = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

/// WCAG contrast ratio of two colours, 1.0 to 21.0.
fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `c`, pushed away from the bar's background until a small glyph reads on it (3:1). A pale
/// amber on a light theme becomes a darker amber; a dark blue on a dark theme a lighter one.
fn readable(c: Rgb, theme: &Theme) -> Rgb {
    let away = if theme.dark {
        Rgb(255, 255, 255)
    } else {
        Rgb(0, 0, 0)
    };
    let mut out = c;
    for _ in 0..12 {
        if contrast(out, theme.background) >= 3.0 {
            break;
        }
        out = out.mix(away, 0.12);
    }
    out
}

/// The colour of the glyph in a state, from the theme. `None`: the bar's own text colour.
fn colour(state: State, theme: &Theme) -> Option<String> {
    let c = match state {
        State::Idle => return None,
        State::Listening => theme.accent,
        State::Thinking => theme.smoke()[1],
        State::Working => theme.smoke()[2],
        State::Asking => theme.yellow,
        State::Done => theme.green,
        State::Error => theme.red,
    };
    Some(readable(c, theme).hex())
}

fn headline(state: State) -> &'static str {
    match state {
        State::Idle => "Parachute is ready",
        State::Listening => "Parachute is listening",
        State::Thinking => "Parachute is thinking",
        State::Working => "Parachute is working",
        State::Asking => "Parachute needs your answer",
        State::Done => "Parachute is done",
        State::Error => "Parachute could not finish",
    }
}

/// Pango needs these escaped.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// What the keys do right now, in plain words. `key`: the one that opens the assistant.
fn hint(status: &Status, key: Option<&str>) -> String {
    match (status.state, key) {
        // Esc is ours only while a pill is up.
        (State::Working | State::Thinking, _) if status.open => "Esc stops it".into(),
        (State::Working | State::Thinking, _) => "Right-click to stop".into(),
        (State::Asking, _) if status.open => "Answer at the top of the screen".into(),
        // On an open pill the key always closes, also while it rests between two requests.
        (_, Some(k)) if status.open || status.state == State::Listening => format!("{k} closes it"),
        (State::Idle | State::Done | State::Error, Some(k)) => format!("{k} to talk"),
        _ => "Middle-click to talk".into(),
    }
}

/// One output line for a status.
pub fn line(status: &Status, format: Format, config: Option<&Config>) -> String {
    let follow = config.is_none_or(|c| c.effective_bool("look.follow_theme"));
    let theme = Theme::current(follow);
    let colour = colour(status.state, &theme);
    if format == Format::Plain {
        return status.state.name().to_string();
    }
    let mut tooltip = headline(status.state).to_string();
    if !status.detail.is_empty() {
        tooltip.push_str(&format!("\n{}", status.detail.trim()));
    }
    // A key of the settings counts once Hyprland has it.
    let key = config
        .map(|c| c.get("keys.toggle"))
        .filter(|k| !k.is_empty() && super::setup::toggle_bound(k))
        .map(|k| parachute_config::keys::pretty(&k));
    tooltip.push_str(&format!("\n{}", hint(status, key.as_deref())));
    // With nothing going on there is room to say what the mouse does.
    if status.state == State::Idle {
        tooltip.push_str("\nClick for Settings, right-click for the menu");
    }
    let text = match (&colour, format) {
        (Some(c), Format::Waybar) => format!("<span color='{c}'>{GLYPH}</span>"),
        _ => GLYPH.to_string(),
    };
    let tooltip = if format == Format::Waybar {
        escape(&tooltip)
    } else {
        tooltip
    };
    let mut v = serde_json::json!({
        "text": text,
        "alt": status.state.name(),
        "class": status.state.name(),
        "tooltip": tooltip,
    });
    if format == Format::Json {
        v["color"] = colour.map_or(serde_json::Value::Null, Into::into);
        v["detail"] = status.detail.clone().into();
        v["smoke"] = theme.smoke().iter().map(|c| c.hex()).collect::<Vec<_>>().into();
    }
    v.to_string()
}

/// Run `parachute bar`.
pub fn run(watch: bool, format: Format) -> anyhow::Result<()> {
    let load = || Config::load().ok();
    if !watch {
        println!("{}", line(&state::current(), format, load().as_ref()));
        return Ok(());
    }
    // A change of the settings files or of the Omarchy theme prints a fresh line too.
    let paths = parachute_config::Paths::discover();
    let stamp = move || {
        parachute_config::stamp(&paths)
            ^ parachute_config::theme::stamp().rotate_left(7)
            ^ super::setup::bindings_stamp().rotate_left(13)
    };
    state::follow(stamp, |status| {
        // Reload the settings on every change: it is one small file, and the key hint and
        // the theme then follow edits live.
        let mut out = std::io::stdout().lock();
        writeln!(out, "{}", line(status, format, load().as_ref())).is_ok() && out.flush().is_ok()
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_colours_read_on_the_bar() {
        // Catppuccin Latte: the theme's yellow is 1.7:1 on its background.
        let latte = Theme::from_colors_toml(
            "background = \"#eff1f5\"\nforeground = \"#4c4f69\"\ncolor3 = \"#df8e1d\"\n",
            "catppuccin-latte",
            true,
        );
        let pale = Rgb(229, 178, 107);
        assert!(contrast(pale, latte.background) < 2.0);
        assert!(contrast(readable(pale, &latte), latte.background) >= 3.0);
        // A colour that already reads is left alone.
        let dark = Theme::builtin(true);
        assert_eq!(readable(Rgb(255, 255, 255), &dark), Rgb(255, 255, 255));
        for state in [State::Listening, State::Asking, State::Done, State::Error] {
            let hex = colour(state, &latte).unwrap();
            let c = Rgb::parse(&hex).unwrap();
            assert!(contrast(c, latte.background) >= 3.0, "{state:?} {hex}");
        }
    }

    #[test]
    fn waybar_line_is_json_with_class_and_markup() {
        let s = Status {
            state: State::Working,
            detail: "Opening <Chromium> & co".into(),
            open: false,
        };
        let v: serde_json::Value = serde_json::from_str(&line(&s, Format::Waybar, None)).unwrap();
        assert_eq!(v["class"], "working");
        assert_eq!(v["alt"], "working");
        assert!(v["text"].as_str().unwrap().starts_with("<span color='#"));
        assert!(
            v["tooltip"]
                .as_str()
                .unwrap()
                .contains("&lt;Chromium&gt; &amp; co")
        );
        let idle: serde_json::Value =
            serde_json::from_str(&line(&Status::idle(), Format::Waybar, None)).unwrap();
        assert_eq!(idle["text"], GLYPH);
        let tip = idle["tooltip"].as_str().unwrap();
        assert!(
            tip.starts_with("Parachute is ready\n") && tip.contains("right-click"),
            "{tip}"
        );
    }

    #[test]
    fn json_line_has_the_colour_apart() {
        let s = Status {
            state: State::Error,
            detail: String::new(),
            open: false,
        };
        let v: serde_json::Value = serde_json::from_str(&line(&s, Format::Json, None)).unwrap();
        assert_eq!(v["text"], GLYPH);
        assert!(v["color"].as_str().unwrap().starts_with('#'));
        assert_eq!(v["smoke"].as_array().unwrap().len(), 4);
        assert_eq!(line(&s, Format::Plain, None), "error");
    }

    #[test]
    fn the_hint_says_what_the_key_does() {
        let says = |state, open, key| {
            let status = Status {
                state,
                detail: String::new(),
                open,
            };
            hint(&status, key)
        };
        let key = Some("SUPER + P");
        assert_eq!(says(State::Idle, false, key), "SUPER + P to talk");
        assert_eq!(says(State::Idle, true, key), "SUPER + P closes it");
        assert_eq!(says(State::Done, true, key), "SUPER + P closes it");
        assert_eq!(says(State::Listening, false, key), "SUPER + P closes it");
        assert_eq!(says(State::Working, true, key), "Esc stops it");
        assert_eq!(says(State::Working, false, key), "Right-click to stop");
        assert_eq!(says(State::Idle, false, None), "Middle-click to talk");
    }
}
