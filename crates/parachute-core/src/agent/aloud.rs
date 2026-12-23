//! The short question for a risky step: what it does, and to what.
//!
//! Someone who does not look at the screen decides on these words alone. So they name the action
//! and its target, and when they cannot (a name that may be a secret, a command that does more than a
//! sentence can say) they say so first, instead of sounding harmless.

use super::confidential::holds_secret;
use super::consent::{THEN, clear_yes};
use super::plan::{self, PlanDecision, word_list};
use super::policy::About;
use super::shell_words;

/// Said before a question whose target is not read out.
const NOT_NAMED: &str = "I won't read the name out, so look at the pill first.";
/// Said before a question about a control that nothing on the screen explains.
const LOOK: &str = "Look at the screen first.";
const NO_RECIPIENT: &str = "I can't tell who gets it.";
/// Said before the question of a payment. The front ends hold to it: see [`About::payment`].
const PAYMENT: &str = "This is a payment, so it needs a tap on the pill.";

/// Verbs of risky controls that make a question with "it": "Delete it?".
const VERBS: &[&str] = &[
    "delete",
    "remove",
    "erase",
    "send",
    "reply",
    "post",
    "publish",
    "submit",
    "share",
    "discard",
    "uninstall",
    "install",
    "buy",
    "order",
    "book",
    "transfer",
    "archive",
    "block",
    "reset",
    "clear",
    "cancel",
    "overwrite",
    "replace",
    "format",
    "unsubscribe",
    "subscribe",
    "forward",
];

/// First words of buttons that move money: only for these the price may stand elsewhere.
const PAYS: &[&str] = &[
    "pay", "buy", "order", "purchase", "book", "checkout", "place", "confirm", "transfer", "withdraw",
    "donate", "bid", "sell", "reserve", "top", "complete",
];

/// What to say for the risky step `what` (the text of
/// [`Approver::approve`](super::policy::Approver::approve)). `subject` is the thing the step is
/// about when the platform knows it ("Mum"), else empty.
///
/// All of it holds text from the screen or from a model. Only short plain names are read out
/// ([`speakable`]); the pill shows the rest.
pub fn question(what: &str, subject: &str, about: &About) -> String {
    let what = what.trim();
    let app = app_name(&about.app);
    let to = speakable(&about.to);
    let place = |lead: &str| app.as_ref().map_or(String::new(), |a| format!("{lead}{a}"));
    let mut ask = if what.starts_with("open an address at ") {
        return "Open a web address with some of your terminal text in it?".into();
    } else if let Some(cmd) = what.strip_prefix("run `") {
        shell_words::question(inside(cmd), true)
    } else if let Some(label) = what.strip_prefix("click \"").and_then(|l| l.split('"').next()) {
        // Before the rest: a label is the app's text, and could hold any of the words below.
        press(label, subject, to.as_deref(), app.as_deref())
    } else if let Some(cmd) = what.strip_prefix("type `") {
        // What is typed may also answer a program, such as one that asks for a password.
        shell_words::question(inside(cmd), false)
    } else if what.contains("(may send a message)") {
        match to {
            Some(to) => format!("Send your message to {to}{}?", place(", in ")),
            None => format!("{NO_RECIPIENT} Send your message{}?", place(" in ")),
        }
    } else if what.contains("(a payment page)") {
        format!(
            "Look at the amount first. Press Enter on the payment page{}?",
            place(" in ")
        )
    } else if what.contains("(deletes for good)") {
        format!("{LOOK} Delete what's selected{} for good?", place(" in "))
    } else if what.contains("(a terminal: runs") {
        format!("{LOOK} Run what's typed in the terminal?")
    } else if let Some(label) = what
        .split("it may click \"")
        .nth(1)
        .and_then(|l| l.split('"').next())
    {
        match speakable(label) {
            Some(l) => format!("Press a button that may be {}{}?", capital(&l), place(", in ")),
            None => format!("{LOOK} Press a button{}?", place(" in ")),
        }
    } else {
        format!("{LOOK} Press the button I marked{}?", place(" in "))
    };
    if what.contains("may carry text from the terminal") {
        ask = format!("It would share some of your terminal text. {ask}");
    }
    if about.payment {
        ask = format!("{PAYMENT} {ask}");
    }
    ask
}

/// A command between its backticks, without what the step says after it.
fn inside(cmd: &str) -> &str {
    cmd.rsplit_once('`').map_or(cmd, |(c, _)| c)
}

