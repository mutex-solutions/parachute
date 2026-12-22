use parachute_core::{
    mock::{Change::*, Event, Mock},
    *,
};
use serde_json::{Value, json};

fn program(steps: Value) -> Program {
    Program::parse(&json!({"version":1,"steps":steps,"goal":{"window":"Doc"}}).to_string()).unwrap()
}

fn doc(nodes: Vec<Node>, events: Vec<Event>) -> Mock {
    Mock::new(
        Ui {
            window: Some("Doc".into()),
            nodes,
            ..Ui::default()
        },
        events,
    )
}

fn save(id: u64) -> Node {
    Node::new(id, "button", "Save")
}
fn click() -> Value {
    json!({"act":{"window":"Doc","target":{"role":"button","name":"Save"},"action":"click"}})
}

#[test]
fn silent_pulse_between_samples_is_not_observable() {
    let p = program(json!([{"wait_until":{"test":{"file":"pulse"},"timeout_ms":50}}]));
    let mut s = Session::new(
        &p,
        doc(
            vec![],
            vec![
                Event::silent(3, File("pulse".into(), true)),
                Event::silent(9, File("pulse".into(), false)),
            ],
        ),
    );
    let failure = s.run().unwrap_err();
    assert_eq!(failure.reason, Reason::Timeout);
    assert_eq!((failure.at_ms, failure.stats.guards), (50, 3));
}

