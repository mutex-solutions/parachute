//! `parachute config`: read and change the settings files from the command line.

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use parachute_config::{Config, Paths, schema, store};
use parachute_core::agent::model::HttpModel;

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Print where the settings files are
    Path,
    /// Print every setting with the value in use and where it comes from
    Show {
        /// As JSON
        #[arg(long)]
        json: bool,
    },
    /// Print one setting (the value in use; secrets are masked unless --reveal)
    Get {
        /// For example model.name
        key: String,
        /// Print a secret in full instead of masked
        #[arg(long)]
        reveal: bool,
    },
    /// Change one setting, after checking the value. Leave the value of a secret out: it is
    /// then asked for (or read from a pipe), and stays out of your shell history
    Set {
        /// For example model.name
        key: String,
        /// The new value. Empty ("") clears it.
        #[arg(allow_negative_numbers = true)]
        value: Option<String>,
    },
    /// Remove one setting, so its default applies
    Unset { key: String },
    /// Open config.toml in your editor ($VISUAL, $EDITOR, else omarchy-launch-editor)
    Edit {
        /// Open secrets.toml instead
        #[arg(long)]
        secrets: bool,
    },
    /// Create config.toml and secrets.toml with every key documented (keeps existing files)
    Init,
    /// Check the files: unknown keys, wrong types, values out of range, loose permissions
    Check,
    /// Move the settings of the older env file (~/.config/parachute/env) into the new files
    Migrate {
        /// Rename the env file to env.migrated afterwards
        #[arg(long)]
        retire: bool,
    },
    /// Print every setting: type, default, valid values, environment variable
    Schema {
        /// As Markdown tables
        #[arg(long, conflicts_with = "json")]
        markdown: bool,
        /// As JSON
        #[arg(long)]
        json: bool,
    },
}

/// Run `parachute config ...`.
pub fn run(cmd: ConfigCmd) -> Result<()> {
    match cmd {
        ConfigCmd::Path => {
            let p = Paths::discover();
            println!("config:  {}", p.config.display());
            println!("secrets: {}", p.secrets.display());
            if p.legacy_env.exists() {
                println!(
                    "legacy:  {} (run `parachute config migrate`)",
                    p.legacy_env.display()
                );
            }
        }
        ConfigCmd::Show { json } => show(json)?,
        ConfigCmd::Get { key, reveal } => {
            let k = schema::key(&key).with_context(|| unknown(&key))?;
            let (value, _) = Config::load()?.effective(k.path);
            println!("{}", if reveal { value } else { k.shown(&value) });
            if let Some(key) = other_key(&Config::load()?).filter(|_| k.path == MODEL_KEY) {
                eprintln!("note: {}", key.said());
            }
        }
        ConfigCmd::Set { key, value } => {
            let secret = schema::key(&key).with_context(|| unknown(&key))?.is_secret();
            let value = match value {
                Some(v) => {
                    if secret && !v.is_empty() {
                        eprintln!(
                            "note: this key may now be in your shell history. Next time leave it out \
                             and you are asked for it: parachute config set {key}"
                        );
                    }
                    v
                }
                None if secret => read_secret(&key)?,
                None => bail!("say what to set it to: parachute config set {key} VALUE"),
            };
            let mut c = Config::load()?;
            c.set(&key, &value)?;
            // Only now: a refused value creates nothing.
            store::init(&c.paths)?;
            c.save()?;
            let k = schema::key(&key).with_context(|| unknown(&key))?;
            let shown = k.shown(&value);
            let file = if k.is_secret() {
                &c.paths.secrets
            } else {
                &c.paths.config
            };
            println!("{key} = {shown}  ({})", file.display());
            if let Some(e) = k.env.filter(|e| store::env_overrides(e)) {
                eprintln!("note: {e} is set in this environment and overrides the file");
            }
        }
        ConfigCmd::Unset { key } => {
            let mut c = Config::load()?;
            c.unset(&key)?;
            c.save()?;
            let k = schema::key(&key).with_context(|| unknown(&key))?;
            match c.effective(k.path) {
                (_, store::Source::Default) => println!("{key} unset (default: {:?})", c.get(&key)),
                (v, from) => println!(
                    "{key} unset in the file; the {} still sets it to {:?}",
                    from.name(),
                    k.shown(&v)
                ),
            }
        }
        ConfigCmd::Edit { secrets } => edit(secrets)?,
        ConfigCmd::Init => {
            let paths = Paths::discover();
            let made = store::init(&paths)?;
            for f in &made {
                println!("created {}", f.display());
            }
            if made.is_empty() {
                println!("already there: {}", paths.config.display());
            }
        }
        ConfigCmd::Check => {
            let c = Config::load()?;
            let problems = c.problems();
            if problems.is_empty() {
                println!(
                    "ok: {} and {}",
                    c.paths.config.display(),
                    c.paths.secrets.display()
                );
            } else {
                for p in &problems {
                    println!("problem: {p}");
                }
                std::process::exit(1);
            }
        }
        ConfigCmd::Migrate { retire } => migrate(retire)?,
        ConfigCmd::Schema { markdown, json } => {
            if markdown {
                emit(&schema::markdown());
            } else if json {
                emit(&(serde_json::to_string_pretty(&schema::json())? + "\n"));
            } else {
                let mut out = String::new();
                for k in schema::KEYS {
                    let default = if k.default.is_empty() {
                        "(unset)"
                    } else {
                        k.default
                    };
                    let env = k.env.map_or(String::new(), |e| format!(" [{e}]"));
                    out.push_str(&format!(
                        "{:<28} {:<34} default {default}\n",
                        k.path,
                        k.kind.name()
                    ));
                    out.push_str(&format!("{:<28} {}{env}\n", "", k.help));
                }
                emit(&out);
            }
        }
    }
    Ok(())
}

