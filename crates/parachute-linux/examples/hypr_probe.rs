//! Exercise the Hyprland client on a live session.
//!   hypr_probe                    provider, clients, monitors
//!   hypr_probe focus <class>      focus the first window of that class (typed Focus)
//!   hypr_probe batch <class>      focus it twice in one [[BATCH]] request
//!   hypr_probe events <secs>      print window events for a while
//!   hypr_probe open <app>         launch::open (the app-launch route the agent uses)
//!   hypr_probe exec <cmd...>      typed Exec dispatch of a command line
//!   hypr_probe close <0xaddr>     close a window you opened for a test
//!   hypr_probe term               terminal context of every terminal window
use parachute_linux::hypr::{self, Events};
use parachute_linux::hypr_lua::Dispatch;
use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let find = |class: &str| {
        hypr::clients()
            .into_iter()
            .find(|w| w.class.eq_ignore_ascii_case(class))
            .ok_or_else(|| anyhow::anyhow!("no {class} window"))
    };
    match args.first().map(String::as_str) {
        None => {
            println!("socket {:?}", hypr::socket());
            println!("provider {:?}", hypr::provider());
            for w in hypr::clients() {
                println!(
                    "{} {:?} {:?} pid={} ws={:?} at={:?} size={:?} xwayland={} stable={:?} focus#={:?}",
                    w.address,
                    w.class,
                    w.title,
                    w.pid,
                    w.workspace,
                    w.at,
                    w.size,
                    w.xwayland,
                    w.stable_id,
                    w.focus_history_id
                );
            }
            let mons = hypr::monitors();
            println!(
                "monitors {mons:?} layout {:?}",
                hypr::CaptureLayout::from_monitors(&mons)
            );
        }
        Some("focus") => {
            let w = find(&args[1])?;
            let t = Instant::now();
            hypr::dispatch(&Dispatch::Focus(w.selector()))?;
            println!(
                "focused {} in {:?}; active now {:?}",
                w.title,
                t.elapsed(),
                hypr::active_window().map(|w| w.title)
            );
        }
        Some("batch") => {
            let w = find(&args[1])?;
            let out = hypr::batch(&[Dispatch::Focus(w.selector()), Dispatch::Focus(w.selector())])?;
            println!("{out:?} all_ok={}", out.all_ok());
        }
        Some("events") => {
            let ev = Events::open().ok_or_else(|| anyhow::anyhow!("no event socket"))?;
            let end = Instant::now() + Duration::from_secs(args[1].parse()?);
            while Instant::now() < end {
                if ev.wait(Duration::from_millis(200)) {
                    println!("event at {:?}", Instant::now());
                }
            }
        }
        Some("open") => println!("{}", parachute_linux::launch::open(&args[1])?.note),
        Some("exec") => hypr::dispatch(&Dispatch::Exec {
            cmd: args[1..].join(" "),
            rule: None,
        })?,
        Some("close") => hypr::dispatch(&Dispatch::Close(format!("address:{}", args[1])))?,
        Some("term") => {
            let t = Instant::now();
            let clients = hypr::clients();
            let ctx = parachute_linux::term_context::terminal_contexts(&clients);
            for w in &clients {
                if let Some(c) = ctx.get(&w.address) {
                    println!(
                        "{} {:?}: {} ({})",
                        w.address,
                        w.title,
                        parachute_linux::term_context::summary(c),
                        c.confidence
                    );
                }
            }
            println!("in {:?}", t.elapsed());
        }
        Some(other) => anyhow::bail!("unknown {other}"),
    }
    Ok(())
}
