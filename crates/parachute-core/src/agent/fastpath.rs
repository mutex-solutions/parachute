//! The fast path for "Open X ...": start the app before the first model call.
//!
//! Most everyday requests begin by naming an app. Waiting about two seconds for the planner to
//! answer `{"open": "X"}` is dead time on screen, and it costs a second model call to look at
//! the app once it is there. When the task plainly starts with "open <an installed app>", the
//! runtime opens it at once, so something happens on screen in the first tenth of a second and
//! the first thing the planner sees is the app itself. When the task asks for nothing else, the
//! done-checker alone decides and no planner call is made.
//!
//! The parse is deliberately narrow: an opening verb, an optional article, then a name the
//! platform confirms as exactly one installed app ([`super::Platform::can_open`]). Anything
//! else ("open the file report.txt", "open a new tab") goes to the planner as before.

/// What the start of a task asks to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    /// Names to try, longest first: "LibreOffice Writer", then "LibreOffice".
    pub candidates: Vec<String>,
    /// Words of the task after the opening verb and article, as written.
    words: Vec<String>,
    /// The task has more lines after the first.
    more: bool,
}

const VERBS: &[&str] = &["open", "launch", "start"];
const POLITE: &[&str] = &[
    "please",
    "hey",
    "ok",
    "okay",
    "now",
    "parachute",
    "can",
    "could",
    "you",
];
const ARTICLES: &[&str] = &["the", "my", "up"];
const SUFFIXES: &[&str] = &["app", "application", "window", "program"];
/// Words that end an app's name.
const STOPS: &[&str] = &[
    "and",
    "then",
    "to",
    "in",
    "on",
    "with",
    "for",
    "at",
    "from",
    "so",
    "but",
    "app",
    "application",
    "window",
    "program",
    "please",
];

/// Words that may follow an app's name and leave the request to open it as it is.
const GOES_ON: &[&str] = &["and", "then", "to", "in", "on", "with", "for", "at", "from", "so"];
/// Words that put a condition or another time on the request.
const CONDITIONS: &[&str] = &[
    "if", "unless", "only", "when", "whenever", "once", "after", "before", "until", "later", "tomorrow",
    "tonight", "but", "not", "except", "instead",
];

fn clean(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).to_string()
}

/// Reads the app a task starts by opening, if it starts that way.
pub fn opening(task: &str) -> Option<Opening> {
    // An approved plan follows the request on lines of its own: not part of an app's name.
    let task = task.trim();
    let (line, more) = task.split_once('\n').unwrap_or((task, ""));
    let mut words = line.split_whitespace().peekable();
    while words
        .peek()
        .is_some_and(|w| POLITE.contains(&clean(w).to_lowercase().as_str()))
    {
        words.next();
    }
    if !VERBS.contains(&clean(words.next()?).to_lowercase().as_str()) {
        return None;
    }
    while words
        .peek()
        .is_some_and(|w| ARTICLES.contains(&clean(w).to_lowercase().as_str()))
    {
        words.next();
    }
    let rest: Vec<String> = words.map(String::from).collect();
    let mut name: Vec<String> = Vec::new();
    for w in rest.iter().take(3) {
        let c = clean(w);
        if c.is_empty() || STOPS.contains(&c.to_lowercase().as_str()) {
            break;
        }
        name.push(c);
        // "Files," or "Files." ends the name.
        if w.ends_with(|c: char| !c.is_alphanumeric()) {
            break;
        }
    }
    if name.is_empty() {
        return None;
    }
    let candidates = (1..=name.len()).rev().map(|n| name[..n].join(" ")).collect();
    Some(Opening {
        candidates,
        words: rest,
        more: !more.trim().is_empty(),
    })
}

/// True when an app map names a link that opens the app at the right place.
pub fn offers_link(map: &str) -> bool {
    ["tel:", "smsto:", "mailto:", "://"]
        .iter()
        .any(|l| map.contains(l))
}

