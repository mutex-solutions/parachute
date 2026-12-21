use parachute_core::{
    mock::{Change, Event, Mock},
    *,
};
use proptest::{prelude::*, test_runner::RngSeed};
use serde_json::json;

fn wait(timeout: u64, stable: u64) -> Program {
    Program::parse(
        &json!({"version":1,"steps":[
        {"wait_until":{"test":{"file":"out"},"timeout_ms":timeout,"stable_ms":stable}}
    ],"goal":{"file":"out"}})
        .to_string(),
    )
    .unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512, rng_seed: RngSeed::Fixed(404), failure_persistence: None,
        ..ProptestConfig::default()
    })]

    // Compare the event-driven interpreter to a 1-ms oracle when every flip
    // is observable. Same-time updates form one atomic batch, last wins.
    #[test]
    fn notified_tapes_match_tick_oracle(
        flips in prop::collection::vec((0u64..120, any::<bool>()), 0..60),
        noise in prop::collection::vec(0u64..120, 0..60),
        stable in 0u64..31,
    ) {
        let mut tape: Vec<_> = flips.iter().map(|&(at, value)| Event::at(at, Change::File("out".into(), value))).collect();
        tape.extend(noise.into_iter().map(|at| Event::at(at, Change::Noise)));
        let mut value = false;
        let mut first = None;
        let expected = (0..=100).find(|&t| {
            for &(_, v) in flips.iter().filter(|(at, _)| *at == t) { value = v; }
            if !value { first = None; return false; }
            t - *first.get_or_insert(t) >= stable
        });
        let p = wait(100, stable);
        let mut s = Session::new(&p, Mock::new(Ui::default(), tape));
        let success = s.run().is_ok();
        prop_assert_eq!(success, expected.is_some());
        prop_assert_eq!(s.backend().now(), expected.unwrap_or(100));
    }

    #[test]
    fn silent_persistent_changes_detected_within_one_poll_or_at_deadline(
        at in 0u64..250, timeout in 1u64..201, noise in prop::collection::vec(0u64..201, 0..50)
    ) {
        let mut tape = vec![Event::silent(at, Change::File("out".into(), true))];
        tape.extend(noise.into_iter().map(|t| Event::at(t, Change::Noise)));
        let p = wait(timeout, 0);
        let mut s = Session::new(&p, Mock::new(Ui::default(), tape));
        let ok = s.run().is_ok();
        let now = s.backend().now();
        prop_assert_eq!(ok, at <= timeout);
        prop_assert!(now <= timeout);
        if ok { prop_assert!((at..=at+25).contains(&now)); }
        else { prop_assert_eq!(now, timeout); }
    }

    #[test]
    fn click_only_delivered_once_to_unique_live_generation(
        count in 0usize..8, enabled in any::<bool>(), stale in any::<bool>(),
    ) {
        let nodes = (0..count).map(|i| {
            let mut n = Node::new(i as u64, "button", "Go");
            if !enabled { n.states.clear(); }
            n
        }).collect();
        let ui = Ui { window: Some("App".into()), nodes, ..Ui::default() };
        let tape = if stale { vec![Event::at(0, Change::InvalidateOnAct(0))] } else { vec![] };
        let p = Program::parse(r#"{"version":1,"steps":[{"act":{"window":"App","target":{"name":"Go"},"action":"click"}}],"goal":{"window":"App"}}"#).unwrap();
        let mut s = Session::new(&p, Mock::new(ui, tape));
        let ok = count == 1 && enabled && !stale;
        for _ in 0..3 { prop_assert_eq!(s.run().is_ok(), ok); }
        prop_assert_eq!(s.backend().log.len(), usize::from(ok));
    }

    #[test]
    fn fuzz_json_entry_points_and_mutated_valid_seed(
        bytes in prop::collection::vec(any::<u8>(), 0..1024),
        edits in prop::collection::vec((any::<usize>(), 0u8..128), 1..12)
    ) {
        let mut seed = include_bytes!("../examples/export.json").to_vec();
        for (pos, byte) in edits { let i = pos % seed.len(); seed[i] = byte; }
        for data in [&seed, &bytes] {
            let text = String::from_utf8_lossy(data);
            let _ = Patch::parse(&text);
            let _ = Predicate::parse(&text);
            let _ = Query::parse(&text);
            if let Ok(p) = Program::parse(&text) {
                let mut s = Session::new(&p, Mock::default());
                let _ = s.run();
                prop_assert!(s.backend().now() <= 120_000);
            }
        }
    }
}
