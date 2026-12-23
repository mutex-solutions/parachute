//! Regression tests for the Linux backend against a scripted desktop (see `fake`). Each names
//! the finding it came from: `hunt-linux-fable` / `hunt-linux-astra` and the `cross-linux-*`
//! checks of them.
mod fake;

use fake::{ACTIVE, Act, Desktop, EDITABLE, desktop, window};
use parachute_core::agent::Platform;
use parachute_core::{Backend, Program, Session};
use parachute_linux::LinuxBackend;
use serde_json::{Value, json};
use std::time::Duration;

/// Not a test of its own: the process in which the other tests run the backend.
#[test]
fn driver() {
    let Ok(program) = std::env::var("FAKE_PROGRAM") else {
        return;
    };
    let var = |n: &str| std::env::var(n).ok();
    let mut b = match LinuxBackend::new(var("FAKE_APP")) {
        Ok(b) => b,
        Err(e) => {
            println!("REPORT {}", json!({"ok": false, "error": format!("{e:#}")}));
            return;
        }
    };
    // The user presses stop when this file appears.
    if let Some(file) = var("FAKE_STOP_FILE") {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        b.set_cancel(Some(stop.clone()));
        std::thread::spawn(move || {
            while !std::path::Path::new(&file).exists() {
                std::thread::sleep(Duration::from_millis(1));
            }
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
        });
    }
    if var("FAKE_MARKER").is_some() {
        b.on_effect = Some(Box::new(|_| {}));
    }
    let can_open = var("FAKE_CAN_OPEN").map(|n| b.can_open(&n));
    let program = Program::parse(&program).unwrap();
    let mut session = Session::new(&program, &mut b);
    let failure = session
        .run()
        .err()
        .map(|f| (serde_json::to_value(f.reason).unwrap(), f.repairable));
    drop(session);
    let log: Vec<Value> = b.log.iter().map(|l| json!([l.effect, l.ok, l.note])).collect();
    b.refresh();
    let others = b.other_windows();
    let ui = b.snapshot();
    let nodes: Vec<Value> = ui
        .nodes
        .iter()
        .map(|n| json!({"id": n.id, "name": n.name, "role": n.role, "value": n.value, "states": n.states}))
        .collect();
    let report = json!({
        "ok": failure.is_none(),
        "reason": failure.as_ref().map(|f| &f.0),
        "repairable": failure.as_ref().map(|f| f.1),
        "log": log, "others": others, "can_open": can_open, "nodes": nodes,
        "window": ui.window, "app": ui.app, "unavailable": ui.unavailable, "context": ui.context,
    });
    println!("REPORT {report}");
}

fn act(name: &str, action: impl Into<Value>) -> Value {
    json!({"act": {"window": "Notes", "target": {"name": name}, "action": action.into()}})
}
fn set(name: &str, text: &str) -> Value {
    act(name, json!({"set_value": text}))
}
fn typed(text: &str) -> Value {
    json!({"type": {"window": "Notes", "text": text}})
}
fn key(chord: &str) -> Value {
    json!({"key": {"window": "Notes", "chord": chord}})
}
fn absent(name: &str) -> Value {
    json!({"not": {"exists": {"name": name}}})
}
/// Let `path`'s `method` do `what`; everything else is normal.
fn when(d: &Desktop, path: &'static str, method: &'static str, what: Act) {
    d.world().on_call = Some(Box::new(move |_, p, m| {
        if p == path && m == method {
            what
        } else {
            Act::Normal
        }
    }));
}

macro_rules! desktop {
    ($name:expr) => {
        match desktop($name) {
            Some(d) => d,
            None => return,
        }
    };
}

// --- keys and typing ------------------------------------------------------------------------

