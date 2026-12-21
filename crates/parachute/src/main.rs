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
