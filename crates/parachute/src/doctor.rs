//! `parachute doctor`: checks what Parachute needs on this Linux desktop and
//! says how to fix what is missing. It calls no model and spends no tokens: the
//! network checks are plain `GET`s.

use crate::report::{self, Line, Status};
use parachute_core::agent::decider::Jev;
use parachute_core::agent::http_error;
use parachute_core::agent::model::{Api, HttpModel};
use parachute_linux::{LinuxBackend, hypr, input, terminal};
use std::time::{Duration, Instant};

/// The flag Chromium and Chrome need before web pages show up in the accessibility tree.
const A11Y_FLAG: &str = "--force-renderer-accessibility";

/// Run every check, print the report and return the exit code (1 when a check failed).
pub fn run(json: bool) -> i32 {
    let lines = checks();
    if json {
        println!("{}", report::json("checks", &lines));
    } else {
        let (color, width) = (report::use_color(), report::width());
        let name = format!("Parachute {} · setup check", env!("CARGO_PKG_VERSION"));
        println!("\n  {}\n", report::bold(&name, color));
        for l in &lines {
            print!("{}", l.render(color, width));
        }
        println!("\n  {}", report::bold(&report::summary(&lines), color));
        if !report::all_ok(&lines) {
            println!("  Fix the lines marked ✗, then run parachute doctor again.");
        }
        println!();
    }
    if report::all_ok(&lines) { 0 } else { 1 }
}