/// fable #2, astra #2.
#[test]
fn typing_stops_when_another_window_takes_the_focus() {
    let d = desktop!("mid-type");
    d.world().on_call = Some(Box::new(|w, _, m| {
        if m == "NotifyKeyboardKeycode" && w.presses().len() == 1 {
            w.active = Some(1);
        }
        Act::Normal
    }));
    let r = d.step(typed("abcd"));
    assert_eq!(r.reason(), "indeterminate", "{}", r.json);
    let calendar = d
        .world()
        .presses()
        .iter()
        .filter(|p| p.starts_with("Calendar"))
        .count();
    // The key that was on its way when the window changed; none after it.
    assert!(calendar <= 1, "{:?}", d.world().log);
}

/// astra #2: the focus moves while the keyboard is being set up.
#[test]
fn nothing_is_typed_if_the_window_changed_before_the_first_key() {
    let d = desktop!("race");
    d.world().on_call = Some(Box::new(|w, _, m| {
        if m == "CreateSession" {
            w.active = Some(1);
        }
        Act::Normal
    }));
    let r = d.step(typed("ab"));
    assert_eq!(r.reason(), "stale", "{}", r.json);
    assert!(d.world().presses().is_empty(), "{:?}", d.world().log);
}

/// fable #3: the focus moves while the tree is being read.
#[test]
fn a_key_is_checked_against_the_live_window() {
    let d = desktop!("old-title");
    let mut reads = 0;
    d.world().on_call = Some(Box::new(move |w, p, m| {
        reads += u32::from(p == "/go" && m == "GetState");
        if reads == 2 {
            w.active = Some(1);
        }
        Act::Normal
    }));
    let r = d.step(key("Enter"));
    assert_eq!(r.reason(), "stale", "{}", r.json);
    assert!(d.world().presses().is_empty(), "{:?}", d.world().log);
}

/// astra #1.
#[test]
fn keys_for_an_app_in_the_background_are_refused() {
    let mut d = desktop!("pinned");
    d.app = Some("editor".into());
    d.world().active = Some(1);
    let r = d.step(key("Tab"));
    assert_eq!(r.reason(), "stale", "{}", r.json);
    assert!(d.world().presses().is_empty());
    d.world().active = Some(0);
    assert!(d.step(key("Tab")).ok());
    assert_eq!(d.world().presses(), ["Notes:15"]);
}

/// The same off Hyprland, where only the app says whether its window is in front.
#[test]
fn keys_are_checked_on_gnome_too() {
    let mut d = desktop!("gnome");
    d.hyprland = false;
    assert!(d.step(key("Tab")).ok());
    d.app = Some("editor".into());
    d.world().tree.get_mut("/notes").unwrap().states = 0;
    assert_eq!(d.step(key("Tab")).reason(), "stale");
    assert_eq!(d.world().presses().len(), 1);
}

/// astra #14.
#[test]
fn a_failed_chord_releases_what_it_pressed() {
    let d = desktop!("stuck-ctrl");
    let mut keys = 0;
    d.world().on_call = Some(Box::new(move |_, _, m| {
        keys += u32::from(m == "NotifyKeyboardKeycode");
        if keys == 2 {
            Act::Fail("Failed")
        } else {
            Act::Normal
        }
    }));
    let r = d.step(key("Ctrl+S"));
    assert_eq!(r.reason(), "indeterminate", "{}", r.json);
    assert_eq!(d.world().log.last().unwrap(), "up Notes:29");
}

/// fable #18.
#[test]
fn stop_ends_typing_on_the_way() {
    let mut d = desktop!("stop");
    d.env("FAKE_STOP_FILE", "stop");
    let stop = d.dir.join("stop");
    d.world().on_call = Some(Box::new(move |w, _, _| {
        if w.presses().len() < 5 {
            return Act::Normal;
        }
        if !stop.exists() {
            std::fs::write(&stop, "").unwrap();
        }
        Act::Late(5) // the other 995 keys would take five seconds
    }));
    let r = d.step(typed(&"a".repeat(1000)));
    assert_eq!(r.reason(), "indeterminate", "{}", r.json);
    let sent = d.world().presses().len();
    assert!(sent < 900, "{sent} of 1000 keys were still sent");
}

