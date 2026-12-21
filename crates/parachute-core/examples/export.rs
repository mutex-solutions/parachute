use parachute_core::{
    Backend, Node, Patch, Program, Session, Ui,
    mock::{Change::*, Event, Mock},
};

fn main() {
    let program = Program::parse(include_str!("export.json")).unwrap();
    let button = |id| Put(Node::new(id, "button", "Continue"));
    let mut mock = Mock::new(
        Ui::default(),
        vec![
            Event::at(12, Window("Editor".into())),
            Event::at(75, Noise),
            Event::at(160, Window("Export options".into())),
            Event::at(165, button(1)),
            Event::at(168, InvalidateOnAct(1)),
            Event::at(190, button(2)),
            Event::at(205, Window("Editor".into())),
            Event::silent(217, File("out.pdf".into(), true)),
        ],
    );
    mock.skills.insert("export_pdf".into());
    let mut session = Session::new(&program, mock);
    let failure = session.run().unwrap_err();
    println!("{}", serde_json::to_string_pretty(failure).unwrap());
    println!("find: {:?}", session.find(r#"{"role":"button"}"#).unwrap());
    let patch = Patch::parse(
        r#"{
        "failure":1, "steps":[{"wait_until":{
            "test":{"exists":{"role":"button","name":"Continue"}},"timeout_ms":100
        }}]
    }"#,
    )
    .unwrap();
    session.patch(&patch).unwrap();
    let stats = session.run().unwrap();
    println!("confirmed at {} ms: {stats:?}", session.backend().now());
    println!("mock log: {:?}", session.backend().log);
}
