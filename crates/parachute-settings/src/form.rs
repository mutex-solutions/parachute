//! What the Settings window shows: pages, groups and rows, built from the config schema.
//! No GTK here, so the layout is checked by tests on any machine.

use parachute_config::schema::{self, Key, Kind};

/// How a setting is edited.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Control {
    /// An on/off switch.
    Switch,
    /// A drop-down of fixed words.
    Choice(&'static [&'static str]),
    /// A text or number field; empty means "not set".
    Entry,
    /// A hidden field with a peek button.
    Secret,
    /// The turn-detection preset: three buttons side by side.
    Segments(&'static [&'static str]),
}

/// One setting on a page.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub key: &'static Key,
    pub control: Control,
}

/// Something on a page that is not a plain setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    /// "Test connection": asks the endpoint for its model list (no tokens).
    ModelTest,
    /// Pick the microphone from the ones `parachute listen --list-mics` finds.
    MicList,
    /// A live level meter of the default microphone.
    MicMeter,
    /// The key list: each key with a button to change it, and whether Hyprland has it.
    Bindings,
    /// A live swatch of the smoky gradient in the theme's colours.
    SmokePreview,
    /// The self-test, the setup check and the pill preview, with their results.
    SelfTest,
    /// Version, doctor, open the config file.
    About,
    /// The editable list of launch overrides (launch.json).
    Launch,
}

/// A titled card of rows.
#[derive(Debug, Clone)]
pub struct Group {
    pub title: &'static str,
    pub help: &'static str,
    pub rows: Vec<Row>,
    pub extra: Option<Extra>,
}

/// One entry in the sidebar.
#[derive(Debug, Clone)]
pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    /// The name of the line icon shown before the title (see `ui::icons`).
    pub icon: &'static str,
    pub help: &'static str,
    pub groups: Vec<Group>,
}

fn row(path: &str) -> Option<Row> {
    let key = schema::key(path)?;
    let control = match key.kind {
        Kind::Bool => Control::Switch,
        Kind::Choice(c) if path == "turn.preset" => Control::Segments(c),
        Kind::Choice(c) => Control::Choice(c),
        _ if key.is_secret() => Control::Secret,
        _ => Control::Entry,
    };
    Some(Row { key, control })
}

/// A group of the named keys (a name the schema no longer has is skipped).
fn group(title: &'static str, help: &'static str, keys: &[&str], extra: Option<Extra>) -> Group {
    Group {
        title,
        help,
        rows: keys.iter().filter_map(|k| row(k)).collect(),
        extra,
    }
}

fn page(
    id: &'static str,
    title: &'static str,
    icon: &'static str,
    help: &'static str,
    groups: Vec<Group>,
) -> Page {
    Page {
        id,
        title,
        icon,
        help,
        groups,
    }
}