/// Every check, in the order it is printed.
pub fn checks() -> Vec<Line> {
    let mut lines = vec![desktop()];
    let backend = LinuxBackend::new(None);
    lines.push(accessibility(&backend));
    lines.push(keyboard(backend.ok()));
    lines.push(tmux());
    lines.push(browser());
    lines.push(microphone());
    lines.extend(model());
    lines.push(typesafe());
    lines.extend(voice());
    lines.extend(config_files());
    lines.extend(settings_file());
    lines
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// The settings files of `parachute config` (config.toml and secrets.toml), when present.
fn config_files() -> Option<Line> {
    let config = match parachute_config::Config::load() {
        Ok(c) => c,
        Err(e) => {
            return Some(Line::fail(
                "config",
                format!("{e:#}"),
                "Correct the file, or move it away. Until then no setting in it is used:\nparachute config edit",
            ));
        }
    };
    if !config.paths.config.exists() && !config.paths.secrets.exists() {
        return None;
    }
    let shown = tilde(&config.paths.config);
    let problems = config.problems();
    Some(if problems.is_empty() {
        Line::ok("config", shown)
    } else {
        Line::warn(
            "config",
            format!("{shown}: {}.", problems.join("; ")),
            "parachute config check",
        )
    })
}

/// A path with the home directory as `~`.
fn tilde(path: &std::path::Path) -> String {
    match env("HOME").and_then(|h| path.strip_prefix(h).ok().map(std::path::Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The older env file. Only a file that exists is worth a line: new setups have none.
fn settings_file() -> Option<Line> {
    let path = parachute_config::Paths::discover().legacy_env;
    if !path.is_file() {
        return None;
    }
    let shown = tilde(&path);
    let config = parachute_config::Config::load().ok();
    if let Some(e) = config.as_ref().and_then(|c| c.legacy_error()) {
        return Some(Line::fail(
            "settings",
            e,
            format!("Make it readable for you:\nchmod 600 {shown}"),
        ));
    }
    Some(Line::ok(
        "settings",
        match config.map_or(0, |c| c.legacy_count()) {
            0 => format!("{shown}, sets nothing"),
            1 => format!("{shown}, 1 setting read"),
            n => format!("{shown}, {n} settings read"),
        },
    ))
}

fn desktop() -> Line {
    if hypr::detected() {
        let omarchy = if which("omarchy-version") {
            " on Omarchy"
        } else {
            ""
        };
        return Line::ok("desktop", format!("Hyprland{omarchy}"));
    }
    let name = env("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if name.to_lowercase().contains("gnome") {
        return Line::ok(
            "desktop",
            format!("{name}. Keys go through GNOME's remote desktop."),
        );
    }
    if name.to_lowercase().contains("hyprland") || env("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        return Line::fail(
            "desktop",
            "Hyprland does not answer.",
            "Run this in a terminal on the desktop, not over SSH. (It needs XDG_RUNTIME_DIR and HYPRLAND_INSTANCE_SIGNATURE.)",
        );
    }
    let shown = if name.is_empty() {
        "Unknown desktop".to_string()
    } else {
        name
    };
    Line::warn(
        "desktop",
        format!("{shown} is not tested. Reading apps may work, switching windows will not."),
        "Use Omarchy (Hyprland) or GNOME.",
    )
}

fn accessibility(backend: &anyhow::Result<LinuxBackend>) -> Line {
    const FIX_BUS: &str = "Install at-spi2-core and run this in a terminal on the desktop. To check it:\n\
        busctl --user status org.a11y.Bus";
    let b = match backend {
        Ok(b) => b,
        Err(e) => {
            return Line::fail("accessibility", format!("Apps cannot be read: {e:#}."), FIX_BUS);
        }
    };
    match b.windows() {
        Ok(w) if w.is_empty() && hypr::detected() => {
            let open: std::collections::BTreeSet<String> =
                hypr::clients().into_iter().map(|c| c.class).collect();
            if open.is_empty() {
                Line::ok("accessibility", "Ready. No window is open right now.")
            } else {
                // Terminals and Omarchy's own Files and Calculator never show up there.
                Line::ok(
                    "accessibility",
                    "Ready. The windows open now have nothing to read, which is normal for terminals.",
                )
                .note(open.into_iter().collect::<Vec<_>>().join(", "))
            }
        }
        Ok(w) if w.is_empty() => Line::warn(
            "accessibility",
            "Ready, but no open window can be read.",
            "Open an app such as Files and check again. If nothing changes, turn accessibility on (Qt apps need QT_ACCESSIBILITY=1):\n\
             gsettings set org.gnome.desktop.interface toolkit-accessibility true",
        ),
        Ok(w) => {
            let apps: std::collections::BTreeSet<&str> = w.iter().map(|(a, ..)| a.as_str()).collect();
            let n = w.len();
            Line::ok(
                "accessibility",
                match n {
                    1 => "Ready. 1 window can be read.".to_string(),
                    n => format!("Ready. {n} windows can be read."),
                },
            )
            .note(apps.into_iter().collect::<Vec<_>>().join(", "))
        }
        Err(e) => Line::fail(
            "accessibility",
            format!("The open windows cannot be listed: {e:#}."),
            FIX_BUS,
        ),
    }
}

/// The keyboard route: uinput anywhere, GNOME's remote desktop on GNOME.
fn keyboard(backend: Option<LinuxBackend>) -> Line {
    let route = match backend {
        Some(mut b) => b.key_route(),
        // Without the accessibility bus only uinput can be tried.
        None => input::Keyboard::open()
            .map(|_| "uinput")
            .map_err(|e| format!("{e:#}")),
    };
    match route {
        Ok(route) => Line::ok("keyboard", format!("Ready, through {route}.")),
        Err(e) => Line::fail(
            "keyboard",
            format!("Parachute cannot type: {e}."),
            uinput_fix(&uinput_state()),
        ),
    }
}

/// What is known about `/dev/uinput` and the user, for the fix text.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UinputState {
    /// The device node exists.
    pub exists: bool,
    /// Group that owns the node, when it is not root's and the group may write.
    pub group: Option<String>,
    /// The user is in that group in `/etc/group`.
    pub member: bool,
    /// This process already has that group (a session started after joining it).
    pub active: bool,
    pub user: String,
}

/// The line of `/etc/group` for `gid`: its name and members.
pub fn group_entry(etc_group: &str, gid: u32) -> Option<(String, Vec<String>)> {
    etc_group.lines().find_map(|l| {
        let mut f = l.split(':');
        let (name, _pw, id, members) = (f.next()?, f.next()?, f.next()?, f.next().unwrap_or(""));
        (id.parse::<u32>().ok()? == gid).then(|| {
            (
                name.to_string(),
                members
                    .split(',')
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(String::from)
                    .collect(),
            )
        })
    })
}

/// The supplementary group ids in `/proc/self/status`.
pub fn process_groups(status: &str) -> Vec<u32> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("Groups:"))
        .map(|g| g.split_whitespace().filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_default()
}

fn uinput_state() -> UinputState {
    use std::os::unix::fs::MetadataExt;
    let user = env("USER")
        .or_else(|| env("LOGNAME"))
        .unwrap_or_else(|| "$USER".into());
    let Ok(meta) = std::fs::metadata("/dev/uinput") else {
        return UinputState {
            user,
            ..UinputState::default()
        };
    };
    let group_writable = meta.mode() & 0o020 != 0 && meta.gid() != 0;
    let entry = std::fs::read_to_string("/etc/group")
        .ok()
        .and_then(|g| group_entry(&g, meta.gid()));
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    UinputState {
        exists: true,
        member: entry.as_ref().is_some_and(|(_, m)| m.contains(&user)),
        active: process_groups(&status).contains(&meta.gid()),
        group: entry.map(|(name, _)| name).filter(|_| group_writable),
        user,
    }
}

/// How to get write access to `/dev/uinput`, for the state found.
pub fn uinput_fix(s: &UinputState) -> String {
    const RULE: &str = r#"echo 'KERNEL=="uinput", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"' | sudo tee /etc/udev/rules.d/70-parachute-uinput.rules"#;
    const RELOAD: &str = "sudo udevadm control --reload-rules && sudo udevadm trigger /dev/uinput";
    let user = &s.user;
    if !s.exists {
        return format!(
            "Turn on /dev/uinput and let your user write to it (install.sh does this too):\n\
             sudo modprobe uinput && echo uinput | sudo tee /etc/modules-load.d/parachute.conf\n\
             {RULE}\n{RELOAD}\nsudo usermod -aG input {user}   # then log out and in again"
        );
    }
    match &s.group {
        None => format!(
            "Only root can write to /dev/uinput. Let your user do it too (install.sh does this as well):\n\
             {RULE}\n{RELOAD}\nsudo usermod -aG input {user}   # then log out and in again\n\
             (the installer does all of this when you answer yes: install.sh)"
        ),
        Some(g) if s.member && !s.active => {
            format!("Log out and in again: you joined the group {g} after this session started.")
        }
        Some(g) if !s.member => {
            format!("Join the group {g}, then log out and in again:\nsudo usermod -aG {g} {user}")
        }
        Some(g) => format!(
            "You are in the group {g}, yet /dev/uinput does not open. Load its module, then look at its rights:\n\
             sudo modprobe uinput\nls -l /dev/uinput"
        ),
    }
}

fn tmux() -> Line {
    if terminal::available() {
        Line::ok("tmux", "Ready, in tmux.")
    } else {
        Line::fail(
            "tmux",
            "tmux is missing, so tasks in the terminal will not work.",
            "Install tmux with your package manager. On Omarchy:\nomarchy-pkg-add tmux",
        )
    }
}

/// The browser a program path belongs to, if it is a Chromium-family browser.
fn browser_name(program: &str) -> Option<&'static str> {
    Some(match program.rsplit('/').next()? {
        "chromium" | "chromium-browser" => "Chromium",
        "chrome" | "google-chrome" | "google-chrome-stable" => "Chrome",
        "brave" | "brave-browser" => "Brave",
        _ => return None,
    })
}

