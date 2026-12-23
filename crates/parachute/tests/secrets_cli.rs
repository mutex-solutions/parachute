//! The real `parachute` program must not print or hand on keys. Each test has its own home
//! folder under `target/`, a bare environment and made-up keys.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const KEY: &str = "synthetic-privacy-marker";

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("secrets-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".config/parachute")).unwrap();
        Self(dir)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(".config/parachute").join(file), text).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_parachute"));
        c.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.0)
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

/// Everything the program printed.
fn printed(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_broken_secrets_file_is_reported_without_its_text() {
    let home = Home::new("quote");
    home.write("secrets.toml", &format!("# keys\napi_key = \"{KEY}\n"));
    for args in [
        &["--version"][..],
        &["config", "check"],
        &["config", "show"],
        &["config", "get", "secrets.api_key"],
    ] {
        let text = printed(&home.run(args));
        assert!(!text.contains(KEY), "{args:?}: {text}");
        // The file and the place, so it can be mended.
        assert!(text.contains("secrets.toml"), "{args:?}: {text}");
        assert!(text.contains("line 2"), "{args:?}: {text}");
    }
}

#[test]
fn a_nul_in_a_key_is_named_not_printed() {
    let home = Home::new("nul");
    for (file, text) in [
        ("secrets.toml", format!("api_key = \"{KEY}\\u0000end\"\n")),
        ("env", format!("PARACHUTE_API_KEY={KEY}\0end\n")),
    ] {
        home.write("secrets.toml", "");
        home.write("env", "");
        home.write(file, &text);
        let out = home.run(&["--version"]);
        let text = printed(&out);
        assert!(out.status.success(), "{file}: {text}");
        assert!(!text.contains(KEY), "{file}: {text}");
        assert!(text.contains("PARACHUTE_API_KEY"), "{file}: {text}");
    }
    home.write("env", "");
    home.write("secrets.toml", &format!("api_key = \"{KEY}\\u0000end\"\n"));
    let out = home.run(&["config", "check"]);
    let text = printed(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("secrets.api_key"), "{text}");
    assert!(!text.contains(KEY), "{text}");
}

#[test]
fn a_password_in_an_address_is_refused_and_never_shown() {
    let home = Home::new("url");
    let url = "https://user:synthetic-password@example.invalid/v1?key=synthetic-password";
    for key in ["model.base_url", "voice.speech_base_url"] {
        let out = home.run(&["config", "set", key, url]);
        let text = printed(&out);
        assert!(!out.status.success(), "{text}");
        assert!(text.contains(key), "{text}");
        assert!(!text.contains("synthetic-password"), "{text}");
    }
    // A file written by hand, and a variable.
    home.write("config.toml", &format!("[model]\nbase_url = \"{url}\"\n"));
    for args in [
        &["config", "show"][..],
        &["config", "show", "--json"],
        &["config", "get", "model.base_url"],
        &["config", "check"],
    ] {
        let from_file = printed(&home.run(args));
        let from_env = printed(
            &home
                .command(args)
                .env("PARACHUTE_BASE_URL", url)
                .output()
                .unwrap(),
        );
        for text in [from_file, from_env] {
            assert!(!text.contains("synthetic-password"), "{args:?}: {text}");
        }
    }
    let shown = printed(&home.run(&["config", "get", "model.base_url"]));
    assert!(shown.contains("example.invalid/v1"), "{shown}");
    let check = printed(&home.run(&["config", "check"]));
    assert!(check.contains("model.base_url"), "{check}");
    // An ordinary address is stored and shown as it is.
    let plain = "http://localhost:11434/v1";
    let text = printed(&home.run(&["config", "set", "model.base_url", plain]));
    assert!(text.contains(plain), "{text}");
}

#[test]
fn doctor_does_not_print_the_address_of_an_endpoint_that_fails() {
    let home = Home::new("doctor");
    // A port nothing listens on.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://user:synthetic-password@127.0.0.1:{port}/private-path-marker");
    let out = home
        .command(&["doctor"])
        .env("PARACHUTE_API_KEY", KEY)
        .env("PARACHUTE_BASE_URL", &url)
        .env("SPEECH_BASE_URL", &url)
        .output()
        .unwrap();
    let text = printed(&out);
    assert!(
        text.contains(&format!("127.0.0.1:{port} does not answer")),
        "{text}"
    );
    for secret in ["synthetic-password", "private-path-marker", KEY] {
        assert!(!text.contains(secret), "{text}");
    }
}

#[test]
fn the_agents_shell_does_not_get_the_keys() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new("shell");
    home.write(
        "secrets.toml",
        &format!("api_key = \"{KEY}\"\nspeech_api_key = \"{KEY}\"\ntypesafe_api_key = \"{KEY}\"\n"),
    );
    home.write("env", &format!("ELEVENLABS_API_KEY={KEY}\nPLAIN_SETTING=kept\n"));
    // Stand-ins that write down the environment they were started with.
    let bin = home.0.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for name in ["tmux", "omarchy-launch-terminal"] {
        let file = bin.join(name);
        std::fs::write(
            &file,
            "#!/bin/sh\n/usr/bin/env >> \"$HOME/seen\"\n\
             case $1 in has-session) exit 1;; capture-pane) echo '$ ';; esac\n",
        )
        .unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = home
        .command(&["terminal"])
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("ANTHROPIC_AUTH_TOKEN", KEY)
        .env("OPENAI_API_KEY", KEY)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", printed(&out));
    let seen = std::fs::read_to_string(home.0.join("seen")).unwrap();
    assert!(seen.contains("PLAIN_SETTING=kept"), "{seen}");
    let leaked: Vec<&str> = seen.lines().filter(|l| l.contains(KEY)).collect();
    assert!(leaked.is_empty(), "{leaked:?}");
}

/// A stand-in model server: answers every request with an empty model list and keeps what it got.
fn model_server() -> (String, std::sync::Arc<std::sync::Mutex<String>>) {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", server.local_addr().unwrap());
    let got = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let seen = got.clone();
    std::thread::spawn(move || {
        for mut c in server.incoming().flatten() {
            let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") && matches!(c.read(&mut byte), Ok(1)) {
                head.push(byte[0]);
            }
            seen.lock().unwrap().push_str(&String::from_utf8_lossy(&head));
            let _ = c.write_all(
                b"HTTP/1.1 200 OK\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"data\":[]}",
            );
        }
    });
    (url, got)
}

