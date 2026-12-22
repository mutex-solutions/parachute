//! `parachute setup`: put Parachute into the desktop — the bar item and the key bindings.
//!
//! Every command shows the exact change as a diff, asks before it writes, keeps a backup
//! of each file it touches (`name.bak.<unix time>`, as Omarchy does) and can undo itself
//! with `--remove`. Files it owns alone (`~/.config/hypr/parachute.lua`, the plugin
//! directory) are written without a backup.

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

/// Show the diffs, ask, back up, write. Returns whether anything was written.
fn apply(what: &str, edits: Vec<Edit>, opts: Opts) -> Result<bool> {
    let mut pending = Vec::new();
    for e in edits {
        let old = std::fs::read_to_string(&e.path).ok();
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
    for (e, old) in pending {
        if e.backup && old.is_some() {
            let name = e.path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            let bak = e.path.with_file_name(format!("{name}.bak.{stamp}"));
            std::fs::copy(&e.path, &bak)?;
            println!("backup: {}", bak.display());
        }
        match e.new {
            Some(text) => {
                if let Some(dir) = e.path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&e.path, text)
                    .with_context(|| format!("cannot write {}", e.path.display()))?;
                println!("wrote:  {}", e.path.display());
            }
            None => {
                std::fs::remove_file(&e.path)?;
                println!("removed: {}", e.path.display());
            }
        }
    }
    Ok(true)
}

