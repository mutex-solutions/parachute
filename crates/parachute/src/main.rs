use anyhow::Result;
use clap::{Parser, Subcommand};
use parachute_core::{Backend, view};
use parachute_linux::LinuxBackend;
use std::time::Instant;

#[derive(Parser)]
#[command(name = "parachute", version, about = "An open screen agent for Linux and Android")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the active window as the model sees it
    Tree {
        /// Pick a window of this app instead of the active one
        #[arg(long)]
        app: Option<String>,
        #[arg(long, default_value_t = 400)]
        limit: usize,
    },
    /// List windows the accessibility bus can see
    Windows,
    /// Open a terminal window showing the agent's own shell session
    Terminal,
    /// Do a task: the model plans short programs, the runtime runs them locally
    Run {
        task: String,
        /// segments (default) or step
        #[arg(long, default_value = "segments")]
        mode: String,
        /// Model id (default: PARACHUTE_MODEL)
        #[arg(long)]
        model: Option<String>,
        /// Approve risky actions (buy, send, delete...) without asking
        #[arg(long)]
        yes: bool,
        #[arg(long, default_value_t = 12)]
        max_turns: u32,
        /// Print the view the model sees each turn
        #[arg(short, long)]
        verbose: bool,
        /// Print the outcome as JSON
        #[arg(long)]
        json: bool,
    },
    /// Run a program (JSON, see SPEC.md) against the desktop
    Do {
        /// The program, or @file to read it from a file
        program: String,
        #[arg(long)]
        app: Option<String>,
        /// Resolve and log every step, but send nothing to apps
        #[arg(long)]
        dry_run: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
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
        Cmd::Do { program, app, dry_run } => {
            let src = match program.strip_prefix('@') {
                Some(path) => std::fs::read_to_string(path)?,
                None => program,
            };
            let program = parachute_core::Program::parse(&src).map_err(|e| anyhow::anyhow!("invalid program: {e}"))?;
            let mut b = LinuxBackend::new(app)?;
            b.dry_run = dry_run;
            b.watch_files(program.files());
            let t = Instant::now();
            let mut session = parachute_core::Session::new(&program, b);
            let result = session.run().map(|s| s).map_err(|f| serde_json::to_value(f).unwrap());
            let ms = t.elapsed().as_millis();
            for l in &session.backend().log {
                eprintln!("{:>6} ms  {:<28} {}  {}", l.at_ms, l.effect, if l.ok { "ok" } else { "FAILED" }, l.note);
            }
            match result {
                Ok(stats) => {
                    println!("{}", serde_json::json!({"ok": true, "ms": ms, "stats": stats}));
                }
                Err(failure) => {
                    println!("{}", serde_json::json!({"ok": false, "ms": ms, "failure": failure}));
                    eprintln!("--- window now ---");
                    eprint!("{}", view::render(session.backend().snapshot(), 120));
                    std::process::exit(1);
                }
            }
        }
        Cmd::Run { task, mode, model, yes, max_turns, verbose, json } => {
            use parachute_core::agent::{self, Options, Mode, decider, model::HttpModel, policy};
            let model = HttpModel::from_env(model.as_deref())?;
            let mut platform = LinuxBackend::new(None)?;
            let mut jev = decider::Jev::from_env();
            let mut model_decider = decider::ModelDecider { model: &model };
            let mut deciders: Vec<&mut dyn decider::Decider> = Vec::new();
            if let Some(j) = jev.as_mut() {
                deciders.push(j);
            }
            deciders.push(&mut model_decider);
            let mut chain = decider::Chain { deciders };
            let decider: &mut dyn decider::Decider = &mut chain;
            let mut ask = TtyApprover;
            let mut allow = policy::AllowAll;
            let mut deny = policy::DenyRisky;
            let approver: &mut dyn policy::Approver = if yes {
                &mut allow
            } else if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                &mut ask
            } else {
                &mut deny
            };
            let opts = Options {
                mode: if mode == "step" { Mode::Step } else { Mode::Segments },
                max_turns,
                verbose,
                ..Options::default()
            };
            eprintln!("parachute: {} on {} (checker: {})", model.model, "linux", decider.name());
            let out = agent::run_task(&mut platform, &model, decider, approver, &task, &opts, &mut |l| eprintln!("{l}"));
            log_outcome(&task, &out);
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "{} {}\n{} model calls, {} in + {} out tokens, {:.1} s",
                    if out.ok { "DONE:" } else { "NOT DONE:" },
                    out.summary,
                    out.model_calls,
                    out.input_tokens,
                    out.output_tokens,
                    out.ms as f64 / 1000.0
                );
            }
            if !out.ok {
                std::process::exit(1);
            }
        }
        Cmd::Terminal => parachute_linux::terminal::show()?,
        Cmd::Windows => {
            let b = LinuxBackend::new(None)?;
            for (app, title, states) in b.windows()? {
                let active = if states.contains("active") { " [active]" } else { "" };
                println!("{app:<28} {title:?}{active}");
            }
        }
    }
    Ok(())
}

struct TtyApprover;

impl parachute_core::agent::policy::Approver for TtyApprover {
    fn approve(&mut self, what: &str) -> bool {
        use std::io::Write;
        eprint!("parachute wants to {what}. Allow? [y/N] ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("y")
    }
}

/// Append one JSON line per task to ~/.local/state/parachute/runs.jsonl.
fn log_outcome(task: &str, out: &parachute_core::agent::Outcome) {
    let Some(home) = std::env::var_os("HOME") else { return };
    let dir = std::path::PathBuf::from(home).join(".local/state/parachute");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let line = serde_json::json!({"task": task, "outcome": out}).to_string();
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("runs.jsonl")) {
        let _ = writeln!(f, "{line}");
    }
}
