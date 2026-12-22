//! Splits a command line into commands and words the way the shell will, for the policy check.
//!
//! This is not a shell parser. It understands plain words, quotes, backslashes, `; & |`, line
//! breaks and redirects to `/dev/null` or another descriptor. For anything else, and wherever
//! bash, zsh and fish read a line differently, it gives up, and the policy asks the user.

/// One word after quotes and backslashes are removed.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Word {
    pub text: String,
    /// The shell may turn this word into an option that is not visible in `text`: it holds a
    /// variable, or a pattern or braces at its start or after a leading `-`.
    pub may_become_flag: bool,
}

/// A control character other than a line break or a tab. Typed into a terminal these are key
/// presses (Ctrl-U erases the line, Ctrl-O runs it), not text.
pub fn has_control_char(cmd: &str) -> bool {
    cmd.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
}

/// Characters that end an unquoted word. No other white space does.
const WORD_END: &[char] = &[' ', '\n', ';', '&', '|', '<', '>', '(', ')'];

/// The commands of the line, each as its words. `None` if the line writes a file, runs a command
/// inside another, or holds anything this scanner does not follow exactly.
pub(super) fn commands(line: &str) -> Option<Vec<Vec<Word>>> {
    // A tab completes the word before it when the line editor sees it as a key.
    if has_control_char(line) || line.contains('\t') {
        return None;
    }
    let mut all = Vec::new();
    let mut words = Vec::new();
    // `None` between words; `Some` also for an empty quoted word.
    let mut word: Option<Word> = None;
    let mut quoted = false;
    let mut rest = line.chars();
    while let Some(c) = rest.next() {
        if c == '$'
            && let Some(after) = arithmetic(rest.as_str())
        {
            // The result is a number, perhaps a negative one: it may look like an option.
            let w = word.get_or_insert_default();
            w.may_become_flag |= w.text.is_empty() || w.text.starts_with('-');
            w.text.push('0');
            rest = after.chars();
            continue;
        }
        match c {
            ' ' => words.extend(word.take()),
            '\n' | ';' | '&' | '|' => {
                words.extend(word.take());
                all.push(std::mem::take(&mut words));
            }
            '<' | '>' => {
                // The number in `2>` belongs to the redirect.
                let number = |w: &Word| !quoted && w.text.chars().all(|c| c.is_ascii_digit());
                words.extend(word.take().filter(|w| !number(w)));
                rest = redirect(c, rest.as_str())?.chars();
            }
            // Subshells, functions, zsh patterns that run code, fish command substitution.
            '(' | ')' | '`' => return None,
            // A comment may hold a quote that would hide the lines after it.
            '#' if word.is_none() => return None,
            '\\' => match rest.next()? {
                '\n' => {}
                // Only fish gives these a meaning (`\x2d` is `-`).
                e if e.is_alphanumeric() => return None,
                e => {
                    quoted = true;
                    word.get_or_insert_default().text.push(e);
                }
            },
            '\'' => {
                quoted = true;
                let (text, after) = rest.as_str().split_once('\'')?;
                // Fish reads `\'` as a quote inside the text.
                if text.ends_with('\\') {
                    return None;
                }
                word.get_or_insert_default().text.push_str(text);
                rest = after.chars();
            }
            '"' => {
                quoted = true;
                let w = word.get_or_insert_default();
                loop {
                    if let Some(after) = rest.as_str().strip_prefix('$').and_then(arithmetic) {
                        w.may_become_flag |= w.text.is_empty() || w.text.starts_with('-');
                        w.text.push('0');
                        rest = after.chars();
                        continue;
                    }
                    match rest.next()? {
                        '"' => break,
                        '`' => return None,
                        '\\' => match rest.next()? {
                            '\n' => {}
                            e @ ('$' | '`' | '"' | '\\') => w.text.push(e),
                            e => w.text.extend(['\\', e]),
                        },
                        c => plain(c, rest.as_str(), w)?,
                    }
                }
            }
            // `$'…'` has escapes of its own.
            '$' if rest.as_str().starts_with(['\'', '"']) => return None,
            c => {
                let w = word.get_or_insert_default();
                let at_start = w.text.is_empty() || w.text.starts_with('-');
                w.may_become_flag |= at_start && matches!(c, '*' | '?' | '[' | '{');
                plain(c, rest.as_str(), w)?;
            }
        }
        if word.is_none() {
            quoted = false;
        }
    }
    words.extend(word);
    all.push(words);
    all.retain(|c| !c.is_empty());
    Some(all)
}

/// What follows `$((…))` when it only calculates with plain numbers. `after` starts behind the `$`.
/// Names are not followed: a variable's text is evaluated again and can run a command.
fn arithmetic(after: &str) -> Option<&str> {
    let inside = after.strip_prefix("((")?;
    let mut depth = 0;
    for (i, c) in inside.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' => return inside[i..].strip_prefix("))"),
            '0'..='9' | ' ' | '+' | '-' | '*' | '/' | '%' => {}
            _ => return None,
        }
    }
    None
}

/// Adds a character that means the same inside and outside double quotes.
fn plain(c: char, next: &str, word: &mut Word) -> Option<()> {
    // The home folder is a path from `/`, so a word that begins with it is no option.
    let home = word.text.is_empty()
        && next
            .strip_prefix("HOME")
            .is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'));
    let next = next.chars().next();
    match c {
        '$' if home => {}
        // `$(…)` and `${…}` can produce any text.
        '$' if matches!(next, Some('(' | '{' | '[')) => return None,
        '$' => word.may_become_flag = true,
        // `!x` is replaced by an earlier command line.
        '!' if next.is_some_and(|n| !matches!(n, ' ' | '\n')) => return None,
        _ => {}
    }
    word.text.push(c);
    Some(())
}

/// What follows a redirect that writes no file. `after` starts right behind the first `<` or `>`.
fn redirect(kind: char, after: &str) -> Option<&str> {
    if kind == '<' {
        // `<<` (the text could hold a quote), `<>` (creates a file) and `<(` are not followed.
        // The file name itself is read as one more word.
        return (!after.starts_with(['<', '>', '(', '&'])).then_some(after);
    }
    let split = |s: &str| s.find(WORD_END).unwrap_or(s.len());
    if let Some(target) = after.strip_prefix('&') {
        // `>&1` and `>&-`, but `>&name` writes a file.
        let (fd, rest) = target.split_at(split(target));
        let is_fd = fd == "-" || (!fd.is_empty() && fd.chars().all(|c| c.is_ascii_digit()));
        return is_fd.then_some(rest);
    }
    let target = after.strip_prefix('>').unwrap_or(after).trim_start_matches(' ');
    let (file, rest) = target.split_at(split(target));
    (file == "/dev/null").then_some(rest)
}
