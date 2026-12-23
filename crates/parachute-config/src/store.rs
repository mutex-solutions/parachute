//! Reading and writing `config.toml` and `secrets.toml`, and turning them into the
//! environment the rest of Parachute reads.
//!
//! Precedence, highest first: the process environment, `config.toml` / `secrets.toml`,
//! the legacy env file (`~/.config/parachute/env`), built-in defaults.

use crate::schema::{self, Key, Kind};
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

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

    /// A free name for the next retired env file: `env.migrated`, else `env.migrated.1`, ...
    fn free_retired_env(&self) -> PathBuf {
        let first = self.retired_env();
        if first.symlink_metadata().is_err() {
            return first;
        }
        (1..)
            .map(|n| self.legacy_env.with_extension(format!("migrated.{n}")))
            .find(|p| p.symlink_metadata().is_err())
            .unwrap_or(first)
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
    /// Why the legacy env file could not be read, when it is there.
    legacy_error: Option<String>,
    /// What `set` and `unset` changed since the last load or save: the key, and its new value
    /// or `None` for removed. `save` applies only these to what is on disk by then.
    edits: Vec<(&'static Key, Option<Value>)>,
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
        // An empty name is "read none".
        let (legacy, legacy_error) = match std::fs::read(&paths.legacy_env) {
            Ok(t) => (crate::legacy::parse(&String::from_utf8_lossy(&t)), None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (BTreeMap::new(), None),
            Err(e) => (
                BTreeMap::new(),
                Some(format!("cannot read {}: {e}", paths.legacy_env.display())),
            ),
        };
        Ok(Self {
            paths,
            doc,
            secrets,
            legacy,
            legacy_error,
            edits: Vec::new(),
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

    /// The effective value as a boolean. A variable may say it in its own words (`1`, `on`,
    /// `0`, `off`, ...); one that says neither counts as the default.
    pub fn effective_bool(&self, path: &str) -> bool {
        parse_bool(&self.effective(path).0)
            .unwrap_or_else(|| schema::key(path).is_some_and(|k| k.default == "true"))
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
        self.change(key, Some(v.clone()))?;
        self.edits.push((key, Some(v)));
        Ok(())
    }

    /// Remove a key, so its default applies.
    pub fn unset(&mut self, path: &str) -> Result<()> {
        let key = schema::key(path).with_context(|| unknown_key(path))?;
        self.change(key, None)?;
        self.edits.push((key, None));
        Ok(())
    }

    /// Put `value` into the right document, or take the key out.
    fn change(&mut self, key: &Key, value: Option<Value>) -> Result<()> {
        let table: &mut dyn TableLike = if key.is_secret() {
            self.secrets.as_table_mut()
        } else {
            if value.is_none() && self.doc.get(key.section()).is_none() {
                return Ok(());
            }
            let table = self.doc.entry(key.section()).or_insert(Item::Table(Table::new()));
            let Some(table) = table.as_table_like_mut() else {
                bail!(
                    "[{}] in {} is not a table",
                    key.section(),
                    self.paths.config.display()
                );
            };
            table
        };
        let Some(v) = value else {
            table.remove(key.name());
            return Ok(());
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
        Ok(())
    }

    /// Write the changes made since the last load or save. Another program may have saved in
    /// the meantime, so the files are locked, read again, and only the changed keys are
    /// applied. A file none of them is in is not written. `secrets.toml` is private (0600)
    /// afterwards and the directory is created with 0700.
    pub fn save(&mut self) -> Result<()> {
        make_dir(&self.paths.dir)?;
        let _lock = lock(&self.paths.dir)?;
        self.doc = read_doc(&self.paths.config, false)?;
        self.secrets = read_doc(&self.paths.secrets, true)?;
        for (key, value) in self.edits.clone() {
            self.change(key, value)?;
        }
        // Both new texts are on disk before either file is replaced.
        let mut staged = Vec::new();
        if self.edits.iter().any(|(k, _)| !k.is_secret()) {
            staged.extend(stage(&self.paths.config, &self.doc.to_string(), 0o644)?);
        }
        if self.edits.iter().any(|(k, _)| k.is_secret()) {
            staged.extend(stage(&self.paths.secrets, &self.secrets.to_string(), 0o600)?);
        }
        commit(staged)?;
        make_private(&self.paths.secrets)?;
        self.edits.clear();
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
        out.extend(self.legacy_error.clone());
        out.extend(self.turn_problem());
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

    /// The three silences of turn detection must be in order once the preset and the single
    /// values are put together; `parachute listen` refuses to start otherwise.
    fn turn_problem(&self) -> Option<String> {
        let ms = |name: &str| self.get(&format!("turn.{name}_ms")).parse::<u32>().ok();
        let (mut min, mut normal, mut max) = schema::turn_preset_silences(&self.get("turn.preset"));
        if let Some(v) = ms("silence") {
            // As the turn detector does: one value moves the other two along.
            (min, normal, max) = (min.min(v), v, max.max(v));
        }
        min = ms("min_silence").unwrap_or(min);
        max = ms("max_silence").unwrap_or(max);
        (min > normal || normal > max).then(|| {
            format!(
                "turn.min_silence_ms, turn.silence_ms and turn.max_silence_ms must be in rising order \
                 (with the preset they are {min}, {normal} and {max})"
            )
        })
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

    /// Why the legacy env file could not be read, when it exists.
    pub fn legacy_error(&self) -> Option<&str> {
        self.legacy_error.as_deref()
    }

    /// How many variables the legacy env file sets.
    pub fn legacy_count(&self) -> usize {
        self.legacy.len()
    }

    /// Rename the legacy env file to `env.migrated`, readable only by the user: the keys are
    /// still in it. An older `env.migrated` is kept. Returns the new path.
    pub fn retire_legacy(&self) -> Result<PathBuf> {
        let (from, to) = (&self.paths.legacy_env, self.paths.free_retired_env());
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
                Kind::Bool => match parse_bool(&value) {
                    Some(on) => on.to_string(),
                    // Not a guess: the file keeps it.
                    None => {
                        unknown.push(name);
                        continue;
                    }
                },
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

/// The names noted in [`FROM_FILES_VAR`] whose variable still has the value the files gave it.
/// One that was changed since (`PARACHUTE_MODEL=x parachute run` in a shell Parachute
/// started) is the user's own.
pub fn from_files() -> Vec<String> {
    noted()
        .into_iter()
        .filter(|(name, sum)| {
            sum.as_ref()
                .is_none_or(|sum| std::env::var(name).is_ok_and(|v| checksum(&v) == *sum))
        })
        .map(|(name, _)| name)
        .collect()
}

/// The entries of [`FROM_FILES_VAR`]: the name, and the checksum of its value.
fn noted() -> Vec<(String, Option<String>)> {
    std::env::var(FROM_FILES_VAR)
        .unwrap_or_default()
        .split(',')
        .filter(|n| !n.is_empty())
        .map(|n| match n.split_once(':') {
            Some((name, sum)) => (name.to_string(), Some(sum.to_string())),
            None => (n.to_string(), None),
        })
        .collect()
}

/// The entry of [`FROM_FILES_VAR`] for a variable set from the files. The value of a key is
/// not summed: a program the key is withheld from must not learn anything about it.
pub fn note(name: &str, value: &str) -> String {
    if holds_key(name) {
        name.to_string()
    } else {
        format!("{name}:{}", checksum(value))
    }
}

/// FNV-1a: tells a changed value from the noted one, the same in every build.
fn checksum(value: &str) -> String {
    let sum = value.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{sum:x}")
}

/// `1`, `on`, `true`, `yes` and their opposites, in any case. `None`: neither.
pub fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// A command for a program that has no use for Parachute's keys (an editor, an app, a shell):
/// it does not inherit the ones that came from the settings files. Keys the user exported
/// are the user's environment and stay.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    let mut rest = Vec::new();
    for (name, sum) in noted() {
        if holds_key(&name) {
            cmd.env_remove(&name);
        } else {
            rest.push(sum.map_or(name.clone(), |sum| format!("{name}:{sum}")));
        }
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
        "# Parachute settings. Docs: https://mutex.solutions/docs/parachute/reference/configuration/, or `parachute config schema`.\n\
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
    let _lock = lock(&paths.dir)?;
    let mut made = Vec::new();
    if !paths.config.exists() {
        commit(stage(&paths.config, &template(), 0o644)?.into_iter().collect())?;
        made.push(paths.config.clone());
    }
    if !paths.secrets.exists() {
        commit(
            stage(&paths.secrets, &secrets_template(), 0o600)?
                .into_iter()
                .collect(),
        )?;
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

/// One writer at a time, held until the file is dropped. The lock is on the directory
/// itself, so no lock file is left lying in it. A file system without locks saves unlocked.
fn lock(dir: &Path) -> Result<std::fs::File> {
    let f = std::fs::File::open(dir).with_context(|| format!("cannot open {}", dir.display()))?;
    let _ = f.lock();
    Ok(f)
}

/// Take a file's access away from other users. A missing file is fine.
pub fn make_private(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path)
            && meta.permissions().mode() & 0o077 != 0
        {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("cannot make {} private", path.display()))?;
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// A new text written beside its file, not yet in its place. Dropped: thrown away.
struct Staged {
    tmp: PathBuf,
    path: PathBuf,
    /// The text it replaces, to put back if a later file cannot be replaced.
    old: Option<Vec<u8>>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.tmp);
    }
}

/// Write `text` to a temporary file next to `path`. A symbolic link (a dotfiles folder) is
/// followed, so the real file changes and the link stays. `None`: nothing would change.
fn stage(path: &Path, text: &str, mode: u32) -> Result<Option<Staged>> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if path.is_dir() {
        bail!("cannot write {}: it is a directory", path.display());
    }
    let old = std::fs::read(&path).ok();
    if old.as_deref() == Some(text.as_bytes()) {
        return Ok(None);
    }
    let staged = Staged {
        tmp: path.with_extension(format!("tmp{}", std::process::id())),
        path,
        old,
    };
    write_new(&staged.tmp, text.as_bytes(), &staged.path, mode)?;
    Ok(Some(staged))
}

/// Write a temporary file, with the mode of the file it will replace, or with `mode`. A
/// secrets file (0600) is never readable by others, not even for a moment.
fn write_new(tmp: &Path, text: &[u8], like: &Path, mode: u32) -> Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let keep = std::fs::metadata(like)
            .ok()
            .map(|m| m.permissions().mode() & 0o777);
        opts.mode(if mode == 0o600 { mode } else { keep.unwrap_or(mode) });
    }
    #[cfg(not(unix))]
    let _ = (like, mode);
    let written = opts.open(tmp).and_then(|mut f| {
        f.write_all(text)?;
        f.sync_all()
    });
    written.with_context(|| format!("cannot write {}", tmp.display()))
}

/// Rename every staged file into place: a reader never sees half a file. When one cannot be
/// replaced, the ones before it get their old text back.
fn commit(staged: Vec<Staged>) -> Result<()> {
    for (i, s) in staged.iter().enumerate() {
        if let Err(e) = std::fs::rename(&s.tmp, &s.path) {
            for done in &staged[..i] {
                let _ = match &done.old {
                    Some(old) => std::fs::write(&done.path, old),
                    None => std::fs::remove_file(&done.path),
                };
            }
            return Err(e).with_context(|| format!("cannot write {}", s.path.display()));
        }
    }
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

    fn write(paths: &Paths, config: &str, secrets: &str) {
        std::fs::create_dir_all(&paths.dir).unwrap();
        std::fs::write(&paths.config, config).unwrap();
        std::fs::write(&paths.secrets, secrets).unwrap();
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_save_keeps_what_others_saved_meanwhile() {
        let paths = temp("concurrent");
        write(&paths, "[model]\nname = \"a\" # mine\n", "");
        let mut mic = Config::load_from(paths.clone()).unwrap();
        let mut model = Config::load_from(paths.clone()).unwrap();
        model.set("model.name", "b").unwrap();
        model.set("secrets.api_key", "k").unwrap();
        model.save().unwrap();
        mic.set("voice.mic", "USB").unwrap();
        mic.save().unwrap();
        let c = Config::load_from(paths.clone()).unwrap();
        assert_eq!(c.get("model.name"), "b");
        assert_eq!(c.get("secrets.api_key"), "k");
        assert_eq!(c.get("voice.mic"), "USB");
        // A second save repeats nothing.
        model.set("model.name", "c").unwrap();
        model.save().unwrap();
        mic.unset("voice.mic").unwrap();
        mic.save().unwrap();
        assert_eq!(Config::load_from(paths.clone()).unwrap().get("model.name"), "c");
        // Many at once.
        std::thread::scope(|s| {
            for key in [
                "voice.tts_voice",
                "voice.stt_language",
                "keys.hold",
                "checker.model",
            ] {
                let paths = paths.clone();
                s.spawn(move || {
                    let mut c = Config::load_from(paths).unwrap();
                    c.set(key, "x").unwrap();
                    c.save().unwrap();
                });
            }
        });
        let c = Config::load_from(paths.clone()).unwrap();
        for key in [
            "voice.tts_voice",
            "voice.stt_language",
            "keys.hold",
            "checker.model",
        ] {
            assert_eq!(c.get(key), "x", "{key}");
        }
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_save_follows_links_and_keeps_comments_and_closes_the_secrets() {
        use std::os::unix::fs::PermissionsExt;
        let paths = temp("links");
        let dots = paths.dir.join("dots");
        std::fs::create_dir_all(&dots).unwrap();
        std::fs::write(dots.join("c"), "[model]\n").unwrap();
        std::fs::write(dots.join("s"), "api_key = \"\" # from the vault\n").unwrap();
        std::fs::set_permissions(dots.join("s"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(dots.join("c"), &paths.config).unwrap();
        std::os::unix::fs::symlink(dots.join("s"), &paths.secrets).unwrap();
        let mut c = Config::load_from(paths.clone()).unwrap();
        c.set("model.name", "m").unwrap();
        c.set("secrets.api_key", "k").unwrap();
        c.save().unwrap();
        assert!(std::fs::symlink_metadata(&paths.config).unwrap().is_symlink());
        assert!(std::fs::read_to_string(dots.join("c")).unwrap().contains("\"m\""));
        assert_eq!(
            std::fs::read_to_string(dots.join("s")).unwrap(),
            "api_key = \"k\" # from the vault\n"
        );
        assert_eq!(mode(&paths.secrets), 0o600);
        // Saving the same key again closes the file too.
        std::fs::set_permissions(dots.join("s"), std::fs::Permissions::from_mode(0o644)).unwrap();
        c.set("secrets.api_key", "k").unwrap();
        c.save().unwrap();
        assert_eq!(mode(&paths.secrets), 0o600);
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[test]
    fn a_save_that_fails_changes_neither_file() {
        let paths = temp("half");
        write(&paths, "[model]\nname = \"old\"\n", "");
        let mut c = Config::load_from(paths.clone()).unwrap();
        c.set("model.name", "new").unwrap();
        c.set("secrets.api_key", "k").unwrap();
        // Something in the way of the second file's temporary copy.
        std::fs::create_dir(paths.secrets.with_extension(format!("tmp{}", std::process::id()))).unwrap();
        assert!(c.save().is_err());
        assert_eq!(
            std::fs::read_to_string(&paths.config).unwrap(),
            "[model]\nname = \"old\"\n"
        );
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[test]
    fn migration_reads_flags_in_any_case_and_leaves_the_unclear_ones() {
        let paths = temp("flags");
        std::fs::create_dir_all(&paths.dir).unwrap();
        let env = "PARACHUTE_PLAN_CHECK=OFF\nPARACHUTE_BARGE_IN=FALSE\nPARACHUTE_STREAM=maybe\nPARACHUTE_PLAN_MODEL=mini\n";
        std::fs::write(&paths.legacy_env, env).unwrap();
        std::fs::write(paths.retired_env(), "older").unwrap();
        let mut c = Config::load_from(paths.clone()).unwrap();
        let (moved, left) = c.migrate_legacy();
        assert_eq!(
            moved,
            ["turn.barge_in", "assistant.plan_check", "model.plan_model"]
        );
        assert_eq!(left, ["PARACHUTE_STREAM"]);
        assert_eq!(c.get("assistant.plan_check"), "false");
        assert_eq!(c.get("turn.barge_in"), "false");
        // The archive of an earlier migration stays.
        let to = c.retire_legacy().unwrap();
        assert_eq!(std::fs::read_to_string(paths.retired_env()).unwrap(), "older");
        assert_eq!(std::fs::read_to_string(to).unwrap(), env);
        let _ = std::fs::remove_dir_all(&paths.dir);
    }

    #[test]
    fn turn_values_listen_refuses_are_problems() {
        let paths = temp("turn");
        let mut c = Config::load_from(paths).unwrap();
        assert!(c.set("turn.silence_ms", "12000").is_err());
        assert!(c.set("turn.max_silence_ms", "12000").is_ok());
        assert!(c.problems().is_empty());
        c.set("turn.min_silence_ms", "8000").unwrap();
        assert!(
            c.problems().join("\n").contains("rising order"),
            "{:?}",
            c.problems()
        );
        // One raw silence moves the other two with it.
        c.unset("turn.min_silence_ms").unwrap();
        c.unset("turn.max_silence_ms").unwrap();
        c.set("turn.silence_ms", "9000").unwrap();
        assert!(c.problems().is_empty(), "{:?}", c.problems());
    }

    #[test]
    fn a_key_chord_is_one_line() {
        let mut c = Config::load_from(temp("chord")).unwrap();
        assert!(c.set("keys.toggle", "SUPER + ALT +\n P").is_err());
        assert!(c.set("keys.toggle", "SUPER + ALT + P").is_ok());
    }

    #[test]
    fn words_for_yes_and_no() {
        for v in ["1", "ON", "True", " yes "] {
            assert_eq!(parse_bool(v), Some(true), "{v}");
        }
        for v in ["0", "OFF", "False", "no"] {
            assert_eq!(parse_bool(v), Some(false), "{v}");
        }
        assert_eq!(parse_bool("maybe"), None);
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