#[test]
fn failure_in_inserted_steps_resumes_both_continuations() {
    let p = program(json!([click(), {"open":"suffix"}]));
    let mut s = Session::new(&p, doc(vec![], vec![Event::at(20, Put(save(3)))]));
    let first =
        Patch::parse(r#"{"failure":1,"steps":[{"open":"prefix"},{"assert":{"exists":{"name":"Save"}}}]}"#)
            .unwrap();
    let second = Patch::parse(
        r#"{"failure":2,"steps":[{"wait_until":{"test":{"exists":{"name":"Save"}},"timeout_ms":30}}]}"#,
    )
    .unwrap();
    assert_eq!(s.run().unwrap_err().reason, Reason::Missing);
    s.patch(&first).unwrap();
    assert_eq!(s.run().unwrap_err().path, "/steps/0/patch/1");
    s.patch(&second).unwrap();
    assert_eq!(s.run().unwrap().patches, 2);
    assert_eq!(
        s.backend().log,
        vec![
            (0, Effect::Open("prefix".into())),
            (
                20,
                Effect::Act {
                    window: "Doc".into(),
                    id: 3,
                    action: Action::Click
                }
            ),
            (20, Effect::Open("suffix".into())),
        ]
    );
}

#[test]
fn rejects_malformed_programs_before_effects() {
    for step in [
        json!({"sleep":100}),
        json!({"call":""}),
        json!({"key":{"chord":"Tab"}}),
        json!({"act":{"window":"Doc","target":{},"action":"click"}}),
        json!({"assert":{"exists":{"role":"button","nmae":"Save"}}}),
        json!({"assert":{"all":[]}}),
        json!({"assert":{"window":"Doc","file":"x"}}),
        json!({"wait_until":{"test":{"file":"x"},"timeout_ms":2,"stable_ms":3}}),
        json!({"wait_until":{"test":{"file":"x"},"timeout_ms":0}}),
        json!({"wait_until":{"test":{"file":"x"},"timeout_ms":60001}}),
        json!({"while":{"test":{"file":"x"},"body":[click()],"max":101}}),
        json!({"if":{"test":{"window":"Doc"},"then":[],"else":[{"open":""}]}}),
        json!({"key":["Doc","Tab"]}),
        json!({"open":"a\0b"}),
    ] {
        let src = json!({"version":1,"steps":[{"open":"doc"},step],"goal":{"window":"Doc"}});
        assert!(Program::parse(&src.to_string()).is_err(), "{src}");
    }
    for src in [
        r#"{"version":1,"steps":[]}"#,
        r#"{"version":2,"steps":[],"goal":{"window":"Doc"}}"#,
        r#"{"version":1,"version":1,"steps":[],"goal":{"window":"Doc"}}"#,
        r#"{"version":1,"steps":[],"goal":{"window":"Doc"},"extra":1}"#,
    ] {
        assert!(Program::parse(src).is_err(), "{src}");
    }
    let deep = format!(
        "{}{}{}",
        "{\"not\":".repeat(1000),
        r#"{"file":"x"}"#,
        "}".repeat(1000)
    );
    assert!(Predicate::parse(&deep).is_err());
    assert!(Program::parse(&" ".repeat(65537)).is_err());
    assert!(Patch::parse(r#"{"failure":1,"steps":[],"replace_action":true}"#).is_err());
}

#[test]
fn noisy_late_dialog_or_direct_success_and_missed_file_notification() {
    let p = Program::parse(include_str!("../examples/export.json")).unwrap();
    for dialog in [true, false] {
        let mut events = vec![
            Event::at(10, Window("Editor".into())),
            Event::silent(302, File("out.pdf".into(), true)),
        ];
        events.extend((11..=240).map(|t| Event::at(t, Noise)));
        if dialog {
            events.extend([
                Event::at(190, Window("Export options".into())),
                Event::at(201, Put(Node::new(7, "button", "Continue"))),
                Event::at(230, Window("Editor".into())),
            ]);
        }
        let mut mock = Mock::new(Ui::default(), events);
        mock.skills.insert("export_pdf".into());
        let mut s = Session::new(&p, mock);
        let stats = s.run().unwrap();
        assert_eq!(stats.acknowledged, if dialog { 3 } else { 2 });
        if dialog {
            assert_eq!(s.backend().log[2].0, 211);
        }
        assert!((322..=357).contains(&s.backend().now()));
        assert_eq!(s.run().unwrap(), stats);
    }
}

#[test]
fn quiescence_restarts_on_witness_change_even_when_truth_never_flips() {
    let p =
        program(json!([{"wait_until":{"test":{"exists":{"role":"button"}},"timeout_ms":20,"stable_ms":10}}]));
    let mut s = Session::new(
        &p,
        doc(
            vec![save(1)],
            vec![
                Event::at(6, Remove(1)),
                Event::at(6, Put(save(2))),
                Event::at(10, Noise),
            ],
        ),
    );
    s.run().unwrap();
    assert_eq!(s.backend().now(), 16);
}

#[test]
fn timeout_includes_final_snapshot_and_rejects_unsettled_truth() {
    let p = program(json!([{"wait_until":{"test":{"file":"out"},"timeout_ms":25,"stable_ms":5}}]));
    for at in [20, 21, 26] {
        let mut s = Session::new(&p, doc(vec![], vec![Event::at(at, File("out".into(), true))]));
        if at == 20 {
            s.run().unwrap();
        } else {
            let f = s.run().unwrap_err();
            assert_eq!(f.reason, Reason::Timeout);
            assert_eq!(f.elapsed_ms, 25);
            assert_eq!(f.observed, Some((at <= 25).into()));
        }
        assert_eq!(s.backend().now(), 25);
    }
}

#[test]
fn unavailable_is_not_absence_or_an_else_branch() {
    let p = program(
        json!([{"if":{"test":{"not":{"exists":{"role":"dialog"}}},"then":[click()],"else":[{"open":"fallback"}]}}]),
    );
    let mut s = Session::new(&p, doc(vec![], vec![Event::at(0, Unavailable(true))]));
    assert_eq!(s.run().unwrap_err().reason, Reason::Unknown);
    assert!(s.backend().log.is_empty());
    assert_eq!(
        s.probe(r#"{"all":[{"window":"Doc"},{"file":"missing"}]}"#)
            .unwrap(),
        Truth::False
    );
    assert_eq!(
        s.probe(r#"{"any":[{"window":"Doc"},{"not":{"file":"missing"}}]}"#)
            .unwrap(),
        Truth::True
    );
    let wait = program(json!([{"wait_until":{"test":{"window":"Doc"},"timeout_ms":9}}]));
    let mut s = Session::new(
        &wait,
        doc(
            vec![],
            vec![
                Event::at(0, Unavailable(true)),
                Event::silent(9, Unavailable(false)),
            ],
        ),
    );
    s.run().unwrap();
}

#[test]
fn checked_actions_focus_and_value_are_immediately_observable() {
    let mut field = Node::new(1, "input", "Title");
    field.states.insert("editable".into());
    let p = program(json!([
        {"act":{"window":"Doc","target":{"name":"Title"},"action":"focus"}},
        {"act":{"window":"Doc","target":{"name":"Title","state":"editable"},"action":{"set_value":"résumé"}}},
        {"assert":{"focus":{"role":"input","name":"Title","value":"résumé","state":"editable"}}},
        {"key":{"window":"Doc","chord":"Ctrl+S"}}
    ]));
    let mut s = Session::new(&p, doc(vec![field], vec![]));
    assert_eq!(s.run().unwrap().acknowledged, 3);
    assert_eq!(s.backend().now(), 0);
}

#[test]
fn resolution_is_unique_enabled_foreground_and_skill_is_allowlisted() {
    let mut disabled = save(1);
    disabled.states.clear();
    for (step, nodes, reason) in [
        (click(), vec![], Reason::Missing),
        (click(), vec![save(1), save(2)], Reason::Ambiguous),
        (click(), vec![disabled], Reason::Disabled),
        (
            json!({"key":{"window":"Other","chord":"Enter"}}),
            vec![],
            Reason::WrongWindow,
        ),
        (
            json!({"call":"nope"}),
            vec![],
            Reason::Dispatch(DispatchError::Denied),
        ),
    ] {
        let p = program(json!([step]));
        let mut s = Session::new(&p, doc(nodes, vec![]));
        assert_eq!(s.run().unwrap_err().reason, reason);
        assert!(s.backend().log.is_empty());
    }
}

#[test]
fn stale_in_nested_frame_can_be_repaired_without_replaying_prefix() {
    let p = program(json!([
        {"open":"doc"},
        {"while":{"test":{"not":{"file":"done"}},"max":1,"body":[
            {"if":{"test":{"window":"Doc"},"then":[click()]}},
            {"wait_until":{"test":{"file":"done"},"timeout_ms":30}}
        ]}},
        {"key":{"window":"Doc","chord":"Tab"}}
    ]));
    let mut s = Session::new(
        &p,
        doc(
            vec![save(1)],
            vec![
                Event::at(0, InvalidateOnAct(1)),
                Event::at(10, Put(save(2))),
                Event::at(20, File("done".into(), true)),
            ],
        ),
    );
    let f = s.run().unwrap_err();
    assert_eq!(f.path, "/steps/1#1/body/0/then/0");
    assert_eq!(f.reason, Reason::Dispatch(DispatchError::Stale));
    assert_eq!(f.stats.acknowledged, 1);
    assert_eq!(s.run().unwrap_err().failure, 1);
    let stale = Patch::parse(r#"{"failure":2,"steps":[]}"#).unwrap();
    assert!(s.patch(&stale).is_err());
    let patch = Patch::parse(
        r#"{"failure":1,"steps":[{"wait_until":{"test":{"exists":{"name":"Save"}},"timeout_ms":15}}]}"#,
    )
    .unwrap();
    s.patch(&patch).unwrap();
    assert!(s.patch(&patch).is_err());
    assert_eq!(s.run().unwrap().acknowledged, 3);
    assert!(matches!(s.backend().log[1], (10, Effect::Act { id: 2, .. })));
    assert!(matches!(s.backend().log[2], (20, Effect::Key { .. })));
}

#[test]
fn lost_ack_is_terminal_and_not_redelivered() {
    let p = program(json!([click()]));
    let mut s = Session::new(&p, doc(vec![save(1)], vec![Event::at(0, LoseNextAck)]));
    let retry = Patch::parse(r#"{"failure":1,"steps":[]}"#).unwrap();
    let f = s.run().unwrap_err();
    assert_eq!(f.reason, Reason::Dispatch(DispatchError::Indeterminate));
    assert!(!f.repairable);
    assert!(s.patch(&retry).is_err());
    assert!(s.run().is_err());
    assert_eq!(s.backend().log.len(), 1);
}

#[test]
fn report_pulls_and_replacement_are_bounded() {
    let p = program(
        json!([{"act":{"window":"Doc","target":{"name":"Old"},"action":{"set_value":"private"}}}, {"open":"suffix"}]),
    );
    let mut s = Session::new(
        &p,
        doc(
            (0..5)
                .map(|i| Node::new(i, "button", &format!("New{i}")))
                .collect(),
            vec![],
        ),
    );
    assert!(s.find(r#"{"role":"button"}"#).is_err());
    let report = serde_json::to_string(s.run().unwrap_err()).unwrap();
    assert!(!report.contains("New0") && !report.contains("private"));
    for _ in 0..8 {
        assert_eq!(s.find(r#"{"role":"button"}"#).unwrap().len(), 3);
    }
    assert!(s.probe(r#"{"window":"Doc"}"#).is_err());
    let replace = Patch::parse(r#"{"failure":1,"replace_action":true,"steps":[{"act":{"window":"Doc","target":{"name":"New1"},"action":"click"}}]}"#).unwrap();
    s.patch(&replace).unwrap();
    assert_eq!(s.run().unwrap().acknowledged, 2);
    assert!(matches!(s.backend().log[0].1, Effect::Act { id: 1, .. }));
}

#[test]
fn goal_is_mandatory_and_patch_budget_is_finite() {
    let p = program(json!([]));
    let mut s = Session::new(&p, Mock::default());
    let replace =
        Patch::parse(r#"{"failure":1,"replace_action":true,"steps":[{"open":"anything"}]}"#).unwrap();
    assert_eq!(s.run().unwrap_err().path, "/goal");
    assert!(s.patch(&replace).is_err());
    let retries: Vec<_> = (1..=4)
        .map(|i| Patch::parse(&json!({"failure":i,"steps":[]}).to_string()).unwrap())
        .collect();
    for (i, retry) in retries.iter().enumerate() {
        let f = s.run().unwrap_err();
        assert_eq!(f.reason, Reason::Assertion);
        assert_eq!(f.repairable, i < 3);
        assert_eq!(s.patch(retry).is_ok(), i < 3);
    }
}

#[test]
fn nested_loop_fuel_and_global_clock_stop_multiplicative_work() {
    let inner = json!({"while":{"max":100,"test":{"window":"Doc"},"body":[{"assert":{"window":"Doc"}}]}});
    let p = program(json!([inner]));
    let mut s = Session::new(&p, doc(vec![], vec![]));
    let f = s.run().unwrap_err();
    assert_eq!(f.reason, Reason::LoopLimit);
    assert_eq!(f.stats.steps, 201);
    let body = vec![json!({"assert":{"window":"Doc"}}); 50];
    let p = program(json!([{"while":{"max":100,"test":{"window":"Doc"},"body":body}}]));
    let mut s = Session::new(&p, doc(vec![], vec![]));
    assert_eq!(s.run().unwrap_err().stats.steps, 4096);
    assert_eq!(s.run().unwrap_err().reason, Reason::Budget);
    let wait = json!({"wait_until":{"test":{"window":"Doc"},"timeout_ms":60000,"stable_ms":50000}});
    let p = program(json!([wait, wait, wait]));
    let mut s = Session::new(&p, doc(vec![], vec![]));
    let f = s.run().unwrap_err();
    assert_eq!((f.at_ms, f.elapsed_ms, f.reason), (120000, 20000, Reason::Budget));
}

#[test]
fn long_click_is_an_action() {
    let p = program(
        json!([{"act":{"window":"Doc","target":{"role":"button","name":"Save"},"action":"long_click"}}]),
    );
    assert!(matches!(
        &p.steps()[0],
        Step::Act {
            action: Action::LongClick,
            ..
        }
    ));
    assert!(Session::new(&p, doc(vec![save(1)], vec![])).run().is_ok());
}

#[test]
fn a_blank_window_means_nothing_is_in_front() {
    // An empty desktop: `{"not":{"window":""}}` must parse, and be false until a window shows.
    let wait = r#"{"version":1,"steps":[{"wait_until":{"test":{"not":{"window":""}},"timeout_ms":1000}}],"goal":{"not":{"window":""}}}"#;
    assert!(Program::parse(wait).is_ok());
    let empty = Ui::default();
    assert!(empty.in_window(""));
    assert!(!empty.in_window("Doc"));
    let open = Ui {
        window: Some("Doc".into()),
        ..Ui::default()
    };
    assert!(!open.in_window(""));
    assert!(open.in_window("doc"));
}

#[test]
fn nth_picks_one_of_identical_twins() {
    // Two "Save" buttons: a bare target is ambiguous, `nth` chooses by view order.
    let twins = || doc(vec![save(1), save(2)], vec![]);
    let bare = program(json!([click()]));
    assert_eq!(
        Session::new(&bare, twins()).run().unwrap_err().reason,
        Reason::Ambiguous
    );
    let pick = |n: u32| {
        program(
            json!([{"act":{"window":"Doc","target":{"role":"button","name":"Save","nth":n},"action":"click"}}]),
        )
    };
    assert!(Session::new(&pick(2), twins()).run().is_ok());
    assert_eq!(
        Session::new(&pick(3), twins()).run().unwrap_err().reason,
        Reason::Missing
    );
    let zero = json!({"version":1,"steps":[{"act":{"window":"Doc","target":{"role":"button","name":"Save","nth":0},"action":"click"}}],"goal":{"window":"Doc"}});
    assert!(Program::parse(&zero.to_string()).is_err());
}

/// hunt-linux-fable #16, hunt-linux-astra #22: in a window read only in part, a missing node may
/// exist and a match may have a twin.
#[test]
fn a_partial_view_proves_neither_absence_nor_uniqueness() {
    let ui = Ui {
        window: Some("Doc".into()),
        nodes: vec![save(1)],
        focus: Some(1),
        partial: true,
        ..Ui::default()
    };
    let eval = |p: serde_json::Value| Predicate::parse(&p.to_string()).unwrap().eval(&ui);
    assert_eq!(eval(json!({"exists": {"name": "Save"}})), Truth::True);
    assert_eq!(eval(json!({"exists": {"name": "Failed"}})), Truth::Unknown);
    assert_eq!(
        eval(json!({"not": {"exists": {"name": "Failed"}}})),
        Truth::Unknown
    );
    // The focused node was read, so what it is not is known.
    assert_eq!(eval(json!({"focus": {"name": "Failed"}})), Truth::False);

    let bare = program(json!([click()]));
    assert_eq!(
        Session::new(&bare, Mock::new(ui.clone(), vec![]))
            .run()
            .unwrap_err()
            .reason,
        Reason::Ambiguous
    );
}

/// cross-linux-opus A: the typed command line is not output.
#[test]
fn output_is_what_the_command_printed() {
    let ui = Ui {
        terminal: Some("$ make; echo DONE-1".into()),
        terminal_output: Some(String::new()),
        ..Ui::default()
    };
    let done = Predicate::parse(r#"{"output": "DONE-1"}"#).unwrap();
    assert_eq!(done.eval(&ui), Truth::False);
}

#[test]
fn long_texts_can_be_typed_and_the_limit_is_named() {
    let program = |step: String| format!(r#"{{"version":1,"steps":[{step}],"goal":{{"window":"w"}}}}"#);
    let typing = |n: usize| {
        program(format!(
            r#"{{"type":{{"window":"w","text":"{}"}}}}"#,
            "a".repeat(n)
        ))
    };
    let filling = |n: usize| {
        program(format!(
            r#"{{"act":{{"window":"w","target":{{"role":"input"}},"action":{{"set_value":"{}"}}}}}}"#,
            "a".repeat(n)
        ))
    };
    let shell = |n: usize| program(format!(r#"{{"shell":"{}"}}"#, "a".repeat(n)));
    // Six long paragraphs.
    for src in [typing(8000), filling(8000), shell(8000)] {
        assert!(Program::parse(&src).is_ok());
    }
    let e = Program::parse(&typing(9000)).unwrap_err();
    assert!(e.contains("8192") && e.contains("more than one"), "{e}");
    // Names, windows and the like stay short.
    let name = program(format!(
        r#"{{"act":{{"window":"w","target":{{"role":"button","name":"{}"}},"action":"click"}}}}"#,
        "a".repeat(1025)
    ));
    assert!(Program::parse(&name).unwrap_err().contains("1024"));
    assert!(parachute_core::agent::prompt::SYSTEM.contains("8000 characters"));
}
