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
    /// Whether the keys are installed in Hyprland, and a button to install them.
    Bindings,
    /// A live swatch of the smoky gradient in the theme's colours.
    SmokePreview,
    /// The self-test button and its output.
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

fn section_help(id: &str) -> &'static str {
    schema::SECTIONS
        .iter()
        .find(|s| s.id == id)
        .map_or("", |s| s.help)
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
            section_help("checker"),
            vec![
                group("", "", &["checker.model", "checker.early_check"], None),
                group(
                    "TypeSafe Jev",
                    "",
                    &["checker.jev", "checker.jev_model", "secrets.typesafe_api_key"],
                    None,
                ),
            ],
        ),
        page(
            "voice",
            "Voice",
            "voice",
            section_help("voice"),
            vec![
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
                group(
                    "Servers and keys",
                    "",
                    &[
                        "voice.speech_base_url",
                        "secrets.speech_api_key",
                        "secrets.elevenlabs_api_key",
                    ],
                    None,
                ),
            ],
        ),
        page(
            "turn",
            "Turn detection",
            "turns",
            section_help("turn"),
            vec![
                group(
                    "",
                    "",
                    &["turn.preset", "turn.smart", "turn.barge_in", "turn.merge_ms"],
                    None,
                ),
                group(
                    "Raw values",
                    "Leave a field empty to take it from the preset.",
                    &[
                        "turn.silence_ms",
                        "turn.min_silence_ms",
                        "turn.max_silence_ms",
                        "turn.sensitivity_db",
                        "turn.margin_db",
                        "turn.max_s",
                        "turn.pre_roll_ms",
                    ],
                    None,
                ),
                group("", "", &[], Some(Extra::MicMeter)),
            ],
        ),
        page(
            "keys",
            "Key bindings",
            "keys",
            section_help("keys"),
            vec![
                group("", "", &[], Some(Extra::Bindings)),
                group(
                    "Change the keys",
                    "Written the way Hyprland writes them. Then write the bindings with the button above.",
                    &["keys.toggle", "keys.stop", "keys.hold"],
                    None,
                ),
            ],
        ),
        page(
            "look",
            "Look",
            "look",
            section_help("look"),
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
            "Launch overrides",
            "apps",
            "Which command opens an app when Parachute is asked for it. Stored in launch.json next to config.toml.",
            vec![group("", "", &[], Some(Extra::Launch))],
        ),
        page(
            "advanced",
            "Advanced",
            "assist",
            section_help("advanced"),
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
            "Checks four parts without calling any AI: a terminal, an app window, the keyboard and the voice. Same as parachute demo; Run doctor checks the setup.",
            vec![group("", "", &[], Some(Extra::SelfTest))],
        ),
        page(
            "about",
            "Help & about",
            "about",
            "An open, voice-triggered screen agent for Omarchy and Android.",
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

/// The small line under a row's title: the key as it is written in the file, then a short
/// hint when the schema's first sentence is short enough.
pub fn subtitle(key: &Key) -> String {
    let path = if key.is_secret() {
        format!("secrets: {}", key.name())
    } else {
        key.path.to_string()
    };
    let first = plain(key.help);
    let first = first
        .split(". ")
        .next()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_string();
    // Only when the whole line fits beside the control without wrapping.
    if !first.is_empty() && path.chars().count() + first.chars().count() <= 41 {
        let mut hint = first;
        if let Some(c) = hint.get_mut(0..1) {
            c.make_ascii_lowercase();
        }
        format!("{path} · {hint}")
    } else {
        path
    }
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

/// The command for the "Same from a terminal: ..." line at the foot of a page.
pub fn cli_hint(page: &Page) -> Option<String> {
    match page.id {
        "selftest" => return Some("parachute demo (the self-test) · parachute doctor (the setup)".into()),
        "about" => return Some("parachute --help".into()),
        "launch" => return Some("parachute config path".into()),
        _ => {}
    }
    let key = page
        .groups
        .iter()
        .flat_map(|g| &g.rows)
        .map(|r| r.key)
        .find(|k| !k.is_secret())?;
    let example = if key.example.contains(' ') {
        format!("\"{}\"", key.example)
    } else {
        key.example.to_string()
    };
    Some(format!("parachute config set {} {example}", key.path))
}

/// A key combination as keycaps: `SUPER + ALT + P` gives Super, Alt, P.
pub fn keycaps(keys: &str) -> Vec<String> {
    keys.split(['+', ','])
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| {
            let lower = k.to_lowercase();
            match lower.as_str() {
                "escape" => "Esc".to_string(),
                "return" | "enter" => "↵".to_string(),
                _ if k.chars().count() > 1 => {
                    let mut c = lower.chars();
                    c.next()
                        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
                }
                _ => k.to_uppercase(),
            }
        })
        .collect()
}

/// Help text for a row: the schema's sentence without Markdown backticks.
pub fn plain(help: &str) -> String {
    help.replace('`', "")
}

/// The greyed hint inside an empty field.
pub fn placeholder(key: &Key) -> String {
    if key.section() == "turn" && key.default.is_empty() {
        "from preset".into()
    } else if !key.default.is_empty() {
        key.default.to_string()
    } else if key.is_secret() {
        "not set".into()
    } else {
        format!("e.g. {}", key.example)
    }
}

/// What a turn preset means, in a few words.
pub fn preset_summary(preset: &str) -> String {
    let (min, normal, max) = schema::turn_preset_silences(preset);
    format!("{normal} ms of silence ({min}–{max} ms)")
}

/// The output of `parachute setup conflicts` (`KEYS<tab>WHAT`) as sentences:
/// `SUPER + SPACE already runs “Omarchy menu”`.
pub fn conflict_lines(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(keys, what)| format!("{} already runs “{}”", keys.trim(), what.trim()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicts_become_sentences() {
        assert_eq!(
            conflict_lines("SUPER + SPACE\tOmarchy menu\n\nnoise\n"),
            vec!["SUPER + SPACE already runs “Omarchy menu”".to_string()]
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
    fn hints() {
        assert_eq!(
            placeholder(schema::key("turn.silence_ms").unwrap()),
            "from preset"
        );
        assert_eq!(placeholder(schema::key("model.max_turns").unwrap()), "12");
        assert_eq!(placeholder(schema::key("secrets.api_key").unwrap()), "not set");
        assert_eq!(preset_summary("fast"), "400 ms of silence (250–1000 ms)");
        assert_eq!(plain("`auto` picks"), "auto picks");
        let home = std::path::Path::new("/home/me");
        assert_eq!(
            tilde(std::path::Path::new("/home/me/.config/x.toml"), Some(home)),
            "~/.config/x.toml"
        );
        assert_eq!(tilde(std::path::Path::new("/etc/x"), Some(home)), "/etc/x");
        assert_eq!(
            subtitle(schema::key("secrets.api_key").unwrap()),
            "secrets: api_key"
        );
        assert_eq!(subtitle(schema::key("model.provider").unwrap()), "model.provider");
        let pages = pages();
        assert_eq!(
            cli_hint(&pages[0]).as_deref(),
            Some("parachute config set model.provider openai")
        );
        assert_eq!(
            cli_hint(pages.last().unwrap()).as_deref(),
            Some("parachute --help")
        );
        assert_eq!(keycaps("SUPER + ALT + P"), ["Super", "Alt", "P"]);
        assert_eq!(keycaps("SUPER + ALT + ESCAPE"), ["Super", "Alt", "Esc"]);
        assert!(keycaps("").is_empty());
    }
}
