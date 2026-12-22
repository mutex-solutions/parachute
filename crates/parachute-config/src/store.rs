//! Reading and writing `config.toml` and `secrets.toml`, and turning them into the
//! environment the rest of Parachute reads.
//!
//! Precedence, highest first: the process environment, `config.toml` / `secrets.toml`,
//! the legacy env file (`~/.config/parachute/env`), built-in defaults.

use crate::schema::{self, Key, Kind};
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, Value};

/// Where the files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// `~/.config/parachute` (or `$PARACHUTE_CONFIG_DIR`, or `$XDG_CONFIG_HOME/parachute`).
    pub dir: PathBuf,
    pub config: PathBuf,
    pub secrets: PathBuf,
    /// The env file of the older setup: `KEY=value` lines a wrapper script sourced.
    pub legacy_env: PathBuf,
    /// Launch overrides: which command opens an app (see [`crate::launch`]).
    pub launch: PathBuf,
}

impl Paths {
    /// The files under `dir`.
    pub fn in_dir(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        Self {
            config: dir.join("config.toml"),
            secrets: dir.join("secrets.toml"),
            legacy_env: dir.join("env"),
            launch: dir.join("launch.json"),
            dir,
        }
    }

    /// From the environment: `PARACHUTE_CONFIG_DIR`, else `XDG_CONFIG_HOME/parachute`,
    /// else `~/.config/parachute`. `PARACHUTE_ENV_FILE` names another legacy env file; set to
    /// nothing, none is read.
    pub fn discover() -> Self {
        let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
        let dir = var("PARACHUTE_CONFIG_DIR")
            .or_else(|| var("XDG_CONFIG_HOME").map(|d| d.join("parachute")))
            .or_else(|| var("HOME").map(|h| h.join(".config/parachute")))
            .unwrap_or_else(|| PathBuf::from(".config/parachute"));
        let mut paths = Self::in_dir(dir);
        if let Some(file) = std::env::var_os("PARACHUTE_ENV_FILE") {
            paths.legacy_env = PathBuf::from(file);
        }
        paths
    }

    /// Where `parachute config migrate --retire` leaves the legacy env file.
    pub fn retired_env(&self) -> PathBuf {
        self.legacy_env.with_extension("migrated")
    }
}

/// Where an effective value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Env,
    File,
    LegacyEnv,
    Default,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Env => "environment",
            Source::File => "file",
            Source::LegacyEnv => "legacy env file",
            Source::Default => "default",
        }
    }
}

/// The loaded settings. Edits keep the comments and layout of the files.
#[derive(Debug, Clone)]
pub struct Config {
    pub paths: Paths,
    doc: DocumentMut,
    secrets: DocumentMut,
    legacy: BTreeMap<String, String>,
}

impl Config {
    /// Load from the default place. Missing files are an empty config, not an error.
    pub fn load() -> Result<Self> {
        Self::load_from(Paths::discover())
    }

    /// Load the files at `paths`.
    pub fn load_from(paths: Paths) -> Result<Self> {
        let doc = read_doc(&paths.config, false)?;
        let secrets = read_doc(&paths.secrets, true)?;
        let legacy = std::fs::read_to_string(&paths.legacy_env)
            .map(|t| crate::legacy::parse(&t))
            .unwrap_or_default();
        Ok(Self {
            paths,
            doc,
            secrets,
            legacy,
        })
    }

    fn item(&self, key: &Key) -> Option<&Item> {
        if key.is_secret() {
            self.secrets.get(key.name())
        } else {
            self.doc.get(key.section())?.get(key.name())
        }
    }

    /// The value written in the files, as text. `None` when the key is absent.
    pub fn file_value(&self, path: &str) -> Option<String> {
        let key = schema::key(path)?;
        item_text(self.item(key)?)
    }

    /// The value from the files, else the default. Does not look at the environment.
    pub fn get(&self, path: &str) -> String {
        self.file_value(path)
            .or_else(|| schema::key(path).map(|k| k.default.to_string()))
            .unwrap_or_default()
    }