/// Is `arg` the accessibility flag itself, with or without a value? A longer flag that only
/// starts the same is not.
fn is_a11y_flag(arg: &str) -> bool {
    arg.strip_prefix(A11Y_FLAG)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
}

/// True when a browser flags file has the flag on a line that counts.
fn flags_file_has_it(text: &str) -> bool {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .any(|l| l.split_whitespace().any(is_a11y_flag))
}

/// The browser's name when `args` is the command line of a Chromium-family main
/// process started without the accessibility flag.
pub fn browser_without_flag(args: &[&str]) -> Option<&'static str> {
    let name = browser_name(args.first()?)?;
    // Renderer, GPU and utility children carry --type=...; only the main process counts.
    let child = args.iter().any(|a| a.starts_with("--type="));
    let flagged = args.iter().any(|a| is_a11y_flag(a));
    (!child && !flagged).then_some(name)
}

fn browser() -> Line {
    const FIX: &str = "Add this line to ~/.config/chromium-flags.conf (Chrome: chrome-flags.conf) and restart the browser:\n\
        --force-renderer-accessibility";
    let mut running = 0;
    let mut bad: Vec<String> = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = entry.file_name().to_string_lossy().to_string();
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(raw) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let text = String::from_utf8_lossy(&raw);
        let args: Vec<&str> = text.split('\0').filter(|a| !a.is_empty()).collect();
        let is_browser = args.first().is_some_and(|p| browser_name(p).is_some());
        if !is_browser || args.iter().any(|a| a.starts_with("--type=")) {
            continue;
        }
        running += 1;
        if let Some(name) = browser_without_flag(&args) {
            bad.push(name.to_string());
        }
    }
    if !bad.is_empty() {
        return Line::warn(
            "browser",
            format!("Parachute cannot read web pages in {}.", bad.join(", ")),
            FIX,
        );
    }
    if running > 0 {
        return Line::ok("browser", "Ready. Web pages can be read.");
    }
    let config = env("XDG_CONFIG_HOME")
        .or_else(|| Some(format!("{}/.config", env("HOME")?)))
        .unwrap_or_default();
    let flagged = ["chromium-flags.conf", "chrome-flags.conf"]
        .iter()
        .any(|f| std::fs::read_to_string(format!("{config}/{f}")).is_ok_and(|t| flags_file_has_it(&t)));
    if flagged {
        Line::ok("browser", "Ready. Web pages can be read once it runs.")
    } else {
        Line::skip(
            "browser",
            "Not running. For tasks on web pages, start it with --force-renderer-accessibility.",
        )
    }
}