/// The pages, in sidebar order. Every schema key appears exactly once; API keys sit next to
/// the service they belong to instead of on a page of their own. A key added to the schema
/// later shows up at the end of its section's page without a change here.
pub fn pages() -> Vec<Page> {
    let mut pages = vec![
        page(
            "model",
            "Model",
            "model",
            "Parachute runs its own inference: the model that plans the work, and where it is served. Keys are stored in secrets.toml (0600).",
            vec![
                group(
                    "",
                    "",
                    &[
                        "model.provider",
                        "model.base_url",
                        "model.name",
                        "secrets.api_key",
                    ],
                    Some(Extra::ModelTest),
                ),
                group(
                    "Behaviour",
                    "",
                    &[
                        "assistant.plan_check",
                        "model.plan_model",
                        "model.max_turns",
                        "model.stream",
                        "model.prewarm",
                        "model.target_maps",
                    ],
                    None,
                ),
            ],
        ),
        page(
            "checker",
            "Checker",
            "checker",
            "Before Parachute says “done”, a second model checks the screen.",
            vec![
                group("", "", &["checker.model", "checker.early_check"], None),
                group(
                    "TypeSafe Jev",
                    "A checker made for this one job. Optional.",
                    &["secrets.typesafe_api_key", "checker.jev", "checker.jev_model"],
                    None,
                ),
            ],
        ),
        page(
            "voice",
            "Voice",
            "voice",
            "How Parachute hears you and answers. It needs one speech service: your own server, or ElevenLabs.",
            vec![
                group(
                    "Speech service",
                    "",
                    &[
                        "voice.speech_base_url",
                        "secrets.speech_api_key",
                        "secrets.elevenlabs_api_key",
                    ],
                    None,
                ),
                group("Microphone", "", &["voice.mic"], Some(Extra::MicList)),
                group(
                    "Speech to text",
                    "",
                    &[
                        "voice.stt",
                        "voice.stt_model",
                        "voice.stt_language",
                        "voice.stt_early",
                    ],
                    None,
                ),
                group(
                    "Text to speech",
                    "",
                    &[
                        "voice.tts",
                        "voice.tts_model",
                        "voice.tts_voice",
                        "voice.tts_rate",
                    ],
                    None,
                ),
            ],
        ),
        page(
            "turn",
            "Turn detection",
            "turns",
            "How Parachute knows that you have finished speaking.",
            vec![
                group(
                    "",
                    "",
                    &["turn.preset", "turn.smart", "turn.barge_in", "turn.merge_ms"],
                    None,
                ),
                group(
                    "Volume",
                    "Speak normally: the bar should move with your voice and rest when you are quiet.",
                    &["turn.sensitivity_db", "turn.margin_db"],
                    Some(Extra::MicMeter),
                ),
                group(
                    "Fine tuning",
                    "Empty fields follow the pace chosen above.",
                    &[
                        "turn.silence_ms",
                        "turn.min_silence_ms",
                        "turn.max_silence_ms",
                        "turn.max_s",
                        "turn.pre_roll_ms",
                    ],
                    None,
                ),
            ],
        ),
        page(
            "keys",
            "Key bindings",
            "keys",
            "Keys that work everywhere on your desktop. Hyprland listens for them.",
            vec![group(
                "",
                "",
                &["keys.toggle", "keys.stop", "keys.hold"],
                Some(Extra::Bindings),
            )],
        ),
        page(
            "look",
            "Look",
            "look",
            "Colours and motion of the pill, the screen glow and this window.",
            vec![
                group("", "", &[], Some(Extra::SmokePreview)),
                group(
                    "",
                    "",
                    &["look.follow_theme", "look.shape", "look.reduce_motion"],
                    None,
                ),
            ],
        ),
        page(
            "launch",
            "App commands",
            "apps",
            "Choose the exact command that opens an app, for example a browser with your work profile.",
            vec![group("", "", &[], Some(Extra::Launch))],
        ),
        page(
            "advanced",
            "Advanced",
            "assist",
            "Limits for reading the screen, and help for finding bugs. The standard values suit most computers.",
            vec![group(
                "",
                "",
                &[
                    "advanced.max_nodes",
                    "advanced.tree_deadline_ms",
                    "advanced.hypr_exec",
                    "advanced.debug",
                ],
                None,
            )],
        ),
        page(
            "selftest",
            "Self-test",
            "selftest",
            "See that everything works here. None of this uses AI or costs anything.",
            vec![group("", "", &[], Some(Extra::SelfTest))],
        ),
        page(
            "about",
            "Help & about",
            "about",
            "Parachute is an open screen agent for Omarchy and Android. You talk, it works.",
            vec![group("", "", &[], Some(Extra::About))],
        ),
    ];
    // Keys the lists above do not name yet.
    for key in schema::KEYS {
        if pages
            .iter()
            .flat_map(|p| &p.groups)
            .flat_map(|g| &g.rows)
            .any(|r| r.key.path == key.path)
        {
            continue;
        }
        let home = match key.section() {
            "assistant" | "secrets" => "model",
            s if pages.iter().any(|p| p.id == s) => s,
            _ => "advanced",
        };
        let group = pages
            .iter_mut()
            .find(|p| p.id == home)
            .and_then(|p| p.groups.last_mut());
        if let (Some(g), Some(r)) = (group, row(key.path)) {
            g.rows.push(r);
        }
    }
    pages
}

/// The whole help of a setting, for the row's tooltip: the schema's text and the key as it
/// is written in the file.
pub fn tooltip(key: &Key) -> String {
    let file = if key.is_secret() {
        "secrets.toml"
    } else {
        "config.toml"
    };
    format!("{}\n\n{} in {file}", plain(key.help), key.path)
}

/// A path as people write it: the home directory as `~`.
pub fn tilde(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// `tilde` with this user's home directory.
pub fn short(path: &std::path::Path) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    tilde(path, home.as_deref())
}

/// The command shown at the foot of a page, for people who prefer the terminal.
///
/// It shows the value in use, so running it changes nothing by surprise; an example stands
/// in for a value that is not set.
pub fn cli_hint(page: &Page, cfg: &parachute_config::Config) -> Option<String> {
    match page.id {
        "selftest" => return Some("parachute demo".into()),
        "about" => return Some("parachute --help".into()),
        // launch.json is edited by hand; there is no command that does the same.
        "launch" => return None,
        _ => {}
    }
    let key = page
        .groups
        .iter()
        .flat_map(|g| &g.rows)
        .map(|r| r.key)
        .find(|k| !k.is_secret())?;
    let value = cfg
        .file_value(key.path)
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| key.example.to_string());
    let example = if value.contains(' ') {
        format!("\"{value}\"")
    } else {
        value
    };
    Some(format!("parachute config set {} {example}", key.path))
}

/// A combination in Hyprland's syntax from the held modifiers and the key's name:
/// `SUPER + ALT + P`. `None` without a modifier: such a key would be lost to every app.
pub fn chord(superkey: bool, ctrl: bool, shift: bool, alt: bool, key: &str) -> Option<String> {
    let held = [
        (superkey, "SUPER"),
        (ctrl, "CTRL"),
        (shift, "SHIFT"),
        (alt, "ALT"),
    ];
    let mut parts: Vec<String> = held
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| (*name).to_string())
        .collect();
    // Shift alone only makes a capital letter.
    if key.is_empty() || !(superkey || ctrl || alt) {
        return None;
    }
    parts.push(key.to_uppercase());
    Some(parts.join(" + "))
}