    /// `get` as a boolean.
    pub fn get_bool(&self, path: &str) -> bool {
        self.get(path) == "true"
    }

    /// The value Parachute will really use, and where it comes from.
    pub fn effective(&self, path: &str) -> (String, Source) {
        let Some(key) = schema::key(path) else {
            return (String::new(), Source::Default);
        };
        if let Some(v) = key
            .env
            .filter(|e| !from_files().iter().any(|n| n == e))
            .and_then(|e| std::env::var(e).ok())
            .filter(|v| !v.is_empty())
        {
            return (v, Source::Env);
        }
        if let Some(v) = self.file_value(path) {
            return (v, Source::File);
        }
        if let Some(v) = key.env.and_then(|e| self.legacy.get(e)) {
            return (v.clone(), Source::LegacyEnv);
        }
        (key.default.to_string(), Source::Default)
    }

    /// Set a key after checking the value. An empty value for a number removes the key.
    pub fn set(&mut self, path: &str, value: &str) -> Result<()> {
        let key = schema::key(path).with_context(|| unknown_key(path))?;
        let value = value.trim();
        if value.is_empty() && !matches!(key.kind, Kind::Text) {
            self.unset(path)?;
            return Ok(());
        }
        key.check(value).map_err(anyhow::Error::msg)?;
        let v: Value = match key.kind {
            Kind::Bool => (value == "true").into(),
            Kind::Int { .. } => value.parse::<i64>()?.into(),
            Kind::Float { .. } => value.parse::<f64>()?.into(),
            Kind::Text | Kind::Choice(_) => value.into(),
        };
        if key.is_secret() {
            self.secrets[key.name()] = Item::Value(v);
        } else {
            let table = self.doc.entry(key.section()).or_insert(Item::Table(Table::new()));
            let Some(table) = table.as_table_like_mut() else {
                bail!(
                    "[{}] in {} is not a table",
                    key.section(),
                    self.paths.config.display()
                );
            };
            // Keep the comment and spacing of a line that is already there.
            match table.get_mut(key.name()).and_then(Item::as_value_mut) {
                Some(old) => {
                    let decor = old.decor().clone();
                    *old = v;
                    *old.decor_mut() = decor;
                }
                None => {
                    table.insert(key.name(), Item::Value(v));
                }
            }
        }
        Ok(())
    }

    /// Remove a key, so its default applies.
    pub fn unset(&mut self, path: &str) -> Result<()> {
        let key = schema::key(path).with_context(|| unknown_key(path))?;
        if key.is_secret() {
            self.secrets.remove(key.name());
        } else if let Some(t) = self.doc.get_mut(key.section()).and_then(Item::as_table_like_mut) {
            t.remove(key.name());
        }
        Ok(())
    }

    /// Write both files. `secrets.toml` is created with mode 0600 and the directory with 0700.
    /// A file that would not change is left alone.
    pub fn save(&self) -> Result<()> {
        make_dir(&self.paths.dir)?;
        let config = if self.paths.config.exists() || !self.doc.is_empty() {
            self.doc.to_string()
        } else {
            String::new()
        };
        if !config.is_empty() || self.paths.config.exists() {
            write_if_changed(&self.paths.config, &config, 0o644)?;
        }
        let secrets = self.secrets.to_string();
        if !secrets.trim().is_empty() || self.paths.secrets.exists() {
            write_if_changed(&self.paths.secrets, &secrets, 0o600)?;
        }
        Ok(())
    }

