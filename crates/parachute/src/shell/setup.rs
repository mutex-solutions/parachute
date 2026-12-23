//! `parachute setup`: put Parachute into the desktop — the bar item and the key bindings.
//!
//! Every command shows the exact change as a diff, asks before it writes, keeps a backup
//! of each file it touches (`name.bak.<unix time>`, as Omarchy does) and can undo itself
//! with `--remove`. Files it wrote itself (`~/.config/hypr/parachute.lua`, the plugin
//! directory) are written without a backup.

use super::jsonc::{self, Node};
use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use parachute_config::Config;
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub enum SetupCmd {
    /// Add the bar item: the Omarchy shell plugin on Omarchy 4, else the Waybar module
    Bar(Opts),
    /// Add the Waybar module (custom/parachute) to ~/.config/waybar
    Waybar(Opts),
    /// Write the Hyprland key bindings from [keys] in config.toml
    Bindings(Opts),
    /// Bar item and key bindings together
    All(Opts),
    /// Try the model, voice in, voice out and the done-checker, and say what to fix. Makes one
    /// tiny call to each service that is set up. Exits non-zero when one does not work
    Check {
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Say what is set up: the bar item and the key bindings
    Status,
    /// List the keys in [keys] that Hyprland already binds to something else, one per
    /// line: the key, a tab, what it runs now. Prints nothing when every key is free
    Conflicts,
}

#[derive(Args, Clone, Copy)]
pub struct Opts {
    /// Undo: take Parachute's lines and files out again
    #[arg(long)]
    pub remove: bool,
    /// Do not ask
    #[arg(long, short)]
    pub yes: bool,
    /// Show the change, write nothing
    #[arg(long)]
    pub dry_run: bool,
}

/// One file to change.
struct Edit {
    path: PathBuf,
    /// The new text. `None`: delete the file.
    new: Option<String>,
    /// Keep a copy of the old file first. Off for files only Parachute owns.
    backup: bool,
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")
}

fn config_home() -> Result<PathBuf> {
    match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(d) => Ok(PathBuf::from(d)),
        None => Ok(home()?.join(".config")),
    }
}

/// The command key bindings and the bar run: this binary by its full path, because
/// Hyprland and the shell start commands without the login shell's PATH.
fn exe() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(str::to_string))
        .unwrap_or_else(|| "parachute".into())
}

/// `s` as one word of a shell command.
pub fn sh_word(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+=:@%".contains(c);
    if !s.is_empty() && s.chars().all(plain) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The text of a file. `None` only when it is not there: a file that cannot be read must
/// never be taken for an empty one and replaced.
fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}; nothing was changed", path.display())),
    }
}

/// Copy `path` to a new `name.bak.<unix time>` beside it. An older backup is never replaced.
fn back_up(path: &Path, stamp: u64) -> Result<PathBuf> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let mut bak = path.with_file_name(format!("{name}.bak.{stamp}"));
    let mut n = 0;
    while bak.symlink_metadata().is_ok() {
        n += 1;
        bak = path.with_file_name(format!("{name}.bak.{stamp}.{n}"));
    }
    std::fs::copy(path, &bak).with_context(|| format!("cannot back up {}", path.display()))?;
    Ok(bak)
}

/// Write (or delete) one file.
fn put(path: &Path, text: Option<&str>) -> Result<()> {
    match text {
        Some(text) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
        }
        None if path.exists() => {
            std::fs::remove_file(path).with_context(|| format!("cannot remove {}", path.display()))
        }
        None => Ok(()),
    }
}