/// fable #6, astra #12.
#[test]
fn the_accessibility_key_route_sends_hardware_codes() {
    let d = desktop!("atspi-keys");
    d.world().on_call = Some(Box::new(|_, _, m| {
        if m == "CreateSession" {
            Act::Fail("Failed")
        } else {
            Act::Normal
        }
    }));
    assert!(d.step(key("Ctrl+S")).ok());
    let expected = [
        "atspi key 37 kind 0",
        "atspi key 39 kind 0",
        "atspi key 39 kind 1",
        "atspi key 37 kind 1",
    ];
    assert_eq!(d.world().log, expected);
}

/// cross-linux-astra new #6: nothing was sent, so the planner may repair the step.
#[test]
fn a_key_that_does_not_exist_is_a_plain_refusal() {
    let d = desktop!("bad-key");
    let r = d.step(key("Ctrl+F13"));
    assert_eq!((r.reason(), &r.json["repairable"]), ("denied", &json!(true)));
}

/// fable #4, astra #8.
#[test]
fn text_beyond_the_keyboard_is_inserted_whole() {
    let d = desktop!("unicode");
    let r = d.step(typed("éZ"));
    assert!(r.ok(), "{}", r.json);
    assert_eq!(d.world().text("/old"), "abéZcd");
    // Nowhere to insert it: refused, not "it may have happened".
    d.world().focus = String::new();
    let r = d.step(typed("é"));
    assert_eq!((r.reason(), &r.json["repairable"]), ("denied", &json!(true)));
}

/// astra #9.
#[test]
fn an_unknown_caret_inserts_nothing() {
    let d = desktop!("caret");
    when(&d, "/old", "CaretOffset", Act::Fail("Failed"));
    assert_eq!(d.step(typed("é")).reason(), "denied");
    assert_eq!(d.world().text("/old"), "abcd");
}

// --- set_value without SetTextContents ------------------------------------------------------

/// Refuses `SetTextContents`, and does `also` for another call.
fn no_set_text(d: &Desktop, method: &'static str, also: Act) {
    d.world().on_call = Some(Box::new(move |_, _, m| match m {
        "SetTextContents" => Act::False,
        _ if m == method => also,
        _ => Act::Normal,
    }));
}

/// fable #10, astra #4.
#[test]
fn a_field_that_refuses_the_focus_gets_no_keys_elsewhere() {
    let d = desktop!("fallback-focus");
    for refusal in [Act::False, Act::Fail("NotSupported")] {
        no_set_text(&d, "GrabFocus", refusal);
        assert_eq!(d.step(set("New", "B")).reason(), "denied");
        assert!(d.world().presses().is_empty(), "{:?}", d.world().log);
    }
}

/// fable #11, astra #5 and #6: into the named field, replacing its text.
#[test]
fn a_replacement_goes_to_the_named_field_and_replaces() {
    let d = desktop!("fallback-target");
    no_set_text(&d, "", Act::Normal);
    let r = d.step(set("New", "éZ"));
    assert!(r.ok(), "{}", r.json);
    assert_eq!(d.world().text("/old"), "abcd");
    assert_eq!(d.world().text("/new"), "éZ");
}

/// astra #7.
#[test]
fn a_tab_in_a_value_does_not_jump_to_the_next_field() {
    let d = desktop!("tab-value");
    no_set_text(&d, "", Act::Normal);
    assert_eq!(d.step(set("Old", "a\tb")).reason(), "denied");
    assert!(d.world().presses().is_empty());
}

#[test]
fn a_replacement_by_keys_still_works() {
    let d = desktop!("fallback-keys");
    no_set_text(&d, "", Act::Normal);
    assert!(d.step(set("New", "b")).ok());
    assert_eq!(d.world().focus, "/new");
    assert_eq!(d.world().presses(), ["Notes:29", "Notes:30", "Notes:48"]);
}

