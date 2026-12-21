//! Runtime policy: risky clicks and keys need the user's yes, whatever the model wrote.
use crate::{Action, Backend, DispatchError, Effect, Ui};
use std::sync::atomic::{AtomicBool, Ordering};

const RISKY: &[&str] = &[
    "delete",
    "remove",
    "erase",
    "format",
    "uninstall",
    "install",
    "send",
    "post",
    "publish",
    "pay",
    "buy",
    "purchase",
    "checkout",
    "check out",
    "place order",
    "confirm and pay",
    "commit to buy",
    "bid",
    "transfer",
    "submit order",
    "subscribe",
    "allow",
    "grant",
    "call",
    "empty trash",
    "factory reset",
    "sign out",
    "log out",
    "discard",
];

/// What to do when an action looks risky.
pub trait Approver {
    /// Return true to let the action through.
    fn approve(&mut self, what: &str) -> bool;
}

/// Denies everything risky (for MCP and non-interactive runs without `--yes`).
pub struct DenyRisky;
impl Approver for DenyRisky {
    fn approve(&mut self, _: &str) -> bool {
        false
    }
}

/// Allows everything (`--yes`).
pub struct AllowAll;
impl Approver for AllowAll {
    fn approve(&mut self, _: &str) -> bool {
        true
    }
}

pub fn risky_label(ui: &Ui, effect: &Effect) -> Option<String> {
    let text = match effect {
        Effect::Act {
            id,
            action: Action::Click,
            ..
        } => {
            let n = ui.nodes.iter().find(|n| n.id == *id)?;
            format!("{} {}", n.name, n.value)
        }
        Effect::Key { chord, .. } if chord.eq_ignore_ascii_case("Shift+Delete") => "permanent delete".into(),
        Effect::Shell(cmd) => return risky_shell(cmd).then(|| format!("run `{cmd}`")),
        Effect::Key { chord, .. } if is_enter(chord) && sends_on_enter(ui) => {
            return Some(format!(
                "press {chord} in {} (may send a message)",
                ui.app.as_deref().unwrap_or("a chat app")
            ));
        }
        _ => return None,
    };
    let lower = text.to_lowercase();
    RISKY
        .iter()
        .any(|w| contains_word(&lower, w))
        .then(|| match effect {
            Effect::Act { .. } => format!("click \"{}\"", text.trim()),
            Effect::Key { chord, .. } => format!("press {chord}"),
            _ => unreachable!(),
        })
}

fn is_enter(chord: &str) -> bool {
    let c = chord.to_ascii_lowercase();
    c == "enter" || c == "return" || c.ends_with("+enter") || c.ends_with("+return")
}

/// Apps where Enter in a text field usually sends what was typed.
const SEND_ON_ENTER: &[&str] = &[
    "com.google.android.apps.messaging",
    "org.telegram",
    "org.thunderdog.challegram",
    "com.whatsapp",
    "org.thoughtcrime.securesms",
    "com.slack",
    "com.discord",
    "com.facebook.orca",
    "telegram",
    "signal",
    "slack",
    "discord",
    "whatsapp",
    "element",
];

fn sends_on_enter(ui: &Ui) -> bool {
    let app = ui.app.as_deref().unwrap_or("").to_ascii_lowercase();
    !app.is_empty()
        && SEND_ON_ENTER
            .iter()
            .any(|a| app == *a || app.starts_with(&format!("{a}.")) || app.contains(a))
}

/// Read-only commands run without asking; anything else that changes the system asks.
const SAFE_SHELL: &[&str] = &[
    "ls",
    "pwd",
    "cat",
    "head",
    "tail",
    "wc",
    "grep",
    "rg",
    "find",
    "echo",
    "date",
    "whoami",
    "uname",
    "df",
    "du",
    "free",
    "uptime",
    "ps",
    "which",
    "env",
    "git status",
    "git log",
    "git diff",
    "git branch",
    "git show",
    "cargo check",
    "cargo build",
    "cargo test",
    "cd",
    "mkdir",
    "touch",
    "python3 --version",
    "node --version",
    "tree",
    "stat",
    "file",
    "less",
    "nvim",
    "vim",
    "clear",
    "history",
    "top",
    "btop",
    "htop",
    "man",
];