/// Show the diffs, ask, back up, write. When one file cannot be written, the ones before it
/// get their old text back. Returns whether anything was written.
fn apply(what: &str, edits: Vec<Edit>, opts: Opts) -> Result<bool> {
    let mut pending = Vec::new();
    for e in edits {
        let old = read(&e.path)?;
        if old == e.new {
            continue;
        }
        let diff =
            similar::TextDiff::from_lines(old.as_deref().unwrap_or(""), e.new.as_deref().unwrap_or(""));
        let (from, to) = match (&old, &e.new) {
            (None, _) => ("/dev/null".to_string(), e.path.display().to_string()),
            (_, None) => (e.path.display().to_string(), "/dev/null".to_string()),
            _ => (e.path.display().to_string(), e.path.display().to_string()),
        };
        print!("{}", diff.unified_diff().context_radius(2).header(&from, &to));
        pending.push((e, old));
    }
    if pending.is_empty() {
        println!("{what}: nothing to change.");
        return Ok(false);
    }
    if opts.dry_run {
        println!("{what}: dry run, nothing written.");
        return Ok(false);
    }
    if !opts.yes {
        use std::io::{IsTerminal, Write};
        if !std::io::stdin().is_terminal() {
            bail!("{what}: not a terminal, so I cannot ask. Run again with --yes to apply the change above.");
        }
        print!("{what}: apply this change? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !answer.trim().eq_ignore_ascii_case("y") {
            println!("Nothing written.");
            return Ok(false);
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    for (i, (e, old)) in pending.iter().enumerate() {
        let write = || -> Result<()> {
            if e.backup && old.is_some() {
                println!("backup: {}", back_up(&e.path, stamp)?.display());
            }
            put(&e.path, e.new.as_deref())
        };
        if let Err(err) = write() {
            for (done, old) in &pending[..i] {
                put(&done.path, old.as_deref())?;
            }
            return Err(err.context(format!("{what}: nothing was changed")));
        }
        let did = if e.new.is_some() { "wrote:  " } else { "removed:" };
        println!("{did} {}", e.path.display());
    }
    Ok(true)
}

/// Run `parachute setup ...`.
pub fn run(cmd: SetupCmd) -> Result<()> {
    match cmd {
        SetupCmd::Bar(o) => bar(o),
        SetupCmd::Waybar(o) => waybar(o),
        SetupCmd::Bindings(o) => bindings(o),
        // One that fails does not keep the other from being done.
        SetupCmd::All(o) => match (bar(o), bindings(o)) {
            (Err(a), Err(b)) => bail!("{a:#}; {b:#}"),
            (a, b) => a.and(b),
        },
        SetupCmd::Check { json } => std::process::exit(super::check::run(json)),
        SetupCmd::Conflicts => {
            for (keys, other) in conflicts(&Chords::load()?) {
                println!("{keys}\t{other}");
            }
            Ok(())
        }
        SetupCmd::Status => {
            let plugin = config_home()?
                .join("omarchy/plugins")
                .join(PLUGIN_ID)
                .join("manifest.json");
            let waybar = waybar_config()?
                .and_then(|p| std::fs::read_to_string(p).ok())
                .is_some_and(|t| waybar_has(&t));
            let bar = if plugin.is_file() {
                "Omarchy shell plugin"
            } else if waybar {
                "Waybar module"
            } else {
                "not set up (parachute setup bar)"
            };
            println!("bar item:     {bar}");
            let keys = if bindings_installed() {
                "set up"
            } else {
                "not set up (parachute setup bindings)"
            };
            println!("key bindings: {keys}");
            Ok(())
        }
    }
}

// ---------------------------------------------------------------- Omarchy shell plugin

/// The plugin's id in the Omarchy shell.
pub const PLUGIN_ID: &str = "mutex-solutions.parachute";

/// The plugin, built into the binary: (file name, text).
const PLUGIN_FILES: &[(&str, &str)] = &[
    (
        "manifest.json",
        include_str!("../../assets/omarchy-plugin/manifest.json"),
    ),
    (
        "BarWidget.qml",
        include_str!("../../assets/omarchy-plugin/BarWidget.qml"),
    ),
];

fn bar(opts: Opts) -> Result<()> {
    let shell_json = config_home()?.join("omarchy/shell.json");
    if opts.remove {
        // Whatever is there of either goes; one that is not there is as good as removed.
        shell_plugin(&shell_json, opts)?;
        if waybar_config()?.is_some() {
            waybar(opts)?;
        }
        return Ok(());
    }
    if shell_json.is_file() {
        return shell_plugin(&shell_json, opts);
    }
    if waybar_config()?.is_some() {
        return waybar(opts);
    }
    bail!(
        "found neither the Omarchy shell ({}) nor a Waybar config. \
         For another bar, run `parachute bar --watch` as a JSON module (see https://mutex.solutions/docs/parachute/use/talk-on-omarchy/).",
        shell_json.display()
    )
}

/// Add or remove `{"id": PLUGIN_ID}` in the bar layout of the Omarchy `shell.json`.
/// The file is machine-written JSON (sorted keys, two spaces), which is how it is written back.
pub fn edit_shell_json(text: &str, remove: bool) -> Result<String> {
    let mut v: serde_json::Value = serde_json::from_str(text).context("shell.json is not valid JSON")?;
    let layout = v
        .pointer_mut("/bar/layout")
        .and_then(|l| l.as_object_mut())
        .context("shell.json has no bar.layout")?;
    let is_ours = |w: &serde_json::Value| w.get("id").and_then(|i| i.as_str()) == Some(PLUGIN_ID);
    let present = layout
        .values()
        .any(|s| s.as_array().is_some_and(|a| a.iter().any(is_ours)));
    if present != remove {
        return Ok(text.to_string());
    }
    if remove {
        for section in layout.values_mut() {
            if let Some(a) = section.as_array_mut() {
                a.retain(|w| !is_ours(w));
            }
        }
    } else {
        // Just left of the clock, where the design puts it; bars without that group get it
        // first on the right.
        if let Some(group) = layout.get_mut("centerBegin").and_then(|g| g.as_array_mut()) {
            group.push(serde_json::json!({ "id": PLUGIN_ID }));
        } else {
            let right = layout
                .entry("right")
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                .as_array_mut()
                .context("bar.layout.right is not a list")?;
            right.insert(0, serde_json::json!({ "id": PLUGIN_ID }));
        }
    }
    Ok(serde_json::to_string_pretty(&v)? + "\n")
}

fn shell_plugin(shell_json: &Path, opts: Opts) -> Result<()> {
    let dir = config_home()?.join("omarchy/plugins").join(PLUGIN_ID);
    let old = read(shell_json)?;
    let mut edits = Vec::new();
    for (name, text) in PLUGIN_FILES {
        let text = text.replace("@PARACHUTE_BIN@", &exe());
        edits.push(Edit {
            path: dir.join(name),
            new: (!opts.remove).then_some(text),
            backup: false,
        });
    }
    edits.retain(|e| e.new.is_some() || e.path.exists());
    // Without a shell.json only the plugin's own files are left to take out.
    if let Some(old) = old {
        edits.push(Edit {
            path: shell_json.to_path_buf(),
            new: Some(edit_shell_json(&old, opts.remove)?),
            backup: true,
        });
    }
    // The shell keeps the first QML it read for a plugin directory until it restarts.
    let update = !opts.remove
        && std::fs::read_to_string(dir.join("BarWidget.qml")).is_ok_and(|old| {
            PLUGIN_FILES
                .iter()
                .any(|(n, t)| *n == "BarWidget.qml" && t.replace("@PARACHUTE_BIN@", &exe()) != old)
        });
    if apply("Omarchy bar item", edits, opts)? {
        // Tell the shell to look at its plugin directory again (it also watches shell.json).
        let _ = std::process::Command::new("omarchy-shell")
            .args(["shell", "rescanPlugins"])
            .env(
                "OMARCHY_PATH",
                std::env::var_os("OMARCHY_PATH").unwrap_or_else(|| "/usr/share/omarchy".into()),
            )
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if opts.remove {
            let _ = std::fs::remove_dir(&dir);
            println!("Parachute is out of the bar.");
        } else {
            println!(
                "Parachute is in the bar, left of the clock. Left click: Settings. Right click: menu. \
                 Move it with the bar's own settings."
            );
            if update {
                println!(
                    "This was an update: run `omarchy-restart-shell` once so the shell loads the new version."
                );
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- Waybar

const WAYBAR_BEGIN: &str = "/* parachute:begin (managed by `parachute setup waybar`) */";
const WAYBAR_END: &str = "/* parachute:end */";

fn waybar_config() -> Result<Option<PathBuf>> {
    let dir = config_home()?.join("waybar");
    // Waybar's own order.
    Ok(["config", "config.jsonc", "config.json"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file()))
}

/// The name of our module in Waybar's config.
const MODULE: &str = "custom/parachute";

/// The definition of the module: its name, a colon and the object.
fn waybar_module(exe: &str) -> String {
    let run = |args: &str| serde_json::Value::from(format!("{} {args}", sh_word(exe)));
    format!(
        "\"{MODULE}\": {{\n    \"exec\": {},\n    \"return-type\": \"json\",\n    \"format\": \"{{}}\",\n    \"tooltip\": true,\n    \"on-click\": {},\n    \"on-click-right\": {},\n    \"on-click-middle\": {}\n  }}",
        run("bar --watch"),
        run("settings"),
        run("menu"),
        run("menu talk")
    )
}

/// The bars of a Waybar config: one object, or a list of them.
fn bars(root: &Node) -> Vec<&Node> {
    match &root.kind {
        jsonc::Kind::List(items) => items.iter().map(|(bar, _)| bar).collect(),
        _ => vec![root],
    }
}

/// The module lists of a bar: `modules-left`, `-center`, `-right`, and those of its groups.
fn module_lists(bar: &Node) -> impl Iterator<Item = &Node> {
    let of_group = |e: &jsonc::Entry| e.key.starts_with("group/");
    let own = bar.entries().iter().filter(|e| e.key.starts_with("modules-"));
    let groups = bar.entries().iter().filter(move |e| of_group(e));
    own.map(|e| &e.value).chain(groups.flat_map(|e| {
        e.value
            .entries()
            .iter()
            .filter(|e| e.key == "modules")
            .map(|e| &e.value)
    }))
}

/// Whether a bar shows the module.
fn lists_module(bar: &Node) -> bool {
    module_lists(bar).any(|l| l.items().iter().any(|(i, _)| i.is_text(MODULE)))
}

/// Whether some bar shows the module and says what it is.
fn waybar_has(text: &str) -> bool {
    jsonc::parse(text).is_ok_and(|root| {
        bars(&root)
            .iter()
            .any(|b| lists_module(b) && b.entries().iter().any(|e| e.key == MODULE))
    })
}

/// Cut one entry of an object or a list out of `text`: `at` is the entry, `comma` the comma
/// after it, `before` the comma before it. The parts are noted in `cuts`.
fn cut_entry(
    text: &str,
    at: std::ops::Range<usize>,
    comma: Option<usize>,
    before: Option<usize>,
    cuts: &mut Vec<std::ops::Range<usize>>,
) {
    let mut end = comma.map_or(at.end, |c| c + 1);
    let line = text[..at.start].rfind('\n');
    let alone = line.is_some_and(|l| text[l..at.start].trim().is_empty())
        && (text[end..].starts_with('\n') || text[end..].starts_with("\r\n"));
    let start = match line {
        // Alone on its line: the line goes.
        Some(l) if alone => l,
        _ => {
            let rest = &text[end..];
            end += rest.len() - rest.trim_start_matches(' ').len();
            at.start
        }
    };
    // The last entry leaves no comma behind.
    if comma.is_none()
        && let Some(b) = before
    {
        cuts.push(b..b + 1);
    }
    cuts.push(start..end);
}

/// Take the module out of every module list and drop its definitions. Other places that name
/// it (a tooltip, a comment) are the user's and stay.
pub fn waybar_remove(text: &str) -> Result<String> {
    let root = jsonc::parse(text).context("the Waybar config is")?;
    let mut cuts = Vec::new();
    for bar in bars(&root) {
        let mut before = None;
        for e in bar.entries() {
            if e.key == MODULE {
                cut_entry(text, e.start..e.value.span.end, e.comma, before, &mut cuts);
            } else {
                before = e.comma;
            }
        }
        for list in module_lists(bar) {
            let mut before = None;
            for (item, comma) in list.items() {
                if item.is_text(MODULE) {
                    cut_entry(text, item.span.clone(), *comma, before, &mut cuts);
                } else {
                    before = *comma;
                }
            }
        }
    }
    cuts.sort_by_key(|c| std::cmp::Reverse(c.start));
    let mut out = text.to_string();
    for c in cuts {
        out.replace_range(c, "");
    }
    jsonc::parse(&out)
        .context("internal error: taking the module out would break the Waybar config; it is")?;
    Ok(out)
}

/// Put the module first in `modules-right`, unless a list has it already (the user may have
/// moved it), and its definition at the end of the same bar. Works on the text, so the user's
/// comments and layout stay.
pub fn waybar_add(text: &str, exe: &str) -> Result<String> {
    let root = jsonc::parse(text).context("the Waybar config is")?;
    let all = bars(&root);
    let right = |bar: &Node| {
        bar.entries()
            .iter()
            .find(|e| e.key == "modules-right" && matches!(e.value.kind, jsonc::Kind::List(_)))
            .map(|e| e.value.clone())
    };
    // The bars that show it already, else the first with a list on the right.
    let mut targets: Vec<&Node> = all.iter().filter(|b| lists_module(b)).copied().collect();
    if targets.is_empty() {
        targets.extend(all.iter().find(|b| right(b).is_some()));
    }
    if targets.is_empty() {
        bail!("the Waybar config has no \"modules-right\" list; add \"{MODULE}\" to a list yourself");
    }
    let mut changes: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for bar in targets {
        if !lists_module(bar)
            && let Some(list) = right(bar)
        {
            let at = list.span.start + 1;
            let rest = &text[at..];
            let entry = if list.items().is_empty() {
                format!("\"{MODULE}\"")
            } else if let Some(after) = rest.strip_prefix('\n') {
                // One entry per line: ours gets its own line, indented like the next.
                let indent = &after[..after.len() - after.trim_start_matches([' ', '\t']).len()];
                format!("\n{indent}\"{MODULE}\",")
            } else {
                format!("\"{MODULE}\", ")
            };
            changes.push((at..at, entry));
        }
        let module = waybar_module(exe);
        let entries = bar.entries();
        if let Some(e) = entries.iter().find(|e| e.key == MODULE) {
            changes.push((e.start..e.value.span.end, module));
            continue;
        }
        // The comma goes right behind the last value, before a comment on its line.
        if let Some(last) = entries.last().filter(|e| e.comma.is_none()) {
            changes.push((last.value.span.end..last.value.span.end, ",".into()));
        }
        let close = bar.span.end - 1;
        let keep = text[..close].trim_end().len();
        changes.push((keep..close, format!("\n  {module}\n")));
    }
    // From the end, so the places before stay right. Two at one place: in the order given.
    changes.reverse();
    changes.sort_by_key(|c| std::cmp::Reverse(c.0.start));
    let mut out = text.to_string();
    for (at, new) in changes {
        out.replace_range(at, &new);
    }
    jsonc::parse(&out).context("internal error: adding the module would break the Waybar config; it is")?;
    Ok(out)
}

/// Parachute's block for Waybar's `style.css`. Colours come from `parachute bar` itself
/// (Pango markup from the theme), so they follow theme switches; this is spacing and motion.
///
/// `import`: the style sheet Waybar would use without a user file. A new user file replaces
/// it, so it is loaded from there.
fn waybar_css(import: Option<&str>) -> String {
    let import = import.map_or(String::new(), |f| format!("@import \"{f}\";\n"));
    format!(
        "{WAYBAR_BEGIN}\n{import}\
         #custom-parachute {{ min-width: 12px; margin: 0 7.5px; }}\n\
         @keyframes parachute-breathe {{ from {{ opacity: 1; }} to {{ opacity: 0.45; }} }}\n\
         #custom-parachute.listening {{ animation: parachute-breathe 0.9s ease-in-out infinite alternate; }}\n\
         #custom-parachute.thinking, #custom-parachute.working {{ animation: parachute-breathe 0.5s ease-in-out infinite alternate; }}\n\
         {WAYBAR_END}\n"
    )
}

/// The `style.css` Waybar uses for a user who has none.
fn system_css() -> Option<String> {
    let dirs = std::env::var("XDG_CONFIG_DIRS").ok().filter(|d| !d.is_empty());
    dirs.as_deref()
        .unwrap_or("/etc/xdg")
        .split(':')
        .map(|d| format!("{d}/waybar/style.css"))
        .find(|f| Path::new(f).is_file() && !f.contains(['"', '\\', '\n']))
}

/// The new `style.css`: `None` for no file.
fn edit_css(old: Option<&str>, remove: bool, system: Option<&str>) -> Result<Option<String>> {
    let text = old.unwrap_or("");
    let own = set_block(text, WAYBAR_BEGIN, WAYBAR_END, None)?;
    // Nothing in it but our block, or no file at all.
    let ours_alone = own.trim().is_empty() && (old.is_none() || own != text);
    if remove {
        // An empty file left behind would keep the system's style sheet from being used.
        return Ok((!ours_alone).then_some(own));
    }
    let css = waybar_css(system.filter(|_| ours_alone));
    set_block(text, WAYBAR_BEGIN, WAYBAR_END, Some(&css)).map(Some)
}

/// Replace or remove a marked block in `text`. The markers count only as whole lines and in
/// pairs; a text where they do not match is refused, because what is ours cannot be told.
pub fn set_block(text: &str, begin: &str, end: &str, block: Option<&str>) -> Result<String> {
    let mut blocks: Vec<std::ops::Range<usize>> = Vec::new();
    let mut open = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let next = at + line.len();
        let (is_begin, is_end) = (line.trim() == begin, line.trim() == end);
        match open {
            None if is_begin => open = Some(at),
            Some(start) if is_end => {
                blocks.push(start..next);
                open = None;
            }
            _ if is_begin || is_end => {
                open = Some(at);
                break;
            }
            _ => {}
        }
        at = next;
    }
    if open.is_some() {
        bail!(
            "the lines `{begin}` and `{end}` do not match up. Take Parachute's lines out by hand, then try again"
        );
    }
    let mut out = text.to_string();
    // The first one is replaced where it stands; any more are leftovers.
    for (i, b) in blocks.iter().enumerate().rev() {
        match block {
            Some(new) if i == 0 => out.replace_range(b.clone(), new),
            _ => {
                let start = if out[..b.start].ends_with("\n\n") {
                    b.start - 1
                } else {
                    b.start
                };
                out.replace_range(start..b.end, "");
            }
        }
    }
    if let Some(block) = block.filter(|_| blocks.is_empty()) {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(block);
    }
    Ok(out)
}

fn waybar(opts: Opts) -> Result<()> {
    let Some(config) = waybar_config()? else {
        bail!("no Waybar config in {}", config_home()?.join("waybar").display());
    };
    let style = config.with_file_name("style.css");
    let old = read(&config)?.unwrap_or_default();
    let old_css = read(&style)?;
    let new = if opts.remove {
        waybar_remove(&old)?
    } else {
        waybar_add(&old, &exe())?
    };
    let new_css = edit_css(old_css.as_deref(), opts.remove, system_css().as_deref())?;
    let edits = vec![
        Edit {
            path: config,
            new: Some(new),
            backup: true,
        },
        Edit {
            path: style,
            new: new_css,
            backup: true,
        },
    ];
    if apply("Waybar module", edits, opts)? {
        // Omarchy's own restart, else Waybar's reload signal.
        let restarted = std::process::Command::new("omarchy-restart-waybar")
            .status()
            .is_ok_and(|s| s.success());
        if !restarted {
            let _ = std::process::Command::new("pkill")
                .args(["-SIGUSR2", "-x", "waybar"])
                .status();
        }
        println!(
            "{}",
            if opts.remove {
                "Parachute is out of Waybar."
            } else {
                "Parachute is in Waybar. Left click: Settings. Right click: menu."
            }
        );
    }
    Ok(())
}

// ---------------------------------------------------------------- key bindings

const BIND_BEGIN: &str = "-- parachute:begin (managed by `parachute setup bindings`; undo with --remove)";
const BIND_END: &str = "-- parachute:end";
const CONF_BEGIN: &str = "# parachute:begin (managed by `parachute setup bindings`; undo with --remove)";
const CONF_END: &str = "# parachute:end";

/// How the files we write begin: what tells them from a file of the user's.
const LUA_HEAD: &str = "-- Parachute key bindings for Hyprland.";
const CONF_HEAD: &str = "# Parachute key bindings for Hyprland.";
/// In the files of the first installers, which said "edit freely".
const OLD_HEAD: &str = "Written by Parachute's install.sh";

/// The Lua file for Hyprland. `o.bind` and `o.bind_hold` are Omarchy's helpers; on a plain
/// Hyprland the file brings its own.
pub fn bindings_lua(toggle: &str, hold: &str, stop: &str, exe: &str) -> String {
    let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut out = format!(
        "{LUA_HEAD}\n\
         -- Written by `parachute setup bindings` from [keys] in ~/.config/parachute/config.toml.\n\
         -- Do not edit: change the keys in Parachute's Settings (or with\n\
         -- `parachute config set keys.toggle \"SUPER + ALT + P\"`) and run the command again.\n\
         -- Remove with `parachute setup bindings --remove`.\n\n",
    );
    out.push_str(&format!("local parachute = {}\n\n", q(&sh_word(exe))));
    out.push_str(PLAIN_LUA);
    if !toggle.trim().is_empty() {
        out.push_str(&format!(
            "-- One key opens the assistant; it stays on top until the key is pressed again.\n\
             o.bind({}, \"Parachute: open / close the assistant\", parachute .. \" menu talk\")\n\n",
            q(toggle.trim())
        ));
    }
    if !stop.trim().is_empty() {
        out.push_str(&format!(
            "-- Stops what Parachute is doing, whatever has the focus. (While it works, Esc stops it too.)\n\
             o.bind({}, \"Parachute: stop\", parachute .. \" menu stop\")\n\n",
            q(stop.trim())
        ));
    }
    if !hold.trim().is_empty() {
        out.push_str(&format!(
            "-- Hold to talk; let go to run what was said.\n\
             o.bind_hold({}, \"Parachute: talk (hold)\", parachute .. \" listen --once --hold\",\n  \
             \"Parachute: run what was said\", parachute .. \" listen --stop\")\n\n",
            q(hold.trim())
        ));
    }
    // Omarchy writes one rule per effect (default/hypr/apps/system.lua).
    out.push_str(
        "-- Parachute's Settings window floats, centred.\n\
         if o.window then\n  \
         o.window(\"^dev\\\\.parachute\\\\.Settings$\", { float = true })\n  \
         o.window(\"^dev\\\\.parachute\\\\.Settings$\", { center = true })\n  \
         o.window(\"^dev\\\\.parachute\\\\.Settings$\", { size = { 940, 760 } })\nend\n",
    );
    out
}

/// Stand-ins for Omarchy's helpers, for a Hyprland without Omarchy.
const PLAIN_LUA: &str = "\
local o = o
if type(o) ~= \"table\" or not o.bind or not o.bind_hold then
  -- No Omarchy here: the same with Hyprland's own functions.
  o = {}
  function o.bind(keys, description, command, options)
    options = options or {}
    options.description = description
    hl.bind(keys, hl.dsp.exec_cmd(command), options)
  end
  function o.bind_hold(keys, press_description, press, release_description, release)
    o.bind(keys, press_description, press)
    o.bind(keys, release_description, release,
      { release = true, transparent = true, ignore_mods = true, non_consuming = true })
  end
end

";

/// `SUPER + ALT + P` as hyprlang's `SUPER ALT, P`.
fn hyprlang_key(keys: &str) -> Option<(String, String)> {
    let mut parts: Vec<&str> = keys.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let key = parts.pop()?;
    Some((parts.join(" "), key.to_string()))
}

/// The same bindings for a hyprlang (`.conf`) Hyprland config.
pub fn bindings_conf(toggle: &str, hold: &str, stop: &str, exe: &str) -> String {
    // hyprlang takes `#` for a comment unless it is doubled.
    let exe = sh_word(exe).replace('#', "##");
    let mut out = format!(
        "{CONF_HEAD} Written by `parachute setup bindings` from [keys]\n\
         # in ~/.config/parachute/config.toml. Do not edit; remove with `parachute setup bindings --remove`.\n",
    );
    if let Some((mods, key)) = hyprlang_key(toggle) {
        out.push_str(&format!(
            "bindd = {mods}, {key}, Parachute: open / close the assistant, exec, {exe} menu talk\n"
        ));
    }
    if let Some((mods, key)) = hyprlang_key(stop) {
        out.push_str(&format!(
            "bindd = {mods}, {key}, Parachute: stop, exec, {exe} menu stop\n"
        ));
    }
    if let Some((mods, key)) = hyprlang_key(hold) {
        out.push_str(&format!(
            "bindd = {mods}, {key}, Parachute: talk (hold), exec, {exe} listen --once --hold\n\
             bindrd = {mods}, {key}, Parachute: run what was said, exec, {exe} listen --stop\n"
        ));
    }
    out.push_str(
        "windowrule = float on, center on, size 940 760, match:class ^dev\\.parachute\\.Settings$\n",
    );
    out
}

/// Hyprland's modifier bits, as `hyprctl binds -j` reports them.
fn modmask(mods: &str) -> u64 {
    mods.split_whitespace()
        .map(|m| match m.to_ascii_uppercase().as_str() {
            "SHIFT" => 1,
            "CTRL" | "CONTROL" => 4,
            "ALT" => 8,
            "SUPER" | "WIN" | "MOD4" => 64,
            _ => 0,
        })
        .sum()
}

/// The keys of `[keys]`.
struct Chords {
    toggle: String,
    hold: String,
    stop: String,
}

impl Chords {
    fn load() -> Result<Self> {
        let config = Config::load()?;
        let get = |path: &str| -> Result<String> {
            let keys = config.get(path);
            // Also for a file edited by hand: a line break would end the line we write.
            if let Some(Err(e)) = parachute_config::schema::key(path).map(|k| k.check(&keys)) {
                bail!("{e}");
            }
            Ok(keys.trim().to_string())
        };
        Ok(Self {
            toggle: get("keys.toggle")?,
            hold: get("keys.hold")?,
            stop: get("keys.stop")?,
        })
    }

    /// Each key with what it is for, and whether its release is bound too.
    fn each(&self) -> [(&str, &'static str, bool); 3] {
        [
            (&self.toggle, "Parachute: open / close the assistant", false),
            (&self.hold, "Parachute: talk (hold)", true),
            (&self.stop, "Parachute: stop", false),
        ]
    }

    fn none(&self) -> bool {
        self.each().iter().all(|(k, ..)| k.is_empty())
    }
}

/// A key as Hyprland compares it: the modifier bits and the key's name.
fn chord(keys: &str) -> Option<(u64, String)> {
    let (mods, key) = hyprlang_key(keys)?;
    Some((modmask(&mods), key.to_ascii_lowercase()))
}

/// Keys that would do two things: `(keys, what else they do)`. Something else in Hyprland, or
/// another key of `[keys]`.
fn conflicts(chords: &Chords) -> Vec<(String, String)> {
    let binds = std::process::Command::new("hyprctl")
        .args(["binds", "-j"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_default();
    conflicts_in(chords, &binds)
}

fn conflicts_in(chords: &Chords, binds: &serde_json::Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let all = chords.each();
    for (i, (keys, _, released)) in all.iter().enumerate() {
        let Some(wanted) = chord(keys) else { continue };
        for (other, what, _) in &all[..i] {
            if chord(other).as_ref() == Some(&wanted) {
                out.push((keys.to_string(), what.to_string()));
            }
        }
        for b in binds.as_array().into_iter().flatten() {
            let bound = (
                b["modmask"].as_u64().unwrap_or(0),
                b["key"].as_str().unwrap_or("").to_ascii_lowercase(),
            );
            // A binding on the release only matters to a key whose release we use.
            if bound != wanted || (b["release"].as_bool().unwrap_or(false) && !released) {
                continue;
            }
            let what = ["description", "arg"]
                .iter()
                .find_map(|k| b[*k].as_str().filter(|s| !s.is_empty()))
                .unwrap_or("?");
            if !what.starts_with("Parachute") {
                out.push((keys.to_string(), what.to_string()));
            }
        }
    }
    out
}

/// Lines of `text` that are not comments.
fn active_lines<'a>(text: &'a str, comment: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .map(str::trim)
        .filter(move |l| !l.is_empty() && !l.starts_with(comment))
}

/// What differs between the two kinds of Hyprland config.
struct Manager {
    /// `hyprland.lua` or `hyprland.conf`.
    root: PathBuf,
    /// The user's file for key bindings, which the root may or may not load.
    user: PathBuf,
    /// The file we write.
    ours: PathBuf,
    lua: bool,
}

impl Manager {
    /// The one in use: Lua when there is a `hyprland.lua`.
    fn find() -> Result<Option<Self>> {
        let hypr = config_home()?.join("hypr");
        Ok([("lua", true), ("conf", false)]
            .into_iter()
            .find_map(|(ext, lua)| {
                let root = hypr.join(format!("hyprland.{ext}"));
                root.is_file().then(|| Self {
                    root,
                    user: hypr.join(format!("bindings.{ext}")),
                    ours: hypr.join(format!("parachute.{ext}")),
                    lua,
                })
            }))
    }

    fn marks(&self) -> (&'static str, &'static str) {
        if self.lua {
            (BIND_BEGIN, BIND_END)
        } else {
            (CONF_BEGIN, CONF_END)
        }
    }

    fn comment(&self) -> &'static str {
        if self.lua { "--" } else { "#" }
    }

    /// True when the root loads the user's bindings file. One it does not load is a leftover:
    /// a line in there would do nothing.
    fn loads_user(&self, root: &str) -> bool {
        self.user.is_file()
            && active_lines(root, self.comment()).any(|l| {
                if self.lua {
                    l.contains("bindings")
                } else {
                    l.starts_with("source") && (l.contains("bindings.conf") || l.contains('*'))
                }
            })
    }

    /// The block that loads our file.
    fn block(&self) -> Result<String> {
        let (begin, end) = self.marks();
        let usual = self.ours.parent() == Some(home()?.join(".config/hypr").as_path());
        let path = self.ours.display().to_string();
        let line = match (self.lua, usual) {
            // pcall: if parachute.lua is ever missing or broken, the rest still loads.
            (true, true) => {
                "pcall(dofile, os.getenv(\"HOME\") .. \"/.config/hypr/parachute.lua\")".to_string()
            }
            (true, false) => format!(
                "pcall(dofile, \"{}\")",
                path.replace('\\', "\\\\").replace('"', "\\\"")
            ),
            (false, true) => "source = ~/.config/hypr/parachute.conf".to_string(),
            (false, false) => format!("source = {}", path.replace('#', "##")),
        };
        Ok(format!("{begin}\n{line}\n{end}\n"))
    }

    fn write(&self, c: &Chords) -> String {
        if self.lua {
            bindings_lua(&c.toggle, &c.hold, &c.stop, &exe())
        } else {
            bindings_conf(&c.toggle, &c.hold, &c.stop, &exe())
        }
    }

    /// The changes to the files. `chords`: `None` to take everything out.
    fn edits(&self, chords: Option<&Chords>) -> Result<Vec<Edit>> {
        let root = read(&self.root)?.unwrap_or_default();
        let target = if self.loads_user(&root) {
            &self.user
        } else {
            &self.root
        };
        let block = self.block()?;
        let mut edits = Vec::new();
        for file in [&self.user, &self.root] {
            let Some(old) = read(file)? else { continue };
            let (begin, end) = self.marks();
            let block = (chords.is_some() && file == target).then_some(block.as_str());
            edits.push(Edit {
                path: file.clone(),
                new: Some(
                    set_block(&old, begin, end, block).with_context(|| format!("in {}", file.display()))?,
                ),
                backup: true,
            });
        }
        let old = read(&self.ours)?;
        let head = if self.lua { LUA_HEAD } else { CONF_HEAD };
        let ours = old.as_deref().is_none_or(|t| t.starts_with(head));
        let older = old.as_deref().is_some_and(|t| t.contains(OLD_HEAD));
        match (chords, old) {
            (Some(c), _) => edits.push(Edit {
                path: self.ours.clone(),
                new: Some(self.write(c)),
                // A file we did not write, or one that asked to be edited, is kept as a copy.
                backup: !ours,
            }),
            (None, Some(_)) if ours || older => edits.push(Edit {
                path: self.ours.clone(),
                new: None,
                backup: !ours,
            }),
            (None, Some(_)) => println!("kept {}: Parachute did not write it.", self.ours.display()),
            (None, None) => {}
        }
        // Our file first: a file that loads it must find it.
        edits.reverse();
        Ok(edits)
    }

    /// Whether the config loads our file, and the file.
    fn installed(&self) -> Option<String> {
        let ours = std::fs::read_to_string(&self.ours).ok()?;
        let root = std::fs::read_to_string(&self.root).ok()?;
        let user = if self.loads_user(&root) {
            std::fs::read_to_string(&self.user).unwrap_or_default()
        } else {
            String::new()
        };
        let names = |text: &str| {
            active_lines(text, self.comment()).any(|l| {
                ["parachute.lua", "parachute.conf", "hypr.parachute"]
                    .iter()
                    .any(|n| l.contains(n))
            })
        };
        (names(&root) || names(&user)).then_some(ours)
    }
}

/// Tell Hyprland to read its config again. False: it did not.
fn reload() -> bool {
    std::process::Command::new("hyprctl")
        .arg("reload")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn bindings(opts: Opts) -> Result<()> {
    // Taking them out does not need the settings, which may be broken.
    let chords = if opts.remove { None } else { Some(Chords::load()?) };
    let Some(manager) = Manager::find()? else {
        if opts.remove {
            println!("Key bindings: nothing to change.");
            return Ok(());
        }
        bail!(
            "no Hyprland config in {} (hyprland.lua or hyprland.conf)",
            config_home()?.join("hypr").display()
        );
    };
    if chords.as_ref().is_some_and(Chords::none) {
        println!("Every key in [keys] is empty: taking the bindings out.");
    }
    let chords = chords.filter(|c| !c.none());
    let edits = manager.edits(chords.as_ref())?;
    for (keys, other) in chords.as_ref().map(conflicts).unwrap_or_default() {
        println!(
            "warning: {keys} is already bound to \"{other}\"; Hyprland would run both. Pick another key with `parachute config set keys.toggle ...`."
        );
    }
    if !apply("Key bindings", edits, opts)? {
        return Ok(());
    }
    // Hyprland watches its own config files, not a file they load: when only
    // Parachute's file changed (a new key), it has to be told.
    let reloaded = reload();
    match &chords {
        None => println!("Parachute's key bindings are out of the config."),
        Some(c) => {
            for (keys, what, _) in c.each().iter().filter(|(k, ..)| !k.is_empty()) {
                println!("{keys}: {}.", what.trim_start_matches("Parachute: "));
            }
        }
    }
    if reloaded {
        println!("Hyprland has reloaded its config; check with `hyprctl binds | grep -i parachute`.");
    } else {
        println!(
            "Hyprland did not reload its config. Run `hyprctl reload` in your session, or log in again."
        );
    }
    Ok(())
}

/// The bindings file, when Hyprland's config loads it.
fn installed_bindings() -> Option<String> {
    Manager::find().ok()??.installed()
}

/// Whether `parachute setup bindings` has been applied.
pub fn bindings_installed() -> bool {
    installed_bindings().is_some()
}

/// Whether `keys` really opens the assistant: the bindings are installed, and with this key.
/// A changed setting counts only once `parachute setup bindings` has run again.
pub fn toggle_bound(keys: &str) -> bool {
    installed_bindings().is_some_and(|text| binds_toggle(&text, keys))
}

fn binds_toggle(text: &str, keys: &str) -> bool {
    let conf = hyprlang_key(keys).map(|(mods, key)| format!("bindd = {mods}, {key}, Parachute: open"));
    text.contains(&format!("o.bind(\"{}\", \"Parachute: open", keys.trim()))
        || conf.is_some_and(|c| text.contains(&c))
}

/// Changes when the bindings file does.
pub fn bindings_stamp() -> u64 {
    Manager::find()
        .ok()
        .flatten()
        .and_then(|m| std::fs::metadata(m.ours).ok()?.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAYBAR: &str = r#"{
  // Omarchy's bar
  "layer": "top",
  "modules-left": ["custom/omarchy", "hyprland/workspaces"],
  "modules-right": [
    "group/tray-expander",
    "battery"
  ],
  "battery": {
    "format": "{capacity}% {icon}" // percent
  }
}
"#;

    #[test]
    fn waybar_add_then_remove_gives_the_file_back() {
        let added = waybar_add(WAYBAR, "/usr/bin/parachute").unwrap();
        assert!(
            added.contains("\"modules-right\": [\n    \"custom/parachute\",\n    \"group/tray-expander\""),
            "{added}"
        );
        assert_eq!(
            waybar_remove(&added).unwrap(),
            WAYBAR,
            "remove gives the file back, byte for byte"
        );
        let one_line = "{ \"modules-right\": [\"clock\"] }";
        let added_one = waybar_add(one_line, "p").unwrap();
        assert!(
            added_one.contains("[\"custom/parachute\", \"clock\"]"),
            "{added_one}"
        );
        assert!(added.contains("\"exec\": \"/usr/bin/parachute bar --watch\""));
        assert!(added.contains("// Omarchy's bar"), "comments stay");
        // Adding twice changes nothing more.
        assert_eq!(waybar_add(&added, "/usr/bin/parachute").unwrap(), added);
        // Valid JSON once the comments are gone.
        let plain: String = added
            .lines()
            .map(|l| l.split(" //").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        let v: serde_json::Value = serde_json::from_str(&plain).unwrap();
        assert_eq!(v["modules-right"][0], "custom/parachute");
        assert_eq!(v["custom/parachute"]["return-type"], "json");
        let removed = waybar_remove(&added).unwrap();
        let plain: String = removed
            .lines()
            .map(|l| l.split(" //").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        let v: serde_json::Value = serde_json::from_str(&plain).unwrap();
        assert_eq!(v["modules-right"][0], "group/tray-expander");
        assert!(v.get("custom/parachute").is_none());
    }

    #[test]
    fn shell_json_add_is_idempotent_and_remove_undoes_it() {
        let text = "{\n  \"bar\": {\n    \"layout\": {\n      \"right\": [\n        {\n          \"id\": \"omarchy.tray\"\n        }\n      ]\n    },\n    \"position\": \"top\"\n  },\n  \"version\": 1\n}\n";
        let added = edit_shell_json(text, false).unwrap();
        let v: serde_json::Value = serde_json::from_str(&added).unwrap();
        assert_eq!(v["bar"]["layout"]["right"][0]["id"], PLUGIN_ID);
        assert_eq!(v["bar"]["layout"]["right"][1]["id"], "omarchy.tray");
        let centred =
            "{\"bar\":{\"layout\":{\"centerBegin\":[{\"id\":\"omarchy.indicators\"}],\"right\":[]}}}";
        let v: serde_json::Value = serde_json::from_str(&edit_shell_json(centred, false).unwrap()).unwrap();
        assert_eq!(v["bar"]["layout"]["centerBegin"][1]["id"], PLUGIN_ID);
        assert_eq!(v["bar"]["layout"]["right"].as_array().unwrap().len(), 0);
        assert_eq!(edit_shell_json(&added, false).unwrap(), added);
        assert_eq!(edit_shell_json(&added, true).unwrap(), text);
    }

    #[test]
    fn blocks_are_added_replaced_and_removed() {
        let user = "-- my binds\no.bind(\"SUPER + O\", \"x\", \"y\")\n";
        let with = set_block(
            user,
            BIND_BEGIN,
            BIND_END,
            Some(
                "-- parachute:begin (managed by `parachute setup bindings`; undo with --remove)\nA\n-- parachute:end\n",
            ),
        )
        .unwrap();
        assert!(with.starts_with(user));
        assert!(with.contains("\n\n-- parachute:begin"));
        let again = set_block(
            &with,
            BIND_BEGIN,
            BIND_END,
            Some(
                "-- parachute:begin (managed by `parachute setup bindings`; undo with --remove)\nB\n-- parachute:end\n",
            ),
        )
        .unwrap();
        assert!(again.contains("\nB\n") && !again.contains("\nA\n"));
        assert_eq!(set_block(&again, BIND_BEGIN, BIND_END, None).unwrap(), user);
    }

    #[test]
    fn binding_files() {
        let lua = bindings_lua(
            "SUPER + ALT + P",
            "",
            "SUPER + ALT + ESCAPE",
            "/usr/bin/parachute",
        );
        assert!(
            lua.contains(
                "o.bind(\"SUPER + ALT + ESCAPE\", \"Parachute: stop\", parachute .. \" menu stop\")"
            )
        );
        assert!(lua.contains("o.bind(\"SUPER + ALT + P\", \"Parachute: open / close the assistant\", parachute .. \" menu talk\")"));
        assert!(
            !lua.contains("\no.bind_hold("),
            "no hold key was asked for: {lua}"
        );
        let conf = bindings_conf("SUPER + ALT + P", "SUPER + SHIFT + ALT + P", "", "parachute");
        assert!(conf.contains(
            "bindd = SUPER ALT, P, Parachute: open / close the assistant, exec, parachute menu talk"
        ));
        assert!(conf.contains("bindrd = SUPER SHIFT ALT, P,"));
        assert_eq!(modmask("SUPER ALT"), 72);
    }

    /// The text without comments, for a strict parser.
    fn strict(text: &str) -> serde_json::Value {
        let plain: Vec<&str> = text.lines().map(|l| l.split("//").next().unwrap_or("")).collect();
        serde_json::from_str(&plain.join("\n")).unwrap_or_else(|e| panic!("{e}\n{text}"))
    }

    #[test]
    fn waybar_comments_spaces_and_plain_values_survive() {
        for text in [
            "{\n  \"modules-right\": [\"clock\"] // clock on the right\n}\n",
            "{\n  \"modules-right\": [\"clock\"],\n  \"clock\": {} // my clock\n}\n",
            "{\n  // \"modules-right\": [\"old\"],\n  \"modules-right\": [\"clock\"]\n}\n",
            "{\n  \"modules-right\": [\"clock\"],\n  \"clock\": {\"tooltip-format\": \"custom/parachute\"}\n}\n",
        ] {
            assert_eq!(waybar_remove(text).unwrap(), text, "nothing of ours in it");
            let added = waybar_add(text, "p").unwrap();
            let v = strict(&added);
            assert_eq!(v["modules-right"][0], MODULE, "{added}");
            assert_eq!(v[MODULE]["exec"], "p bar --watch", "{added}");
            assert!(waybar_has(&added));
            assert_eq!(waybar_remove(&added).unwrap(), text);
        }
        let spaced =
            "{ \"modules-left\": [\"clock\", \"custom/parachute\"], \"custom/parachute\" : {}, \"a\": 1 }";
        assert_eq!(
            strict(&waybar_remove(spaced).unwrap()),
            serde_json::json!({"modules-left": ["clock"], "a": 1})
        );
        assert!(waybar_add("{ \"modules-right\": [\"clock\" }", "p").is_err());
    }

    #[test]
    fn waybar_with_several_bars_gets_the_whole_module_in_one() {
        let text = "[{\"modules-right\": [\"clock\"]}, {\"modules-right\": [\"clock\"]}]";
        let added = waybar_add(text, "p").unwrap();
        let v = strict(&added);
        assert_eq!(v[0]["modules-right"][0], MODULE);
        assert!(v[0][MODULE].is_object() && v[1].get(MODULE).is_none(), "{added}");
        let both = "[{\"modules-right\": [\"custom/parachute\"], \"custom/parachute\": {}},\n {\"modules-right\": [], \"custom/parachute\": {}}]";
        let v = strict(&waybar_remove(both).unwrap());
        assert_eq!(
            v,
            serde_json::json!([{"modules-right": []}, {"modules-right": []}])
        );
    }

    #[test]
    fn waybar_keeps_where_the_user_moved_the_module() {
        let moved = waybar_add(
            "{\"modules-left\": [\"custom/parachute\"], \"modules-right\": [\"clock\"]}",
            "p",
        )
        .unwrap();
        let v = strict(&moved);
        assert_eq!(v["modules-left"][0], MODULE);
        assert_eq!(v["modules-right"], serde_json::json!(["clock"]));
        assert_eq!(waybar_add(&moved, "p").unwrap(), moved);
        let group = "{\"modules-right\": [\"group/g\"], \"group/g\": {\"modules\": [\"custom/parachute\"]}}";
        assert_eq!(
            strict(&waybar_add(group, "p").unwrap())["modules-right"],
            serde_json::json!(["group/g"])
        );
    }

    #[test]
    fn a_new_style_sheet_builds_on_the_system_one_and_goes_away_again() {
        let new = edit_css(None, false, Some("/etc/xdg/waybar/style.css"))
            .unwrap()
            .unwrap();
        assert!(
            new.contains("@import \"/etc/xdg/waybar/style.css\";\n#custom-parachute"),
            "{new}"
        );
        let again = edit_css(Some(&new), false, Some("/etc/xdg/waybar/style.css")).unwrap();
        assert_eq!(again.as_deref(), Some(new.as_str()));
        assert_eq!(edit_css(Some(&new), true, None).unwrap(), None);
        assert_eq!(edit_css(None, true, None).unwrap(), None);
        // A sheet of the user's own.
        let with = edit_css(Some("* { color: red; }\n"), false, Some("/x"))
            .unwrap()
            .unwrap();
        assert!(!with.contains("@import"));
        assert_eq!(
            edit_css(Some(&with), true, None).unwrap().unwrap(),
            "* { color: red; }\n"
        );
        assert_eq!(edit_css(Some(""), true, None).unwrap().as_deref(), Some(""));
    }

    #[test]
    fn a_damaged_block_is_refused() {
        let block = format!("{BIND_BEGIN}\nx\n{BIND_END}\n");
        for text in [
            format!("a\n{BIND_BEGIN}\nx\nuser\n"),
            format!("{BIND_END}\nx\n{BIND_BEGIN}\n"),
            format!("{BIND_BEGIN}\nx\nuser\n{block}"),
            format!("{BIND_END}\n"),
        ] {
            assert!(set_block(&text, BIND_BEGIN, BIND_END, None).is_err(), "{text}");
            assert!(
                set_block(&text, BIND_BEGIN, BIND_END, Some(&block)).is_err(),
                "{text}"
            );
        }
        // Two whole blocks: both are ours. What stands between and behind them stays.
        let twice = format!("a\n\n{block}b\n\n{block}c\n");
        assert_eq!(
            set_block(&twice, BIND_BEGIN, BIND_END, None).unwrap(),
            "a\nb\nc\n"
        );
        let once = set_block(&twice, BIND_BEGIN, BIND_END, Some(&block)).unwrap();
        assert_eq!(once, format!("a\n\n{block}b\nc\n"));
    }

    #[test]
    fn a_path_with_spaces_or_quotes_is_one_word() {
        assert_eq!(sh_word("/usr/bin/parachute"), "/usr/bin/parachute");
        for exe in [
            "/My Tools/parachute",
            "/Sam's $(x)/parachute",
            "/a \"b\"/parachute",
            "/c#d/parachute",
        ] {
            let word = sh_word(exe);
            let out = std::process::Command::new("sh")
                .args(["-c", &format!("printf %s {word}")])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), exe);
            let v = strict(&waybar_add("{\"modules-right\": []}", exe).unwrap());
            assert_eq!(v[MODULE]["on-click"], format!("{word} settings"));
            let conf = bindings_conf("", "", "SUPER + S", exe);
            assert!(
                conf.contains(&format!("exec, {} menu stop\n", word.replace('#', "##"))),
                "{conf}"
            );
        }
    }

    #[test]
    fn keys_that_do_two_things_are_named() {
        let c = |toggle: &str, hold: &str, stop: &str| Chords {
            toggle: toggle.into(),
            hold: hold.into(),
            stop: stop.into(),
        };
        let binds = serde_json::json!([
            {"modmask": 72, "key": "P", "release": true, "description": "", "arg": "their release"},
            {"modmask": 64, "key": "S", "release": false, "description": "Search", "arg": "x"},
            {"modmask": 72, "key": "P", "release": false, "description": "Parachute: stop"},
        ]);
        assert_eq!(conflicts_in(&c("SUPER + ALT + P", "", ""), &binds), []);
        assert_eq!(
            conflicts_in(&c("SUPER + ALT + P", "ALT + SUPER + p", "SUPER + s"), &binds),
            [
                (
                    "ALT + SUPER + p".into(),
                    "Parachute: open / close the assistant".into()
                ),
                ("ALT + SUPER + p".into(), "their release".into()),
                ("SUPER + s".into(), "Search".into()),
            ]
        );
    }

    #[test]
    fn the_bar_knows_which_key_is_bound() {
        for text in [
            bindings_lua("SUPER + ALT + P", "", "", "p"),
            bindings_conf("SUPER + ALT + P", "", "", "p"),
        ] {
            assert!(binds_toggle(&text, "SUPER + ALT + P"));
            assert!(!binds_toggle(&text, "SUPER + F8"));
        }
    }

    #[test]
    fn an_unchanged_shell_json_keeps_its_bytes() {
        let compact = "{\"bar\":{\"layout\":{\"right\":[{\"id\":\"clock\"}]}}}";
        assert_eq!(edit_shell_json(compact, true).unwrap(), compact);
    }
}
