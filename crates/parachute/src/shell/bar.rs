//! `parachute bar`: the top-bar item. Prints what Waybar's custom modules read (one JSON
//! object: `text`, `alt`, `class`, `tooltip`); the Omarchy shell plugin reads the same
//! lines. With `--watch` it stays and prints a line on every change.

use super::state::{self, State, Status};
use parachute_config::{Config, Theme};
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

/// The colour of the glyph in a state, from the theme. `None`: the bar's own text colour.
fn colour(state: State, theme: &Theme) -> Option<String> {
    Some(
        match state {
            State::Idle => return None,
            State::Listening => theme.accent,
            State::Thinking => theme.smoke()[1],
            State::Working => theme.smoke()[2],
            State::Asking => theme.yellow,
            State::Done => theme.green,
            State::Error => theme.red,
        }
        .hex(),
    )
}

fn headline(state: State) -> &'static str {
    match state {
        State::Idle => "Parachute is ready",
        State::Listening => "Parachute is listening",
        State::Thinking => "Parachute is thinking",
        State::Working => "Parachute is working",
        State::Asking => "Parachute is waiting for your answer",
        State::Done => "Parachute is done",
        State::Error => "Parachute hit a problem",
    }
}

/// Pango needs these escaped.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// One output line for a status.
pub fn line(status: &Status, format: Format, config: Option<&Config>) -> String {
    let follow = config.is_none_or(|c| c.get_bool("look.follow_theme"));
    let theme = Theme::current(follow);
    let colour = colour(status.state, &theme);
    if format == Format::Plain {
        return status.state.name().to_string();
    }
    let mut tooltip = headline(status.state).to_string();
    if !status.detail.is_empty() {
        tooltip.push_str(&format!("\n{}", status.detail.trim()));
    }
    let key = config.map(|c| c.get("keys.toggle")).filter(|k| !k.is_empty());
    let hint = match (status.state, key) {
        (State::Working | State::Thinking, _) => "Esc stops it".to_string(),
        (_, Some(k)) => format!("{k} to talk"),
        _ => String::new(),
    };
    if !hint.is_empty() {
        tooltip.push_str(&format!("\n{hint}"));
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
    let stamp = move || parachute_config::stamp(&paths) ^ parachute_config::theme::stamp().rotate_left(7);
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
    fn waybar_line_is_json_with_class_and_markup() {
        let s = Status {
            state: State::Working,
            detail: "Opening <Chromium> & co".into(),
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
    }

    #[test]
    fn json_line_has_the_colour_apart() {
        let s = Status {
            state: State::Error,
            detail: String::new(),
        };
        let v: serde_json::Value = serde_json::from_str(&line(&s, Format::Json, None)).unwrap();
        assert_eq!(v["text"], GLYPH);
        assert!(v["color"].as_str().unwrap().starts_with('#'));
        assert_eq!(v["smoke"].as_array().unwrap().len(), 4);
        assert_eq!(line(&s, Format::Plain, None), "error");
    }
}
