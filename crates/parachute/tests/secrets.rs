//! Where the user's keys may go: regression tests for the privacy audit. They run the real
//! command line in a throwaway home, with made-up keys and nothing on the network.
#![cfg(target_os = "linux")]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const KEYS: [(&str, &str); 4] = [
    ("secrets.api_key", "PARACHUTE_API_KEY"),
    ("secrets.speech_api_key", "SPEECH_API_KEY"),
    ("secrets.elevenlabs_api_key", "ELEVENLABS_API_KEY"),
    ("secrets.typesafe_api_key", "TYPESAFE_API_KEY"),
];

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        // Under target/, not the system temp directory.
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // An "editor" that prints its own environment, then the one its parent started with.
        std::fs::write(
            dir.join("editor.sh"),
            "env\necho PARENT\ntr '\\0' '\\n' < /proc/$PPID/environ\n",
        )
        .unwrap();
        Home(dir)
    }

    fn config(&self, name: &str) -> PathBuf {
        self.0.join(".config/parachute").join(name)
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_parachute"));
        c.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.0)
            .env(
                "EDITOR",
                format!("/bin/sh {}", self.0.join("editor.sh").display()),
            )
            .stdin(Stdio::null());
        c
    }

    fn ok(&self, args: &[&str]) -> String {
        text(&self.cmd(args).output().unwrap(), true)
    }

    /// The environment of the editor, and of the `parachute` process that started it.
    fn edit(&self, extra: &[(&str, &str)]) -> (String, String) {
        let out = self
            .cmd(&["config", "edit"])
            .envs(extra.iter().copied())
            .output()
            .unwrap();
        let out = text(&out, true);
        let (editor, parent) = out.split_once("PARENT\n").expect("the editor ran");
        (editor.to_string(), parent.to_string())
    }

    fn write(&self, name: &str, body: &str, mode: u32) {
        let path = self.config(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(out: &Output, success: bool) -> String {
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.success(), success, "{all}");
    all
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn jev_off_keeps_a_legacy_key_out() {
    let home = Home::new("jev-off");
    home.ok(&["config", "set", "checker.jev", "false"]);
    home.write("env", "TYPESAFE_API_KEY=made-up-jev\n", 0o600);
    // The env file used to be applied a second time, by a re-exec that ignored the switch.
    let (_, parent) = home.edit(&[]);
    assert!(!parent.contains("made-up-jev"), "the switch is off");
    let off = |extra: &[(&str, &str)]| {
        let out = home
            .cmd(&["doctor", "--json"])
            .envs(extra.iter().copied())
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(out.contains("Jev is never asked"), "{out}");
    };
    off(&[]);
    // Another env file, or an exported key, does not get around it either.
    let other = home.config("other");
    home.write("other", "TYPESAFE_API_KEY=made-up-jev\nFOO=bar\n", 0o600);
    let other = [("PARACHUTE_ENV_FILE", other.to_str().unwrap())];
    assert!(home.edit(&other).0.contains("FOO=bar"), "the file was read");
    off(&other);
    off(&[("TYPESAFE_API_KEY", "made-up-jev")]);
}

#[test]
fn an_emptied_setting_is_not_refilled_from_the_env_file() {
    let home = Home::new("applied-once");
    home.write("config.toml", "[model]\nprovider = \"auto\"\n", 0o644);
    home.write("env", "PARACHUTE_API=openai\n", 0o600);
    let (editor, parent) = home.edit(&[]);
    assert!(!(editor + &parent).contains("PARACHUTE_API=openai"));
}

#[test]
fn the_editor_gets_no_keys_from_the_files() {
    let home = Home::new("editor");
    for (path, var) in KEYS {
        home.ok(&["config", "set", path, &format!("made-up-{var}")]);
    }
    home.write("env", "ANTHROPIC_API_KEY=made-up-legacy\n", 0o600);
    home.write("other", "OPENAI_API_KEY=made-up-other\n", 0o600);
    let other = home.config("other");
    let (editor, _) = home.edit(&[
        ("PARACHUTE_ENV_FILE", other.to_str().unwrap()),
        ("USERS_OWN", "kept"),
    ]);
    assert!(!editor.contains("made-up-"), "{editor}");
    assert!(editor.contains("USERS_OWN=kept"));
    // Nor are they noted as coming from the files: one exported in there later is the user's.
    assert!(!editor.contains("_API_KEY"), "{editor}");
    // What the user exported is the user's own environment, and stays.
    let (editor, _) = home.edit(&[("SPEECH_API_KEY", "exported")]);
    assert!(editor.contains("SPEECH_API_KEY=exported"), "{editor}");
}

#[test]
fn the_state_file_is_private() {
    let home = Home::new("state");
    let dir = home.0.join(".local/state/parachute");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    home.ok(&["state", "set", "working", "a private request"]);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("state.json")), 0o600);
}

#[test]
fn a_legacy_key_file_open_to_others_is_reported_and_closed() {
    let home = Home::new("legacy");
    home.write("env", "PARACHUTE_API_KEY=made-up-key\n", 0o644);
    let out = text(&home.cmd(&["config", "check"]).output().unwrap(), false);
    assert!(out.contains("chmod 600") && out.contains("/env "), "{out}");
    home.ok(&["config", "migrate", "--retire"]);
    let backup = home.config("env.migrated");
    assert!(
        std::fs::read_to_string(&backup).unwrap().contains("made-up-key"),
        "the backup stays"
    );
    assert_eq!(mode(&backup), 0o600);
    home.ok(&["config", "check"]);
    // A backup an older version left open.
    std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o644)).unwrap();
    let out = text(&home.cmd(&["config", "check"]).output().unwrap(), false);
    assert!(out.contains("env.migrated is readable by others"), "{out}");
}

#[test]
fn a_key_can_be_piped_in() {
    let home = Home::new("stdin");
    let set = |args: &[&str], input: &str| {
        let mut child = home
            .cmd(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The command may refuse before it reads; that is what some cases check.
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
    };
    let out = text(
        &set(&["config", "set", "secrets.api_key"], "made-up-piped-key\n"),
        true,
    );
    assert!(!out.contains("made-up-piped-key"), "{out}");
    assert_eq!(
        home.ok(&["config", "get", "secrets.api_key", "--reveal"]).trim(),
        "made-up-piped-key"
    );
    // Nothing on stdin is a mistake, not a request to clear the key.
    text(&set(&["config", "set", "secrets.api_key"], "\n"), false);
    // Only keys are asked for.
    text(&set(&["config", "set", "model.name"], "x\n"), false);
    // A key on the command line still works, with a warning that does not repeat it.
    let out = home.ok(&["config", "set", "secrets.api_key", "made-up-typed-key"]);
    assert!(out.contains("shell history"), "{out}");
    assert!(!out.contains("made-up-typed-key"), "{out}");
}