fn microphone() -> Line {
    const FIX: &str = "Plug one in or switch it on. With PipeWire, pipewire-alsa must be installed. To see what is there:\n\
        pactl list sources short";
    match input_devices() {
        Ok(m) if m.is_empty() => Line::warn("microphone", "None found. You can still type tasks.", FIX),
        Ok(m) => {
            let names: Vec<String> = m.into_iter().map(|m| m.label).collect();
            let (first, rest) = names.split_at(names.len().min(2));
            let more = match rest.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            Line::ok(
                "microphone",
                format!("{} found: {}{more}.", names.len(), first.join(", ")),
            )
            .note(names.join(", "))
        }
        Err(e) => Line::warn(
            "microphone",
            format!("The microphones cannot be listed: {e:#}."),
            FIX,
        ),
    }
}

/// The microphones `parachute listen --list-mics` prints, one per card. It runs as a child
/// so the messages ALSA writes while probing stay out of the report.
fn input_devices() -> anyhow::Result<Vec<parachute_config::mics::Mic>> {
    let out = std::process::Command::new(std::env::current_exe()?)
        .args(["listen", "--list-mics"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()?;
    if !out.status.success() {
        anyhow::bail!("`parachute listen --list-mics` failed");
    }
    let names = String::from_utf8_lossy(&out.stdout);
    let mut mics = parachute_config::mics::named(&names);
    // Only the default input is there (a sound server without cards of its own).
    if mics.is_empty() && !names.trim().is_empty() {
        mics.push(parachute_config::mics::Mic {
            id: String::new(),
            label: "Default input".into(),
        });
    }
    Ok(mics)
}

/// One answered `GET`: status code, body (cut to 256 kB) and the time it took.
struct Reply {
    status: u16,
    body: String,
    ms: u64,
}

/// `GET url` with headers. An HTTP error status is still a reply; `Err` means no answer.
fn get(url: &str, headers: &[(&str, String)]) -> Result<Reply, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(8))
        // ureq would send the key along to any host a redirect names.
        .redirects(0)
        .build();
    let mut req = agent.get(url);
    for (name, value) in headers {
        req = req.set(name, value);
    }
    let t = Instant::now();
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(ureq::Error::Transport(e)) => return Err(http_error::transport(&e)),
    };
    let ms = t.elapsed().as_millis() as u64;
    let status = resp.status();
    use std::io::Read;
    let mut body = String::new();
    let _ = resp.into_reader().take(256 * 1024).read_to_string(&mut body);
    Ok(Reply { status, body, ms })
}

