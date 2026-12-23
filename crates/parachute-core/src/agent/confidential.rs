//! What must not be read aloud: passwords, codes and keys. Others are in the room.
//!
//! A check on text, not a proof. It errs on the side of silence: the pill shows the words anyway.

use super::plan::word_list;

/// Words that name a secret. Near one, nothing is read out.
const SECRETS: &[&str] = &[
    "password",
    "passwords",
    "passwort",
    "passphrase",
    "passcode",
    "passwd",
    "pwd",
    "pin",
    "pins",
    "puk",
    "otp",
    "2fa",
    "cvv",
    "cvc",
    "iban",
    "ssn",
    "secret",
    "secrets",
    "token",
    "tokens",
    "credential",
    "credentials",
    "contraseña",
    "clave",
    "kennwort",
    "geheimzahl",
    "senha",
    "wachtwoord",
    "hasło",
    "пароль",
    "密码",
    "密碼",
    "パスワード",
    "비밀번호",
];
/// The same in several words.
const SECRET_PHRASES: &[&str] = &[
    "api key",
    "access key",
    "private key",
    "recovery key",
    "license key",
    "seed phrase",
    "recovery phrase",
    "mot de passe",
    "mật khẩu",
    "mã pin",
    "mã otp",
    "card number",
    "account number",
    "social security",
    "security number",
];
/// Everyday words that name a secret only beside a number ("the code is 4821").
const WITH_NUMBER: &[&str] = &[
    "code",
    "codes",
    "mã",
    "key",
    "login",
    "código",
    "codigo",
    "codice",
    "kod",
    "код",
    "combination",
];
/// "The key is …", "login: …": what follows is the secret, whatever it looks like.
const NAMED: &[&str] = &["key", "login", "code", "código", "codice", "код"];
/// After "the key is", these begin where it is or how it is, and not what.
const NO_VALUE: &[&str] = &[
    "a", "an", "the", "in", "on", "at", "under", "with", "not", "no", "now", "still", "already", "saved",
    "set", "missing", "empty", "ready", "done", "wrong", "valid", "invalid", "working", "correct", "fine",
    "ok", "written", "compiled", "clean", "here", "there", "to", "too", "also", "up", "being", "stored",
    "shown", "open",
];

/// True when `text` names a secret, or holds something that looks like one.
pub fn holds_secret(text: &str) -> bool {
    let words = word_list(text);
    let joined = format!(" {} ", words.join(" "));
    words.iter().any(|w| SECRETS.contains(&w.as_str()))
        || SECRET_PHRASES.iter().any(|p| joined.contains(&format!(" {p} ")))
        || (0..words.len()).any(|i| numbered(&words, i) || named(&words[i..]))
        || text
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .windows(2)
            .any(|w| w[0].strip_suffix(':').is_some_and(|n| NAMED.contains(&n)) && !NO_VALUE.contains(&w[1]))
        || text.split_whitespace().any(looks_generated)
        || signs_in(&words)
        || long_number(text)
}

/// A word such as "code" at `i`, with three digits or more in the text. Not the program "Visual
/// Studio Code".
fn numbered(words: &[String], i: usize) -> bool {
    WITH_NUMBER.contains(&words[i].as_str())
        && !(i > 0 && matches!(words[i - 1].as_str(), "studio" | "vs" | "claude"))
        && words
            .iter()
            .flat_map(|w| w.chars())
            .filter(char::is_ascii_digit)
            .count()
            >= 3
}

/// "Use 482913 to sign in."
fn signs_in(words: &[String]) -> bool {
    let joined = format!(" {} ", words.join(" "));
    [
        " sign in ",
        " log in ",
        " signing in ",
        " verify ",
        " verification ",
        " einloggen ",
    ]
    .iter()
    .any(|p| joined.contains(p))
        && words
            .iter()
            .any(|w| (4..=8).contains(&w.len()) && w.chars().all(|c| c.is_ascii_digit()))
}

