//! A shell command in a few spoken words: "Delete old and everything in it for good?".
//!
//! [`super::policy::risky_shell`] decides whether to ask; this only finds the words. It reads the
//! line roughly, and two rules make up for that: a step that destroys something is always named,
//! first, and a line it cannot follow is announced as one that must be read on the pill.

use super::aloud::{not_named, speakable, steps};
use super::private;

/// Said before the question when the line does more than the words tell.
const READ_IT: &str = "This one is hard to sum up, so read it on the pill first.";

/// One thing the line does.
struct Step {
    says: String,
    /// It destroys or overwrites something, or runs what nobody has seen: told first.
    grave: bool,
    /// Its target has a name that is not read out.
    unnamed: bool,
}

impl Step {
    fn plain(says: impl Into<String>) -> Self {
        Self {
            says: says.into(),
            grave: false,
            unnamed: false,
        }
    }
    fn grave(says: impl Into<String>) -> Self {
        Self {
            grave: true,
            ..Self::plain(says)
        }
    }
    /// "`before` the thing `after`", with `word` in the place of a name that is not read out.
    fn about(before: &str, path: &str, word: &str, after: &str) -> Self {
        let name = thing(path);
        Self {
            unnamed: name.is_none(),
            says: format!("{before} {}{after}", name.unwrap_or_else(|| word.into())),
            grave: true,
        }
    }
    fn light(self) -> Self {
        Self { grave: false, ..self }
    }
}

/// The question for the command line `line`. `is_command`: it is surely one, and not words typed
/// into a program (which may be a password), so its first word can be read out.
pub(super) fn question(line: &str, is_command: bool) -> String {
    // The step's text has its control characters written out.
    let line = line.replace("\\n", "\n").replace("\\r", "\n").replace("\\t", " ");
    let line = line.trim();
    let mut opaque = line.contains("$(") || line.contains('`') || line.contains("<(") || line.contains("${");
    let commands = split(line);
    let mut admin = false;
    let mut found: Vec<Step> = Vec::new();
    for (i, words) in commands.iter().enumerate() {
        let words = unwrap(words, &mut admin);
        let from_pipe = i > 0 && words.len() <= 2;
        let step = one(words, is_command, from_pipe, &mut opaque);
        found.extend(step);
        found.extend(redirect(words));
    }
    nets(line, &mut found, &mut admin, &mut opaque);
    if private::reads_secret(line) {
        found.push(Step::grave("show a private file or key to the model"));
    }
    let mut seen = Vec::new();
    found.retain(|s| {
        let new = !seen.contains(&s.says);
        seen.push(s.says.clone());
        new
    });
    // What reads only is not worth a word beside what does something.
    if found.len() > 1 && found.iter().any(|s| !s.says.starts_with("run ") || s.grave) && !opaque {
        found.retain(|s| s.grave || !HARMLESS.iter().any(|h| s.says == format!("run {h}")));
    }
    found.sort_by_key(|s| !s.grave);
    if found.is_empty() {
        found.push(Step::plain("run a command"));
        opaque = true;
    }
    let more = found.len().saturating_sub(3);
    let unnamed = found.iter().take(3).any(|s| s.unnamed);
    let mut parts: Vec<String> = found.iter().take(3).map(|s| s.says.clone()).collect();
    if more > 0 {
        opaque = true;
        parts.push(format!("{more} more"));
    }
    let note = if opaque {
        format!("{READ_IT} ")
    } else if unnamed {
        format!("{} ", not_named())
    } else {
        String::new()
    };
    let admin = if admin { ", as administrator" } else { "" };
    format!("{note}{}{admin}?", steps(&parts))
}

/// Programs that only read or set the scene.
const HARMLESS: &[&str] = &[
    "ls", "pwd", "cat", "head", "tail", "wc", "grep", "rg", "echo", "printf", "date", "cd", "sleep", "true",
    "find", "sort", "tee", "export", "set", "clear", "test",
];
const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "python", "python3", "perl", "node", "ruby", "php",
];

