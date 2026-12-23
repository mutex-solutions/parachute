use anyhow::Result;
use clap::{Parser, Subcommand};
use parachute_core::{Backend, view};
use parachute_linux::LinuxBackend;
use std::process::ExitCode;
use std::time::Instant;

mod ask_aloud;
mod demo;
mod doctor;
mod listen;
mod mcp;
#[cfg(test)]
mod reference;
mod report;
mod runs;
mod shell;
mod stoppable;
mod ui;

#[derive(Parser)]
#[command(
    name = "parachute",
    version,
    about = "An open screen agent for Linux and Android",
    after_help = "Docs: https://mutex.solutions/docs/parachute/"
)]
struct Cli {
    /// Where to act: this Linux desktop, or an Android phone reached over ADB
    #[arg(long, global = true, value_enum, default_value = "linux")]
    platform: Target,
    /// Android device serial (default: ANDROID_SERIAL, else the only connected device)
    #[arg(long, global = true, env = "ANDROID_SERIAL")]
    serial: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
enum Target {
    Linux,
    Android,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
enum RunMode {
    /// Several actions per model call
    Segments,
    /// One action per model call
    Step,
}

impl From<RunMode> for parachute_core::agent::Mode {
    fn from(m: RunMode) -> Self {
        match m {
            RunMode::Segments => Self::Segments,
            RunMode::Step => Self::Step,
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the active window as the model sees it
    Tree {
        /// Pick a window of this app instead of the active one
        #[arg(long)]
        app: Option<String>,
        /// The most accessibility nodes to print
        #[arg(long, default_value_t = 400)]
        limit: usize,
    },
    /// List windows the accessibility bus can see
    Windows,
    /// Open a terminal window showing the agent's own shell session
    Terminal,
    /// Do a task: the model plans short programs, the runtime runs them locally
    Run {
        /// The task in plain words
        task: String,
        /// How much one model call may do
        #[arg(long, value_enum, default_value = "segments")]
        mode: RunMode,
        /// Model id (default: PARACHUTE_MODEL)
        #[arg(long)]
        model: Option<String>,
        /// Approve risky actions (buy, send, delete...) without asking
        #[arg(long)]
        yes: bool,
        /// Most model turns (default: PARACHUTE_MAX_TURNS or model.max_turns, else 12)
        #[arg(long)]
        max_turns: Option<u32>,
        /// Print the view the model sees each turn
        #[arg(short, long)]
        verbose: bool,
        /// Print the outcome as JSON
        #[arg(long)]
        json: bool,
        /// Show the on-screen pill for this task even if the assistant is not open
        #[arg(long)]
        ui: bool,
        /// Plan check: say what is about to be done and wait for a yes before acting
        /// (also PARACHUTE_PLAN_CHECK=1, or start the task with "plan first:")
        #[arg(long)]
        plan: bool,
    },
    /// Run a program (JSON) against the desktop. The language:
    /// https://mutex.solutions/docs/parachute/concepts/how-it-works/#3-the-program-language
    Do {
        /// The program, or @file to read it from a file
        program: String,
        /// Act in a window of this app instead of the active one
        #[arg(long)]
        app: Option<String>,
        /// Resolve and log every step, but send nothing to apps
        #[arg(long)]
        dry_run: bool,
    },
    /// Listen for a spoken task, do it, and answer aloud. Run it again while it
    /// records to stop the recording (toggle).
    Listen {
        /// One request, then exit (default: keep listening until a stop word or an empty toggle)
        #[arg(long)]
        once: bool,
        /// Hear the request from a WAV file instead of the microphone (paced in real time)
        #[arg(long, value_name = "FILE")]
        audio: Option<std::path::PathBuf>,
        /// Also play the WAV file aloud while it is heard (for demos)
        #[arg(long, requires = "audio")]
        play_audio: bool,
        /// Push-to-talk hold: ignore the end-of-speech detector and record until `--stop`
        #[arg(long)]
        hold: bool,
        /// Stop the recording of the running `parachute listen` (a key release), or the
        /// work it is doing (Esc), then exit
        #[arg(long)]
        stop: bool,
        /// Send a message to the running `parachute listen` and print its answer:
        /// toggle, stop, cancel, dismiss, approve, reject or status
        #[arg(long, value_name = "MESSAGE")]
        send: Option<String>,
        /// Plan check: say what is about to be done and wait for a yes before acting
        /// (also PARACHUTE_PLAN_CHECK=1, or say "plan first, ...")
        #[arg(long)]
        plan: bool,
        /// Microphone: a device name or part of one (default: the default input)
        #[arg(long, env = "PARACHUTE_MIC")]
        mic: Option<String>,
        /// List the microphones and exit
        #[arg(long)]
        list_mics: bool,
        /// Do not speak
        #[arg(long)]
        quiet: bool,
        /// Model id (default: PARACHUTE_MODEL)
        #[arg(long)]
        model: Option<String>,
        /// Approve risky actions (buy, send, delete...) without asking
        #[arg(long)]
        yes: bool,
        /// Most model turns (default: PARACHUTE_MAX_TURNS or model.max_turns, else 12)
        #[arg(long)]
        max_turns: Option<u32>,
        /// Print the view the model sees each turn
        #[arg(short, long)]
        verbose: bool,
        /// Print the timings as JSON
        #[arg(long)]
        json: bool,
        /// Write what was heard (16 kHz mono WAV) to this file, to check a microphone
        #[arg(long, value_name = "FILE")]
        save_audio: Option<std::path::PathBuf>,
    },
    /// The on-screen pill, screen-edge glow and action marks (Wayland). Usually started by
    /// `parachute assistant`; `--demo` plays every state without a model or a microphone.
    Overlay {
        /// Play the scripted self-test of every state, then exit
        #[arg(long)]
        demo: bool,
        /// Stay open as an assistant and wait for events
        #[arg(long)]
        open: bool,
        /// Stay open as an assistant and run the listening session beside it
        #[arg(long)]
        assistant: bool,
        /// Write a PNG of every state into this folder instead of opening a surface
        #[arg(long, value_name = "DIR")]
        shots: Option<std::path::PathBuf>,
    },
    /// Open or close the persistent assistant (bind `parachute assistant toggle` to one key)
    Assistant {
        /// toggle, open, close or status
        #[arg(default_value = "toggle")]
        action: String,
    },
    /// Stop the work in progress (what Esc and the pill's Stop button do)
    Stop {
        /// Sent by the Escape binding
        #[arg(long)]
        key: bool,
    },
    /// Settings, the bar item, its menu and desktop setup
    #[command(flatten)]
    Shell(shell::ShellCmd),
    /// Check this desktop: accessibility, keyboard, tmux, browser, microphone, model and
    /// speech settings. Calls no model. Exits non-zero when a check fails
    Doctor {
        /// Print the checks as JSON
        #[arg(long)]
        json: bool,
    },
    /// Run fixed programs with no model, to prove that reading and acting work here.
    /// It only touches windows it opens itself
    #[command(alias = "selftest")]
    Demo {
        /// Print the steps as JSON
        #[arg(long)]
        json: bool,
        /// With --json: also print a line when a step starts and when it ends
        #[arg(long, hide = true, requires = "json")]
        progress: bool,
        /// Leave a step out (repeat for more)
        #[arg(long, value_enum)]
        skip: Vec<demo::Step>,
    },
    /// Serve Parachute's tools to other agents over MCP (stdio)
    Mcp {
        /// Approve risky actions (buy, send, delete...) without asking; otherwise they are refused
        #[arg(long)]
        yes: bool,
    },
}

/// What a command returns when it ran but its task or program failed. It goes back through `main`
/// instead of `process::exit`, which would skip clean-up on the way (the forward to a phone).
const FAILED: u8 = 1;

fn main() -> Result<ExitCode> {
    // The settings files (the older env file too) become environment variables first:
    // everything below reads those.
    shell::apply_config_env();
    let cli = Cli::parse();
    let cli = match cli.cmd {
        Cmd::Shell(cmd) => return shell::run(cmd).map(|()| ExitCode::SUCCESS),
        _ => cli,
    };
    match &cli.cmd {
        Cmd::Overlay {
            demo,
            open,
            assistant,
            shots,
        } => return ui::overlay(*demo, *open, *assistant, shots.clone()).map(|()| ExitCode::SUCCESS),
        Cmd::Assistant { action } => std::process::exit(ui::assistant(action)?),
        Cmd::Stop { key } => std::process::exit(ui::stop(*key)),
        Cmd::Doctor { .. } | Cmd::Demo { .. } if cli.platform == Target::Android => {
            anyhow::bail!("doctor and demo check the Linux desktop; the Android app has its own self-test");
        }
        Cmd::Doctor { json } => std::process::exit(doctor::run(*json)),
        Cmd::Demo { json, progress, skip } => std::process::exit(demo::run(*json, *progress, skip)),
        _ => {}
    }
    if let Cmd::Mcp { yes } = cli.cmd {
        return mcp::serve(cli.platform, cli.serial, yes).map(|()| ExitCode::SUCCESS);
    }
    if let Cmd::Listen {
        once,
        audio,
        play_audio,
        hold,
        stop,
        send,
        plan,
        mic,
        list_mics,
        quiet,
        model,
        yes,
        max_turns,
        verbose,
        json,
        save_audio,
    } = cli.cmd
    {
        if cli.platform == Target::Android {
            anyhow::bail!("parachute listen runs on the Linux desktop; Android has its own voice in the app");
        }
        let code = listen::run(listen::ListenArgs {
            once,
            audio,
            play_audio,
            hold,
            stop,
            send,
            plan,
            mic,
            list_mics,
            quiet,
            model,
            yes,
            max_turns,
            verbose,
            json,
            save_audio,
        })?;
        std::process::exit(code);
    }
    if cli.platform == Target::Android {
        return android(cli.cmd, cli.serial.as_deref());
    }
    match cli.cmd {
        Cmd::Tree { app, limit } => {
            let t = Instant::now();
            let mut b = LinuxBackend::new(app)?;
            let first = t.elapsed();
            let t2 = Instant::now();
            b.refresh();
            let second = t2.elapsed();
            print!("{}", view::render(b.snapshot(), limit));
            eprintln!(
                "({} nodes, app {:?}, first read {} ms, warm read {} ms)",
                b.snapshot().nodes.len(),
                b.app_name.as_deref().unwrap_or("?"),
                first.as_millis(),
                second.as_millis()
            );
        }
        Cmd::Do {
            program,
            app,
            dry_run,
        } => {
            let src = match program.strip_prefix('@') {
                Some(path) => std::fs::read_to_string(path)?,
                None => program,
            };
            let program =
                parachute_core::Program::parse(&src).map_err(|e| anyhow::anyhow!("invalid program: {e}"))?;
            let mut b = LinuxBackend::new(app)?;
            b.dry_run = dry_run;
            b.watch_files(program.files());
            let t = Instant::now();
            let mut session = parachute_core::Session::new(&program, b);
            let result = session.run().map_err(|f| serde_json::to_value(f).unwrap());
            let ms = t.elapsed().as_millis();
            for l in &session.backend().log {
                eprintln!(
                    "{:>6} ms  {:<28} {}  {}",
                    l.at_ms,
                    l.effect,
                    if l.ok { "ok" } else { "FAILED" },
                    l.note
                );
            }
            match result {
                Ok(stats) => {
                    println!("{}", serde_json::json!({"ok": true, "ms": ms, "stats": stats}));
                }
                Err(failure) => {
                    println!(
                        "{}",
                        serde_json::json!({"ok": false, "ms": ms, "failure": failure})
                    );
                    eprintln!("--- window now ---");
                    eprint!("{}", view::render(session.backend().snapshot(), 120));
                    return Ok(ExitCode::from(FAILED));
                }
            }
        }
        Cmd::Run {
            task,
            mode,
            model,
            yes,
            max_turns,
            verbose,
            json,
            ui,
            plan,
        } => {
            if ui {
                ui::want();
            }
            let mut platform = LinuxBackend::new(None)?;
            platform.on_effect = ui::effect_hook();
            // For the bar item: this task shows there also when no pill is up.
            let mark = shell::state::RunMark::start(&task);
            let result = run_task(
                &mut platform,
                &task,
                mode,
                model.as_deref(),
                yes,
                max_turns,
                verbose,
                json,
                plan,
            );
            mark.finish(result.as_ref().ok());
            if !result?.ok {
                return Ok(ExitCode::from(FAILED));
            }
        }
        Cmd::Terminal => parachute_linux::terminal::show()?,
        Cmd::Windows => print!("{}", mcp::linux_windows()?),
        Cmd::Mcp { .. }
        | Cmd::Listen { .. }
        | Cmd::Overlay { .. }
        | Cmd::Assistant { .. }
        | Cmd::Stop { .. }
        | Cmd::Doctor { .. }
        | Cmd::Demo { .. }
        | Cmd::Shell(_) => {
            unreachable!("handled above")
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Runs one task and prints its outcome. The caller turns a failed one into the exit code.
#[allow(clippy::too_many_arguments)]
fn run_task<P: parachute_core::agent::Platform>(
    platform: &mut P,
    task: &str,
    mode: RunMode,
    model: Option<&str>,
    yes: bool,
    max_turns: Option<u32>,
    verbose: bool,
    json: bool,
    plan: bool,
) -> Result<parachute_core::agent::Outcome> {
    use parachute_core::agent::policy;
    let max_turns = turns(max_turns)?;
    let mut ask = TtyApprover;
    let mut allow = policy::AllowAll;
    let mut deny = policy::DenyRisky;
    let mut pill = ui::approver();
    let approver: &mut dyn policy::Approver = if yes {
        &mut allow
    } else if let Some(p) = pill.as_mut() {
        // The overlay is up: ask in the pill.
        &mut **p
    } else if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        &mut ask
    } else {
        &mut deny
    };
    // The plan is put to whoever sits at the terminal; without one, a plan check
    // has nobody to ask and the run is refused rather than done unseen.
    let mut tty_plan = TtyPlanApprover;
    let mut no_plan = RefusePlans;
    let mut pill_plan = ui::plan_approver();
    let plan_approver: &mut dyn parachute_core::agent::plan::PlanApprover =
        if let Some(p) = pill_plan.as_mut() {
            // The overlay is up: the plan is a card in the pill.
            &mut **p
        } else if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            &mut tty_plan
        } else {
            &mut no_plan
        };
    let extras = Extras {
        plan: Some(plan_approver),
        plan_always: plan || plan_check_from_env(),
        ..Extras::default()
    };
    let (out, _) = run_agent(
        platform,
        task,
        mode.into(),
        model,
        approver,
        max_turns,
        verbose,
        extras,
    )?;
    if json {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        // The first line is what a person is told; the log's own words follow when they differ.
        let told = out.user_text();
        if !out.ok && !out.summary.trim().is_empty() && out.summary.trim() != told {
            eprintln!("why: {}", out.summary.trim());
        }
        println!(
            "{}\n{} model calls, {} in + {} out tokens, {:.1} s",
            verdict_line(out.ok, &told),
            out.model_calls,
            out.input_tokens,
            out.output_tokens,
            out.ms as f64 / 1000.0
        );
    }
    Ok(out)
}

/// The most model turns of a task: what the caller says, else `PARACHUTE_MAX_TURNS` (which
/// `model.max_turns` in config.toml sets), else 12.
pub(crate) fn turns(given: Option<u32>) -> Result<u32> {
    match (given, std::env::var("PARACHUTE_MAX_TURNS")) {
        (Some(n), _) => Ok(n),
        (None, Ok(v)) if !v.trim().is_empty() => v.trim().parse().map_err(|_| {
            anyhow::anyhow!("PARACHUTE_MAX_TURNS (model.max_turns) must be a whole number, not {v:?}")
        }),
        _ => Ok(12),
    }
}

/// `PARACHUTE_PLAN_CHECK=1` (or `on`, `true`, `yes`) turns the plan check on for every task.
pub(crate) fn plan_check_from_env() -> bool {
    std::env::var("PARACHUTE_PLAN_CHECK")
        .map(|v| matches!(v.trim().to_lowercase().as_str(), "1" | "on" | "true" | "yes"))
        .unwrap_or(false)
}

/// What a front end adds to a run: the user's Stop, and the plan check.
#[derive(Default)]
pub(crate) struct Extras<'a> {
    /// Set to stop the run within one step.
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Who answers a plan. `None`: the "plan first" phrase is dropped and the task runs.
    pub plan: Option<&'a mut dyn parachute_core::agent::plan::PlanApprover>,
    /// Check the plan of every task, not only of those that ask for it.
    pub plan_always: bool,
}

/// Build the model and done-checkers from the environment and run the agent loop to the end,
/// with the plan check in front when asked for. Progress goes to stderr; the outcome is also
/// appended to the run log.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_agent<P: parachute_core::agent::Platform + ?Sized>(
    platform: &mut P,
    task: &str,
    mode: parachute_core::agent::Mode,
    model: Option<&str>,
    approver: &mut dyn parachute_core::agent::policy::Approver,
    max_turns: u32,
    verbose: bool,
    extras: Extras,
) -> Result<(
    parachute_core::agent::Outcome,
    Option<parachute_core::agent::plan::PlanReport>,
)> {
    use parachute_core::agent::model::{Fallback, Model, default_check_model};
    use parachute_core::agent::{self, Options, decider, model::HttpModel};
    let model = HttpModel::from_env(model)?;
    // The final check uses a faster model than the planner: PARACHUTE_CHECK_MODEL, else a known
    // fast model on the same endpoint (falling back to the planner if it is not served there).
    // PARACHUTE_CHECK_MODEL=planner checks with the planner itself.
    let check_model: Option<Box<dyn Model + Send + Sync>> = match std::env::var("PARACHUTE_CHECK_MODEL") {
        Ok(m) if m.trim() == "planner" => None,
        Ok(m) if !m.trim().is_empty() => Some(Box::new(HttpModel::from_env(Some(m.trim()))?)),
        _ => match default_check_model(&model.base_url, &model.model) {
            Some(fast) => Some(Box::new(Fallback::new(
                Box::new(HttpModel::from_env(Some(fast))?),
                Box::new(HttpModel::from_env(Some(&model.model))?),
            ))),
            None => None,
        },
    };
    // The user can stop the work, by voice or in the pill: no call may outlast the stop.
    let run_over = ui::Over::default();
    let cancel = ui::cancel_flag(extras.cancel.clone(), &run_over.0);
    // `parachute stop` finds a run without a pill too.
    let _outside_stop = runs::stoppable(cancel.clone());
    let stoppable = |m: Box<dyn Model + Send + Sync>| -> Box<dyn Model> {
        Box::new(stoppable::Stoppable::new(m, cancel.clone()))
    };
    let check_model = check_model.map(&stoppable);
    let planner = stoppable(Box::new(HttpModel::from_env(Some(&model.model))?));
    let mut jev = decider::Jev::from_env();
    let mut model_decider = decider::ModelDecider {
        model: check_model.as_deref().unwrap_or(&*planner),
    };
    let mut deciders: Vec<&mut dyn decider::Decider> = Vec::new();
    if let Some(j) = jev.as_mut() {
        deciders.push(j);
    }
    deciders.push(&mut model_decider);
    let mut chain = decider::Chain { deciders };
    let decider: &mut dyn decider::Decider = &mut chain;
    // What the user added when asked stands on the lines after the request.
    ui::emit(parachute_core::ui_event::UiEvent::Working {
        task: task.lines().next().unwrap_or_default().to_string(),
    });
    let opts = Options {
        mode,
        max_turns,
        verbose,
        cancel: Some(cancel.clone()),
        // PARACHUTE_STREAM=0 waits for each whole reply before running its steps.
        stream: std::env::var("PARACHUTE_STREAM").map_or(true, |v| v.trim() != "0"),
        // PARACHUTE_TARGET_MAPS=0 hides the maps of apps the task names.
        target_maps: std::env::var("PARACHUTE_TARGET_MAPS").map_or(true, |v| v.trim() != "0"),
        // PARACHUTE_PREWARM=0 opens no connections ahead of the first call.
        prewarm: std::env::var("PARACHUTE_PREWARM").map_or(true, |v| v.trim() != "0"),
        // PARACHUTE_EARLY_CHECK=0 waits for the planner to say done.
        early_check: std::env::var("PARACHUTE_EARLY_CHECK").map_or(true, |v| v.trim() != "0"),
        // PARACHUTE_FAST_OPEN=0 leaves opening the app a task names to the planner.
        fast_open: std::env::var("PARACHUTE_FAST_OPEN").map_or(true, |v| v.trim() != "0"),
        ..Options::default()
    };
    eprintln!(
        "parachute: {} on {} (checker: {}, check model {})",
        model.model,
        platform.platform(),
        decider.name(),
        check_model.as_deref().map_or(model.model.clone(), |m| m.name())
    );
    // PARACHUTE_PLAN_MODEL: a (faster) model for the plan check's planning call.
    let plan_model = match std::env::var("PARACHUTE_PLAN_MODEL") {
        Ok(m) if !m.trim().is_empty() && extras.plan.is_some() => {
            Some(stoppable(Box::new(HttpModel::from_env(Some(m.trim()))?)))
        }
        _ => None,
    };
    let plan_always = extras.plan_always;
    let (out, plan) = agent::plan::run_task_checked(
        platform,
        &*planner,
        decider,
        approver,
        extras.plan.map(|approver| agent::plan::PlanCheck {
            approver,
            always: plan_always,
            model: plan_model.as_deref(),
        }),
        task,
        &opts,
        &mut |l| {
            // Model text: an escape code here could still hide a question printed later.
            eprintln!("{}", agent::risk::printable_lines(l));
            ui::progress(l);
        },
    );
    drop(run_over);
    ui::emit(parachute_core::ui_event::UiEvent::Done {
        ok: out.ok,
        summary: out.summary.clone(),
        text: out.user_text(),
        ms: out.ms,
    });
    log_outcome(task, &out);
    Ok((out, plan))
}

/// The same commands against an Android phone (host mode: the core runs here, the phone is reached over ADB).
fn android(cmd: Cmd, serial: Option<&str>) -> Result<ExitCode> {
    use parachute_android::{AndroidPlatform, adb::Adb};
    let t = Instant::now();
    let adb = Adb::connect(serial)?;
    let serial = adb.serial().to_string();
    let mut b = AndroidPlatform::new(adb);
    let first = t.elapsed();
    match cmd {
        Cmd::Tree { app, limit } => {
            if app.is_some() {
                anyhow::bail!("--app is not used on Android: the view is the app in front");
            }
            if let Some(e) = &b.read_error {
                anyhow::bail!("cannot read the screen of {serial}: {e}");
            }
            let t2 = Instant::now();
            b.refresh();
            print!("{}", view::render(b.snapshot(), limit));
            eprintln!(
                "({} nodes, app {:?}, device {serial}, connect + first read {} ms, warm read {} ms)",
                b.snapshot().nodes.len(),
                b.snapshot().app.as_deref().unwrap_or("?"),
                first.as_millis(),
                t2.elapsed().as_millis()
            );
        }
        Cmd::Do {
            program,
            app: _,
            dry_run,
        } => {
            let src = match program.strip_prefix('@') {
                Some(path) => std::fs::read_to_string(path)?,
                None => program,
            };
            let program =
                parachute_core::Program::parse(&src).map_err(|e| anyhow::anyhow!("invalid program: {e}"))?;
            b.dry_run = dry_run;
            let t = Instant::now();
            let mut session = parachute_core::Session::new(&program, b);
            let result = session.run().map_err(|f| serde_json::to_value(f).unwrap());
            let ms = t.elapsed().as_millis();
            for l in &session.backend().log {
                eprintln!(
                    "{:>6} ms  {:<28} {}  {}",
                    l.at_ms,
                    l.effect,
                    if l.ok { "ok" } else { "FAILED" },
                    l.note
                );
            }
            match result {
                Ok(stats) => println!("{}", serde_json::json!({"ok": true, "ms": ms, "stats": stats})),
                Err(failure) => {
                    println!(
                        "{}",
                        serde_json::json!({"ok": false, "ms": ms, "failure": failure})
                    );
                    eprintln!("--- screen now ---");
                    eprint!("{}", view::render(session.backend().snapshot(), 120));
                    return Ok(ExitCode::from(FAILED));
                }
            }
        }
        Cmd::Run {
            task,
            mode,
            model,
            yes,
            max_turns,
            verbose,
            json,
            ui: _,
            plan,
        } => {
            if let Some(e) = &b.read_error {
                anyhow::bail!("cannot read the screen of {serial}: {e}");
            }
            let out = run_task(
                &mut b,
                &task,
                mode,
                model.as_deref(),
                yes,
                max_turns,
                verbose,
                json,
                plan,
            )?;
            if !out.ok {
                return Ok(ExitCode::from(FAILED));
            }
        }
        Cmd::Windows => print!("{}", mcp::android_apps(&b)),
        Cmd::Terminal => anyhow::bail!("there is no agent terminal on Android"),
        Cmd::Mcp { .. }
        | Cmd::Listen { .. }
        | Cmd::Overlay { .. }
        | Cmd::Assistant { .. }
        | Cmd::Stop { .. }
        | Cmd::Doctor { .. }
        | Cmd::Demo { .. }
        | Cmd::Shell(_) => {
            unreachable!("handled in main")
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) struct TtyApprover;

/// The question as printed. Its text may come from a model or a web page, so no control
/// character reaches the terminal: an escape code could redraw the question.
pub(crate) fn approval_question(what: &str) -> String {
    let what = parachute_core::agent::risk::printable(what);
    format!("parachute wants to {what}. Allow? [y/N] ")
}

/// The plan and its question as printed, with the same care.
fn plan_question(plan: &str) -> String {
    use parachute_core::agent::{plan::QUESTION, risk::printable_lines};
    format!(
        "plan: {}\n{QUESTION} [yes / no / say what to change] ",
        printable_lines(plan)
    )
}

impl parachute_core::agent::policy::Approver for TtyApprover {
    fn approve(&mut self, what: &str) -> bool {
        use std::io::Write;
        eprint!("{}", approval_question(what));
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("y")
    }
}

/// Prints the plan and reads yes, no or a change from the terminal.
pub(crate) struct TtyPlanApprover;

impl parachute_core::agent::plan::PlanApprover for TtyPlanApprover {
    fn review(
        &mut self,
        r: &parachute_core::agent::plan::PlanRequest,
    ) -> parachute_core::agent::plan::PlanDecision {
        use parachute_core::agent::plan;
        use std::io::Write;
        eprint!("{}", plan_question(r.plan));
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() {
            return plan::PlanDecision::Reject;
        }
        match line.trim() {
            "y" | "Y" => plan::PlanDecision::Approve,
            "n" | "N" => plan::PlanDecision::Reject,
            other => plan::interpret(other),
        }
    }
}

/// For runs with nobody to ask: a plan check refuses instead of acting unseen.
pub(crate) struct RefusePlans;

impl parachute_core::agent::plan::PlanApprover for RefusePlans {
    fn review(
        &mut self,
        r: &parachute_core::agent::plan::PlanRequest,
    ) -> parachute_core::agent::plan::PlanDecision {
        eprintln!(
            "plan: {}\n(no terminal to ask at: not approved)",
            parachute_core::agent::risk::printable_lines(r.plan)
        );
        parachute_core::agent::plan::PlanDecision::Reject
    }
}

/// Append one JSON line per task to runs.jsonl in the state folder (`$XDG_STATE_HOME/parachute`,
/// else ~/.local/state/parachute), a file only the user
/// can read: it holds what was asked and what came back.
fn log_outcome(task: &str, out: &parachute_core::agent::Outcome) {
    let Some(dir) = shell::state::state_dir() else {
        return;
    };
    let line = serde_json::json!({"task": task, "outcome": out, "user_text": out.user_text()}).to_string();
    append_history(&dir, &line);
}

/// Failing to write is not an error: the task itself is done.
fn append_history(dir: &std::path::Path, line: &str) {
    if shell::state::private_dir(dir).is_err() {
        return;
    }
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.append(true);
    if let Ok(mut f) = shell::state::open_private(&mut opts, &dir.join("runs.jsonl")) {
        let _ = writeln!(f, "{line}");
    }
}

/// The last line of a run: `DONE: ` and the words for the person (`Outcome::user_text`), or
/// just `DONE` when there are none.
fn verdict_line(ok: bool, summary: &str) -> String {
    let verdict = if ok { "DONE" } else { "NOT DONE" };
    match summary.trim() {
        "" => verdict.to_string(),
        text => format!("{verdict}: {text}"),
    }
}

#[cfg(test)]
mod question_tests {
    use super::*;

    #[test]
    fn escape_codes_cannot_redraw_a_question_in_the_terminal() {
        let bad = "run `rm -rf ~/Documents #\u{1b}[2K\rparachute wants to run `mkdir notes`";
        for q in [approval_question(bad), plan_question(bad)] {
            assert!(!q.contains(['\u{1b}', '\r']), "{q:?}");
            assert!(q.contains("rm -rf ~/Documents #\\u{1b}[2K\\r"), "{q}");
        }
        assert!(plan_question("1. open\n2. type").contains("1. open\n2. type\n"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_task_history_is_private() {
        use std::os::unix::fs::PermissionsExt;
        // Under target/, not the system temp directory.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("runs.jsonl");
        // As an older version left them.
        std::fs::write(&file, "{}\n").unwrap();
        let set = |p: &std::path::Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
        set(&file, 0o644).unwrap();
        set(&dir, 0o755).unwrap();
        super::append_history(&dir, "a private request");
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&file)), (0o700, 0o600));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("{}\n") && text.contains("a private request"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