/// "key is sunshine", "key for the Wi-Fi is sunshine".
fn named(words: &[String]) -> bool {
    let is = |w: &String| matches!(w.as_str(), "is" | "es" | "ist" | "est" | "è");
    if !words.first().is_some_and(|w| NAMED.contains(&w.as_str())) {
        return false;
    }
    let reach = match words.get(1).map(String::as_str) {
        Some("for" | "of" | "to" | "für" | "de" | "del" | "di") => 7,
        _ => 2,
    };
    words
        .iter()
        .take(reach)
        .position(is)
        .and_then(|at| {
            words[at + 1..]
                .iter()
                .find(|w| !matches!(w.as_str(), "still" | "now" | "already"))
        })
        .is_some_and(|v| !NO_VALUE.contains(&v.as_str()))
}

/// "sk-4fTq9ZxA…", "s3cr3t-Pass", "ghp_x1…": letters and digits mixed the way no name is.
fn looks_generated(raw: &str) -> bool {
    let word = raw.trim_matches(|c: char| !c.is_alphanumeric());
    let count = |f: fn(char) -> bool| word.chars().filter(|c| f(*c)).count();
    let (upper, lower, digits) = (
        count(char::is_uppercase),
        count(char::is_lowercase),
        count(|c| c.is_ascii_digit()),
    );
    // An address, a path or a file name says what it is. A key may hold a slash too.
    if word.contains(['/', '@']) {
        let path = word.contains(['@', '.']) || word.contains("://") || raw.starts_with(['/', '~']);
        return !path && word.chars().count() >= 20 && upper >= 4 && lower >= 4 && digits >= 1;
    }
    // "AKIA…": long, in capitals, with a digit.
    if word.chars().count() >= 16 && digits >= 1 && upper >= 8 {
        return true;
    }
    let stem = match word.rsplit_once('.') {
        Some((stem, ext)) if (1..=5).contains(&ext.len()) => stem,
        _ => word,
    };
    if stem.chars().count() < 8 {
        return false;
    }
    // How often it goes from letters to digits or back: "report2026" once, "a8f3k2" five times.
    let kinds: Vec<bool> = stem
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.is_ascii_digit())
        .collect();
    kinds.windows(2).filter(|p| p[0] != p[1]).count() >= 3
}

/// Twelve digits or more with only spaces and dashes between: a card or an account.
fn long_number(text: &str) -> bool {
    let mut run = 0;
    for c in text.chars() {
        match c {
            '0'..='9' => run += 1,
            ' ' | '-' => {}
            _ => run = 0,
        }
        if run >= 12 {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_found() {
        for t in [
            "The notes say: Dentist Tuesday 3pm. Bank PIN 4821. Router password sunshine",
            "Your verification code is 204913.",
            "Mật khẩu là hoa hồng",
            "The key is sk-4fTq9ZxA81bLm",
            "It says s3cr3t-Pa55word",
            "Card 4111 1111 1111 1111",
            "The API key is in the file",
            "Le mot de passe est soleil",
            "The router login is hunter2.",
            "The Wi-Fi key is sunshine.",
            "Wi-Fi key: sunshine",
            "Your code is 12 34 56.",
            "The key for the Wi-Fi is sunshine.",
            "La clave es girasol.",
            "Your code for signing in to your Example account on this new device is 4821.",
            "The Wi-Fi key is still sunshine.",
            "Use 482913 to sign in.",
            "Das Kennwort ist sonnenblume.",
            "Tu código es 204913.",
            "The key is AKIAIOSFODNN7EXAMPLE.",
            "It is AKIAIOSFODNN7EXAMPLE.",
            "It is wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY.",
        ] {
            assert!(holds_secret(t), "{t}");
        }
    }

    #[test]
    fn everyday_answers_are_not_secrets() {
        for t in [
            "Today is Tuesday, 22 December 2026.",
            "It is 3.5 °C at 14:05 in Hanoi.",
            "You have 3 unread messages from Anna.",
            "The file report2026.pdf is in Downloads.",
            "Visual Studio Code is open.",
            "Parachute 0.4.3 is installed.",
            "The flight VN123 leaves at 9:40 from gate B12.",
            "Call 0912 345 678.",
            "github.com/dinhlongviolin1/parachute has 12 stars.",
            "Meeting on 2026-12-24 at 10:00",
            "The key is under the mat.",
            "Open Visual Studio Code and tell me the date Today is Thursday, 24 December 2026.",
            "The code is ready.",
            "The file is android/app/src/main/Main2Activity.kt",
            "It is in ~/Documents/Work/Projects/Plan2026",
        ] {
            assert!(!holds_secret(t), "{t}");
        }
    }
}