// --- actions --------------------------------------------------------------------------------

/// fable #10, astra #10.
#[test]
fn an_action_the_app_refused_did_not_succeed() {
    let d = desktop!("refused");
    when(&d, "/go", "DoAction", Act::False);
    assert_eq!(d.step(act("Go", "click")).reason(), "denied");
    when(&d, "/new", "GrabFocus", Act::False);
    assert_eq!(d.step(act("New", "focus")).reason(), "denied");
    when(&d, "/old", "InsertText", Act::False);
    assert_eq!(d.step(typed("é")).reason(), "denied");
}

/// astra #11.
#[test]
fn a_lost_answer_is_not_a_refusal() {
    let d = desktop!("lost");
    when(&d, "/go", "DoAction", Act::Fail("NoReply"));
    let r = d.step(act("Go", "click"));
    assert_eq!(
        (r.reason(), &r.json["repairable"]),
        ("indeterminate", &json!(false))
    );
}

/// fable #9, astra #30.
#[test]
fn an_app_that_never_answers_does_not_block() {
    let d = desktop!("hang");
    when(&d, "/go", "DoAction", Act::Hang);
    let r = d.step(act("Go", "click"));
    assert_eq!(r.reason(), "indeterminate");
    assert!(r.elapsed < Duration::from_secs(12), "{:?}", r.elapsed);
}

/// cross-linux-opus B: a GTK 3 field's only action is "activate", which is Enter.
#[test]
fn a_click_on_a_text_field_focuses_it() {
    let d = desktop!("click-input");
    assert!(d.step(act("New", "click")).ok());
    assert_eq!(d.world().log, ["focus /new"]);
}

/// cross-linux-opus C: GTK 4 answers "done" and does nothing.
#[test]
fn a_field_that_did_not_take_the_focus_is_reported() {
    let d = desktop!("gtk4-input");
    d.world().tree.get_mut("/new").unwrap().actions = vec!["click".into()];
    when(&d, "/new", "GrabFocus", Act::Fail("NotSupported"));
    assert_eq!(d.step(act("New", "click")).reason(), "denied");
    assert_eq!(d.step(act("New", "focus")).reason(), "denied");
}

/// astra #3 and #27: the marker's bounds read moves the focus, and lies about the place.
#[test]
fn a_click_is_checked_after_the_marker() {
    let mut d = desktop!("marker");
    d.env("FAKE_MARKER", "1");
    let mut reads = 0;
    d.world().tree.get_mut("/go").unwrap().rect = Some((i32::MIN, i32::MIN, 50, 16));
    d.world().windows[0]["at"] = json!([-1280, 0]);
    d.world().on_call = Some(Box::new(move |w, p, m| {
        reads += u32::from(p == "/go" && m == "GetExtents");
        if reads == 3 {
            w.active = Some(1);
        }
        Act::Normal
    }));
    let r = d.step(act("Go", "click"));
    assert_eq!(r.reason(), "stale", "{}", r.json);
    assert!(d.world().log.is_empty(), "{:?}", d.world().log);
}

/// fable #12, astra #29.
#[test]
fn a_slow_step_does_not_use_up_the_next_wait() {
    let d = desktop!("slow-step");
    let mut clicked: Option<std::time::Instant> = None;
    d.world().on_call = Some(Box::new(move |w, p, m| {
        if clicked.is_some_and(|c| c.elapsed() > Duration::from_millis(2000)) {
            w.tree.get_mut("/go").unwrap().name = "Ready".into();
        }
        if p == "/go" && m == "DoAction" {
            clicked = Some(std::time::Instant::now());
            return Act::Late(1500);
        }
        Act::Normal
    }));
    let ready = json!({"exists": {"name": "Ready"}});
    let wait = json!({"wait_until": {"test": ready, "timeout_ms": 1800}});
    let r = d.run(vec![act("Go", "click"), wait], ready.clone());
    assert!(r.ok(), "{}", r.json);
}

