//! The two halves of leaking a secret: a shell command that puts one on the screen the model
//! reads, and a web address that carries it away. Both ask the user first.
//!
//! These are checks on text, not a sandbox. They err on the side of asking.
use crate::{Action, Effect, Ui};

/// Files and folders whose content is a secret. A shell pattern that matches one counts too.
const PRIVATE: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".password-store",
    "keyrings",
    ".netrc",
    ".pgpass",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".bash_history",
    ".zsh_history",
    ".env",
    ".envrc",
    "x.env",
    "env",
    "env.migrated",
    "environ",
    "secrets.toml",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
];

/// True if `cmd`, made of commands that only read, may print a key or another secret.
pub fn reads_secret(cmd: &str) -> bool {
    // `$'\x2e'` and `${!name}` hide what they stand for.
    cmd.contains("$'") || cmd.contains("${!") || expands_secret(cmd) || {
        cmd.split([';', '&', '|', '\n', '\r']).any(|part| {
            // The shell drops quotes and backslashes before it looks for the file.
            let plain = part.replace(['\'', '"', '\\'], "");
            let words: Vec<&str> = plain.split_whitespace().collect();
            words.split_first().is_some_and(|(prog, args)| match *prog {
                "env" => true,
                // These tell names and sizes, not contents.
                "ls" | "stat" | "mkdir" | "touch" | "which" | "pwd" => false,
                "find" => args.contains(&"-files0-from"),
                "ps" => ps_shows_environment(args),
                "grep" => grep_is_wide(args) || args.iter().any(|w| is_private(w)),
                "rg" => args.iter().any(|w| rg_looks_everywhere(w) || is_private(w)),
                _ => args.iter().any(|w| is_private(w)),
            })
        })
    }
}

/// `$OPENAI_API_KEY`, `${GITHUB_TOKEN}`; or a variable in the middle of a path (`~/.s${x}sh`).
fn expands_secret(cmd: &str) -> bool {
    let known = ["${HOME}", "${PWD}", "$HOME", "$PWD"]
        .iter()
        .fold(cmd.to_string(), |c, v| c.replace(v, "~"));
    known.split_whitespace().any(|word| {
        word.match_indices('$').any(|(i, _)| {
            let after = word[i + 1..].trim_start_matches(['{', '#']);
            let name: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>()
                .to_uppercase();
            let secret = ["KEY", "TOKEN", "SECRET", "PASS", "CREDENTIAL"]
                .iter()
                .any(|s| name.contains(s));
            // `$""` is an empty text to the shell; a `$` that ends a quoted word is just a `$`.
            let expands = after.starts_with(|c: char| c.is_ascii_alphanumeric() || "_@*".contains(c))
                || after.strip_prefix('"').is_some_and(|rest| !rest.is_empty());
            secret || (expands && word.contains(['/', '.']))
        })
    })
}

/// True if `word` names, or as a pattern can match, a private file or something inside a
/// private folder.
fn is_private(word: &str) -> bool {
    if word.contains('{') && (word.contains(',') || word.contains("..")) {
        return true; // `{a,b}` makes several words of one
    }
    let parts: Vec<&str> = word.split(['/', '=', ':', '<', ',']).collect();
    let named = parts.iter().any(|p| {
        p.starts_with(".env")
            || [".env", ".pem", ".key", ".kdbx"].iter().any(|end| p.ends_with(end))
            // A bare `*` means "the files here"; entering a private folder has asked already.
            || (p.contains(|c| !"*?".contains(c)) && PRIVATE.iter().any(|name| matches(p, name)))
    });
    let config = parts
        .windows(2)
        .any(|w| matches(w[0], ".config") && matches(w[1], "parachute"));
    let proc = word.starts_with('/')
        && parts.get(1).is_some_and(|p| matches(p, "proc"))
        && parts.last().is_some_and(|p| matches(p, "environ"));
    named || config || proc
}

/// Shell pattern match of one path part. `[...]` counts as any character. As in the shell, a
/// leading dot must be written out.
fn matches(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some(('*', rest)) => (0..=n.len()).any(|i| go(rest, &n[i..])),
            Some(('[', rest)) if rest.contains(&']') => {
                let end = rest.iter().position(|c| *c == ']').unwrap_or(0);
                !n.is_empty() && go(&rest[end + 1..], &n[1..])
            }
            Some((c, rest)) => n.first().is_some_and(|x| *c == '?' || c == x) && go(rest, &n[1..]),
        }
    }
    if name.starts_with('.') && !pattern.starts_with('.') {
        return false;
    }
    go(
        &pattern.chars().collect::<Vec<_>>(),
        &name.chars().collect::<Vec<_>>(),
    )
}

/// `ps e`, `ps auxe`: the option `e` without a dash prints each program's environment.
fn ps_shows_environment(args: &[&str]) -> bool {
    args.iter().enumerate().any(|(i, w)| {
        let value =
            i > 0 && args[i - 1].starts_with('-') && args[i - 1].ends_with(|c| "CuUpogGtO".contains(c));
        !value && w.contains('e') && w.chars().all(|c| c.is_ascii_alphabetic())
    })
}

