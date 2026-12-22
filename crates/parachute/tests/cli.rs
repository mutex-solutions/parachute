//! The real `parachute` program in a home folder of its own under `target/`: exit codes and
//! what goes to whom. No desktop, no model, no network.
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".config/parachute")).unwrap();
        Self(dir)
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_parachute"));
        c.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.0)
            // A short relative path: the name of a socket has at most 107 bytes.
            .env("XDG_RUNTIME_DIR", ".")
            .current_dir(&self.0);
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn printed(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// `parachute stop` against a `parachute listen` (without a pill) that is in `phase`. Returns
/// what it was asked, and the exit code of `stop`.
fn stop_while(phase: &'static str) -> (Vec<String>, Option<i32>) {
    let home = Home::new(phase);
    let dir = std::fs::File::open(&home.0).unwrap();
    let socket = format!("/proc/self/fd/{}/parachute-listen.sock", dir.as_raw_fd());
    let listener = UnixListener::bind(socket).unwrap();
    let server = std::thread::spawn(move || {
        let mut asked = Vec::new();
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let mut line = String::new();
            BufReader::new(&conn).read_line(&mut line).unwrap();
            let line = line.trim().to_string();
            if line == "end-of-test" {
                break;
            }
            let reply = if line == "status" { phase } else { "ok" };
            let _ = writeln!(conn, "{reply}");
            asked.push(line);
        }
        asked
    });
    let out = home.run(&["stop"]);
    let mut end = std::os::unix::net::UnixStream::connect(format!(
        "/proc/self/fd/{}/parachute-listen.sock",
        dir.as_raw_fd()
    ))
    .unwrap();
    writeln!(end, "end-of-test").unwrap();
    (server.join().unwrap(), out.status.code())
}

#[test]
fn stop_reaches_a_listener_without_a_pill() {
    // While it records, "stop" would mean "that was all, now do it".
    assert_eq!(
        stop_while("listening"),
        (vec!["status".into(), "dismiss".into()], Some(0))
    );
    assert_eq!(
        stop_while("working"),
        (vec!["status".into(), "stop".into()], Some(0))
    );
    assert_eq!(stop_while("idle"), (vec!["status".into()], Some(1)));
}

#[test]
fn a_bad_turn_limit_does_not_break_stopping() {
    let home = Home::new("turns");
    let out = home
        .command(&["listen", "--stop"])
        .env("PARACHUTE_MAX_TURNS", "many")
        .output()
        .unwrap();
    assert!(!printed(&out).contains("many"), "{}", printed(&out));
}

#[test]
fn an_unknown_mode_is_refused() {
    let home = Home::new("mode");
    let out = home.run(&["run", "--mode", "stpe", "x"]);
    assert_eq!(out.status.code(), Some(2), "{}", printed(&out));
    assert!(printed(&out).contains("segments"), "{}", printed(&out));
}