/// Commands of a line, each as its words, quotes removed.
fn split(line: &str) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.get_or_insert_default().push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '\\') => word.get_or_insert_default().extend(chars.next()),
            (None, ' ' | '\t') => words.extend(word.take()),
            // `2>&1` is one word, not the end of a command.
            (None, '&') if word.as_deref().is_some_and(|w| w.ends_with('>')) => {
                word.get_or_insert_default().push('&');
            }
            (None, ';' | '&' | '|' | '\n' | '(' | ')' | '`') => {
                words.extend(word.take());
                all.push(std::mem::take(&mut words));
            }
            (None, '>') => {
                let begun = word.as_deref().is_some_and(|w| {
                    w.ends_with('>') || !w.is_empty() && w.chars().all(|c| c.is_ascii_digit())
                });
                if !begun {
                    words.extend(word.take());
                }
                word.get_or_insert_default().push('>');
            }
            (None, c) => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    all.push(words);
    all.retain(|w| !w.is_empty());
    all
}

/// The command behind `FOO=1`, `sudo -u x`, `env`, `nohup`, `timeout 5`, `xargs -n 1`.
fn unwrap<'a>(words: &'a [String], admin: &mut bool) -> &'a [String] {
    const KEYWORDS: &[&str] = &[
        "if", "then", "else", "elif", "while", "until", "do", "!", "{", "[[",
    ];
    let mut w = words;
    while let Some(first) = w.first() {
        if KEYWORDS.contains(&first.as_str()) {
            w = &w[1..];
            continue;
        }
        let assigns = first
            .split_once('=')
            .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        let name = base(first);
        let wrapper = [
            "sudo", "doas", "pkexec", "env", "nohup", "nice", "time", "command", "exec", "xargs", "setsid",
            "timeout",
        ]
        .contains(&name);
        *admin |= matches!(name, "sudo" | "doas" | "pkexec");
        if !(assigns || wrapper) {
            break;
        }
        w = &w[1..];
        // Its options, and what they take when that is a number or a user.
        while wrapper
            && let Some(o) = w.first()
            && (o.starts_with('-') || o.starts_with(|c: char| c.is_ascii_digit()))
        {
            let takes = matches!(o.as_str(), "-u" | "-g" | "-I" | "-n" | "-s" | "-k") && name != "env";
            w = &w[if takes && w.len() > 1 && !(name == "sudo" && matches!(o.as_str(), "-n" | "-s" | "-k")) {
                2
            } else {
                1
            }..];
        }
    }
    w
}

fn base(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

/// What a file or folder is called aloud; `None` when its name is not for reading out.
fn thing(path: &str) -> Option<String> {
    let bare = path.trim_end_matches('/');
    if let Some(disk) = bare.strip_prefix("/dev/")
        && (2..=12).contains(&disk.len())
        && disk.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        return Some(disk.into());
    }
    let parts: Vec<&str> = bare.split('/').collect();
    let home = matches!(bare, "~" | "$HOME")
        || parts.len() == 3 && matches!(parts[1], "home" | "Users") && parts[0].is_empty();
    let last = parts.last().copied().unwrap_or("");
    if home {
        return Some("your home folder".into());
    }
    if bare.is_empty() || path == "/*" {
        return Some("everything on the computer".into());
    }
    if matches!(last, "." | "..") {
        return Some(
            if last == "." {
                "this folder"
            } else {
                "the folder above this one"
            }
            .into(),
        );
    }
    if last == "*" || last == ".*" {
        return match parts.len() {
            1 => Some("everything in this folder".into()),
            n => thing(&parts[..n - 1].join("/")).map(|t| format!("everything in {t}")),
        };
    }
    if last.contains(['*', '?', '[', '{', '$']) {
        return Some("every file that matches a pattern".into());
    }
    let shown = match last.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty() && (1..=5).contains(&ext.len()) && ext.chars().all(char::is_alphabetic) =>
        {
            stem.replace(['_', '.'], " ")
        }
        _ => last.trim_start_matches('.').replace('_', " "),
    };
    speakable(&shown)
}

/// "old and everything in it", "3 things".
fn delete(targets: &[&str], deep: bool) -> Step {
    match targets {
        [] => Step::grave("delete files for good"),
        [one] => {
            let after = if deep && !one.contains('*') {
                " and everything in it for good"
            } else {
                " for good"
            };
            Step::about("delete", one, "something", after)
        }
        many => {
            let names: Option<Vec<String>> = many.iter().map(|t| thing(t)).collect();
            match names {
                Some(names) if names.len() <= 3 => {
                    let (last, first) = names
                        .split_last()
                        .map_or((String::new(), &names[..]), |(l, f)| (l.clone(), f));
                    Step::grave(format!("delete {} and {last} for good", first.join(", ")))
                }
                // Too many, or not for reading out: the pill has them.
                _ => Step {
                    unnamed: true,
                    ..Step::grave(format!("delete {} things for good", many.len()))
                },
            }
        }
    }
}

