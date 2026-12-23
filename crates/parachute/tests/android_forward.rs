//! A run against a phone must not leave a way in behind it: the `adb forward` is removed when the
//! run fails, not only when it succeeds, and meanwhile no other user of the computer can reach it.
//! A fake `adb` and a fake phone stand in for the device.
#![cfg(target_os = "linux")]
use serde_json::{Value, json};
use std::fs::{self, File, Permissions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Output};

/// Answers like the app's HostSocket.kt: one JSON object per line.
fn phone(conn: impl Read + Write) {
    let mut conn = BufReader::new(conn);
    let mut line = String::new();
    while conn.read_line(&mut line).is_ok_and(|n| n > 0) {
        let req: Value = serde_json::from_str(&line).unwrap();
        let result = match req["method"].as_str() {
            Some("apps") => json!({"apps": [{"package": "com.a", "label": "A"}]}),
            _ => json!({"gen": 1, "app": "com.a", "size": [1080, 2400], "nodes": [
                {"id": 0, "depth": 0, "window": 1, "path": "", "class": "android.widget.Button",
                 "text": "Hi", "bounds": [0, 0, 100, 100], "flags": ["clickable"]}]}),
        };
        let reply = json!({"id": req["id"], "ok": true, "result": result});
        writeln!(conn.get_mut(), "{reply}").unwrap();
        line.clear();
    }
}

/// The fake `adb`: logs its arguments, and for each forward the mode of the socket's folder.
/// The phone listens on TCP port `$PHONE_TCP` and on the Unix socket `$PHONE_SOCK`.
const ADB: &str = r#"#!/bin/sh
echo "$*" >> "$LAB/adb.log"
case "$4" in
  tcp:0) echo "$PHONE_TCP" ;;
  localfilesystem:*)
    path=${4#localfilesystem:}
    echo "folder mode $(stat -c %a "$(dirname "$path")")" >> "$LAB/adb.log"
    ln -s "$PHONE_SOCK" "$path" ;;
esac
[ "$1" = devices ] && printf 'List of devices attached\nfake-1\tdevice\n'
exit 0
"#;

struct Lab {
    dir: PathBuf,
    /// Keeps `/proc/<pid>/fd/<n>` alive: a short name for `dir` (a socket's path has 107 bytes at most).
    handle: File,
    port: u16,
}

impl Lab {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        for d in ["bin", "home", "run"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        fs::write(dir.join("bin/adb"), ADB).unwrap();
        fs::set_permissions(dir.join("bin/adb"), Permissions::from_mode(0o755)).unwrap();
        let handle = File::open(&dir).unwrap();
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = tcp.local_addr().unwrap().port();
        std::thread::spawn(move || tcp.incoming().flatten().for_each(phone));
        let lab = Self { dir, handle, port };
        let unix = UnixListener::bind(lab.short().join("phone.sock")).unwrap();
        std::thread::spawn(move || unix.incoming().flatten().for_each(phone));
        lab
    }

    fn short(&self) -> PathBuf {
        PathBuf::from(format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            self.handle.as_raw_fd()
        ))
    }

    fn parachute(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_parachute"))
            .args(["--platform", "android"])
            .args(args)
            .env_clear()
            .env("PATH", format!("{}/bin:/usr/bin:/bin", self.dir.display()))
            .env("HOME", self.dir.join("home"))
            .env("XDG_RUNTIME_DIR", self.short().join("run"))
            .env("LAB", &self.dir)
            .env("PHONE_TCP", self.port.to_string())
            .env("PHONE_SOCK", self.dir.join("phone.sock"))
            // Nothing listens there: the model call fails and so does the run.
            .env("PARACHUTE_BASE_URL", "http://127.0.0.1:9")
            .env("PARACHUTE_API_KEY", "not-a-real-key")
            .env("PARACHUTE_MODEL", "none")
            .output()
            .unwrap()
    }

    /// The `forward` calls the fake adb saw.
    fn forwards(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("adb.log"))
            .unwrap()
            .lines()
            .filter(|l| l.contains("forward") || l.starts_with("folder"))
            .map(str::to_string)
            .collect()
    }

    /// The forward that was made is gone again, and it was never open to other users.
    fn assert_closed(&self) {
        let calls = self.forwards();
        let made = calls
            .iter()
            .filter(|l| l.contains(" localabstract:parachute"))
            .count();
        let removed = calls.iter().filter(|l| l.contains(" --remove ")).count();
        assert_eq!((made, removed), (1, 1), "{calls:#?}");
        assert!(
            calls.iter().all(|l| !l.contains("tcp:")),
            "an open TCP port: {calls:#?}"
        );
        assert!(calls.contains(&"folder mode 700".to_string()), "{calls:#?}");
        let left: Vec<_> = fs::read_dir(self.dir.join("run"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .filter(|n| n.to_string_lossy().contains("adb"))
            .collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_failed_run_closes_the_way_to_the_phone() {
    let lab = Lab::new("run");
    let out = lab.parachute(&["run", "open settings"]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    lab.assert_closed();
}

#[test]
fn a_failed_program_closes_the_way_to_the_phone() {
    let lab = Lab::new("do");
    let program = r#"{"version": 1, "steps": [], "goal": {"exists": {"name": "Not there"}}}"#;
    let out = lab.parachute(&["do", program]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    lab.assert_closed();
}

#[test]
fn a_good_read_closes_the_way_to_the_phone() {
    let lab = Lab::new("tree");
    let out = lab.parachute(&["tree"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    lab.assert_closed();
}
