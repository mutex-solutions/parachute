//! Ask the planner for one segment from a saved view, without a device:
//!
//! ```sh
//! parachute --platform android run -v "..." 2> run.log     # views are in the log
//! cargo run -p parachute-core --example plan -- android "Open Settings and turn on Dark theme." view.txt
//! ```
//!
//! It builds the same prompt as the agent loop (system prompt, app map, target app maps, view),
//! prints the reply, and says whether its program is valid. Nothing is run. Use it to try a
//! prompt or app-map change against a model. The model comes from the `PARACHUTE_*` variables.
//! `PLAN_NOTES` names a file with the platform's notes; `PLAN_HISTORY` a file with the history.
use parachute_core::Program;
use parachute_core::agent::model::{HttpModel, Model, Msg, extract_json};
use parachute_core::agent::{maps, prompt};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [platform, task, view_file] = args.as_slice() else {
        anyhow::bail!("usage: plan <linux|android> <task> <view file>");
    };
    let view = std::fs::read_to_string(view_file)?;
    let file = |var: &str| {
        std::env::var(var)
            .ok()
            .and_then(|p| std::fs::read_to_string(p).ok())
    };
    let mut system = prompt::SYSTEM.to_string();
    if let Some(notes) = file("PLAN_NOTES") {
        system.push('\n');
        system.push_str(&notes);
    }
    // The app id is the second quoted text of the view's first line: window "..." app "...".
    let app = view
        .lines()
        .next()
        .and_then(|l| l.split('"').nth(3))
        .map(String::from);
    let map = app
        .as_deref()
        .and_then(|a| maps::for_app(a, platform))
        .unwrap_or_else(|| "(none)".into());
    let targets: Vec<String> = maps::for_task(task, platform, app.as_deref())
        .iter()
        .map(|(n, m)| format!("- {n}: {m}"))
        .collect();
    let targets = if targets.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nTARGET APP MAPS (apps the task names):\n{}",
            targets.join("\n")
        )
    };
    let user = format!(
        "TASK: {task}\n\nAPP MAP ({}):\n{map}{targets}\n\nHISTORY:\n{}\n\nVIEW:\n{view}",
        app.as_deref().unwrap_or("unknown app"),
        file("PLAN_HISTORY")
            .unwrap_or_else(|| "(none yet)".into())
            .trim_end(),
    );
    let model = HttpModel::from_env(None)?;
    let reply = model.complete(
        &system,
        &[Msg {
            user: true,
            text: user,
        }],
    )?;
    println!("{}", reply.text.trim());
    let verdict = match extract_json(&reply.text) {
        Some(a) if a["program"].is_object() => match Program::parse(&a["program"].to_string()) {
            Ok(p) => format!("valid program, {} steps and the goal", p.steps().len() - 1),
            Err(e) => format!("INVALID program: {e}"),
        },
        Some(_) => "no program (done or fail)".into(),
        None => "not a JSON object".into(),
    };
    eprintln!(
        "{verdict}; {} ms, {} in + {} out tokens, {}",
        reply.ms,
        reply.input_tokens,
        reply.output_tokens,
        model.name()
    );
    Ok(())
}