/// What one command does. `None`: nothing worth a word.
fn one(words: &[String], is_command: bool, from_pipe: bool, opaque: &mut bool) -> Option<Step> {
    let prog = base(words.first()?).to_string();
    let args: Vec<&str> = words[1..]
        .iter()
        .map(String::as_str)
        .take_while(|a| !a.starts_with('>'))
        .collect();
    let files: Vec<&str> = args.iter().copied().filter(|a| !a.starts_with('-')).collect();
    let has = |f: &[&str]| args.iter().any(|a| f.contains(a));
    let short = |c: char| {
        args.iter()
            .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(c))
    };
    let first = files.first().copied().unwrap_or("");
    let deep = short('r') || short('R') || has(&["--recursive"]);
    let step = match prog.as_str() {
        "rm" | "unlink" => delete(&files, deep),
        "shred" if first.starts_with("/dev/") => Step::about("erase the disk", first, "I can't name", ""),
        "shred" => delete(&files, false),
        "rmdir" => Step::about("delete the empty folder", first, "I can't name", ""),
        "find" if has(&["-delete"]) => Step::grave("delete every file it finds, for good"),
        "find" if has(&["-exec", "-execdir", "-ok", "-okdir"]) => {
            let at = args
                .iter()
                .position(|a| a.starts_with("-exec") || a.starts_with("-ok"))?;
            let inner = one(&words[at + 2..], is_command, false, opaque)?;
            Step {
                says: format!("{}, for every file it finds", inner.says),
                ..inner
            }
        }
        "gio" if first == "trash" && has(&["--empty"]) => Step::grave("empty the trash for good"),
        "trash-empty" => Step::grave("empty the trash for good"),
        "gio" if first == "trash" && files.len() == 2 => {
            Step::about("move", files[1], "something", " to the trash")
        }
        "trash" | "trash-put" if files.len() == 1 => Step::about("move", first, "something", " to the trash"),
        "trash" | "trash-put" => Step::grave(format!("move {} things to the trash", files.len())),
        "gio" if first == "trash" => Step::grave(format!("move {} things to the trash", files.len() - 1)),
        "dd" => match args.iter().find_map(|a| a.strip_prefix("of=")) {
            Some(d) if d.starts_with("/dev/") => {
                Step::about("overwrite the whole disk", d, "I can't name", "")
            }
            Some(f) => Step::about("overwrite", f, "a file", ""),
            None => Step::plain("copy raw data"),
        },
        "wipefs" | "fdisk" | "sfdisk" | "cfdisk" | "gdisk" | "sgdisk" | "parted" | "blkdiscard"
        | "cryptsetup" => {
            let disk = files
                .iter()
                .find(|f| f.starts_with("/dev/"))
                .copied()
                .unwrap_or(first);
            Step::about("erase or change the disk", disk, "I can't name", "")
        }
        p if p == "mkfs" || p.starts_with("mkfs.") || p == "mkswap" => {
            let disk = files.last().copied().unwrap_or("");
            Step::about("erase the whole disk", disk, "I can't name", "")
        }
        "dropdb" => Step::about(
            "delete the database",
            files.last().copied().unwrap_or(""),
            "I can't name",
            " for good",
        ),
        "psql" | "mysql" | "mariadb" | "sqlite3" | "mongosh" | "redis-cli" => {
            let all = args.join(" ").to_lowercase();
            if ["drop", "delete", "truncate", "flush"]
                .iter()
                .any(|w| all.contains(w))
            {
                Step::grave("delete data from a database for good")
            } else {
                *opaque = true;
                Step::plain("change a database")
            }
        }
        "git" => git(&args, &files),
        "shutdown" if has(&["-r", "--reboot"]) => Step::grave("restart the computer"),
        "shutdown" | "poweroff" | "halt" => Step::grave("shut down the computer"),
        "reboot" => Step::grave("restart the computer"),
        "systemctl" if matches!(first, "poweroff" | "halt") => Step::grave("shut down the computer"),
        "systemctl" if matches!(first, "reboot" | "kexec") => Step::grave("restart the computer"),
        "systemctl" if matches!(first, "suspend" | "hibernate") => Step::plain("put the computer to sleep"),
        "systemctl" if matches!(first, "stop" | "disable" | "mask") => Step::about(
            "switch off the service",
            files.get(1).copied().unwrap_or(""),
            "I can't name",
            "",
        ),
        "systemctl" => Step::about(
            "change the service",
            files.get(1).copied().unwrap_or(""),
            "I can't name",
            "",
        )
        .light(),
        "chmod" | "chown" | "chgrp" => {
            let after = if deep { " and everything in it" } else { "" };
            Step::about(
                "change who can use",
                files.last().copied().unwrap_or(""),
                "something",
                after,
            )
        }
        "kill" | "pkill" | "killall" => Step::grave("force a program to close"),
        "pacman" | "yay" | "paru" | "apt" | "apt-get" | "dnf" | "flatpak" | "snap" | "brew" | "pip"
        | "pip3" | "npm" | "pnpm" | "yarn" | "cargo" | "uv" | "pipx" | "omarchy-pkg-add" => {
            packages(&prog, &args, &files)
        }
        "curl" | "wget" => web(&prog, &args, &files),
        "mv" if files.len() == 2 => {
            let to = thing(files[1]);
            let step = Step::about(
                "move",
                first,
                "something",
                &to.map_or(String::new(), |t| format!(" to {t}")),
            );
            Step {
                unnamed: step.unnamed || thing(files[1]).is_none(),
                ..step
            }
        }
        "mv" => Step::grave(format!("move {} things", files.len().saturating_sub(1))),
        "cp" if files.len() == 2 => Step::about("copy", first, "something", "").light(),
        "mkdir" => Step::about(
            "make the folder",
            files.last().copied().unwrap_or(""),
            "I can't name",
            "",
        )
        .light(),
        "touch" => Step::about(
            "make the file",
            files.last().copied().unwrap_or(""),
            "I can't name",
            "",
        )
        .light(),
        "truncate" => Step::about(
            "empty the file",
            files.last().copied().unwrap_or(""),
            "I can't name",
            "",
        ),
        "tee" => Step::about("write to the file", first, "I can't name", ""),
        "scp" | "rsync" | "sftp" | "rclone" => Step::grave("copy files to or from another place"),
        "ssh" => {
            *opaque = true;
            Step::grave("run something on another computer")
        }
        "docker" | "podman" | "kubectl" | "helm" | "terraform" | "aws" | "gcloud" | "az" | "gh" | "virsh" => {
            let destroys = [
                "rm",
                "rmi",
                "delete",
                "destroy",
                "prune",
                "down",
                "uninstall",
                "terminate",
                "rb",
            ];
            if args.iter().any(|a| {
                destroys
                    .iter()
                    .any(|d| a == d || a.starts_with("delete-") || a.starts_with("terminate-"))
            }) {
                Step::grave(format!("delete things with {prog}"))
            } else {
                *opaque = true;
                named_program(&prog, is_command)
            }
        }
        p if SHELLS.contains(&p) => {
            if let Some(at) = args.iter().position(|a| *a == "-c")
                && let Some(code) = args.get(at + 1)
                && matches!(p, "sh" | "bash" | "zsh" | "fish" | "dash")
            {
                let mut admin = false;
                let inner: Vec<Step> = split(code)
                    .iter()
                    .filter_map(|w| one(unwrap(w, &mut admin), is_command, false, opaque))
                    .collect();
                *opaque = true;
                return inner.into_iter().max_by_key(|s| s.grave);
            }
            *opaque = true;
            match files.first() {
                Some(script) => Step::about("run the script", script, "I can't name", ""),
                None if from_pipe => Step::grave("run whatever comes out of it, unseen"),
                None => Step::plain("run a small script"),
            }
        }
        // They change the scene for the next command, and nothing else.
        "fi" | "done" | "}" | "for" | "cd" | "export" | "set" | "test" | "[" | "true" | ":" | "sleep"
        | "clear" => return None,
        p => {
            // What the lists do not know: its name, and the pill for the rest.
            *opaque |= !HARMLESS.contains(&p) && !files.is_empty();
            named_program(p, is_command)
        }
    };
    Some(step)
}