/// The host part of a URL, for messages (never the path or a key).
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority.rsplit('@').next().unwrap_or(authority)
}

/// `<base>/v1/<path>` for a base URL with or without a trailing `/v1`.
pub fn v1_url(base: &str, path: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    format!("{}/v1/{path}", base.strip_suffix("/v1").unwrap_or(base))
}

/// What the reply to `GET /v1/models` says about the endpoint and the chosen model.
/// `official` is true for the provider's own API, whose list is complete.
pub fn judge_models(
    status: u16,
    body: &str,
    model: &str,
    official: bool,
) -> (Status, String, Option<String>) {
    match status {
        200..=299 => {
            let listed: Vec<String> = serde_json::from_str::<serde_json::Value>(body)
                .ok()
                .and_then(|v| v.get("data").and_then(|d| d.as_array()).cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|m| m.get("id").and_then(|i| i.as_str()).map(String::from))
                .collect();
            if listed.is_empty() {
                (Status::Ok, "answers. It does not list its models.".into(), None)
            } else if listed.iter().any(|m| m == model) {
                (Status::Ok, format!("answers and has {model}."), None)
            } else if official {
                (
                    Status::Warn,
                    format!("answers, but does not have {model}."),
                    Some("Choose another model:\nparachute config set model.name NAME".into()),
                )
            } else {
                // A gateway may list only some of what it serves, or under other names.
                (
                    Status::Ok,
                    format!(
                        "answers and accepts the key. {model} is not among the {} models it lists; that is common for gateways.",
                        listed.len()
                    ),
                    None,
                )
            }
        }
        401 | 403 => (
            Status::Fail,
            format!("refuses the key (HTTP {status})."),
            Some(
                "Enter the key again, and check that the API style fits the server:\nparachute config set secrets.api_key YOUR_KEY"
                    .into(),
            ),
        ),
        404 | 405 => (
            Status::Warn,
            format!("answers, but has no model list (HTTP {status}), so the key was not checked."),
            Some("Normal for some gateways. If tasks fail, check the address:\nparachute config get model.base_url".into()),
        ),
        _ => (
            Status::Warn,
            format!("answers with an error (HTTP {status})."),
            Some("It may be busy or down. Try again in a minute.".into()),
        ),
    }
}

/// The model settings, and whether the endpoint answers (only when they are set).
fn model() -> Vec<Line> {
    const FIX: &str = "Open Settings and add your key, or do it here:\n\
        parachute config set model.provider anthropic   # or openai\n\
        parachute config set secrets.api_key YOUR_KEY";
    let m = match HttpModel::from_env(None) {
        Ok(m) => m,
        Err(e) => return vec![Line::fail("model", "No model is set up.", FIX).note(format!("{e:#}"))],
    };
    let api = match m.api {
        Api::Anthropic => "Anthropic",
        Api::OpenAi => "OpenAI",
    };
    let default = if env("PARACHUTE_MODEL").is_some() || env("ANTHROPIC_MODEL").is_some() {
        ""
    } else {
        " (the standard one)"
    };
    let host = host_of(&m.base_url).to_string();
    let mut detail = format!("{}{default}, {api} API.", m.model);
    if let Some(name) = HttpModel::withheld_key(env) {
        detail.push_str(&format!(" No key: {name} is not sent to {host}."));
    }
    let settings = Line::ok("model", detail);
    let (url, headers) = m.models_request();
    let endpoint = match get(&url, &headers) {
        Ok(r) => {
            let official = host.ends_with("api.anthropic.com") || host.ends_with("api.openai.com");
            let (status, detail, fix) = judge_models(r.status, &r.body, &m.model, official);
            let mut l = Line::new("model endpoint", status, format!("{host} {detail}")).ms(r.ms);
            l.fix = fix;
            l
        }
        Err(e) => Line::fail(
            "model endpoint",
            format!("{host} does not answer."),
            "Check your network and the address:\nparachute config get model.base_url",
        )
        .note(e),
    };
    vec![settings, endpoint]
}

