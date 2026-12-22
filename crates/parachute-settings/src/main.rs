//! `parachute-settings`: Parachute's Settings window.
//!
//! GTK4 + libadwaita, coloured with the current Omarchy theme. It edits the same
//! `config.toml` and `secrets.toml` as `parachute config set`, saves on every change and
//! picks up edits made elsewhere.
//!
//! Options: `--page ID` opens a page (setup, model, checker, assistant, voice, turn, keys, look,
//! launch, advanced, selftest, about); `--self-test` opens the Self-test page and runs it at
//! once; `--print-css` prints the generated stylesheet.

#![cfg_attr(not(feature = "gui"), allow(dead_code))]

mod copy;
mod css;
mod form;
mod probe;
mod report;
mod setup;
#[cfg(feature = "gui")]
mod ui;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "parachute-settings [--page ID] [--self-test] [--print-css]\nPages: {}",
            form::pages().iter().map(|p| p.id).collect::<Vec<_>>().join(", ")
        );
        return std::process::ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--print-css") {
        let cfg = parachute_config::Config::load().ok();
        let follow = cfg.as_ref().is_none_or(|c| c.get_bool("look.follow_theme"));
        let theme = parachute_config::Theme::current(follow);
        print!("{}", css::css(&theme, css::Shape { rounding: 0 }, false));
        return std::process::ExitCode::SUCCESS;
    }
    let page = args
        .iter()
        .position(|a| a == "--page")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let self_test = args.iter().any(|a| a == "--self-test");
    run(if self_test { Some("selftest".into()) } else { page }, self_test)
}

#[cfg(feature = "gui")]
fn run(page: Option<String>, self_test: bool) -> std::process::ExitCode {
    ui::run(page, self_test)
}

#[cfg(not(feature = "gui"))]
fn run(_page: Option<String>, _self_test: bool) -> std::process::ExitCode {
    // Keep the GTK-free modules "used" in this build.
    let _ = (form::pages().len(), probe::plan_from(|_| None).is_ok());
    eprintln!(
        "parachute-settings was built without the gui feature.\n\
         Build it with: cargo build --release -p parachute-settings --features gui\n\
         (needs the GTK4 and libadwaita development files)."
    );
    std::process::ExitCode::from(2)
}