    /// Everything that is wrong with the files: unknown sections and keys, wrong types,
    /// values out of range, secrets in `config.toml`, loose permissions.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (section, item) in self.doc.iter() {
            if section == "secrets" {
                out.push("config.toml has a [secrets] table: keys belong in secrets.toml".into());
                continue;
            }
            let Some(table) = item.as_table_like() else {
                out.push(format!("config.toml: `{section}` must be a [table]"));
                continue;
            };
            if !schema::SECTIONS.iter().any(|s| s.id == section) {
                out.push(format!("config.toml: unknown section [{section}]"));
                continue;
            }
            for (name, value) in table.iter() {
                self.check_item(&format!("{section}.{name}"), value, &mut out);
            }
        }
        for (name, value) in self.secrets.iter() {
            self.check_item(&format!("secrets.{name}"), value, &mut out);
        }
        #[cfg(unix)]
        for file in [
            &self.paths.secrets,
            &self.paths.legacy_env,
            &self.paths.retired_env(),
        ] {
            use std::os::unix::fs::PermissionsExt;
            let Ok(meta) = std::fs::metadata(file) else {
                continue;
            };
            let mode = meta.permissions().mode() & 0o777;
            if meta.is_file() && mode & 0o077 != 0 {
                out.push(format!(
                    "{0} is readable by others (mode {mode:o}); run: chmod 600 {0}",
                    file.display()
                ));
            }
        }
        out
    }

    fn check_item(&self, path: &str, item: &Item, out: &mut Vec<String>) {
        let Some(key) = schema::key(path) else {
            out.push(format!("unknown key `{path}`{}", suggest(path)));
            return;
        };
        let type_ok = match key.kind {
            Kind::Bool => item.as_bool().is_some(),
            Kind::Int { .. } => item.as_integer().is_some(),
            Kind::Float { .. } => item.as_float().is_some() || item.as_integer().is_some(),
            Kind::Text | Kind::Choice(_) => item.as_str().is_some(),
        };
        if !type_ok {
            out.push(format!(
                "`{path}` must be a {} (example: {})",
                key.kind.name(),
                key.example
            ));
            return;
        }
        if let Some(Err(e)) = item_text(item).map(|v| key.check(&v)) {
            out.push(e);
        }
    }

    /// The environment variables the files stand for: `(name, value)` for every key that is
    /// set in the files (or the legacy env file) and maps to a variable. The caller sets
    /// only those the process environment does not already have.
    pub fn env_pairs(&self) -> Vec<(String, String)> {
        let mut out: BTreeMap<String, String> = self.legacy.clone();
        let jev = self.get_bool("checker.jev");
        if !jev {
            out.remove("TYPESAFE_API_KEY");
        }
        for key in schema::KEYS {
            let Some(env) = key.env else { continue };
            if key.path == "secrets.typesafe_api_key" && !jev {
                continue;
            }
            if let Some(v) = self.file_value(key.path) {
                match key.env_value(&v) {
                    Some(v) => out.insert(env.to_string(), v),
                    None => out.remove(env),
                };
            }
        }
        out.into_iter().collect()
    }

    /// The value a run started now would see in the variable `name`: from the user's
    /// environment, else from the files. What the files said when this process started does
    /// not count, so the Settings window sees its own edits.
    pub fn var(&self, name: &str) -> Option<String> {
        if env_overrides(name) {
            return std::env::var(name).ok();
        }
        self.env_pairs()
            .into_iter()
            .find_map(|(n, v)| (n == name).then_some(v))
    }

    /// True when the legacy env file has settings (so `parachute config migrate` has work).
    pub fn has_legacy(&self) -> bool {
        !self.legacy.is_empty()
    }

    /// How many variables the legacy env file sets.
    pub fn legacy_count(&self) -> usize {
        self.legacy.len()
    }

    /// Rename the legacy env file to `env.migrated`, readable only by the user: the keys are
    /// still in it. Returns the new path.
    pub fn retire_legacy(&self) -> Result<PathBuf> {
        let (from, to) = (&self.paths.legacy_env, self.paths.retired_env());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(from, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("cannot make {} private", from.display()))?;
        }
        std::fs::rename(from, &to).with_context(|| format!("cannot rename {}", from.display()))?;
        Ok(to)
    }

    /// Copy the legacy env file's settings into `config.toml` and `secrets.toml` (keys the
    /// files already have win). Returns the keys written and the variables it did not know.
    pub fn migrate_legacy(&mut self) -> (Vec<String>, Vec<String>) {
        let (mut moved, mut unknown) = (Vec::new(), Vec::new());
        for (name, value) in self.legacy.clone() {
            let Some(key) = schema::KEYS.iter().find(|k| k.env == Some(name.as_str())) else {
                unknown.push(name);
                continue;
            };
            if self.file_value(key.path).is_some() {
                continue;
            }
            let text = match key.kind {
                Kind::Bool => if matches!(value.trim(), "0" | "false" | "off" | "no") {
                    "false"
                } else {
                    "true"
                }
                .to_string(),
                _ => value.clone(),
            };
            if self.set(key.path, &text).is_ok() {
                moved.push(key.path.to_string());
            } else {
                unknown.push(name);
            }
        }
        (moved, unknown)
    }
}