impl Opening {
    /// True when the task asks to open `app` (one of the candidates) now and in any case: the name
    /// ends there ("Open Calculator Plus" does not name Calculator), and no condition follows it
    /// ("only if Settings is open") before the task goes on to its next part.
    pub fn is_plain(&self, app: &str) -> bool {
        let n = app.split_whitespace().count();
        let ends = |w: &String| w.ends_with(|c: char| !c.is_alphanumeric());
        let mut ended = self.words.get(n.wrapping_sub(1)).is_some_and(ends);
        for (i, w) in self.words.iter().skip(n).enumerate() {
            let c = clean(w).to_lowercase();
            let c = c.as_str();
            if CONDITIONS.contains(&c) {
                return false;
            }
            if i == 0 && !ended && ![GOES_ON, SUFFIXES, POLITE].iter().any(|set| set.contains(&c)) {
                return false;
            }
            // The next part of the task: only a condition right at its start concerns the opening.
            if matches!(c, "and" | "then") || ended {
                let next = self.words.get(n + i + 1).map(|w| clean(w).to_lowercase());
                return ended || !next.is_some_and(|w| CONDITIONS.contains(&w.as_str()));
            }
            ended = ends(w);
        }
        true
    }

    /// True when the task asks for nothing but opening `app` (one of the candidates):
    /// "Open the calculator.", "open Files app please".
    pub fn is_whole_task(&self, app: &str) -> bool {
        let n = app.split_whitespace().count();
        !self.more
            && self.words.iter().skip(n).all(|w| {
                let c = clean(w).to_lowercase();
                c.is_empty() || SUFFIXES.contains(&c.as_str()) || POLITE.contains(&c.as_str())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(task: &str) -> Option<String> {
        opening(task).map(|o| o.candidates[0].clone())
    }

    #[test]
    fn reads_the_app_a_task_opens() {
        assert_eq!(
            first("Open the Files app and go to Pictures.").as_deref(),
            Some("Files")
        );
        assert_eq!(first("Open the calculator.").as_deref(), Some("calculator"));
        assert_eq!(
            opening("Open LibreOffice Writer and type Hello").map(|o| o.candidates),
            Some(vec!["LibreOffice Writer".to_string(), "LibreOffice".to_string()])
        );
        assert_eq!(
            first("please launch Settings, then turn on Dark theme").as_deref(),
            Some("Settings")
        );
        assert_eq!(
            first("Open Chrome and go to example.com.").as_deref(),
            Some("Chrome")
        );
    }

    #[test]
    fn other_tasks_are_left_to_the_planner() {
        assert_eq!(opening("What is the date today?"), None);
        assert_eq!(opening("Switch to the Chromium window"), None);
        assert_eq!(opening("In the terminal, open vim"), None);
        assert_eq!(opening("Open"), None);
        // Parsed, but no platform has an app called "a" or "a new tab": `can_open` says no.
        assert_eq!(first("Open a new tab in Chromium").as_deref(), Some("a new tab"));
    }

    #[test]
    fn knows_a_map_with_a_deep_link() {
        assert!(offers_link(
            r#"Fastest way: {"open":"smsto:<number>"} opens the conversation"#
        ));
        assert!(offers_link(r#"{"open":"https://example.com"}"#));
        assert!(!offers_link(
            "Settings. First screen: Search settings, Network & internet"
        ));
    }

    #[test]
    fn knows_when_opening_is_the_whole_task() {
        let whole = |task: &str, app: &str| opening(task).is_some_and(|o| o.is_whole_task(app));
        assert!(whole("Open the calculator.", "calculator"));
        assert!(whole("open Files app please", "Files"));
        assert!(whole("Open LibreOffice Writer", "LibreOffice Writer"));
        assert!(!whole("Open LibreOffice Writer", "LibreOffice"));
        assert!(!whole("Open the Files app and go to Pictures.", "Files"));
        assert!(!whole("Open Settings, then turn on Dark theme", "Settings"));
    }
}