/// Why a value does not fit its setting, as a sentence for the row.
pub fn problem(key: &Key) -> String {
    match key.kind {
        Kind::Int { min, max } => format!("Enter a whole number from {min} to {max}."),
        Kind::Float { min, max } => format!("Enter a number from {min} to {max}."),
        _ => "This value does not fit.".into(),
    }
}

/// Help text for a row: the schema's sentence without Markdown backticks.
pub fn plain(help: &str) -> String {
    help.replace('`', "")
}

/// The greyed hint inside an empty field.
pub fn placeholder(key: &Key) -> String {
    if key.section() == "turn" && key.default.is_empty() {
        "Automatic".into()
    } else if !key.default.is_empty() {
        key.default.to_string()
    } else if key.is_secret() {
        "Paste your key".into()
    } else {
        format!("e.g. {}", key.example)
    }
}

/// What a turn preset means, in a few words.
pub fn preset_summary(preset: &str) -> String {
    let (min, normal, max) = schema::turn_preset_silences(preset);
    let s = |ms: u32| f64::from(ms) / 1000.0;
    format!(
        "Waits {} s after you stop talking ({} to {} s).",
        s(normal),
        s(min),
        s(max)
    )
}

/// The output of `parachute setup conflicts` (`KEYS<tab>WHAT`) as sentences:
/// `Super + Space already runs “Omarchy menu”`.
pub fn conflict_lines(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(keys, what)| {
            let keys = parachute_config::keys::pretty(keys);
            format!("{keys} already runs “{}”", what.trim())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicts_become_sentences() {
        assert_eq!(
            conflict_lines("SUPER + SPACE\tOmarchy menu\n\nnoise\n"),
            vec!["Super + Space already runs “Omarchy menu”".to_string()]
        );
        assert!(conflict_lines("").is_empty());
    }

    #[test]
    fn every_key_appears_exactly_once() {
        let pages = pages();
        for key in schema::KEYS {
            let n = pages
                .iter()
                .flat_map(|p| &p.groups)
                .flat_map(|g| &g.rows)
                .filter(|r| r.key.path == key.path)
                .count();
            assert_eq!(n, 1, "{} appears {n} times", key.path);
        }
    }

    #[test]
    fn controls_fit_kinds() {
        let control = |p: &str| row(p).map(|r| r.control);
        assert_eq!(control("model.stream"), Some(Control::Switch));
        assert_eq!(control("secrets.api_key"), Some(Control::Secret));
        assert!(matches!(control("turn.preset"), Some(Control::Segments(_))));
        assert!(matches!(control("voice.stt"), Some(Control::Choice(_))));
        assert_eq!(control("turn.silence_ms"), Some(Control::Entry));
        assert_eq!(control("no.such"), None);
    }

    #[test]
    fn page_ids_are_unique() {
        let pages = pages();
        for (i, a) in pages.iter().enumerate() {
            assert!(pages[i + 1..].iter().all(|b| b.id != a.id));
        }
    }

    #[test]
    fn pressed_keys_become_a_binding() {
        assert_eq!(
            chord(true, false, false, true, "p").as_deref(),
            Some("SUPER + ALT + P")
        );
        assert_eq!(
            chord(false, true, true, false, "Escape").as_deref(),
            Some("CTRL + SHIFT + ESCAPE")
        );
        assert_eq!(chord(false, false, true, false, "a"), None);
        assert_eq!(chord(true, false, false, false, ""), None);
        assert_eq!(
            problem(schema::key("turn.merge_ms").unwrap()),
            "Enter a whole number from 0 to 30000."
        );
    }

    #[test]
    fn hints() {
        assert_eq!(placeholder(schema::key("turn.silence_ms").unwrap()), "Automatic");
        assert_eq!(placeholder(schema::key("model.max_turns").unwrap()), "12");
        assert_eq!(
            placeholder(schema::key("secrets.api_key").unwrap()),
            "Paste your key"
        );
        assert_eq!(
            preset_summary("fast"),
            "Waits 0.4 s after you stop talking (0.25 to 1 s)."
        );
        assert_eq!(plain("`auto` picks"), "auto picks");
        let home = std::path::Path::new("/home/me");
        assert_eq!(
            tilde(std::path::Path::new("/home/me/.config/x.toml"), Some(home)),
            "~/.config/x.toml"
        );
        assert_eq!(tilde(std::path::Path::new("/etc/x"), Some(home)), "/etc/x");
        assert!(
            tooltip(schema::key("secrets.api_key").unwrap()).ends_with("secrets.api_key in secrets.toml")
        );
        let pages = pages();
        let none = parachute_config::Paths::in_dir("/nonexistent/parachute");
        let cfg = parachute_config::Config::load_from(none).unwrap();
        assert_eq!(
            cli_hint(&pages[0], &cfg).as_deref(),
            Some("parachute config set model.provider openai")
        );
        assert_eq!(
            cli_hint(pages.last().unwrap(), &cfg).as_deref(),
            Some("parachute --help")
        );
    }
}