// --- which window ---------------------------------------------------------------------------

/// fable #8: a terminal in front, and some other app that hangs.
#[test]
fn a_hung_app_does_not_hide_the_window_in_front() {
    let d = desktop!("hung-app");
    d.world().windows[0] = window("0x1", "zsh", "foot", 4_000_002);
    d.world().apps.push("/auxapp".into());
    when(&d, "/auxapp", "Name", Act::Hang);
    let r = d.run(vec![], json!({"window": "zsh"}));
    assert!(r.ok(), "{}", r.json);
}

/// cross-linux-astra new #2: the list of other windows has a limit too.
#[test]
fn a_hung_app_does_not_block_the_window_list() {
    let mut d = desktop!("hung-list");
    d.hyprland = false;
    d.world().apps.push("/auxapp".into());
    d.world().node("/auxapp", "application", "other", &["/auxwin"]);
    d.world().node("/auxwin", "frame", "Report", &[]);
    assert!(
        d.step(key("Tab")).json["others"]
            .as_str()
            .unwrap()
            .contains("Report")
    );
    when(&d, "/auxapp", "GetChildren", Act::Hang);
    let r = d.run(vec![], json!({"window": "Notes"}));
    assert!(
        r.ok() && r.elapsed < Duration::from_secs(8),
        "{:?} {}",
        r.elapsed,
        r.json
    );
}

/// astra #17, live in GTK 4: a second window of the app, with the role `window`.
#[test]
fn another_window_of_the_app_is_not_part_of_this_one() {
    let d = desktop!("gtk4-windows");
    d.world().add_child("/app", "/letter");
    d.world()
        .node("/letter", "window", "Private letter", &["/delete"]);
    d.world().node("/delete", "push button", "Delete everything", &[]);
    assert_eq!(d.step(act("Delete everything", "click")).reason(), "missing");
    assert!(d.world().log.is_empty());
}

/// fable #17.
#[test]
fn two_windows_that_look_alike_are_not_mixed() {
    let d = desktop!("twins");
    let me = std::process::id();
    d.world().windows.push(window("0x3", "Notes", "editor", me));
    d.world().add_child("/app", "/twin");
    d.world().node("/twin", "frame", "Notes", &["/remote"]).states = ACTIVE;
    d.world().node("/remote", "push button", "Different", &[]);
    let r = d.step(act("Different", "click"));
    assert!(!r.ok() && d.world().log.is_empty(), "{}", r.json);
    assert!(r.json["context"].as_str().unwrap().contains("look alike"));
    // The size tells them apart when it differs.
    d.world().tree.get_mut("/notes").unwrap().rect = Some((0, 0, 900, 600));
    assert!(d.step(act("Go", "click")).ok());
    assert_eq!(d.step(act("Different", "click")).reason(), "missing");
}

/// astra #15.
#[test]
fn a_frame_of_another_process_needs_the_title() {
    let d = desktop!("borrowed");
    d.world().windows[0] = window("0x1", "Project - Chromium", "chromium", 4_000_002);
    d.world().tree.get_mut("/app").unwrap().name = "chromium".into();
    let r = d.run(vec![], json!({"window": "Project - Chromium"}));
    assert!(r.ok() && r.names().is_empty(), "{}", r.json);
    d.world().tree.get_mut("/notes").unwrap().name = "Project - Chromium".into();
    assert!(d.run(vec![], json!({"exists": {"name": "Go"}})).ok());
}

/// astra #16.
#[test]
fn the_app_id_is_that_of_the_chosen_window() {
    let d = desktop!("owner");
    d.world().windows[0] = window("0x1", "Other", "editorPlus", 4_000_002);
    d.world().apps.push("/auxapp".into());
    d.world()
        .node("/auxapp", "application", "editorPlus", &["/auxwin"]);
    d.world().node("/auxwin", "frame", "Other", &["/auxprint"]);
    d.world().node("/auxprint", "push button", "Print", &[]);
    let r = d.run(vec![], json!({"window": "editorPlus"}));
    assert!(r.ok(), "{}", r.json);
    assert_eq!(r.names(), ["Print"]);
}