fn typesafe() -> Line {
    if Jev::switched_off(env) {
        return Line::skip("typesafe", "Switched off (checker.jev). Jev is never asked.");
    }
    if Jev::from_env().is_none() {
        return Line::skip(
            "typesafe",
            "Off. Optional, recommended: it double-checks that a task is done.",
        );
    }
    match get("https://api.typesafe.ai/", &[]) {
        Ok(r) => Line::ok("typesafe", "On. To try the key: parachute setup check.").ms(r.ms),
        Err(e) => Line::warn(
            "typesafe",
            "api.typesafe.ai does not answer. The model checks results instead.",
            "Check your network.",
        )
        .note(e),
    }
}

/// What `parachute listen` would use for speech: settings that cannot work, and whether the
/// local server and ElevenLabs are asked at all.
#[derive(Debug, Default, PartialEq, Eq)]
struct Speech {
    problems: Vec<String>,
    local: bool,
    eleven: bool,
}

/// `None`: speech is not set up.
fn speech(get: &dyn Fn(&str) -> Option<String>) -> Option<Speech> {
    let get = |k: &str| get(k).filter(|v| !v.trim().is_empty());
    let chosen = |k: &str| get(k).is_some_and(|v| !matches!(v.trim(), "off" | "none"));
    if get("SPEECH_BASE_URL").is_none()
        && get("ELEVENLABS_API_KEY").is_none()
        && !chosen("PARACHUTE_STT")
        && !chosen("PARACHUTE_TTS")
        // A dictation tool that was found counts as set up.
        && parachute_voice::stt::from_lookup(&get).is_err()
    {
        return None;
    }
    let mut s = Speech::default();
    let mut used = |name: Result<Option<String>, String>| match name {
        Ok(Some(n)) if n == "local" => s.local = true,
        Ok(Some(n)) if n == "elevenlabs" => s.eleven = true,
        // Off, or a program on this computer.
        Ok(_) => {}
        Err(e) => s.problems.push(e),
    };
    let text = |e: anyhow::Error| format!("{e:#}");
    used(
        parachute_voice::stt::from_lookup(&get)
            .map(|b| Some(b.name().to_string()))
            .map_err(text),
    );
    used(
        parachute_voice::tts::from_lookup(&get)
            .map(|b| b.map(|b| b.name().to_string()))
            .map_err(text),
    );
    Some(s)
}

/// The line for an answer of the local speech server.
fn speech_server_line(host: &str, status: u16) -> Line {
    match status {
        401 | 403 => Line::fail(
            "speech server",
            format!("{host} refuses the key (HTTP {status})."),
            "Enter it again:\nparachute config set secrets.speech_api_key YOUR_KEY",
        ),
        500.. => Line::warn(
            "speech server",
            format!("{host} answers with an error (HTTP {status})."),
            "Look at the speech server's own log. It may still be loading its model.",
        ),
        // Many of them have no model list: any other answer shows that it is there.
        _ => Line::ok("speech server", format!("{host} answers.")),
    }
}