/// Pressing the control called `label`.
fn press(label: &str, subject: &str, to: Option<&str>, app: Option<&str>) -> String {
    let words = word_list(label);
    let lower = words.join(" ");
    let named = speakable(subject);
    let place = app.map_or(String::new(), |a| format!(" in {a}"));
    let verb = words.first().map(String::as_str).unwrap_or_default();
    let hidden = named.is_none() && !subject.trim().is_empty();
    match (lower.as_str(), &named) {
        ("call", Some(who)) => return format!("Call {who}?"),
        ("call", None) if hidden => return format!("{NOT_NAMED} Make the call{place}?"),
        ("call", None) => return format!("{LOOK} Make the call{place}?"),
        ("sign out" | "log out", _) => return format!("Sign you out{place}?").replace(" in ", " of "),
        _ => {}
    }
    let sends = matches!(verb, "send" | "reply" | "submit" | "post" | "forward");
    let in_app = place.replacen(" in ", ", in ", 1);
    // The price on the button. One in the subject is what the thing cost ("Invoice $49.00"), and
    // only a button that pays means it.
    let pays = PAYS.contains(&verb);
    if let Some(price) = amount(label).or_else(|| amount(subject).filter(|_| pays)) {
        let to = to.map_or(String::new(), |t| format!(" to {t}"));
        // The label's own verb: "Withdraw $500" pays nobody.
        let before = label
            .split(|c: char| c.is_ascii_digit())
            .next()
            .unwrap_or_default();
        let before = before.trim_matches(|c: char| !c.is_alphanumeric());
        return match speakable(before) {
            Some(b) if matches!(verb, "place" | "confirm" | "complete" | "top") => {
                format!("{}, {price}{to}{place}?", capital(&b))
            }
            _ if VERBS.contains(&verb) || pays => format!("{} {price}{to}{place}?", capital(verb)),
            _ => format!("Pay {price}{to}{place}?"),
        };
    }
    if verb == "pay" {
        return format!("Look at the amount first. Pay for it{place}?");
    }
    if words.len() == 1 && VERBS.contains(&verb) {
        let verb = capital(verb);
        return match (named, to) {
            (_, Some(to)) if sends => format!("{verb} it to {to}{in_app}?"),
            (Some(it), None) if verb == "Send" => format!("{NO_RECIPIENT} {verb} {it}?"),
            (Some(it), _) => format!("{verb} {it}?"),
            _ if hidden => format!("{NOT_NAMED} {verb} it{place}?"),
            _ if verb == "Send" => format!("{NO_RECIPIENT} {verb} it{place}?"),
            _ => format!("{LOOK} {verb} it{place}?"),
        };
    }
    // "Send message", and to whom.
    let told = lower.split(' ').any(|w| w == "to") || !matches!(verb, "send" | "reply" | "forward");
    // "Delete contact", and which one.
    let known = named
        .as_ref()
        .is_some_and(|n| lower.contains(&word_list(n).join(" ")));
    let which = match &named {
        Some(it) if !known => format!(" {it}"),
        _ => String::new(),
    };
    match speakable(label) {
        // "Empty trash", "Buy now", "Delete 3 files": the label is the question.
        Some(l) if words.len() > 1 => {
            let l = capital(&l);
            match to {
                Some(to) if sends && !lower.contains(" to ") => format!("{l} to {to}{in_app}?"),
                None if !told => format!("{NO_RECIPIENT} {l}{place}?"),
                _ if hidden => format!("{NOT_NAMED} {l}{place}?"),
                _ if !which.is_empty() => format!("{l},{which}{in_app}?"),
                _ if words.len() == 2
                    && matches!(verb, "delete" | "remove" | "erase" | "block" | "uninstall") =>
                {
                    format!("{LOOK} {l}{place}?")
                }
                _ => format!("{l}{place}?"),
            }
        }
        // A word the lists do not know, maybe of another language.
        Some(l) if hidden => format!("{NOT_NAMED} Press {}{place}?", capital(&l)),
        Some(l) if !which.is_empty() => format!("Press {}, for{which}{in_app}?", capital(&l)),
        Some(l) => format!("{LOOK} Press {}{place}?", capital(&l)),
        // The control has a verb we know, but the rest is not for reading out.
        None if VERBS.contains(&verb) => format!("{NOT_NAMED} {} it{place}?", capital(verb)),
        None => format!("{LOOK} Press the button I marked{place}?"),
    }
}