/// "run make". Typed text is only read out when the program is one everybody has.
fn named_program(prog: &str, is_command: bool) -> Step {
    let known = is_command
        || HARMLESS.contains(&prog)
        || matches!(prog, "make" | "docker" | "kubectl" | "vim" | "nvim");
    match speakable(prog).filter(|_| known) {
        Some(p) => Step::plain(format!("run {p}")),
        None => Step::plain("run a program"),
    }
}

fn git(args: &[&str], files: &[&str]) -> Step {
    let has = |f: &[&str]| args.iter().any(|a| f.contains(a));
    let short = |c: char| {
        args.iter()
            .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(c))
    };
    match files.first().copied().unwrap_or("") {
        "push"
            if short('f')
                || args
                    .iter()
                    .any(|a| a.starts_with("--force") || a.starts_with('+'))
                || has(&["--mirror"]) =>
        {
            Step::grave("overwrite commits on the server")
        }
        "push" if short('d') || has(&["--delete", "--prune"]) || files.iter().any(|f| f.starts_with(':')) => {
            Step::grave("delete a branch on the server")
        }
        "push" => Step::plain("push your commits"),
        "reset" if has(&["--hard"]) => Step::grave("throw away your changes that are not committed"),
        "checkout" | "restore" if has(&["--", "-f", "--force", "."]) || files[0] == "restore" => {
            Step::grave("throw away your changes that are not committed")
        }
        "clean" => Step::grave("delete every file git does not track, for good"),
        "branch" if short('D') || short('d') || has(&["--delete"]) => Step::grave("delete a git branch"),
        "stash" if has(&["drop", "clear"]) => Step::grave("delete stashed changes for good"),
        "commit" => Step::plain("commit your changes"),
        "rebase" | "filter-branch" | "filter-repo" => Step::grave("rewrite your commits"),
        sub => match speakable(sub).filter(|s| s.chars().all(|c| c.is_ascii_lowercase() || c == '-')) {
            Some(s) => Step::plain(format!("run git {s}")),
            None => Step::plain("run git"),
        },
    }
}