/// Run `parachute setup ...`.
pub fn run(cmd: SetupCmd) -> Result<()> {
    match cmd {
        SetupCmd::Bar(o) => bar(o),
        SetupCmd::Waybar(o) => waybar(o),
        SetupCmd::Bindings(o) => bindings(o),
        SetupCmd::All(o) => {
            bar(o)?;
            bindings(o)
        }
        SetupCmd::Check { json } => std::process::exit(super::check::run(json)),
        SetupCmd::Conflicts => {
            let config = Config::load()?;
            for name in ["keys.toggle", "keys.hold", "keys.stop"] {
                let keys = config.get(name);
                for other in taken(&keys) {
                    println!("{keys}\t{other}");
                }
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
                .is_some_and(|t| t.contains("\"custom/parachute\""));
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
    if shell_json.is_file() {
        return shell_plugin(&shell_json, opts);
    }
    if waybar_config()?.is_some() {
        return waybar(opts);
    }
    bail!(
        "found neither the Omarchy shell ({}) nor a Waybar config. \
         For another bar, run `parachute bar --watch` as a JSON module (see docs/omarchy.md).",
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
    if remove {
        for section in layout.values_mut() {
            if let Some(a) = section.as_array_mut() {
                a.retain(|w| !is_ours(w));
            }
        }
    } else if !present {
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
    } else {
        return Ok(text.to_string());
    }
    Ok(serde_json::to_string_pretty(&v)? + "\n")
}

fn shell_plugin(shell_json: &Path, opts: Opts) -> Result<()> {
    let dir = config_home()?.join("omarchy/plugins").join(PLUGIN_ID);
    let old = std::fs::read_to_string(shell_json)?;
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
    edits.push(Edit {
        path: shell_json.to_path_buf(),
        new: Some(edit_shell_json(&old, opts.remove)?),
        backup: true,
    });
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
    Ok(["config.jsonc", "config.json", "config"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file()))
}

fn waybar_module(exe: &str) -> String {
    format!(
        "  \"custom/parachute\": {{\n    \"exec\": \"{exe} bar --watch\",\n    \"return-type\": \"json\",\n    \"format\": \"{{}}\",\n    \"tooltip\": true,\n    \"on-click\": \"{exe} settings\",\n    \"on-click-right\": \"{exe} menu\",\n    \"on-click-middle\": \"{exe} menu talk\"\n  }}"
    )
}

/// Take `"custom/parachute"` out of the module lists and drop its definition.
pub fn waybar_remove(text: &str) -> String {
    let mut out = text.to_string();
    // The definition: from the comma before the key to its closing brace.
    if let Some(key) = out.find("\"custom/parachute\":")
        && let Some(open) = out[key..].find('{').map(|i| key + i)
        && let Some(close) = matching_brace(&out, open)
    {
        let before = out[..key].trim_end();
        let start = if before.ends_with(',') {
            before.len() - 1
        } else {
            before.len()
        };
        let mut end = close + 1;
        // First entry of the object: its own trailing comma goes instead.
        if !before.ends_with(',') && out[end..].trim_start().starts_with(',') {
            end += out[end..].find(',').map_or(0, |i| i + 1);
        }
        out.replace_range(start..end, "");
    }
    // The list entries.
    while let Some(at) = out.find("\"custom/parachute\"") {
        let mut end = at + "\"custom/parachute\"".len();
        let rest = &out[end..];
        let ws = rest.len() - rest.trim_start().len();
        if rest.trim_start().starts_with(',') {
            end += ws + 1;
        }
        // Alone on its line: the line goes. Else the spaces after the comma go.
        let line = out[..at].rfind('\n').unwrap_or(0);
        let alone = out[line..at].trim().is_empty() && out[end..].starts_with('\n');
        if alone {
            out.replace_range(line..end, "");
        } else {
            let rest = &out[end..];
            end += rest.len() - rest.trim_start_matches(' ').len();
            out.replace_range(at..end, "");
        }
    }
    out
}

fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let (mut depth, mut in_string, mut escaped) = (0i32, false, false);
    for (i, c) in text[open..].char_indices() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Put `"custom/parachute"` first in `modules-right` and its definition at the end of the
/// top-level object. Works on the text, so the user's comments and layout stay.
pub fn waybar_add(text: &str, exe: &str) -> Result<String> {
    let mut out = waybar_remove(text);
    let list = out
        .find("\"modules-right\"")
        .and_then(|k| out[k..].find('[').map(|i| k + i + 1))
        .context(
            "the Waybar config has no \"modules-right\" list; add \"custom/parachute\" to a list yourself",
        )?;
    let rest = &out[list..];
    let entry = if rest.trim_start().starts_with(']') {
        "\"custom/parachute\"".to_string()
    } else if let Some(after) = rest.strip_prefix('\n') {
        // One entry per line: ours gets its own line, indented like the next.
        let indent = &after[..after.len() - after.trim_start_matches([' ', '\t']).len()];
        format!("\n{indent}\"custom/parachute\",")
    } else {
        "\"custom/parachute\", ".to_string()
    };
    out.insert_str(list, &entry);
    let end = out.rfind('}').context("the Waybar config has no closing brace")?;
    let before = out[..end].trim_end();
    let comma = if before.ends_with(',') || before.ends_with('{') {
        ""
    } else {
        ","
    };
    let insert = format!("{comma}\n{}\n", waybar_module(exe));
    let keep = before.len();
    out.replace_range(keep..end, &insert);
    Ok(out)
}

/// Parachute's block for Waybar's `style.css`. Colours come from `parachute bar` itself
/// (Pango markup from the theme), so they follow theme switches; this is spacing and motion.
fn waybar_css() -> String {
    format!(
        "{WAYBAR_BEGIN}\n\
         #custom-parachute {{ min-width: 12px; margin: 0 7.5px; }}\n\
         @keyframes parachute-breathe {{ from {{ opacity: 1; }} to {{ opacity: 0.45; }} }}\n\
         #custom-parachute.listening {{ animation: parachute-breathe 0.9s ease-in-out infinite alternate; }}\n\
         #custom-parachute.thinking, #custom-parachute.working {{ animation: parachute-breathe 0.5s ease-in-out infinite alternate; }}\n\
         {WAYBAR_END}\n"
    )
}

/// Replace or remove a marked block in `text`.
pub fn set_block(text: &str, begin: &str, end: &str, block: Option<&str>) -> String {
    let mut out = text.to_string();
    if let (Some(a), Some(b)) = (out.find(begin), out.find(end)) {
        let b = b + end.len();
        let b = if out[b..].starts_with('\n') { b + 1 } else { b };
        let a = if out[..a].ends_with("\n\n") { a - 1 } else { a };
        out.replace_range(a..b, "");
    }
    if let Some(block) = block {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(block);
    }
    out
}

fn waybar(opts: Opts) -> Result<()> {
    let Some(config) = waybar_config()? else {
        bail!("no Waybar config in {}", config_home()?.join("waybar").display());
    };
    let style = config.with_file_name("style.css");
    let old = std::fs::read_to_string(&config)?;
    let old_css = std::fs::read_to_string(&style).unwrap_or_default();
    let new = if opts.remove {
        waybar_remove(&old)
    } else {
        waybar_add(&old, &exe())?
    };
    let css = waybar_css();
    let new_css = set_block(
        &old_css,
        WAYBAR_BEGIN,
        WAYBAR_END,
        (!opts.remove).then_some(css.as_str()),
    );
    let edits = vec![
        Edit {
            path: config,
            new: Some(new),
            backup: true,
        },
        Edit {
            path: style,
            new: Some(new_css),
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

/// The Lua file for Omarchy's Hyprland config (`o.bind`, `o.bind_hold` are Omarchy's helpers).
pub fn bindings_lua(toggle: &str, hold: &str, stop: &str, exe: &str) -> String {
    let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut out = String::from(
        "-- Parachute key bindings for Hyprland.\n\
         -- Written by `parachute setup bindings` from [keys] in ~/.config/parachute/config.toml.\n\
         -- Do not edit: change the keys in Parachute's Settings (or with\n\
         -- `parachute config set keys.toggle \"SUPER + ALT + P\"`) and run the command again.\n\
         -- Remove with `parachute setup bindings --remove`.\n\n",
    );
    out.push_str(&format!("local parachute = {}\n\n", q(exe)));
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

/// `SUPER + ALT + P` as hyprlang's `SUPER ALT, P`.
fn hyprlang_key(keys: &str) -> Option<(String, String)> {
    let mut parts: Vec<&str> = keys.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let key = parts.pop()?;
    Some((parts.join(" "), key.to_string()))
}

/// The same bindings for a hyprlang (`.conf`) Hyprland config.
pub fn bindings_conf(toggle: &str, hold: &str, stop: &str, exe: &str) -> String {
    let mut out = String::from(
        "# Parachute key bindings for Hyprland. Written by `parachute setup bindings` from [keys]\n\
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

/// Bindings Hyprland already has on `keys` that are not Parachute's: their descriptions.
fn taken(keys: &str) -> Vec<String> {
    let Some((mods, key)) = hyprlang_key(keys) else {
        return Vec::new();
    };
    let Ok(out) = std::process::Command::new("hyprctl")
        .args(["binds", "-j"])
        .output()
    else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Array(binds)) = serde_json::from_slice(&out.stdout) else {
        return Vec::new();
    };
    binds
        .iter()
        .filter(|b| {
            b["modmask"].as_u64() == Some(modmask(&mods))
                && b["key"].as_str().is_some_and(|k| k.eq_ignore_ascii_case(&key))
                && !b["release"].as_bool().unwrap_or(false)
        })
        .map(|b| {
            let d = b["description"].as_str().unwrap_or("");
            if d.is_empty() {
                b["arg"].as_str().unwrap_or("?").to_string()
            } else {
                d.to_string()
            }
        })
        .filter(|d| !d.starts_with("Parachute"))
        .collect()
}

fn bindings(opts: Opts) -> Result<()> {
    let config = Config::load()?;
    let (toggle, hold, stop) = (
        config.get("keys.toggle"),
        config.get("keys.hold"),
        config.get("keys.stop"),
    );
    let hypr = config_home()?.join("hypr");
    let lua = hypr.join("hyprland.lua").is_file();
    if !lua && !hypr.join("hyprland.conf").is_file() {
        bail!(
            "no Hyprland config in {} (hyprland.lua or hyprland.conf)",
            hypr.display()
        );
    }
    let none = [&toggle, &hold, &stop].iter().all(|k| k.trim().is_empty());
    let remove = opts.remove || none;
    if none && !opts.remove {
        println!("Every key in [keys] is empty: taking the bindings out.");
    }
    let edits = if lua {
        let ours = hypr.join("parachute.lua");
        let user = hypr.join("bindings.lua");
        let user = if user.is_file() {
            user
        } else {
            hypr.join("hyprland.lua")
        };
        let old = std::fs::read_to_string(&user)?;
        // pcall: if parachute.lua is ever missing or broken, the rest of the config still loads.
        let block = format!(
            "{BIND_BEGIN}\npcall(dofile, os.getenv(\"HOME\") .. \"/.config/hypr/parachute.lua\")\n{BIND_END}\n"
        );
        vec![
            Edit {
                path: ours,
                new: (!remove).then(|| bindings_lua(&toggle, &hold, &stop, &exe())),
                backup: false,
            },
            Edit {
                path: user,
                new: Some(set_block(
                    &old,
                    BIND_BEGIN,
                    BIND_END,
                    (!remove).then_some(block.as_str()),
                )),
                backup: true,
            },
        ]
    } else {
        let ours = hypr.join("parachute.conf");
        let user = hypr.join("bindings.conf");
        let user = if user.is_file() {
            user
        } else {
            hypr.join("hyprland.conf")
        };
        let old = std::fs::read_to_string(&user)?;
        let block = format!("{CONF_BEGIN}\nsource = ~/.config/hypr/parachute.conf\n{CONF_END}\n");
        vec![
            Edit {
                path: ours,
                new: (!remove).then(|| bindings_conf(&toggle, &hold, &stop, &exe())),
                backup: false,
            },
            Edit {
                path: user,
                new: Some(set_block(
                    &old,
                    CONF_BEGIN,
                    CONF_END,
                    (!remove).then_some(block.as_str()),
                )),
                backup: true,
            },
        ]
    };
    let mut edits = edits;
    edits.retain(|e| e.new.is_some() || e.path.exists());
    if !remove {
        for keys in [&toggle, &hold, &stop] {
            for other in taken(keys) {
                println!(
                    "warning: {keys} is already bound to \"{other}\"; Hyprland would run both. Pick another key with `parachute config set keys.toggle ...`."
                );
            }
        }
    }
    if apply("Key bindings", edits, opts)? {
        // Hyprland watches its own config files, not a file they load: when only
        // Parachute's file changed (a new key), it has to be told.
        let _ = std::process::Command::new("hyprctl")
            .arg("reload")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if remove {
            println!("Parachute's key bindings are gone (Hyprland has reloaded its config).");
        } else {
            if !toggle.trim().is_empty() {
                println!("{toggle}: open / close the assistant.");
            }
            if !hold.trim().is_empty() {
                println!("{hold}: hold to talk.");
            }
            if !stop.trim().is_empty() {
                println!("{stop}: stop.");
            }
            println!("Hyprland has reloaded its config; check with `hyprctl binds | grep -i parachute`.");
        }
    }
    Ok(())
}

/// Whether `parachute setup bindings` has been applied (for Settings and doctor).
pub fn bindings_installed() -> bool {
    config_home()
        .is_ok_and(|c| c.join("hypr/parachute.lua").is_file() || c.join("hypr/parachute.conf").is_file())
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
            waybar_remove(&added),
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
        let removed = waybar_remove(&added);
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
        );
        assert!(with.starts_with(user));
        assert!(with.contains("\n\n-- parachute:begin"));
        let again = set_block(
            &with,
            BIND_BEGIN,
            BIND_END,
            Some(
                "-- parachute:begin (managed by `parachute setup bindings`; undo with --remove)\nB\n-- parachute:end\n",
            ),
        );
        assert!(again.contains("\nB\n") && !again.contains("\nA\n"));
        assert_eq!(set_block(&again, BIND_BEGIN, BIND_END, None), user);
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
        assert!(!lua.contains("bind_hold"));
        let conf = bindings_conf("SUPER + ALT + P", "SUPER + SHIFT + ALT + P", "", "parachute");
        assert!(conf.contains(
            "bindd = SUPER ALT, P, Parachute: open / close the assistant, exec, parachute menu talk"
        ));
        assert!(conf.contains("bindrd = SUPER SHIFT ALT, P,"));
        assert_eq!(modmask("SUPER ALT"), 72);
    }
}
