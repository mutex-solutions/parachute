//! Which commands the short question tells in full.
//!
//! A closed list, like the one of what is a yes: a command is told in full only when its program
//! **and every option** are here. Any other one is announced as one to read on the pill, so an
//! option nobody thought of (`--pre=…`, `-c file`, `--upload-pack=…`) cannot hide behind a harmless
//! sentence.

/// The options of one program that change nothing the question leaves out.
struct Known {
    names: &'static [&'static str],
    /// One-letter options, also several in one word (`-rf`).
    letters: &'static str,
    long: &'static [&'static str],
}

const fn known(
    names: &'static [&'static str],
    letters: &'static str,
    long: &'static [&'static str],
) -> Known {
    Known { names, letters, long }
}

const KNOWN: &[Known] = &[
    known(
        &["rm", "unlink", "rmdir"],
        "rRfvidp",
        &["--recursive", "--force", "--verbose"],
    ),
    known(&["shred"], "uzvf", &[]),
    known(
        &["gio", "trash", "trash-put", "trash-empty"],
        "fv",
        &["--empty", "--force"],
    ),
    known(
        &["mv", "cp"],
        "fvinrRapu",
        &["--verbose", "--recursive", "--no-clobber"],
    ),
    known(&["mkdir", "touch"], "pv", &["--parents"]),
    // They only read, whatever the option.
    known(&["ls"], "aAlhtrSR1dFi", &["--all", "--color"]),
    known(
        &["pwd", "true", "clear", "sleep", "fi", "done", "}", ":"],
        "",
        &[],
    ),
    known(
        &["cat", "head", "tail", "wc"],
        "nclwqbmA0123456789",
        &["--lines", "--bytes"],
    ),
    known(
        &["grep"],
        "rnilvcEFwoqhHRsP",
        &["--color", "--include", "--exclude"],
    ),
    known(&["rg"], "nilvcFwN", &["--files", "--hidden"]),
    known(&["echo"], "neE", &[]),
    known(&["set"], "eux", &[]),
    known(&["printf"], "", &[]),
    known(&["date"], "uIR", &[]),
    known(&["test", "["], "edfrwxsznLh", &[]),
    known(&["sort"], "nrukhVfb", &[]),
    known(&["tee"], "a", &["--append"]),
    known(&["shutdown", "poweroff", "halt", "reboot"], "rhcP", &["--reboot"]),
    known(&["systemctl"], "", &["--user", "--now"]),
    known(&["chmod", "chown", "chgrp"], "Rv", &["--recursive"]),
    known(&["pkill", "killall"], "9", &[]),
    known(&["dd"], "", &[]),
    known(
        &["mkfs.ext4", "mkfs.vfat", "mkfs.btrfs", "mkfs.xfs", "mkswap"],
        "fF",
        &[],
    ),
    known(
        &["wipefs", "blkdiscard", "truncate"],
        "afs",
        &["--all", "--force"],
    ),
    known(&["dropdb", "omarchy-pkg-add"], "", &[]),
    known(&["crontab"], "r", &[]),
    known(&["scp"], "rpCqv", &[]),
    known(
        &["rsync"],
        "avzhPrnu",
        &["--delete", "--progress", "--partial", "--archive", "--verbose"],
    ),
    known(&["rclone"], "Pv", &["--progress"]),
    known(
        &["pacman", "yay", "paru"],
        "SRQynusiq",
        &["--noconfirm", "--needed", "--remove", "--sync", "--query"],
    ),
    known(
        &[
            "apt", "apt-get", "dnf", "flatpak", "snap", "brew", "pip", "pip3", "npm", "pnpm", "yarn", "uv",
            "pipx",
        ],
        "yqgDU",
        &[
            "--yes",
            "--user",
            "--global",
            "--save-dev",
            "--dev",
            "--upgrade",
            "--quiet",
        ],
    ),
    known(
        &["cargo"],
        "qv",
        &[
            "--release",
            "--workspace",
            "--all",
            "--locked",
            "--all-targets",
            "--lib",
        ],
    ),
    known(
        &["curl"],
        "fsSLOJkgvo#46dX",
        &[
            "--silent",
            "--show-error",
            "--location",
            "--fail",
            "--remote-name",
            "--output",
            "--data",
            "--request",
        ],
    ),
    known(
        &["wget"],
        "qcNvO",
        &["--quiet", "--continue", "--output-document"],
    ),
];

/// The options of `git`, by its command.
const GIT: &[Known] = &[
    known(
        &["status", "log", "diff", "show"],
        "psbn123456789",
        &["--oneline", "--stat", "--short", "--cached", "--staged"],
    ),
    known(
        &["fetch", "pull", "merge"],
        "pat",
        &["--all", "--prune", "--tags", "--ff-only", "--rebase", "--no-ff"],
    ),
    known(&["add"], "Aup", &["--all"]),
    known(&["commit"], "amv", &["--all", "--message"]),
    known(
        &["push"],
        "ufd",
        &[
            "--force",
            "--force-with-lease",
            "--delete",
            "--mirror",
            "--prune",
            "--set-upstream",
            "--tags",
            "--all",
        ],
    ),
    known(&["reset"], "q", &["--hard"]),
    known(
        &["checkout", "restore", "switch"],
        "fc",
        &["--force", "--discard-changes"],
    ),
    known(&["clean"], "fdxX", &["--force"]),
    known(&["branch"], "dDav", &["--delete", "--list", "--all"]),
    known(&["stash", "init", "rebase", "clone"], "", &[]),
];

