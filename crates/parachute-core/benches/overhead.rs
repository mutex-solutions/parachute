//! cargo bench --bench overhead. Times batches, not individual instructions.
use parachute_core::{Backend, Node, Predicate, Program, Session, Ui, mock::Mock};
use std::{hint::black_box, time::Instant};

fn measure(label: &str, batches: usize, units: usize, mut batch: impl FnMut()) {
    for _ in 0..batches / 10 {
        batch();
    }
    let mut samples = Vec::new();
    for _ in 0..21 {
        let start = Instant::now();
        for _ in 0..batches {
            batch();
        }
        samples.push(start.elapsed().as_secs_f64() * 1e6 / (batches * units) as f64);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{label:36} median {:8.4} us    p95 {:8.4} us",
        samples[10], samples[19]
    );
}

fn main() {
    for (label, step, count) in [
        ("step/assert window", r#"{"assert":{"window":"Doc"}}"#, 0),
        (
            "step/key + mock log",
            r#"{"key":{"window":"Doc","chord":"Tab"}}"#,
            0,
        ),
        (
            "step/wait already true",
            r#"{"wait_until":{"test":{"window":"Doc"},"timeout_ms":5}}"#,
            0,
        ),
        (
            "step/act last of 128 + mock log",
            r#"{"act":{"window":"Doc","target":{"role":"button","name":"Save"},"action":"click"}}"#,
            128,
        ),
    ] {
        let steps = [step; 256].join(",");
        let program = Program::parse(&format!(
            r#"{{"version":1,"steps":[{steps}],"goal":{{"window":"Doc"}}}}"#
        ))
        .unwrap();
        let ui = Ui {
            window: Some("Doc".into()),
            nodes: (1..=count)
                .map(|i| Node::new(i, "button", if i == count { "Save" } else { "Back" }))
                .collect(),
            ..Ui::default()
        };
        measure(label, if count == 0 { 1200 } else { 50 }, 257, || {
            let mut session = Session::new(black_box(&program), Mock::new(ui.clone(), vec![]));
            let stats = session.run().unwrap();
            assert_eq!(stats.steps, 257);
            black_box((stats, session.backend().snapshot(), &session.backend().log));
        });
    }
    let guard = Predicate::parse(r#"{"exists":{"role":"button","name":"Save","state":"enabled"}}"#)
        .unwrap();
    for count in [1, 128, 1024] {
        let ui = Ui {
            nodes: (1..=count)
                .map(|i| Node::new(i, "button", if i == count { "Save" } else { "Back" }))
                .collect(),
            ..Ui::default()
        };
        measure(
            &format!("guard/exists last of {count}"),
            2_000_000 / (count as usize + 8),
            1,
            || {
                black_box(black_box(&guard).eval(black_box(&ui)));
            },
        );
    }
}