/// astra-web-update-2 #1: `config show` said there is no key, and the local server got one.
#[test]
fn a_cloud_key_in_the_environment_is_not_sent_to_a_local_server() {
    let home = Home::new("local");
    let (url, got) = model_server();
    let config =
        |base: &str| format!("[model]\nprovider = \"openai\"\nbase_url = \"{base}\"\nname = \"qwen3:32b\"\n");
    home.write("config.toml", &config(&url));
    for name in ["OPENAI_API_KEY", "ANTHROPIC_API_KEY"] {
        for args in [&["doctor"][..], &["setup", "check"]] {
            got.lock().unwrap().clear();
            let text = printed(&home.command(args).env(name, KEY).output().unwrap());
            let request = got.lock().unwrap().clone();
            assert!(request.contains("/v1/"), "{args:?} asked nothing: {text}");
            assert!(!request.contains(KEY), "{args:?} sent {name}: {request}");
            assert!(!text.contains(KEY), "{text}");
            // The report is wrapped to the terminal.
            let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                args != ["doctor"] || words.contains(&format!("{name} is not sent to 127.0.0.1")),
                "{text}"
            );
        }
        let show = printed(&home.command(&["config", "show"]).env(name, KEY).output().unwrap());
        let row = show.lines().find(|l| l.starts_with("api_key ")).unwrap();
        assert!(
            row.contains("(unset)") && row.contains(&format!("{name} is set too, but is not sent")),
            "{row}"
        );
    }
    // The vendor's own address: the key is used, and the row says so.
    home.write("config.toml", &config("https://api.openai.com/v1"));
    let show = |args: &[&str]| {
        let out = home.command(args).env("OPENAI_API_KEY", KEY).output();
        printed(&out.unwrap())
    };
    let text = show(&["config", "show"]);
    let row = text.lines().find(|l| l.starts_with("api_key ")).unwrap();
    assert!(
        !row.contains("(unset)") && row.contains("environment; OPENAI_API_KEY is used"),
        "{row}"
    );
    let json = show(&["config", "show", "--json"]);
    assert!(!text.contains(KEY) && !json.contains(KEY), "{text}{json}");
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["secrets.api_key"]["source"], "environment");
}