/// `find`: its tests, and the two actions the question tells.
const FIND: &[&str] = &[
    "-L",
    "-H",
    "-P",
    "-name",
    "-iname",
    "-type",
    "-maxdepth",
    "-mindepth",
    "-size",
    "-mtime",
    "-mmin",
    "-newer",
    "-path",
    "-ipath",
    "-empty",
    "-print",
    "-print0",
    "-not",
    "-o",
    "-a",
    "-delete",
];

/// Whether `words`, one command without its redirects, holds nothing but what the question tells
/// or what does not matter.
pub(super) fn told_in_full(words: &[String]) -> bool {
    let Some(prog) = words.first().map(|w| super::shell_words::system_name(w)) else {
        return true;
    };
    let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
    if prog.contains('/') {
        return false;
    }
    match prog {
        // What `-exec` runs is a command of its own, up to its ";" or "+".
        "find" => {
            let at = args.iter().position(|a| matches!(*a, "-exec" | "-execdir"));
            let (own, run) = args.split_at(at.unwrap_or(args.len()));
            // Behind the first ";" there may be a second action.
            let last = run.iter().position(|a| matches!(*a, ";" | "+"));
            let whole = last.is_none_or(|at| at + 1 == run.len());
            let run: Vec<String> = run
                .iter()
                .skip(1)
                .take_while(|a| !matches!(**a, ";" | "+"))
                .map(ToString::to_string)
                .collect();
            own.iter()
                .all(|a| !a.starts_with('-') || is_number(a) || FIND.contains(a))
                && whole
                && told_in_full(&run)
        }
        "git" => {
            // `-C folder` is told; other options before the command are not.
            let rest = match args.as_slice() {
                ["-C", _, rest @ ..] => rest,
                all => all,
            };
            let Some((sub, options)) = rest.split_first() else {
                return true;
            };
            // "host:project", an address or "from:to" leads somewhere else than the project's server.
            let elsewhere = matches!(*sub, "push" | "pull" | "fetch")
                && options
                    .iter()
                    .any(|a| a.trim_start_matches(':').contains([':', '/', '@']));
            !elsewhere && allowed(GIT, sub, options)
        }
        // "apt install x-" uninstalls x.
        "apt" | "apt-get" if args.iter().any(|a| a.ends_with(['-', '+'])) => false,
        // Which database, and what goes from it, is in the statement.
        "psql" | "mysql" | "mariadb" | "sqlite3" => false,
        // "u+s", "4755": it would run with the rights of its owner.
        "chmod"
            if args
                .iter()
                .any(|a| a.contains('s') && a.contains(['+', '=']) || a.len() >= 4 && is_number(a)) =>
        {
            false
        }
        // "date -s", "date 12242026" set the clock.
        "date" => args.iter().all(|a| a.starts_with(['+', '-'])) && allowed(KNOWN, prog, &args),
        // Without a word behind it there is nothing the name does not tell: "make".
        _ => args.is_empty() || allowed(KNOWN, prog, &args),
    }
}

fn is_number(word: &str) -> bool {
    word.trim_start_matches(['-', '+'])
        .chars()
        .all(|c| c.is_ascii_digit())
}

fn allowed(list: &[Known], name: &str, args: &[&str]) -> bool {
    let Some(k) = list.iter().find(|k| k.names.contains(&name)) else {
        return false;
    };
    // Behind "--" there are only names.
    args.iter().take_while(|a| **a != "--").all(|a| {
        if let Some(long) = a.strip_prefix("--") {
            let long = long.split('=').next().unwrap_or(long);
            k.long.iter().any(|l| l[2..] == *long)
        } else if let Some(short) = a.strip_prefix('-') {
            short.chars().all(|c| k.letters.contains(c))
        } else {
            true
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(line: &str) -> bool {
        let words: Vec<String> = line.split(' ').map(String::from).collect();
        told_in_full(&words)
    }

    #[test]
    fn everyday_commands_are_told_in_full() {
        for line in [
            "rm -rf old",
            "rm -r -- old",
            "ls -la",
            "make",
            "git push -u origin main",
            "find . -name x -delete",
            "find . -type f -exec rm {} +",
            "curl -fsSL https://a.example -o x",
            "date +%F",
            "git -C work status",
            "pacman -Syu --noconfirm",
            "gio trash old",
            "mv a b",
            "git commit -am words",
        ] {
            assert!(told(line), "{line}");
        }
    }

    #[test]
    fn an_option_nobody_listed_is_not_told() {
        for line in [
            "rg --pre=/tmp/x foo",
            "sort --output=a b",
            "sort -o a b",
            "find . -fprint a",
            "find . -exec sh -c x ;",
            "git push host:project",
            "git push https://a.example/x",
            "git fetch --upload-pack=/tmp/x .",
            "git -c core.pager=x log",
            "git diff --output=a",
            "git config a b",
            "curl -c a https://a.example",
            "curl -D a https://a.example",
            "wget -P a https://a.example",
            "pip install -ihttps://a.example x",
            "rm --surprise x",
            "/tmp/ls",
            "date -s x",
            "make deploy",
            "tar --to-command=x a",
            "date 12242026",
            "find . -exec ls ; -fprint a",
            "find . -exec ls ; -exec /tmp/x ;",
            "apt install network-manager-",
            "psql -c x",
            "chmod u+s x",
            "chmod 4755 x",
        ] {
            assert!(!told(line), "{line}");
        }
    }
}