/// astra #18.
#[test]
fn an_empty_workspace_has_no_window_to_act_in() {
    let d = desktop!("empty");
    d.world().active = None;
    assert_eq!(d.step(act("Go", "click")).reason(), "wrong_window");
    assert!(d.run(vec![], json!({"window": ""})).ok());
}

/// astra #19.
#[test]
fn an_app_that_is_not_there_is_not_replaced_by_another() {
    let mut d = desktop!("missing-app");
    d.app = Some("NotHere".into());
    let r = d.run(vec![], json!({"window": "Notes"}));
    assert!(!r.ok() && r.json["window"].is_null(), "{}", r.json);
}

/// astra #20.
#[test]
fn a_window_with_the_same_title_is_still_another_window() {
    let d = desktop!("same-title");
    d.world().windows[1]["title"] = json!("Notes");
    let r = d.step(key("Tab"));
    assert!(
        r.json["others"].as_str().unwrap().contains("calendar"),
        "{}",
        r.json
    );
}

// --- the tree -------------------------------------------------------------------------------

/// fable #16, astra #22.
#[test]
fn an_incomplete_tree_proves_no_absence() {
    let d = desktop!("partial");
    assert!(!d.run(vec![], absent("Go")).ok());
    assert!(d.run(vec![], absent("Nothing")).ok());
    for what in [Act::Fail("Failed"), Act::Hang] {
        when(&d, "/go", "GetState", what);
        let r = d.run(vec![], absent("Go"));
        assert_eq!(r.reason(), "unknown", "{}", r.json);
        assert!(r.json["context"].as_str().unwrap().contains("tree incomplete"));
    }
    when(&d, "/notes", "GetChildren", Act::Fail("Failed"));
    assert_eq!(d.run(vec![], absent("Go")).reason(), "unknown");
}

/// astra #22: nor does it prove that a match is the only one.
#[test]
fn an_incomplete_tree_makes_no_target_unique() {
    let mut d = desktop!("limit");
    d.world().add_child("/notes", "/also");
    d.world().node("/also", "push button", "Go", &[]);
    assert_eq!(d.step(act("Go", "click")).reason(), "ambiguous");
    d.env("PARACHUTE_MAX_NODES", "3");
    assert_eq!(d.step(act("Go", "click")).reason(), "ambiguous");
    assert!(d.world().log.is_empty());
    let first = json!({"act": {"window": "Notes", "target": {"name": "Go", "nth": 1}, "action": "click"}});
    assert!(d.step(first).ok());
}

/// An object that is gone is not an unread one.
#[test]
fn a_vanished_object_leaves_the_tree_complete() {
    let d = desktop!("vanished");
    d.world().add_child("/notes", "/ghost");
    assert!(d.step(act("Go", "click")).ok());
}

/// astra #25.
#[test]
fn an_object_listed_twice_is_one_node() {
    let d = desktop!("cycle");
    d.world().add_child("/notes", "/go");
    d.world().add_child("/go", "/go");
    let r = d.step(act("Go", "click"));
    assert!(r.ok(), "{}", r.json);
    assert_eq!(r.names(), ["Old", "New", "Go"]);
}

/// astra #26.
#[test]
fn a_new_object_at_an_old_address_gets_a_new_id() {
    let d = desktop!("recycled");
    let mut looks = 0;
    d.world().on_call = Some(Box::new(move |w, p, m| {
        if p == "/app" && m == "GetChildren" {
            looks += 1;
            // Looks: start, click, "gone" test, goal, and the report's.
            if looks == 3 {
                w.tree.get_mut("/notes").unwrap().children.pop();
            } else if looks == 4 {
                w.add_child("/notes", "/go");
                w.node("/go", "toggle button", "Next", &[]);
            }
        }
        Act::Normal
    }));
    let r = d.run(
        vec![act("Go", "click"), json!({"assert": absent("Go")})],
        json!({"exists": {"name": "Next"}}),
    );
    assert!(r.ok(), "{}", r.json);
    // Go was the third object seen.
    assert!(r.json["nodes"][2]["id"].as_u64().unwrap() > 3, "{}", r.json);
}

