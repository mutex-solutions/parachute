//! Parachute as a desktop app: the settings files, the bar item, its menu, the Settings
//! window and the commands that put all of it into Omarchy.

use anyhow::{Result, bail};
use clap::Subcommand;

pub mod bar;
pub mod check;
pub mod config_cmd;
mod jsonc;
pub mod menu;
pub mod setup;
pub mod state;

#[derive(Subcommand)]
pub enum ShellCmd {
    /// Read and change the settings (~/.config/parachute/config.toml and secrets.toml)
    Config {
        #[command(subcommand)]
        cmd: config_cmd::ConfigCmd,
    },
    /// Open the Settings window
    Settings {
        /// The page to show: model, checker, voice, turn, keys, look, launch, advanced,
        /// selftest or about
        #[arg(long)]
        page: Option<String>,
    },
    /// The top-bar item: print Parachute's state as Waybar JSON
    Bar {
        /// Stay and print a line on every change (Waybar: "exec" without "interval")
        #[arg(long, alias = "waybar")]
        watch: bool,
        #[arg(long, value_enum, default_value = "waybar")]
        format: bar::Format,
    },
    /// The bar item's menu (Talk, Stop, Settings, Self-test, Help, Quit), or one of its actions
    Menu {
        #[arg(value_enum)]
        action: Option<menu::Action>,
    },
    /// Set Parachute up. Alone, it opens the Setup page of the Settings window (or, without a
    /// display, prints these subcommands); the subcommands put the bar item and key bindings in
    Setup {
        #[command(subcommand)]
        cmd: Option<setup::SetupCmd>,
    },
    /// Read or set the state the bar item shows
    #[command(hide = true)]
    State {
        #[command(subcommand)]
        cmd: StateCmd,
    },
}

#[derive(Subcommand)]
pub enum StateCmd {
    /// Print the state word
    Get,
    /// Write the state file (a script or a test can drive the bar item with this)
    Set {
        #[arg(value_enum)]
        state: state::State,
        #[arg(default_value = "")]
        detail: String,
        /// Tie the state to this process: when it is gone, the state reads as idle
        #[arg(long)]
        pid: Option<u32>,
    },
}

/// Run one of the desktop commands.
pub fn run(cmd: ShellCmd) -> Result<()> {
    match cmd {
        ShellCmd::Config { cmd } => config_cmd::run(cmd),
        ShellCmd::Settings { page } => settings(page.as_deref()),
        ShellCmd::Bar { watch, format } => bar::run(watch, format),
        ShellCmd::Menu { action } => menu::run(action),
        ShellCmd::Setup { cmd: Some(cmd) } => setup::run(cmd),
        ShellCmd::Setup { cmd: None } => {
            let display = ["WAYLAND_DISPLAY", "DISPLAY"]
                .iter()
                .any(|v| std::env::var_os(v).is_some_and(|x| !x.is_empty()));
            if display {
                settings(Some("setup"))
            } else {
                use clap::CommandFactory;
                let mut top = crate::Cli::command();
                let sub = top
                    .find_subcommand_mut("setup")
                    .map(|c| c.render_help().to_string())
                    .unwrap_or_default();
                println!(
                    "No display here, so the Setup page cannot open. Run `parachute config` to set up from a terminal.\n\n{sub}"
                );
                Ok(())
            }
        }
        ShellCmd::State { cmd } => {
            match cmd {
                StateCmd::Get => println!("{}", state::current().state.name()),
                StateCmd::Set { state, detail, pid } => {
                    let open = false;
                    state::write(&state::Status { state, detail, open }, pid)?;
                }
            }
            Ok(())
        }
    }
}

/// Start the Settings window: the `parachute-settings` program next to this one, else on PATH.
pub fn settings(page: Option<&str>) -> Result<()> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("parachute-settings")))
        .filter(|p| p.is_file());
    let bin = beside.unwrap_or_else(|| "parachute-settings".into());
    let page = page.into_iter().flat_map(|p| ["--page", p]);
    // In place of this process, so its exit code is the window's own.
    use std::os::unix::process::CommandExt;
    let e = std::process::Command::new(&bin).args(page).exec();
    bail!(
        "cannot start the Settings window ({}: {e}). It is the `parachute-settings` program; \
         until it is installed, use `parachute config show` and `parachute config set`.",
        bin.display()
    )
}

/// Make the settings files count: for every setting they hold, set its environment variable
/// unless the environment already has it. Call once, first thing in `main`, before any
/// thread exists. A broken file is reported and skipped, never fatal.
pub fn apply_config_env() {
    let config = match parachute_config::Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("parachute: settings ignored: {e:#}");
            return;
        }
    };
    // What a parent `parachute` took from the files is read afresh: they may have changed
    // since (the Settings window starts `doctor` after an edit).
    for name in parachute_config::store::from_files() {
        unset_env(&name);
    }
    let mut set = Vec::new();
    let is_set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    for (name, value) in config.env_pairs() {
        // `set_var` panics on these, and prints the value.
        if value.contains('\0') {
            eprintln!("parachute: {name} ignored: its value in the settings files has a NUL character in it");
            continue;
        }
        if !is_set(&name) {
            set_env(&name, &value);
            set.push(parachute_config::store::note(&name, &value));
        }
    }
    // Nothing chosen for speech: use the dictation tool and the voice this computer has.
    for (name, value) in
        parachute_config::speech::defaults(&parachute_config::speech::Places::from_env(), &is_set)
    {
        set_env(&name, &value);
        set.push(parachute_config::store::note(&name, &value));
    }
    set_env(parachute_config::store::FROM_FILES_VAR, &set.join(","));
}

/// See [`set_env`].
#[allow(unsafe_code)]
fn unset_env(name: &str) {
    // SAFETY: as in `set_env`.
    unsafe { std::env::remove_var(name) }
}

/// Where Parachute changes its own environment.
#[allow(unsafe_code)]
fn set_env(name: &str, value: &str) {
    // SAFETY: called only from `apply_config_env`, which `main` runs before it starts any
    // thread, so nothing else can be reading or writing the environment.
    unsafe { std::env::set_var(name, value) }
}
