//! `parachute mcp`: Parachute's tools for other agents, served over MCP on stdio.
//!
//! Platform work is blocking, and `LinuxBackend` runs its own tokio runtime, so every
//! tool call runs on a fresh std thread outside the server's runtime. One call runs at
//! a time: two agents must not drive the same screen at once.
use crate::Target;
use anyhow::{Result, bail};
use parachute_android::{AndroidPlatform, adb::Adb};
use parachute_core::agent::{Platform, policy};
use parachute_core::{Program, Session, view};
use parachute_linux::LinuxBackend;
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::Arc;

/// Run the server on stdin/stdout until the client hangs up.
pub fn serve(platform: Target, serial: Option<String>, yes: bool) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async {
        eprintln!(
            "parachute mcp: serving on stdio ({platform:?}, risky actions {})",
            if yes { "allowed" } else { "refused" }
        );
        let service = Server::new(platform, serial, yes)
            .serve(rmcp::transport::stdio())
            .await?;
        service.waiting().await?;
        Ok(())
    })
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PlatformArg {
    Linux,
    Android,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ObserveArgs {
    /// "linux" (this desktop) or "android" (a phone over ADB). Default: the server's --platform.
    pub platform: Option<PlatformArg>,
    /// Read a window of this app instead of the active one (Linux only).
    pub app: Option<String>,
    /// Maximum number of nodes to render (default 400).
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunProgramArgs {
    /// A program in Parachute's JSON program language, as a JSON string or object.
    pub program: serde_json::Value,
    /// "linux" or "android". Default: the server's --platform.
    pub platform: Option<PlatformArg>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunTaskArgs {
    /// The task in plain words, e.g. "Open the Files app and go to Downloads".
    pub task: String,
    /// Maximum model turns (default 12).
    pub max_turns: Option<u32>,
    /// "linux" or "android". Default: the server's --platform.
    pub platform: Option<PlatformArg>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct WindowsArgs {
    /// "linux" or "android". Default: the server's --platform.
    pub platform: Option<PlatformArg>,
}

#[derive(Clone)]
pub struct Server {
    platform: Target,
    serial: Option<String>,
    yes: bool,
    busy: Arc<tokio::sync::Mutex<()>>,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl Server {
    pub fn new(platform: Target, serial: Option<String>, yes: bool) -> Self {
        Self {
            platform,
            serial,
            yes,
            busy: Arc::default(),
            tool_router: Self::tool_router(),
        }
    }

    /// Read the screen: the active window (or one app's window) as Parachute's model sees it,
    /// with node ids, followed by the other open windows.
    #[tool]
    async fn observe(&self, Parameters(a): Parameters<ObserveArgs>) -> CallToolResult {
        let (target, serial) = self.target(a.platform);
        let limit = a.limit.unwrap_or(400);
        self.blocking(move || observe(target, serial.as_deref(), a.app, limit))
            .await
    }

    /// List the open windows (Linux) or the launchable apps (Android).
    #[tool]
    async fn windows(&self, Parameters(a): Parameters<WindowsArgs>) -> CallToolResult {
        let (target, serial) = self.target(a.platform);
        self.blocking(move || match target {
            Target::Linux => linux_windows().map(Report::from),
            Target::Android => Ok(android_apps(&android(serial.as_deref())?).into()),
        })
        .await
    }

    /// Run a program in Parachute's JSON program language (the same as `parachute do`).
    /// Every step is checked against a fresh read of the screen. Returns an ok or failure
    /// report with the effects delivered. Risky steps (buy, send, delete...) are refused
    /// unless the server was started with --yes.
    #[tool]
    async fn run_program(&self, Parameters(a): Parameters<RunProgramArgs>) -> CallToolResult {
        let (target, serial) = self.target(a.platform);
        let yes = self.yes;
        let src = match a.program {
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        };
        self.blocking(move || {
            let program = Program::parse(&src).map_err(|e| anyhow::anyhow!("invalid program: {e}"))?;
            match target {
                Target::Linux => run_program(&mut LinuxBackend::new(None)?, &program, yes),
                Target::Android => run_program(&mut android(serial.as_deref())?, &program, yes),
            }
        })
        .await
    }

    /// Do a task end to end with Parachute's own agent loop (the same as `parachute run --json`),
    /// using the model set by PARACHUTE_* environment variables. Risky actions are refused
    /// unless the server was started with --yes.
    #[tool]
    async fn run_task(&self, Parameters(a): Parameters<RunTaskArgs>) -> CallToolResult {
        let (target, serial) = self.target(a.platform);
        let yes = self.yes;
        let max_turns = a.max_turns.unwrap_or(12);
        self.blocking(move || match target {
            Target::Linux => run_task(&mut LinuxBackend::new(None)?, &a.task, max_turns, yes),
            Target::Android => run_task(&mut android(serial.as_deref())?, &a.task, max_turns, yes),
        })
        .await
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(rmcp::model::Implementation::new(
                "parachute",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Parachute drives desktop (Linux AT-SPI) and Android apps through their accessibility \
                 tree. Call observe to read the screen, run_program to run a short checked program, \
                 run_task to hand a whole task to Parachute's own agent, windows to list windows.",
            )
    }
}

impl Server {
    fn target(&self, over: Option<PlatformArg>) -> (Target, Option<String>) {
        let t = match over {
            Some(PlatformArg::Linux) => Target::Linux,
            Some(PlatformArg::Android) => Target::Android,
            None => self.platform,
        };
        (t, self.serial.clone())
    }

    /// Run blocking platform work on its own thread, one call at a time.
    async fn blocking<F>(&self, work: F) -> CallToolResult
    where
        F: FnOnce() -> Result<Report> + Send + 'static,
    {
        let _turn = self.busy.lock().await;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("parachute-tool".into())
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
                let _ = tx.send(r);
            });
        let result = match spawned {
            Err(e) => Err(format!("cannot start a worker thread: {e}")),
            Ok(_) => match rx.await {
                Ok(Ok(Ok(report))) => Ok(report),
                Ok(Ok(Err(e))) => Err(format!("{e:#}")),
                Ok(Err(_)) | Err(_) => Err("the tool crashed (see the server's stderr)".into()),
            },
        };
        match result {
            Ok(Report { text, ok: true }) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Ok(Report { text, ok: false }) => CallToolResult::error(vec![ContentBlock::text(text)]),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
        }
    }
}

/// A tool's text and whether it succeeded.
struct Report {
    text: String,
    ok: bool,
}

impl From<String> for Report {
    fn from(text: String) -> Self {
        Self { text, ok: true }
    }
}

fn android(serial: Option<&str>) -> Result<AndroidPlatform<Adb>> {
    let b = AndroidPlatform::new(Adb::connect(serial)?);
    if let Some(e) = &b.read_error {
        bail!("cannot read the phone's screen: {e}");
    }
    Ok(b)
}

fn observe(target: Target, serial: Option<&str>, app: Option<String>, limit: usize) -> Result<Report> {
    match target {
        Target::Linux => Ok(observe_on(&mut LinuxBackend::new(app)?, limit).into()),
        Target::Android => {
            if app.is_some() {
                bail!("app is not used on Android: the view is the app in front");
            }
            Ok(observe_on(&mut android(serial)?, limit).into())
        }
    }
}

/// The view, as `parachute tree` prints it, then the other windows.
fn observe_on<P: Platform + ?Sized>(p: &mut P, limit: usize) -> String {
    p.refresh();
    let mut text = view::render(p.snapshot(), limit);
    let others = p.other_windows();
    if !others.trim().is_empty() {
        text.push_str("\nOTHER WINDOWS:\n");
        text.push_str(&others);
    }
    text
}

/// One line per window the accessibility bus can see.
pub(crate) fn linux_windows() -> Result<String> {
    let b = LinuxBackend::new(None)?;
    let mut out = String::new();
    for (app, title, states) in b.windows()? {
        let active = if states.contains("active") {
            " [active]"
        } else {
            ""
        };
        out.push_str(&format!("{app:<28} {title:?}{active}\n"));
    }
    Ok(out)
}

/// A phone shows one app at a time, so list what can be opened instead.
pub(crate) fn android_apps<T: parachute_android::Transport>(b: &AndroidPlatform<T>) -> String {
    b.apps()
        .iter()
        .map(|(package, label)| format!("{package:<48} {label:?}\n"))
        .collect()
}

/// Run a program behind the risk policy, as `parachute do` does, and report what happened.
fn run_program<P: Platform + ?Sized>(p: &mut P, program: &Program, yes: bool) -> Result<Report> {
    p.watch_files(program.files());
    let mut allow = policy::AllowAll;
    let mut deny = policy::DenyRisky;
    let approver: &mut dyn policy::Approver = if yes { &mut allow } else { &mut deny };
    let guarded = policy::Guarded {
        inner: p,
        approver,
        refused: Vec::new(),
        cancel: None,
    };
    let t = std::time::Instant::now();
    let mut session = Session::new(program, guarded);
    let result = session.run().map_err(|f| serde_json::to_value(f).unwrap());
    let ms = t.elapsed().as_millis();
    let guarded = session.into_backend();
    let refused = guarded.refused;
    let p = guarded.inner;
    let ok = result.is_ok();
    let mut text = match &result {
        Ok(stats) => serde_json::json!({"ok": true, "ms": ms, "stats": stats}).to_string(),
        Err(failure) => serde_json::json!({"ok": false, "ms": ms, "failure": failure}).to_string(),
    };
    text.push('\n');
    if !refused.is_empty() {
        text.push_str(
            "REFUSED (risky; the MCP server was started without --yes, so ask the user to do this \
             step or to restart the server with `parachute mcp --yes`):\n",
        );
        for r in &refused {
            text.push_str(&format!("- {r}\n"));
        }
    }
    let log = p.drain_log();
    if !log.is_empty() {
        text.push_str("EFFECTS:\n");
        for l in log {
            text.push_str(&format!("- {l}\n"));
        }
    }
    if !ok {
        p.refresh();
        text.push_str("WINDOW NOW:\n");
        text.push_str(&view::render(p.snapshot(), 120));
    }
    Ok(Report { text, ok })
}

/// Run Parachute's agent loop and report the outcome as JSON, as `parachute run --json` does.
fn run_task<P: Platform + ?Sized>(p: &mut P, task: &str, max_turns: u32, yes: bool) -> Result<Report> {
    let mut allow = policy::AllowAll;
    let mut deny = policy::DenyRisky;
    let approver: &mut dyn policy::Approver = if yes { &mut allow } else { &mut deny };
    let (out, _) = crate::run_agent(
        p,
        task,
        "segments",
        None,
        approver,
        max_turns,
        false,
        crate::Extras::default(),
    )?;
    let mut text = serde_json::to_string_pretty(&out)?;
    if !yes {
        text.push_str(
            "\n(Risky actions such as buy, send or delete are refused: the MCP server was started \
             without --yes.)",
        );
    }
    Ok(Report { text, ok: out.ok })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::ClientConfig;

    #[derive(Clone, Default)]
    struct Client;
    impl rmcp::ClientHandler for Client {
        fn get_info(&self) -> ClientConfig {
            ClientConfig::default()
        }
    }

    #[tokio::test]
    async fn lists_the_four_tools() -> Result<()> {
        let (server_io, client_io) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(async move {
            let s = Server::new(Target::Linux, None, false).serve(server_io).await?;
            s.waiting().await?;
            anyhow::Ok(())
        });
        let client = Client.serve(client_io).await?;
        let info = client.peer_info().expect("server info after initialize");
        assert_eq!(info.server_info.as_ref().unwrap().name, "parachute");
        let mut names: Vec<String> = client
            .list_all_tools()
            .await?
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        names.sort();
        assert_eq!(names, ["observe", "run_program", "run_task", "windows"]);
        let tools = client.list_all_tools().await?;
        let run_task = tools.iter().find(|t| t.name == "run_task").unwrap();
        let schema = serde_json::to_value(&run_task.input_schema)?;
        assert_eq!(schema["required"], serde_json::json!(["task"]));
        client.cancel().await?;
        let _ = server.await;
        Ok(())
    }

    /// The core's mock screen, dressed up as a platform.
    struct Fake(parachute_core::mock::Mock);
    impl parachute_core::Backend for Fake {
        fn now(&self) -> u64 {
            self.0.now()
        }
        fn snapshot(&self) -> &parachute_core::Ui {
            self.0.snapshot()
        }
        fn advance(&mut self, until: u64) {
            self.0.advance(until)
        }
        fn dispatch(&mut self, e: parachute_core::Effect) -> Result<(), parachute_core::DispatchError> {
            self.0.dispatch(e)
        }
    }
    impl Platform for Fake {
        fn platform(&self) -> &'static str {
            "fake"
        }
        fn other_windows(&mut self) -> String {
            String::new()
        }
        fn watch_files(&mut self, _: Vec<String>) {}
        fn drain_log(&mut self) -> Vec<String> {
            Vec::new()
        }
    }

    fn shop() -> Fake {
        let ui = parachute_core::Ui {
            window: Some("Shop".into()),
            nodes: vec![parachute_core::Node::new(1, "button", "Buy It Now")],
            ..Default::default()
        };
        Fake(parachute_core::mock::Mock::new(ui, vec![]))
    }

    const BUY: &str = r#"{"version":1,"steps":[{"act":{"window":"Shop","target":{"name":"Buy It Now"},"action":"click"}}],"goal":{"window":"Shop"}}"#;

    #[test]
    fn run_program_refuses_risky_steps_without_yes() {
        let program = Program::parse(BUY).unwrap();
        let mut p = shop();
        let r = run_program(&mut p, &program, false).unwrap();
        assert!(!r.ok, "{}", r.text);
        assert!(r.text.contains("REFUSED"), "{}", r.text);
        assert!(r.text.contains("Buy It Now"), "{}", r.text);
        assert!(p.0.log.is_empty(), "nothing may reach the app");
    }

    #[test]
    fn run_program_lets_risky_steps_through_with_yes() {
        let program = Program::parse(BUY).unwrap();
        let mut p = shop();
        let r = run_program(&mut p, &program, true).unwrap();
        assert!(!r.text.contains("REFUSED"), "{}", r.text);
        assert_eq!(p.0.log.len(), 1, "{}", r.text);
    }
}