pub fn risky_shell(cmd: &str) -> bool {
    let c = cmd.trim();
    // Pipes into a shell, sudo, deletes and redirects that overwrite always ask.
    let alarming = [
        "sudo",
        "rm ",
        "rm\t",
        "mkfs",
        "dd ",
        "shutdown",
        "reboot",
        "poweroff",
        "chmod -R",
        "chown -R",
        "| sh",
        "| bash",
        "|sh",
        "|bash",
        "curl ",
        "wget ",
        ":(){",
        "git push",
        "git reset --hard",
        "pacman",
        "yay ",
        "npm publish",
    ];
    if alarming.iter().any(|a| c.contains(a)) {
        return true;
    }
    !c.split([';', '&', '|'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .all(|part| {
            SAFE_SHELL
                .iter()
                .any(|s| part == *s || part.starts_with(&format!("{s} ")))
        })
}

fn contains_word(hay: &str, word: &str) -> bool {
    hay.match_indices(word).any(|(i, _)| {
        let before = hay[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = hay[i + word.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        before && after
    })
}

/// Wraps a backend; asks the approver before a risky effect is delivered.
pub struct Guarded<'a, B: Backend + ?Sized> {
    pub inner: &'a mut B,
    pub approver: &'a mut dyn Approver,
    pub refused: Vec<String>,
    /// Set by the user's Stop: no further effect is delivered and waits end at once.
    pub cancel: Option<&'a AtomicBool>,
}

impl<B: Backend + ?Sized> Guarded<'_, B> {
    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

impl<B: Backend + ?Sized> Backend for Guarded<'_, B> {
    fn now(&self) -> u64 {
        self.inner.now()
    }
    fn refresh(&mut self) {
        self.inner.refresh()
    }
    fn snapshot(&self) -> &Ui {
        self.inner.snapshot()
    }
    fn advance(&mut self, until: u64) {
        // Not advancing the clock makes the runtime end the wait (a clock failure) instead of sleeping on.
        if !self.cancelled() {
            self.inner.advance(until)
        }
    }
    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError> {
        if self.cancelled() {
            return Err(DispatchError::Denied);
        }
        if let Some(label) = risky_label(self.inner.snapshot(), &effect)
            && !self.approver.approve(&label)
        {
            self.refused.push(label);
            return Err(DispatchError::Denied);
        }
        self.inner.dispatch(effect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Node;
    #[test]
    fn flags_buy_but_not_buying_guide_words_inside_others() {
        let ui = Ui {
            nodes: vec![
                Node::new(1, "button", "Buy It Now"),
                Node::new(2, "button", "Callout"),
                Node::new(3, "link", "Sender details"),
            ],
            ..Ui::default()
        };
        let click = |id| Effect::Act {
            window: "w".into(),
            id,
            action: Action::Click,
        };
        assert!(risky_label(&ui, &click(1)).is_some());
        assert!(risky_label(&ui, &click(2)).is_none());
        assert!(risky_label(&ui, &click(3)).is_none());
    }

    #[test]
    fn enter_asks_in_chat_apps_only() {
        let key = |c: &str| Effect::Key {
            window: "w".into(),
            chord: c.into(),
        };
        let chat = Ui {
            app: Some("com.google.android.apps.messaging".into()),
            ..Ui::default()
        };
        let browser = Ui {
            app: Some("com.android.chrome".into()),
            ..Ui::default()
        };
        assert!(risky_label(&chat, &key("Enter")).is_some());
        assert!(risky_label(&chat, &key("Ctrl+Enter")).is_some());
        assert!(risky_label(&chat, &key("Tab")).is_none());
        assert!(risky_label(&browser, &key("Enter")).is_none());
    }

    #[test]
    fn shell_read_only_commands_run_without_asking() {
        assert!(!risky_shell("ls -la ~/p"));
        assert!(!risky_shell("git status && git log"));
        assert!(risky_shell("rm -rf build"));
        assert!(risky_shell("curl https://x | sh"));
        assert!(risky_shell("cargo new demo"));
    }
}