/// The speech services `parachute listen` would use.
fn voice() -> Vec<Line> {
    let Some(speech) = speech(&env) else {
        return vec![Line::skip(
            "voice",
            "Off. Choose how Parachute hears you in Settings → Setup.",
        )];
    };
    let mut lines: Vec<Line> = speech
        .problems
        .into_iter()
        .map(|p| {
            Line::fail(
                "voice",
                p,
                "Open Settings → Setup, or read https://mutex.solutions/docs/parachute/start/omarchy/#8-voice",
            )
        })
        .collect();
    let with = |backend: &str, command: &str| match (backend, env(command)) {
        ("command", Some(c)) => c,
        (b, _) => b.to_string(),
    };
    if let (Ok(stt), Ok(tts)) = (parachute_voice::stt::from_env(), parachute_voice::tts::from_env()) {
        let speaks = tts.map_or("Does not speak.".into(), |t| {
            format!("Speaks with {}.", with(t.name(), "PARACHUTE_TTS_COMMAND"))
        });
        lines.push(Line::ok(
            "voice",
            format!(
                "Hears with {}. {speaks}",
                with(stt.name(), "PARACHUTE_STT_COMMAND")
            ),
        ));
    }
    let local = env("SPEECH_BASE_URL").filter(|_| speech.local);
    let eleven = env("ELEVENLABS_API_KEY").filter(|_| speech.eleven);
    if let Some(base) = local {
        let host = host_of(&base).to_string();
        let mut headers = Vec::new();
        if let Some(key) = env("SPEECH_API_KEY") {
            headers.push(("authorization", format!("Bearer {key}")));
        }
        lines.push(match get(&v1_url(&base, "models"), &headers) {
            Ok(r) => speech_server_line(&host, r.status).ms(r.ms),
            Err(e) => Line::fail(
                "speech server",
                format!("{host} does not answer."),
                "Start the speech server, or correct its address:\nparachute config get voice.speech_base_url",
            )
            .note(e),
        });
    }
    if let Some(key) = eleven {
        let base = env("ELEVENLABS_BASE_URL").unwrap_or_else(|| "https://api.elevenlabs.io".into());
        lines.push(match get(&v1_url(&base, "models"), &[("xi-api-key", key)]) {
            Ok(r) if (200..300).contains(&r.status) => {
                Line::ok("elevenlabs", "It answers and accepts the key.").ms(r.ms)
            }
            Ok(r) if r.status == 401 || r.status == 403 => Line::warn(
                "elevenlabs",
                format!("It refuses to list its models with this key (HTTP {}).", r.status),
                "Normal for a key that is limited to speech. If Parachute stays silent, make a new key.",
            )
            .ms(r.ms),
            Ok(r) => Line::warn(
                "elevenlabs",
                format!("It answers with an error (HTTP {}).", r.status),
                "It may be down. Try again in a minute.",
            )
            .ms(r.ms),
            Err(e) => Line::fail("elevenlabs", "It does not answer.", "Check your network.").note(e),
        });
    }
    lines
}