#[test]
fn doctor_fails_on_a_broken_settings_file() {
    let home = Home::new("doctor");
    home.write(".config/parachute/config.toml", "[model\n");
    let out = home.run(&["doctor", "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let config = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "config")
        .unwrap_or_else(|| panic!("no config line: {report}"));
    assert_eq!(config["status"], "fail", "{config}");
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn a_demo_that_ran_nothing_does_not_pass() {
    let home = Home::new("demo");
    let out = home.run(&[
        "demo", "--json", "--skip", "terminal", "--skip", "app", "--skip", "keyboard", "--skip", "voice",
    ]);
    let report: serde_json::Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", printed(&out)));
    assert_eq!(report["ok"], false, "{report}");
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn talk_in_the_menu_reports_an_assistant_that_did_not_start() {
    let home = Home::new("talk");
    let out = home.run(&["menu", "talk"]);
    assert!(!out.status.success(), "{}", printed(&out));
}

#[test]
fn bindings_are_taken_out_although_the_settings_are_broken() {
    let home = Home::new("remove");
    let conf = "bind = SUPER, X, exec, true\n";
    home.write(".config/hypr/hyprland.conf", conf);
    let out = home.run(&["setup", "bindings", "--yes"]);
    assert!(out.status.success(), "{}", printed(&out));
    assert_ne!(home.read(".config/hypr/hyprland.conf"), conf);
    home.write(".config/parachute/config.toml", "[model\n");
    let out = home.run(&["setup", "bindings", "--remove", "--yes"]);
    assert!(out.status.success(), "{}", printed(&out));
    assert_eq!(home.read(".config/hypr/hyprland.conf"), conf);
    assert!(!home.0.join(".config/hypr/parachute.conf").exists());
}

#[test]
fn a_negative_number_is_a_value_not_an_option() {
    let home = Home::new("negative");
    let out = home.run(&["config", "set", "turn.sensitivity_db", "-50"]);
    assert!(out.status.success(), "{}", printed(&out));
    let out = home.run(&["config", "get", "turn.sensitivity_db"]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "-50");
}

const HYPR: &str = ".config/hypr/hyprland.conf";

#[test]
fn bindings_are_loaded_from_where_the_settings_folder_is() {
    let home = Home::new("xdg");
    home.write("alt/hypr/hyprland.conf", "# mine\n");
    let out = home
        .command(&["setup", "bindings", "--yes"])
        .env("XDG_CONFIG_HOME", home.0.join("alt"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", printed(&out));
    let loader = home.read("alt/hypr/hyprland.conf");
    let source = loader.lines().find_map(|l| l.strip_prefix("source = ")).unwrap();
    assert!(Path::new(source).is_file(), "{source} does not exist:\n{loader}");
}

#[test]
fn bindings_go_into_the_file_hyprland_reads() {
    let home = Home::new("unloaded");
    home.write(".config/hypr/hyprland.lua", "-- require(\"bindings\") is off\n");
    home.write(".config/hypr/bindings.lua", "-- old\n");
    let out = home.run(&["setup", "bindings", "--yes"]);
    assert!(out.status.success(), "{}", printed(&out));
    assert_eq!(home.read(".config/hypr/bindings.lua"), "-- old\n");
    assert!(home.read(".config/hypr/hyprland.lua").contains("parachute.lua"));
    // Without Omarchy there is no `o`: the file brings what it needs.
    assert!(home.read(".config/hypr/parachute.lua").contains("hl.bind("));
}

#[test]
fn a_bindings_file_of_the_user_is_backed_up_first() {
    let home = Home::new("own-file");
    home.write(HYPR, "# mine\n");
    home.write(
        ".config/hypr/parachute.conf",
        "bind = SUPER, Z, exec, MY_OWN_KEY\n",
    );
    let out = home.run(&["setup", "bindings", "--yes"]);
    assert!(out.status.success(), "{}", printed(&out));
    let kept = std::fs::read_dir(home.0.join(".config/hypr"))
        .unwrap()
        .flatten()
        .any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains("MY_OWN_KEY")));
    assert!(kept, "{}", printed(&out));
}

#[test]
fn removing_everything_works_without_a_bar() {
    let home = Home::new("barless");
    home.write(HYPR, "# mine\n");
    assert!(home.run(&["setup", "bindings", "--yes"]).status.success());
    let out = home.run(&["setup", "all", "--remove", "--yes"]);
    assert!(out.status.success(), "{}", printed(&out));
    assert_eq!(home.read(HYPR), "# mine\n");
}

#[test]
fn waybar_gets_the_file_it_reads_and_a_style_it_can_read() {
    let home = Home::new("waybar");
    let config = "{\n  \"modules-right\": [\"clock\"]\n}\n";
    home.write(".config/waybar/config", config);
    home.write(".config/waybar/config.jsonc", config);
    let style = home.0.join(".config/waybar/style.css");
    std::fs::write(&style, b"/* caf\xe9 */ window { color: red; }\n").unwrap();
    let out = home.run(&["setup", "waybar", "--yes"]);
    assert!(
        !out.status.success(),
        "a style sheet that cannot be read: {}",
        printed(&out)
    );
    assert_eq!(
        std::fs::read(&style).unwrap(),
        b"/* caf\xe9 */ window { color: red; }\n"
    );
    assert_eq!(
        home.read(".config/waybar/config"),
        config,
        "half of the setup stayed"
    );
    std::fs::write(&style, "window { color: red; }\n").unwrap();
    let out = home.run(&["setup", "waybar", "--yes"]);
    assert!(out.status.success(), "{}", printed(&out));
    assert!(home.read(".config/waybar/config").contains("custom/parachute"));
    assert_eq!(home.read(".config/waybar/config.jsonc"), config);
}

#[test]
fn a_refused_value_writes_no_file() {
    let home = Home::new("refused");
    let out = home.run(&["config", "set", "model.max_turns", "banana"]);
    assert!(!out.status.success());
    let files = std::fs::read_dir(home.0.join(".config/parachute"))
        .unwrap()
        .count();
    assert_eq!(files, 0);
}

#[test]
fn unset_says_what_counts_now() {
    let home = Home::new("unset");
    home.write(".config/parachute/env", "PARACHUTE_MODEL=from-the-old-file\n");
    assert!(home.run(&["config", "set", "model.name", "x"]).status.success());
    let out = home.run(&["config", "unset", "model.name"]);
    assert!(printed(&out).contains("from-the-old-file"), "{}", printed(&out));
}

#[test]
fn a_second_retirement_keeps_the_first_archive() {
    let home = Home::new("retire");
    for text in ["PARACHUTE_MODEL=first\n", "PARACHUTE_MODEL=second\n"] {
        home.write(".config/parachute/env", text);
        let out = home.run(&["config", "migrate", "--retire"]);
        assert!(out.status.success(), "{}", printed(&out));
    }
    assert_eq!(
        home.read(".config/parachute/env.migrated"),
        "PARACHUTE_MODEL=first\n"
    );
}

/// The Settings window runs `parachute doctor` as its child, after it changed a setting.
#[test]
fn a_child_sees_what_changed_since_its_parent_started() {
    let home = Home::new("nested");
    home.write(".config/parachute/config.toml", "[model]\nname = \"old\"\n");
    let exe = env!("CARGO_BIN_EXE_parachute");
    home.write(
        "editor",
        &format!("#!/bin/sh\n'{exe}' config set model.name new > /dev/null 2>&1\n'{exe}' doctor --json > seen 2>&1\n"),
    );
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(home.0.join("editor"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = home
        .command(&["config", "edit"])
        .env("EDITOR", home.0.join("editor"))
        .env("PARACHUTE_API_KEY", "fixture")
        .env("PARACHUTE_API", "openai")
        .env("PARACHUTE_BASE_URL", "http://127.0.0.1:9")
        .output()
        .unwrap();
    let seen = home.read("seen");
    assert!(seen.contains("new,"), "{}\n{seen}", printed(&out));
}