/// astra #23.
#[test]
fn a_field_that_cannot_be_read_is_not_known_to_be_empty() {
    let d = desktop!("unread");
    let empty = json!({"exists": {"name": "Old", "value": ""}});
    when(&d, "/old", "GetText", Act::Fail("Failed"));
    assert_eq!(d.run(vec![], empty.clone()).reason(), "unknown");
    d.world().on_call = None;
    d.world().tree.get_mut("/old").unwrap().text = Some("   ".into());
    assert_eq!(d.run(vec![], empty.clone()).reason(), "assertion");
    d.world().tree.get_mut("/old").unwrap().text = Some(String::new());
    assert!(d.run(vec![], empty).ok());
}

/// astra #24.
#[test]
fn every_kind_of_input_shows_its_text() {
    let d = desktop!("roles");
    for role in ["entry", "editbar", "document text", "search box"] {
        d.world().tree.get_mut("/old").unwrap().role = role.into();
        let r = d.run(
            vec![],
            json!({"exists": {"role": "input", "name": "Old", "value": "abcd"}}),
        );
        assert!(r.ok(), "{role}: {}", r.json);
    }
    let mut w = d.world();
    let old = w.tree.get_mut("/old").unwrap();
    (old.role, old.states) = ("password text".into(), EDITABLE);
    drop(w);
    assert!(
        d.run(vec![], json!({"exists": {"name": "Old", "value": ""}}))
            .ok()
    );
}

/// astra #28.
#[test]
fn a_pane_inside_a_pane_is_clipped_by_both() {
    let d = desktop!("clip");
    d.world().add_child("/notes", "/outer");
    d.world().node("/outer", "scroll pane", "", &["/inner"]).rect = Some((0, 0, 100, 100));
    d.world().node("/inner", "viewport", "", &["/kid"]).rect = Some((0, 50, 100, 400));
    d.world().node("/kid", "push button", "Clipped", &[]).rect = Some((0, 250, 50, 50));
    assert!(
        d.run(
            vec![],
            json!({"exists": {"name": "Clipped", "state": "offscreen"}})
        )
        .ok()
    );
}

// --- opening apps ---------------------------------------------------------------------------

const CALCULATOR: &str = "Type=Application\nName=Calculator\nExec=/usr/bin/true";

/// astra #33, fable #20: another app's window comes to the front instead.
#[test]
fn an_unrelated_window_is_not_the_opened_app() {
    let d = desktop!("open-other");
    d.install("Calculator", CALCULATOR);
    d.world().on_hypr = Some(Box::new(|w, q| {
        if q.contains("/dispatch exec") {
            w.active = Some(1);
        }
        None
    }));
    let r = d.step(json!({"open": "Calculator"}));
    assert_eq!(r.reason(), "indeterminate", "{}", r.json);
    assert!(
        r.json["log"][0][2]
            .as_str()
            .unwrap()
            .contains("no window of Calculator")
    );
}

