//! Host mode transport: `adb forward localfilesystem:SOCKET localabstract:parachute`, then one
//! JSON object per line. The app's HostSocket.kt is the other end.
//!
//! Whoever reaches this end can read the phone's screen and tap on it, so it is a Unix socket in a
//! folder only this user can open, not a TCP port, which every user and sandbox of the computer can.
use crate::{CallError, Transport};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SOCKET: &str = "localabstract:parachute";
pub const SERVICE: &str = "dev.parachute.android/com.phoneuse.service.PhoneUseAccessibilityService";

pub struct Adb {
    adb: String,
    serial: String,
    socket: PrivateSocket,
    conn: Option<(BufReader<UnixStream>, UnixStream)>,
    next_id: u64,
}

/// A place for our end of the forward: a new folder of mode 0700, removed when dropped.
struct PrivateSocket(PathBuf);

impl PrivateSocket {
    fn new() -> Result<Self> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|d| d.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let dir = base.join(format!("parachute-adb-{}-{nanos}", std::process::id()));
        // Fails when the folder exists, so nobody can have prepared it for us.
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
        Ok(Self(dir.join("phone")))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// As `adb forward` names it.
    fn spec(&self) -> String {
        format!("localfilesystem:{}", self.0.display())
    }
}

impl Drop for PrivateSocket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// `adb` from PATH, else the SDK's copy.
fn adb_binary() -> String {
    if Command::new("adb").arg("version").output().is_ok() {
        return "adb".into();
    }
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(home) = std::env::var_os(var) {
            let p = std::path::PathBuf::from(home).join("platform-tools/adb");
            if p.exists() {
                return p.to_string_lossy().into_owned();
            }
        }
    }
    "adb".into()
}

fn run(adb: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(adb)
        .args(args)
        .output()
        .with_context(|| format!("cannot run {adb}; is the Android SDK's platform-tools on PATH?"))?;
    if !out.status.success() {
        bail!(
            "adb {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Serials of devices in state `device` (not offline or unauthorized).
pub fn devices() -> Result<Vec<String>> {
    let out = run(&adb_binary(), &["devices"])?;
    Ok(out
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            match (p.next(), p.next()) {
                (Some(serial), Some("device")) => Some(serial.to_string()),
                _ => None,
            }
        })
        .collect())
}

impl Adb {
    /// `serial` None means the only connected device.
    pub fn connect(serial: Option<&str>) -> Result<Self> {
        let adb = adb_binary();
        let serial = match serial {
            Some(s) => s.to_string(),
            None => {
                let mut d = devices()?;
                match d.len() {
                    1 => d.remove(0),
                    0 => bail!("no Android device is connected (check `adb devices`)"),
                    _ => bail!(
                        "several Android devices are connected ({}); pick one with --serial",
                        d.join(", ")
                    ),
                }
            }
        };
        let socket = PrivateSocket::new()?;
        run(&adb, &["-s", &serial, "forward", &socket.spec(), SOCKET])?;
        let mut me = Self {
            adb,
            serial,
            socket,
            conn: None,
            next_id: 0,
        };
        me.open()?;
        // adb accepts the connection even when nothing listens on the phone; one call tells.
        if let Err(e) = me.call("apps", json!({})) {
            bail!(
                "cannot reach Parachute on {}: {}.\nInstall the app (android/build.sh, then `adb install`), and turn its accessibility service on:\n  adb -s {} shell settings put secure enabled_accessibility_services {SERVICE}\n  adb -s {} shell settings put secure accessibility_enabled 1",
                me.serial,
                e.text(),
                me.serial,
                me.serial
            );
        }
        Ok(me)
    }

    pub fn serial(&self) -> &str {
        &self.serial
    }

    fn open(&mut self) -> std::io::Result<()> {
        let s = UnixStream::connect(self.socket.path())?;
        s.set_read_timeout(Some(Duration::from_secs(30)))?;
        s.set_write_timeout(Some(Duration::from_secs(10)))?;
        self.conn = Some((BufReader::new(s.try_clone()?), s));
        Ok(())
    }

    fn exchange(&mut self, line: &str) -> std::io::Result<String> {
        if self.conn.is_none() {
            self.open()?;
        }
        let (reader, writer) = self.conn.as_mut().unwrap();
        writer.write_all(line.as_bytes())?;
        writer.write_all(b"\n")?;
        let mut reply = String::new();
        if reader.read_line(&mut reply)? == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "the phone closed the connection",
            ));
        }
        Ok(reply)
    }
}

impl Transport for Adb {
    fn call(&mut self, method: &str, args: Value) -> Result<Value, CallError> {
        self.next_id += 1;
        let id = self.next_id;
        let line = json!({"id": id, "method": method, "args": args}).to_string();
        let reply = match self.exchange(&line) {
            Ok(r) => r,
            Err(first) => {
                self.conn = None;
                // Reads change nothing, so they may be sent again; an action whose answer was
                // lost may have happened, and must not be repeated.
                if !matches!(method, "observe" | "apps") {
                    return Err(CallError::Lost(first.to_string()));
                }
                self.exchange(&line).map_err(|e| {
                    self.conn = None;
                    CallError::Lost(e.to_string())
                })?
            }
        };
        let v: Value =
            serde_json::from_str(&reply).map_err(|e| CallError::Lost(format!("bad reply: {e}")))?;
        if v["id"].as_u64() != Some(id) {
            self.conn = None;
            return Err(CallError::Lost("reply for another request".into()));
        }
        if v["ok"].as_bool() == Some(true) {
            Ok(v["result"].clone())
        } else {
            Err(CallError::Refused(
                v["error"].as_str().unwrap_or("unknown error").to_string(),
            ))
        }
    }
}

impl Drop for Adb {
    fn drop(&mut self) {
        self.conn = None;
        let _ = Command::new(&self.adb)
            .args(["-s", &self.serial, "forward", "--remove", &self.socket.spec()])
            .output();
    }
}