/// A key from the terminal (not shown while typed or pasted), or the first line of a pipe.
fn read_secret(key: &str) -> Result<String> {
    use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
    use std::io::Write;
    let stdin = std::io::stdin();
    let mut line = String::new();
    // Only a terminal has these.
    if let Ok(before) = tcgetattr(&stdin) {
        eprint!("{key} (not shown): ");
        let _ = std::io::stderr().flush();
        let mut quiet = before.clone();
        quiet.local_modes.remove(LocalModes::ECHO);
        quiet.local_modes.insert(LocalModes::ECHONL);
        tcsetattr(&stdin, OptionalActions::Flush, &quiet).context("cannot hide what you type")?;
        let read = stdin.read_line(&mut line);
        let _ = tcsetattr(&stdin, OptionalActions::Now, &before);
        read?;
    } else {
        stdin.read_line(&mut line).context("cannot read the key")?;
    }
    let value = line.trim();
    if value.is_empty() {
        bail!("no key given; nothing changed (to remove it: parachute config unset {key})");
    }
    Ok(value.to_string())
}

fn unknown(key: &str) -> String {
    format!("unknown setting `{key}` (list them with `parachute config schema`)")
}

const MODEL_KEY: &str = "secrets.api_key";

/// What becomes of a key in a vendor's own variable when `secrets.api_key` is not set.
enum OtherKey {
    /// Runs send it: the variable and the key.
    Used(&'static str, String),
    /// `model.base_url` is not that vendor's address, so it stays here.
    Withheld(&'static str),
}

impl OtherKey {
    fn said(&self) -> String {
        match self {
            Self::Used(name, _) => format!("{name} is used"),
            Self::Withheld(name) => format!("{name} is set too, but is not sent to model.base_url"),
        }
    }
}

fn other_key(c: &Config) -> Option<OtherKey> {
    let var = |n: &str| c.var(n);
    if let Some(name) = HttpModel::withheld_key(var) {
        return Some(OtherKey::Withheld(name));
    }
    let api = HttpModel::resolve(var, None).ok()?.api;
    HttpModel::vendor_key(api, var).map(|(name, key)| OtherKey::Used(name, key))
}

fn show(json: bool) -> Result<()> {
    let c = Config::load()?;
    let other = other_key(&c);
    // The model key in use, the vendors' own variables included.
    let in_use = |k: &schema::Key| match &other {
        Some(OtherKey::Used(name, key)) if k.path == MODEL_KEY => {
            let from = if store::env_overrides(name) {
                store::Source::Env
            } else {
                store::Source::LegacyEnv
            };
            (key.clone(), from)
        }
        _ => c.effective(k.path),
    };
    if json {
        let mut map = serde_json::Map::new();
        for k in schema::KEYS {
            let (value, source) = in_use(k);
            let value = k.shown(&value);
            map.insert(
                k.path.into(),
                serde_json::json!({"value": value, "source": source.name()}),
            );
        }
        emit(&(serde_json::to_string_pretty(&map)? + "\n"));
        return Ok(());
    }
    let mut out = format!("# {}\n", c.paths.config.display());
    let mut section = "";
    for k in schema::KEYS {
        if k.section() != section {
            section = k.section();
            out.push_str(&format!("\n[{section}]\n"));
        }
        let (value, source) = in_use(k);
        let value = k.shown(&value);
        let shown = if value.is_empty() {
            "(unset)".to_string()
        } else {
            value
        };
        out.push_str(&format!("{:<20} {:<40} # {}", k.name(), shown, source.name()));
        if let Some(key) = other.as_ref().filter(|_| k.path == MODEL_KEY) {
            out.push_str(&format!("; {}", key.said()));
        }
        out.push('\n');
    }
    let problems = c.problems();
    if !problems.is_empty() {
        out.push('\n');
        for p in problems {
            out.push_str(&format!("problem: {p}\n"));
        }
    }
    emit(&out);
    Ok(())
}

/// Print long output in one write. A reader that stopped reading (`| head`) is not an error.
fn emit(text: &str) {
    use std::io::Write;
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

fn edit(secrets: bool) -> Result<()> {
    let paths = Paths::discover();
    store::init(&paths)?;
    let file = if secrets { &paths.secrets } else { &paths.config };
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|e| !e.trim().is_empty()));
    let status = match editor {
        // $EDITOR may carry arguments ("code -w").
        Some(e) => {
            let mut parts = e.split_whitespace();
            let Some(bin) = parts.next() else {
                bail!("EDITOR is empty")
            };
            store::command(bin).args(parts).arg(file).status()
        }
        None => store::command("omarchy-launch-editor").arg(file).status(),
    }
    .with_context(|| format!("cannot start an editor; open {} yourself", file.display()))?;
    if !status.success() {
        bail!("the editor exited with {status}");
    }
    store::make_private(&paths.secrets)?;
    let problems = Config::load()?.problems();
    for p in &problems {
        println!("problem: {p}");
    }
    Ok(())
}

fn migrate(retire: bool) -> Result<()> {
    let mut c = Config::load()?;
    if let Some(e) = c.legacy_error() {
        bail!("{e}");
    }
    if !c.has_legacy() {
        println!(
            "nothing to migrate: no settings in {}",
            c.paths.legacy_env.display()
        );
        return Ok(());
    }
    store::init(&c.paths)?;
    c = Config::load()?;
    let (moved, unknown) = c.migrate_legacy();
    c.save()?;
    for k in &moved {
        println!("moved {k}");
    }
    for name in &unknown {
        println!(
            "left  {name} (not a setting of config.toml, or not a value it can have; it still applies from the env file)"
        );
    }
    if retire && unknown.is_empty() {
        let to = c.retire_legacy()?;
        println!("renamed the env file to {}", to.display());
    } else if retire {
        println!("kept the env file: not everything in it could be moved");
    } else {
        println!(
            "The env file still applies where the new files say nothing. Retire it with `parachute config migrate --retire`."
        );
    }
    Ok(())
}