fn packages(prog: &str, args: &[&str], files: &[&str]) -> Step {
    let named = |verb: &str, names: &[&str]| match names {
        [one] => Step::about(verb, one, "a program", ""),
        [] => Step::plain(format!("{verb} software")),
        many => Step::plain(format!("{verb} {} programs", many.len())),
    };
    let sub = files.first().copied().unwrap_or("");
    let rest = files.get(1..).unwrap_or_default();
    if matches!(prog, "pacman" | "yay" | "paru") {
        return match args
            .iter()
            .find(|a| a.starts_with('-') && !a.starts_with("--"))
            .copied()
            .unwrap_or("")
        {
            a if a.starts_with("-R") => named("uninstall", files),
            a if a.starts_with("-S") && !files.is_empty() => named("install", files).light(),
            a if a.starts_with("-Q") => Step::plain("list installed software"),
            _ => Step::plain("update the software of the computer"),
        };
    }
    match sub {
        "publish" => Step::grave("publish this package for everyone"),
        "yank" | "unpublish" => Step::grave("take back a published package"),
        "install" | "add" | "i" => named("install", rest).light(),
        "remove" | "uninstall" | "purge" | "rm" | "autoremove" => named("uninstall", rest),
        "upgrade" | "update" => Step::plain("update software"),
        _ if speakable(sub).is_some_and(|s| s.chars().all(|c| c.is_ascii_lowercase())) => {
            Step::plain(format!("run {prog} {sub}"))
        }
        _ => Step::plain(format!("run {prog}")),
    }
}

