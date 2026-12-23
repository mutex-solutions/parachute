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
const WITH_NUMBER: &[&str] = &["code", "codes", "mã", "key", "login"];

/// True when `text` names a secret, or holds something that looks like one.
pub fn holds_secret(text: &str) -> bool {
    let words = word_list(text);
    let joined = format!(" {} ", words.join(" "));
    let digits = |w: &str| w.chars().filter(char::is_ascii_digit).count();
    words.iter().any(|w| SECRETS.contains(&w.as_str()))
        || SECRET_PHRASES.iter().any(|p| joined.contains(&format!(" {p} ")))
        || words.iter().any(|w| WITH_NUMBER.contains(&w.as_str())) && words.iter().any(|w| digits(w) >= 3)
        || text.split_whitespace().any(looks_generated)
        || long_number(text)
}

/// "sk-4fTq9ZxA…", "s3cr3t-Pass", "ghp_x1…": letters and digits mixed the way no name is.
fn looks_generated(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    // An address, a path or a file name says what it is.
    if word.contains(['/', '@']) || word.contains("://") {
        return false;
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
        ] {
            assert!(!holds_secret(t), "{t}");
        }
    }
}