/// The sum of money in `label`: "$49.00" of "Pay $49.00 now", "12 €", "500.000 ₫".
pub(super) fn amount(label: &str) -> Option<String> {
    const SIGNS: &[char] = &['$', '€', '£', '¥', '₫', '₹', '₩', '₽', '₺', '฿', 'đ'];
    const CODES: &[&str] = &[
        "usd", "eur", "gbp", "vnd", "jpy", "chf", "aud", "cad", "sgd", "inr", "pln", "dollars", "euros",
        "pounds", "đồng",
    ];
    let chars: Vec<char> = label.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        if !chars[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let end = chars[at..]
            .iter()
            .position(|c| !(c.is_ascii_digit() || matches!(c, '.' | ',')))
            .map_or(chars.len(), |n| at + n);
        let number: String = chars[at..end].iter().collect();
        let number = number.trim_end_matches(['.', ',']);
        let before = chars[..at].iter().rev().find(|c| !c.is_whitespace());
        let after: String = chars[end..].iter().collect();
        let after = after.trim_start();
        let code: String = after.chars().take_while(|c| c.is_alphabetic()).collect();
        // "x9$k" is no price.
        let alone = (at == 0 || !chars[at - 1].is_alphanumeric())
            && !matches!((chars.get(end), chars.get(end + 1)), (Some(s), Some(n)) if SIGNS.contains(s) && n.is_alphanumeric());
        if alone && number.len() <= 14 {
            if let Some(sign) = before.filter(|c| SIGNS[..10].contains(c)) {
                return Some(format!("{sign}{number}"));
            }
            if let Some(sign) = after.chars().next().filter(|c| SIGNS.contains(c))
                && (sign != 'đ' || code == "đ")
            {
                return Some(format!("{number} {sign}"));
            }
            if CODES.contains(&code.to_lowercase().as_str()) {
                return Some(format!("{number} {code}"));
            }
        }
        at = end;
    }
    None
}

/// "org.telegram.desktop" → "Telegram", "Slack" → "Slack". `None` when it is no plain name.
fn app_name(id: &str) -> Option<String> {
    const NOT_NAMES: &[&str] = &[
        "com",
        "org",
        "net",
        "io",
        "dev",
        "app",
        "apps",
        "de",
        "uk",
        "co",
        "google",
        "android",
        "gnome",
        "kde",
        "desktop",
        "client",
        "mobile",
        "main",
        "stable",
        "microsoft",
        "browser",
    ];
    let id = id.trim();
    let name = if id.contains('.') && !id.contains(' ') {
        id.split('.')
            .rfind(|p| !NOT_NAMES.contains(&p.to_lowercase().as_str()))?
    } else {
        id
    };
    let name = if name.eq_ignore_ascii_case("nautilus") {
        "Files"
    } else {
        name
    };
    speakable(name).map(|n| capital(&n))
}

pub(super) fn capital(text: &str) -> String {
    let mut c = text.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// `text` if it can be read out: at most five plain words, 40 characters. Not something that
/// names or looks like a password, a code or a number of an account ("hunter2", "x9$k", "4111 1111"), and
/// nothing with a word that is a yes, which the microphone could hear back.
pub(super) fn speakable(text: &str) -> Option<String> {
    let text = text
        .trim()
        .trim_end_matches(['.', '…', '!', '?', ':'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let words: Vec<&str> = text.split(' ').collect();
    let plain = |w: &&str| {
        let digits = w.chars().filter(char::is_ascii_digit).count();
        let letters = w.chars().filter(|c| c.is_alphabetic()).count();
        w.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '\'' | '’' | '-'))
            && (digits == 0 && letters > 0 || digits <= 3 && letters <= 2)
            && w.chars().count() <= 16
    };
    let numbers = words
        .iter()
        .filter(|w| w.contains(|c: char| c.is_ascii_digit()))
        .count();
    let ok = !text.is_empty()
        && words.len() <= 5
        && text.chars().count() <= 40
        && numbers <= 1
        && words.iter().all(plain)
        && !holds_secret(&text)
        && !holds_a_yes(&text);
    ok.then_some(text)
}

/// True when some run of words in `text` would be taken for a yes.
pub fn holds_a_yes(text: &str) -> bool {
    let words = word_list(text);
    (0..words.len()).any(|i| {
        (i + 1..=words.len().min(i + 6)).any(|j| {
            let piece = words[i..j].join(" ");
            clear_yes(&piece, "") || plan::interpret(&piece) == PlanDecision::Approve
        })
    })
}

/// Joins what a command does into one question.
pub(super) fn steps(parts: &[String]) -> String {
    capital(&parts.join(THEN))
}

/// The notes [`shell_words`] puts before its question.
pub(super) const fn not_named() -> &'static str {
    NOT_NAMED
}