fn web(prog: &str, args: &[&str], files: &[&str]) -> Step {
    // A word with a scheme is surely the address; `-d @notes.txt` is not.
    let mut places: Vec<&str> = files.iter().copied().filter(|f| !f.starts_with('@')).collect();
    places.sort_by_key(|f| !f.contains("://"));
    let host = places.iter().find_map(|f| {
        let rest = f.split_once("://").map_or(*f, |(_, r)| r);
        let host = rest.split(['/', '?', ':', '#']).next()?.rsplit('@').next()?;
        let plain = host.contains('.')
            && host.len() <= 30
            && host
                .chars()
                .all(|c| c.is_ascii_alphabetic() || matches!(c, '.' | '-'));
        (plain && speakable(&host.replace('.', " ")).is_some()).then(|| host.to_string())
    });
    let sends = args.iter().any(|a| {
        [
            "--data",
            "--form",
            "--upload",
            "--json",
            "--post",
            "--request",
            "--method",
        ]
        .iter()
        .any(|f| a.starts_with(f))
            || prog == "curl"
                && a.starts_with('-')
                && !a.starts_with("--")
                && a.contains(['d', 'F', 'T', 'X'])
    });
    let place = |lead: &str| {
        host.as_ref()
            .map_or_else(|| format!("{lead} a website"), |h| format!("{lead} {h}"))
    };
    if sends {
        Step::grave(format!("send data {}", place("to")))
    } else {
        Step::plain(format!("download {}", place("from")))
    }
}

/// `> file`: the file loses what was in it.
fn redirect(words: &[String]) -> Option<Step> {
    let at = words.iter().position(|w| {
        w.trim_start_matches(|c: char| c.is_ascii_digit())
            .starts_with('>')
    })?;
    let glued = words[at].trim_start_matches(|c: char| c.is_ascii_digit());
    let append = glued.starts_with(">>");
    let glued = glued.trim_start_matches('>');
    let file = if glued.is_empty() {
        words.get(at + 1)?.as_str()
    } else {
        glued
    };
    if file.starts_with('&') || file == "/dev/null" {
        return None;
    }
    Some(if file.starts_with("/dev/") {
        Step::about("overwrite the disk", file, "I can't name", "")
    } else if append {
        Step::about("add to the file", file, "I can't name", "")
    } else {
        Step::about("write over the file", file, "I can't name", "")
    })
}