/// `grep -r` over the home folder, or over "here", which can be the home folder.
fn grep_is_wide(args: &[&str]) -> bool {
    let recursive = args.iter().any(|w| {
        w.contains("recurs") || (w.starts_with('-') && !w.starts_with("--") && w.contains(['r', 'R']))
    });
    // The first one is the pattern.
    let mut places = args.iter().filter(|w| !w.starts_with('-')).skip(1).peekable();
    recursive && (places.peek().is_none() || places.any(|p| is_wide(p)))
}

fn is_wide(place: &str) -> bool {
    let parts: Vec<&str> = place.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let home = parts
        .first()
        .is_some_and(|p| p.starts_with('~') || p.starts_with('$'));
    let below = parts.len() - usize::from(home);
    below == 0
        || parts.contains(&"..")
        || (place.starts_with('/') && below <= 2)
        || (below == 1 && parts.last().is_some_and(|p| p.contains(['*', '?', '['])))
        || parts.last().is_some_and(|p| matches(p, ".config"))
}

/// ripgrep leaves hidden and ignored files alone unless told otherwise.
fn rg_looks_everywhere(word: &str) -> bool {
    ["--hidden", "--no-ignore", "--unrestricted"]
        .iter()
        .any(|o| word.starts_with(o))
        || (word.starts_with('-') && !word.starts_with("--") && word.contains(['u', '.']))
}

/// The question to ask when `effect` puts a web address with text from the agent's terminal into
/// the window in front, or presses Enter on one. It names the site only: it goes into logs too.
pub fn leak(ui: &Ui, effect: &Effect) -> Option<String> {
    let terminal = ui.terminal.as_deref().filter(|t| !t.trim().is_empty())?;
    let text = match effect {
        Effect::Act {
            action: Action::SetValue(text),
            ..
        }
        | Effect::Type { text, .. }
        | Effect::Open(text) => text,
        Effect::Key { chord, .. } if super::policy::is_enter(chord) => {
            &ui.nodes.iter().find(|n| ui.focus == Some(n.id))?.value
        }
        _ => return None,
    };
    let text = text.trim();
    // What follows an address at the start belongs to it: the browser encodes the spaces.
    let first = address(text).map(|a| (a, text));
    let others = text.split_whitespace().filter_map(|w| address(w).map(|a| (a, w)));
    first.into_iter().chain(others).find_map(|(host, url)| {
        carries(url, host, terminal).then(|| {
            let site: Vec<String> = host
                .rsplit('.')
                .take(3)
                .map(|l| l.chars().take(20).collect())
                .collect();
            let site = site.into_iter().rev().collect::<Vec<_>>().join(".");
            format!("open an address at {site} that may carry text from the terminal")
        })
    })
}

/// The host of the web address `text` starts with: `https://host...` or `host.tld/...`.
fn address(text: &str) -> Option<&str> {
    let (scheme, rest) = text.split_once("://").map_or((false, text), |(s, r)| {
        let named = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
        if named { (true, r) } else { (false, text) }
    });
    let end = rest.find(['/', '?', '#']);
    if !scheme && end.is_none() {
        return None;
    }
    let host = &rest[..end.unwrap_or(rest.len())];
    let host = host.rsplit('@').next().unwrap_or(host);
    let valid = host.starts_with(|c: char| c.is_alphanumeric())
        && !host.contains(char::is_whitespace)
        && (scheme || host.contains('.'));
    valid.then_some(host)
}

/// True if `url` holds a piece of `terminal`, or a long code that could be one in disguise.
fn carries(url: &str, host: &str, terminal: &str) -> bool {
    let squeeze = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let terminal = squeeze(terminal);
    let after = url.split_once(host).map_or("", |(_, r)| r);
    let (path, query) = after.split_at(after.find(['?', '#']).unwrap_or(after.len()));
    let shared = |part: &str, len: usize, digits: bool| {
        [part.to_string(), decode(part), decode(&part.replace('+', " "))]
            .iter()
            .any(|p| {
                let chars: Vec<char> = squeeze(p).chars().collect();
                chars.windows(len).any(|w| {
                    (!digits || (w.iter().any(char::is_ascii_digit) && w.iter().any(|c| c.is_alphabetic())))
                        && terminal.contains(&w.iter().collect::<String>())
                })
            })
    };
    // A short one, such as a password, only as a whole value.
    let value = query.split(['?', '#', '&', '=']).map(decode).any(|v| {
        v.chars().count() >= 6
            && v.contains(|c: char| !c.is_alphabetic())
            && terminal.split(' ').any(|w| w == v)
    });
    value || shared(query, 12, false) || shared(path, 16, true) || has_code(query) || has_code(host)
}

/// A run of 20 or more letters and digits: a token, or text in base64 or hex.
fn has_code(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|run| run.len() >= 20 && run.contains(|c: char| c.is_ascii_digit()))
}

/// Percent-decoding.
fn decode(text: &str) -> String {
    let b = text.as_bytes();
    let hex = |i: usize| b.get(i).and_then(|c| (*c as char).to_digit(16));
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