/// astra #34 and #37: a window that flashes up, then the app itself, whose tree takes a moment.
#[test]
fn open_waits_for_the_window_that_stays_and_its_tree() {
    let d = desktop!("open");
    d.install("Calculator", CALCULATOR);
    // The app runs already, without a window.
    d.world().node("/app", "application", "calculator", &["/notes"]);
    d.world().windows = vec![window("0x2", "Calendar", "calendar", 4_000_001)];
    let mut launched: Option<std::time::Instant> = None;
    let started = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen = started.clone();
    d.world().on_hypr = Some(Box::new(move |w, q| {
        if q.contains("/dispatch exec") {
            launched = Some(std::time::Instant::now());
            *started.lock().unwrap() = launched;
            w.windows.push(window("0x8", "Splash", "calculator", 4_000_009));
            w.active = Some(1);
        } else if launched.is_some_and(|l| l.elapsed() > Duration::from_millis(400)) {
            w.windows = vec![
                w.windows[0].clone(),
                window("0x9", "Calculator", "calculator", std::process::id()),
            ];
            w.active = Some(1);
        } else if launched.is_some_and(|l| l.elapsed() > Duration::from_millis(20)) {
            w.active = Some(0);
        }
        None
    }));
    d.world().tree.get_mut("/notes").unwrap().name = "Calculator".into();
    d.world().on_call = Some(Box::new(move |_, p, m| {
        let early = seen
            .lock()
            .unwrap()
            .is_some_and(|l: std::time::Instant| l.elapsed() < Duration::from_millis(1300));
        if p == "/app" && m == "GetChildren" && early {
            Act::Fail("Failed")
        } else {
            Act::Normal
        }
    }));
    let r = d.run(
        vec![json!({"open": "Calculator"})],
        json!({"exists": {"name": "Go"}}),
    );
    assert!(r.ok(), "{}", r.json);
}

/// astra #35, fable #14: with no list of windows nobody knows whether the app is open.
#[test]
fn can_open_needs_to_know_the_open_windows() {
    let mut d = desktop!("can-open");
    d.install("Calculator", CALCULATOR);
    d.env("FAKE_CAN_OPEN", "Calculator");
    assert_eq!(d.step(key("Tab")).json["can_open"], true);
    d.world().on_hypr = Some(Box::new(|_, q| (q == "j/clients").then(Vec::new)));
    assert_eq!(d.step(key("Tab")).json["can_open"], false);
}

/// astra #40: what the compositor starts knows that an assistive tool runs.
#[test]
fn a_launched_app_is_told_to_build_its_tree() {
    let d = desktop!("launch-env");
    d.install("Game Vibes", "Type=Application\nName=Vibes\nExec=/usr/bin/true");
    d.world().on_hypr = Some(Box::new(|w, q| {
        if q.contains("/dispatch exec") {
            w.windows.push(window("0x9", "Vibes", "vibes", 4_000_009));
            w.active = Some(2);
        }
        None
    }));
    let r = d.step(json!({"open": "Vibes"}));
    assert!(r.ok(), "{}", r.json);
    let log = d.world().log.join("\n");
    assert!(
        log.contains("QT_ACCESSIBILITY=1") && log.contains("data/applications/Game Vibes.desktop"),
        "{log}"
    );
}

/// fable #22, astra #39 and #40: off Hyprland, with `gio` as the only launcher.
#[test]
fn gio_gets_a_file_and_the_accessibility_environment() {
    let mut d = desktop!("gio");
    d.hyprland = false;
    d.install("Vibes", "Type=Application\nName=Vibes\nExec=/usr/bin/true");
    let bin = d.dir().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gio = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake/gio");
    std::os::unix::fs::symlink(gio, bin.join("gio")).unwrap();
    let r = d.step(json!({"open": "Vibes"}));
    let got = std::fs::read_to_string(d.dir().join("gio.txt")).unwrap_or_default();
    assert!(
        got.contains("/Vibes.desktop QT_ACCESSIBILITY=1"),
        "{got:?} {}",
        r.json
    );
}

/// cross-linux-opus D.
#[test]
fn a_silent_accessibility_service_is_an_error_not_a_hang() {
    let d = desktop!("startup");
    when(&d, "/org/a11y/bus", "GetAddress", Act::Hang);
    let r = d.step(key("Tab"));
    assert!(
        r.json["error"].as_str().unwrap().contains("at-spi2-core"),
        "{}",
        r.json
    );
    assert!(d.dir().exists());
}