/// The variable in which `parachute` notes the names it set from the files itself, so they
/// are not mistaken for overrides from the user's environment (also by programs it starts).
pub const FROM_FILES_VAR: &str = "PARACHUTE_ENV_FROM_FILES";

/// True when `name` is in the real environment, not put there from the settings files.
pub fn env_overrides(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty()) && !from_files().iter().any(|n| n == name)
}

/// The names `parachute` (this one, or the one that started it) set from the files.
pub fn from_files() -> Vec<String> {
    std::env::var(FROM_FILES_VAR)
        .map(|v| {
            v.split(',')
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// A command for a program that has no use for Parachute's keys (an editor, an app, a shell):
/// it does not inherit the ones that came from the settings files. Keys the user exported
/// are the user's environment and stay.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    let (keys, rest): (Vec<_>, Vec<_>) = from_files().into_iter().partition(|n| holds_key(n));
    for name in &keys {
        cmd.env_remove(name);
    }
    // A key exported in there later is the user's own.
    cmd.env(FROM_FILES_VAR, rest.join(","));
    cmd
}

/// True for the variable of a secret setting, and for one Parachute does not define (from the
/// legacy env file) that is named like a credential.
fn holds_key(name: &str) -> bool {
    match schema::KEYS.iter().find(|k| k.env == Some(name)) {
        Some(key) => key.is_secret(),
        None => {
            let name = name.to_ascii_uppercase();
            ["KEY", "TOKEN", "SECRET", "PASS", "AUTH"]
                .iter()
                .any(|w| name.contains(w))
        }
    }
}

/// The starting `config.toml`: every key commented out with its meaning, so the file
/// documents itself.
pub fn template() -> String {
    let mut out = String::from(
        "# Parachute settings. Docs: docs/configure-with-an-agent.md, or `parachute config schema`.\n\
         # Every key is optional; a commented line shows the default or an example.\n\
         # Environment variables override this file. API keys go in secrets.toml, not here.\n\
         # Check the file with `parachute config check`; see what applies with `parachute config show`.\n",
    );
    for s in schema::SECTIONS.iter().filter(|s| s.id != "secrets") {
        out.push_str(&format!("\n# {}\n[{}]\n", s.help, s.id));
        for k in schema::keys_of(s.id) {
            let shown = if k.default.is_empty() {
                k.example
            } else {
                k.default
            };
            let value = match k.kind {
                Kind::Text | Kind::Choice(_) => format!("\"{shown}\""),
                _ => shown.to_string(),
            };
            let valid = match k.kind {
                Kind::Choice(c) => format!(" One of: {}.", c.join(", ")),
                _ => String::new(),
            };
            out.push_str(&format!("# {}{valid}\n# {} = {value}\n", k.help, k.name()));
        }
    }
    out
}

/// The starting `secrets.toml`.
pub fn secrets_template() -> String {
    let mut out = String::from("# Parachute API keys. Keep this file private (mode 0600).\n");
    for k in schema::keys_of("secrets") {
        out.push_str(&format!("# {}\n# {} = \"\"\n", k.help, k.name()));
    }
    out
}

/// Create the directory and both files with their templates when they do not exist.
/// Returns the files it created.
pub fn init(paths: &Paths) -> Result<Vec<PathBuf>> {
    make_dir(&paths.dir)?;
    let mut made = Vec::new();
    if !paths.config.exists() {
        write_if_changed(&paths.config, &template(), 0o644)?;
        made.push(paths.config.clone());
    }
    if !paths.secrets.exists() {
        write_if_changed(&paths.secrets, &secrets_template(), 0o600)?;
        made.push(paths.secrets.clone());
    }
    Ok(made)
}

/// Hide all but the ends of a secret.
pub fn mask(secret: &str) -> String {
    let n = secret.chars().count();
    if n == 0 {
        String::new()
    } else if n <= 8 {
        "••••".into()
    } else {
        let head: String = secret.chars().take(3).collect();
        let tail: String = secret.chars().skip(n - 2).collect();
        format!("{head}••••{tail}")
    }
}

fn unknown_key(path: &str) -> String {
    format!(
        "unknown setting `{path}`{} (list them with `parachute config schema`)",
        suggest(path)
    )
}

/// " (did you mean `x`?)" for a near miss.
fn suggest(path: &str) -> String {
    let name = path.rsplit('.').next().unwrap_or(path);
    schema::KEYS
        .iter()
        .find(|k| k.name() == name || k.path.replace('_', "") == path.replace(['_', '-'], ""))
        .map(|k| format!(" (did you mean `{}`?)", k.path))
        .unwrap_or_default()
}

fn item_text(item: &Item) -> Option<String> {
    let v = item.as_value()?;
    Some(match v {
        Value::String(s) => s.value().clone(),
        Value::Integer(i) => i.value().to_string(),
        Value::Float(f) => f.value().to_string(),
        Value::Boolean(b) => b.value().to_string(),
        _ => return None,
    })
}

/// The parser's own error quotes the broken line, which in either file can hold a key. So it is
/// replaced by the place, and for a file that is not `secret` by the parser's reason too.
fn read_doc(path: &Path, secret: bool) -> Result<DocumentMut> {
    match std::fs::read_to_string(path) {
        Ok(text) => text.parse::<DocumentMut>().map_err(|e| {
            let before = e.span().and_then(|s| text.get(..s.start)).unwrap_or(&text);
            let line = before.matches('\n').count() + 1;
            let why = if secret {
                "look for a missing quote or `=`"
            } else {
                e.message().trim()
            };
            anyhow::anyhow!("{} is not valid TOML at line {line}: {why}", path.display())
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DocumentMut::new()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

fn make_dir(dir: &Path) -> Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Write through a temporary file in the same directory, then rename: a reader never sees
/// half a file, and a secrets file is never world-readable, not even for a moment.
fn write_if_changed(path: &Path, text: &str, mode: u32) -> Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // An existing file keeps its (possibly stricter) mode.
            let keep = std::fs::metadata(path).ok().map(|m| {
                use std::os::unix::fs::PermissionsExt;
                m.permissions().mode() & 0o777
            });
            opts.mode(if mode == 0o600 {
                0o600
            } else {
                keep.unwrap_or(mode)
            });
        }
        #[cfg(not(unix))]
        let _ = mode;
        let mut f = opts
            .open(&tmp)
            .with_context(|| format!("cannot write {}", tmp.display()))?;
        f.write_all(text.as_bytes())?;
        f.sync_all().ok();
    }
    std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> Paths {
        // Under target/, not the system temp directory.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("config-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Paths::in_dir(dir)
    }

    #[test]
    fn set_get_save_reload() {
        let paths = temp("roundtrip");
        init(&paths).unwrap();
        let mut c = Config::load_from(paths.clone()).unwrap();
        assert_eq!(c.get("model.max_turns"), "12");
        assert_eq!(c.file_value("model.max_turns"), None);
        c.set("model.name", "gpt-6.1-terra").unwrap();
        c.set("model.stream", "false").unwrap();
        c.set("turn.silence_ms", "800").unwrap();
        c.set("secrets.api_key", "sk-123456789").unwrap();
        assert!(c.set("model.max_turns", "0").is_err());
        assert!(c.set("voice.stt", "whisper").is_err());
        assert!(c.set("model.nmae", "x").is_err());
        c.save().unwrap();
        let text = std::fs::read_to_string(&paths.config).unwrap();
        assert!(text.contains("# name = "), "the template's comments stay");
        assert!(!text.contains("sk-123456789"));
        let c = Config::load_from(paths.clone()).unwrap();
        assert_eq!(c.get("model.name"), "gpt-6.1-terra");
        assert_eq!(c.get("secrets.api_key"), "sk-123456789");
        assert!(c.problems().is_empty(), "{:?}", c.problems());
        let env = c.env_pairs();
        assert!(env.contains(&("PARACHUTE_MODEL".into(), "gpt-6.1-terra".into())));
        assert!(env.contains(&("PARACHUTE_STREAM".into(), "0".into())));
        assert!(env.contains(&("PARACHUTE_TURN_SILENCE_MS".into(), "800".into())));
        assert!(env.contains(&("PARACHUTE_API_KEY".into(), "sk-123456789".into())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&paths.secrets).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[test]
    fn problems_are_reported() {
        let paths = temp("problems");
        std::fs::create_dir_all(&paths.dir).unwrap();
        std::fs::write(
            &paths.config,
            "[model]\nname = 5\nmax_turns = 500\nmodel = \"x\"\n[nope]\na = 1\n[voice]\nstt = \"whisper\"\n",
        )
        .unwrap();
        let c = Config::load_from(paths.clone()).unwrap();
        let p = c.problems().join("\n");
        assert!(p.contains("`model.name` must be a string"), "{p}");
        assert!(p.contains("model.max_turns must be a whole number"), "{p}");
        assert!(p.contains("unknown key `model.model`"), "{p}");
        assert!(p.contains("unknown section [nope]"), "{p}");
        assert!(p.contains("voice.stt must be one of"), "{p}");
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[test]
    fn legacy_env_file_still_works_and_migrates() {
        let paths = temp("legacy");
        std::fs::create_dir_all(&paths.dir).unwrap();
        std::fs::write(
            &paths.legacy_env,
            "# old setup\nexport PARACHUTE_MODEL='old-model'\nPARACHUTE_API_KEY=\"sk-old\"\nPARACHUTE_STREAM=0\nFOO=bar\n",
        )
        .unwrap();
        std::fs::write(&paths.config, "[model]\nname = \"new-model\"\n").unwrap();
        let mut c = Config::load_from(paths.clone()).unwrap();
        let env = c.env_pairs();
        assert!(
            env.contains(&("PARACHUTE_MODEL".into(), "new-model".into())),
            "the file wins"
        );
        assert!(env.contains(&("PARACHUTE_API_KEY".into(), "sk-old".into())));
        assert!(
            env.contains(&("FOO".into(), "bar".into())),
            "unknown variables pass through"
        );
        let (moved, unknown) = c.migrate_legacy();
        assert_eq!(moved, ["secrets.api_key", "model.stream"]);
        assert_eq!(unknown, ["FOO"]);
        assert_eq!(c.get("model.name"), "new-model");
        assert_eq!(c.get("model.stream"), "false");
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[test]
    fn jev_off_withholds_its_key() {
        let paths = temp("jev");
        let mut c = Config::load_from(paths).unwrap();
        c.set("secrets.typesafe_api_key", "ts_1").unwrap();
        assert!(c.env_pairs().iter().any(|(k, _)| k == "TYPESAFE_API_KEY"));
        c.set("checker.jev", "false").unwrap();
        assert!(!c.env_pairs().iter().any(|(k, _)| k == "TYPESAFE_API_KEY"));
        assert!(c.env_pairs().contains(&("PARACHUTE_JEV".into(), "0".into())));
    }

    #[test]
    fn knows_which_variables_hold_keys() {
        for name in ["PARACHUTE_API_KEY", "ANTHROPIC_AUTH_TOKEN", "OPENAI_API_KEY"] {
            assert!(holds_key(name), "{name}");
        }
        for name in ["PARACHUTE_MODEL", "PARACHUTE_API", "FOO"] {
            assert!(!holds_key(name), "{name}");
        }
    }

    #[test]
    fn masks() {
        assert_eq!(mask(""), "");
        assert_eq!(mask("short"), "••••");
        assert_eq!(mask("sk-abcdefgh12"), "sk-••••12");
    }
}