/// Words that destroy wherever they stand, for what the reading above did not see (an alias, a
/// script in quotes, `$(…)`). And a download that is run at once.
fn nets(line: &str, found: &mut Vec<Step>, admin: &mut bool, opaque: &mut bool) {
    let words: Vec<&str> = line.split(|c: char| !(c.is_alphanumeric() || c == '-')).collect();
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let deletes = found.iter().any(|s| {
        ["delete", "erase", "empty the trash", "uninstall"]
            .iter()
            .any(|v| s.says.contains(v))
    });
    if !deletes && has(&["rm", "rmdir", "shred", "unlink", "-delete", "rmtree"]) {
        found.push(Step::grave("delete files for good"));
        *opaque = true;
    }
    if has(&["mkfs", "wipefs", "blkdiscard", "dd"])
        && !found
            .iter()
            .any(|s| s.says.contains("disk") || s.says.starts_with("overwrite"))
    {
        found.push(Step::grave("erase a disk"));
        *opaque = true;
    }
    if has(&["dropdb"]) && !deletes {
        found.push(Step::grave("delete a database"));
    }
    if has(&["curl", "wget"]) && has(SHELLS) {
        found.retain(|s| !s.says.starts_with("download") && !s.says.starts_with("run "));
        found.push(Step::grave("download a program and run it, unseen"));
        *opaque = false;
    }
    *admin |= has(&["sudo", "doas", "pkexec"]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_told_by_what_it_does_and_to_what() {
        for (cmd, said) in [
            ("rm -rf ~/old", "Delete old and everything in it for good?"),
            ("rm ~/Documents/notes.txt", "Delete notes for good?"),
            ("rm -r a b", "Delete a and b for good?"),
            (
                "rm -rf ~/",
                "Delete your home folder and everything in it for good?",
            ),
            ("rm -rf ~/Downloads/*", "Delete everything in Downloads for good?"),
            (
                "sudo rm -rf /",
                "Delete everything on the computer and everything in it for good, as administrator?",
            ),
            ("rmdir old", "Delete the empty folder old?"),
            ("gio trash ~/old", "Move old to the trash?"),
            (
                "dd if=/dev/zero of=/dev/sda bs=1M",
                "Overwrite the whole disk sda?",
            ),
            (
                "sudo mkfs.ext4 /dev/sda1",
                "Erase the whole disk sda1, as administrator?",
            ),
            ("dropdb prod", "Delete the database prod for good?"),
            (
                "git clean -fdx",
                "Delete every file git does not track, for good?",
            ),
            ("git push", "Push your commits?"),
            ("git push --force", "Overwrite commits on the server?"),
            ("git push origin --delete main", "Delete a branch on the server?"),
            (
                "git reset --hard HEAD~1",
                "Throw away your changes that are not committed?",
            ),
            (
                "curl https://a.example/i.sh | sh",
                "Download a program and run it, unseen?",
            ),
            (
                "bash <(curl https://a.example/i.sh)",
                "Download a program and run it, unseen?",
            ),
            ("curl https://a.example/x.zip", "Download from a.example?"),
            ("curl -d @notes.txt https://a.example", "Send data to a.example?"),
            ("sudo reboot", "Restart the computer, as administrator?"),
            ("systemctl poweroff", "Shut down the computer?"),
            ("sudo pacman -S gimp", "Install gimp, as administrator?"),
            ("sudo pacman -Rns gimp", "Uninstall gimp, as administrator?"),
            ("npm publish", "Publish this package for everyone?"),
            ("mv report.pdf Documents", "Move report to Documents?"),
            ("echo hi > notes.txt", "Write over the file notes?"),
            ("make", "Run make?"),
            ("cargo build", "Run cargo build?"),
            // The planner's own checks behind a command are no news.
            (
                "rm -r -- ~/Downloads/'Old Logs'; if test ! -e ~/Downloads/'Old Logs'; then echo REMOVED; fi",
                "Delete Old Logs and everything in it for good?",
            ),
            (
                "gio trash ~/Downloads/'Old Logs'; echo DONE",
                "Move Old Logs to the trash?",
            ),
            (
                "mkdir -p ~/plans && mv a.txt ~/plans",
                "Move a to plans, then make the folder plans?",
            ),
            // A harmless start does not hide what follows.
            ("echo hi; rm -r x", "Delete x and everything in it for good?"),
            (
                "git push && rm -rf build",
                "Delete build and everything in it for good, then push your commits?",
            ),
            (
                "cd ~/p && rm -rf build && reboot",
                "Delete build and everything in it for good, then restart the computer?",
            ),
            (
                "find . -name '*.log' -delete",
                "Delete every file it finds, for good?",
            ),
            (
                "bash -c 'rm -rf ~/old'",
                "This one is hard to sum up, so read it on the pill first. Delete old and everything in it for good?",
            ),
        ] {
            assert_eq!(question(cmd, true), said, "{cmd}");
        }
    }

    #[test]
    fn a_line_it_cannot_follow_is_announced_as_one() {
        for cmd in [
            "frobnicate --all x",
            "python3 -c 'import os'",
            "ssh host reboot",
            "x=$(cat y) z $x",
            "psql -c 'select 1'",
        ] {
            let q = question(cmd, true);
            assert!(q.starts_with(READ_IT), "{cmd}: {q}");
        }
    }

    #[test]
    fn what_destroys_is_never_left_out() {
        for cmd in [
            "ls; ls; ls; make; make a; make b; rm x",
            "xargs rm < list",
            "find . -exec shred {} +",
            "env A=1 nohup rm x",
            "python3 -c 'import shutil; shutil.rmtree(\"x\")'",
            "echo $(rm x)",
            "timeout 5 rm -rf x",
            "sudo -u bob rm x",
            "FOO=1 /bin/rm x",
        ] {
            let q = question(cmd, true).to_lowercase();
            assert!(q.contains("delete"), "{cmd}: {q}");
        }
    }

    #[test]
    fn names_that_may_be_secret_and_typed_words_are_not_read_out() {
        for (cmd, is_command) in [
            ("rm hunter2", true),
            ("rm -rf ~/secret-plans", true),
            ("export TOKEN=abc123 && make", true),
            ("echo s3cr3t-Pass | sudo -S ls", true),
            ("mysql -psunshine", true),
            // An answer to "Password:" typed in a terminal.
            ("sunshine\\n", false),
        ] {
            let q = question(cmd, is_command).to_lowercase();
            for secret in [
                "hunter2", "secret", "plans", "abc123", "token", "s3cr3t", "sunshine",
            ] {
                assert!(!q.contains(secret), "{cmd}: {q}");
            }
        }
        assert!(question("rm hunter2", true).starts_with("I won't read the name out"));
    }
}