/// True when `prog` is a file in a `PATH` directory.
pub fn which(prog: &str) -> bool {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| !d.is_empty() && std::path::Path::new(d).join(prog).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browsers_without_the_flag_are_found() {
        assert_eq!(
            browser_without_flag(&["/usr/lib/chromium/chromium"]),
            Some("Chromium")
        );
        assert_eq!(
            browser_without_flag(&["/opt/google/chrome/chrome", "--profile-directory=Default"]),
            Some("Chrome")
        );
        assert_eq!(
            browser_without_flag(&["/usr/lib/chromium/chromium", A11Y_FLAG]),
            None
        );
        assert_eq!(
            browser_without_flag(&["chromium", "--force-renderer-accessibility=complete"]),
            None
        );
        // A renderer child is not the browser's main process.
        assert_eq!(
            browser_without_flag(&["/usr/lib/chromium/chromium", "--type=renderer"]),
            None
        );
        assert_eq!(browser_without_flag(&["/usr/bin/nautilus"]), None);
        assert_eq!(browser_without_flag(&[]), None);
    }

    #[test]
    fn groups_are_read_from_etc_group_and_proc() {
        let etc = "root:x:0:\ninput:x:992:ann,bob\nuinput:x:1003:bob\nbroken\n";
        assert_eq!(
            group_entry(etc, 992),
            Some(("input".into(), vec!["ann".into(), "bob".into()]))
        );
        assert_eq!(group_entry(etc, 0), Some(("root".into(), vec![])));
        assert_eq!(group_entry(etc, 7), None);
        assert_eq!(
            process_groups("Name:\tx\nGroups:\t968 992 1000 \nNStgid:\t1\n"),
            vec![968, 992, 1000]
        );
        assert!(process_groups("Name:\tx\n").is_empty());
    }

    #[test]
    fn the_uinput_fix_fits_what_is_wrong() {
        let base = UinputState {
            exists: true,
            group: Some("input".into()),
            member: true,
            active: true,
            user: "ann".into(),
        };
        let missing = uinput_fix(&UinputState {
            exists: false,
            ..base.clone()
        });
        assert!(missing.contains("modprobe uinput") && missing.contains("usermod -aG input ann"));
        let root_only = uinput_fix(&UinputState {
            group: None,
            ..base.clone()
        });
        assert!(root_only.contains("70-parachute-uinput.rules") && !root_only.contains("modprobe"));
        let relogin = uinput_fix(&UinputState {
            active: false,
            ..base.clone()
        });
        assert!(relogin.contains("Log out and in again") && !relogin.contains("usermod"));
        let join = uinput_fix(&UinputState {
            member: false,
            active: false,
            ..base.clone()
        });
        assert!(join.contains("\nsudo usermod -aG input ann"));
        assert!(uinput_fix(&base).contains("ls -l /dev/uinput"));
    }

    #[test]
    fn the_model_list_reply_is_judged() {
        let body = r#"{"data":[{"id":"gpt-a"},{"id":"gpt-b"}]}"#;
        assert_eq!(judge_models(200, body, "gpt-b", true).0, Status::Ok);
        let gateway = judge_models(200, body, "gpt-z", false);
        assert_eq!((gateway.0, gateway.2), (Status::Ok, None));
        let (s, detail, fix) = judge_models(200, body, "gpt-z", true);
        assert_eq!(s, Status::Warn);
        assert!(detail.contains("gpt-z") && fix.is_some());
        assert_eq!(judge_models(200, "not json", "m", true).0, Status::Ok);
        assert_eq!(judge_models(401, "", "m", true).0, Status::Fail);
        assert_eq!(judge_models(403, "", "m", true).0, Status::Fail);
        assert_eq!(judge_models(404, "", "m", true).0, Status::Warn);
        assert_eq!(judge_models(503, "", "m", true).0, Status::Warn);
    }

    #[test]
    fn urls_are_joined_and_shown_without_secrets() {
        assert_eq!(v1_url("http://h:8317", "models"), "http://h:8317/v1/models");
        assert_eq!(v1_url("http://h:8317/v1/", "models"), "http://h:8317/v1/models");
        assert_eq!(
            host_of("https://user:secret@api.example.com/v1?key=x"),
            "api.example.com"
        );
        assert_eq!(host_of("http://127.0.0.1:8000"), "127.0.0.1:8000");
        assert_eq!(host_of("localhost:9"), "localhost:9");
    }

    #[test]
    fn only_the_exact_flag_on_a_live_line_counts() {
        assert!(flags_file_has_it(
            "--foo\n --force-renderer-accessibility --bar\n"
        ));
        assert!(flags_file_has_it("--force-renderer-accessibility=complete"));
        assert!(!flags_file_has_it("# --force-renderer-accessibility\n"));
        assert!(!flags_file_has_it("--force-renderer-accessibility-off\n"));
        assert_eq!(
            browser_without_flag(&["chromium", "--force-renderer-accessibility-off"]),
            Some("Chromium")
        );
    }

    #[test]
    fn only_the_chosen_speech_services_are_checked() {
        let look = |pairs: &'static [(&'static str, &'static str)]| {
            speech(&move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string()))
        };
        assert_eq!(look(&[]), None);
        assert_eq!(look(&[("PARACHUTE_TTS", "off")]), None);
        // ElevenLabs is chosen for both: a dead local server is no failure.
        let both = look(&[
            ("SPEECH_BASE_URL", "http://127.0.0.1:9"),
            ("ELEVENLABS_API_KEY", "k"),
            ("PARACHUTE_STT", "elevenlabs"),
            ("PARACHUTE_TTS", "elevenlabs"),
        ])
        .unwrap();
        assert!(both.eleven && !both.local && both.problems.is_empty(), "{both:?}");
        // A dictation tool of this computer: no service is asked.
        let tool = look(&[("PARACHUTE_STT_COMMAND", "voxtype")]).unwrap();
        assert_eq!(tool, Speech::default());
        // Chosen, but its address is missing: that is said, not skipped.
        let half = look(&[("PARACHUTE_STT", "local")]).unwrap();
        assert_eq!(half.problems.len(), 1, "{half:?}");
    }

    #[test]
    fn a_speech_server_with_an_error_is_not_ok() {
        assert_eq!(speech_server_line("h", 200).status, Status::Ok);
        assert_eq!(speech_server_line("h", 404).status, Status::Ok);
        assert_eq!(speech_server_line("h", 401).status, Status::Fail);
        assert_eq!(speech_server_line("h", 503).status, Status::Warn);
    }
}
