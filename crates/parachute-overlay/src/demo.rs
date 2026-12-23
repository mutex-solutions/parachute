//! A scripted run through every state with no model and no microphone:
//! the self-test of the UI (`parachute overlay --demo`) and the source of the shots.
use crate::state::Control;
use parachute_core::ui_event::{ActionKind, UiEvent};

/// One scripted moment.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Event(UiEvent),
    Click(Control),
}

/// A synthetic voice: the level of a spoken sentence at `t` seconds.
pub fn voice(t: f64) -> f32 {
    let syllable = (t * 7.3).sin().abs() as f32;
    let phrase = (0.5 + 0.5 * (t * 1.9 - 1.2).sin()) as f32;
    let pause = if (1.35..1.6).contains(&(t % 2.1)) {
        0.15
    } else {
        1.0
    };
    (0.25 + 0.75 * syllable) * (0.35 + 0.65 * phrase) * pause
}

/// The timeline: (seconds from the start, step). Listening levels are added by the caller.
pub fn timeline() -> Vec<(f64, Step)> {
    use Step::{Click, Event};
    let e = |t: f64, ev: UiEvent| (t, Event(ev));
    vec![
        e(0.0, UiEvent::Open),
        e(0.9, UiEvent::Listening),
        e(
            4.6,
            UiEvent::Heard {
                text: "Empty the trash and open my Documents folder".into(),
            },
        ),
        e(
            5.6,
            UiEvent::PlanCheck {
                id: 1,
                tldr: "I will open Files, empty the Trash after you confirm, then open the Documents folder."
                    .into(),
                timeout_ms: 12_000,
            },
        ),
        (9.2, Click(Control::Primary)),
        e(
            9.3,
            UiEvent::Working {
                task: "Empty the trash and open Documents".into(),
            },
        ),
        e(
            11.4,
            UiEvent::Step {
                index: 1,
                title: "open Files".into(),
            },
        ),
        e(
            12.2,
            UiEvent::Action {
                label: "open Files".into(),
                kind: ActionKind::Click,
                rect: Some([-1, 300, 120, 34]),
            },
        ),
        e(
            13.6,
            UiEvent::Step {
                index: 2,
                title: "go to Trash".into(),
            },
        ),
        e(
            14.3,
            UiEvent::Action {
                label: "click Trash".into(),
                kind: ActionKind::Click,
                rect: Some([-1, 420, 150, 30]),
            },
        ),
        e(
            15.6,
            UiEvent::Approval {
                id: 2,
                what: "click “Empty Trash” in Files".into(),
                timeout_ms: 9_000,
                payment: false,
            },
        ),
        (20.4, Click(Control::Primary)),
        e(
            20.5,
            UiEvent::Step {
                index: 3,
                title: "open Documents".into(),
            },
        ),
        e(
            21.4,
            UiEvent::Action {
                label: "click Documents".into(),
                kind: ActionKind::Click,
                rect: Some([-1, 360, 150, 30]),
            },
        ),
        e(22.8, UiEvent::Checking),
        e(
            24.3,
            UiEvent::Done {
                ok: true,
                summary: "Trash is empty and Documents is open.".into(),
                text: String::new(),
                ms: 15_000,
            },
        ),
        // The result keeps its reading time (4 s and 40 ms a character), then the pill rests.
        e(28.2, UiEvent::Idle),
        e(
            33.0,
            UiEvent::Error {
                message: "I could not reach the model. Check the connection.".into(),
            },
        ),
        e(37.4, UiEvent::Idle),
        e(40.0, UiEvent::Dismiss),
    ]
}

/// Total length of the demo, seconds.
pub const LENGTH: f64 = 41.3;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Model, Out, Phase};
    use parachute_core::ui_event::UiReply;

    #[test]
    fn the_demo_visits_every_phase_and_ends_hidden() {
        let mut m = Model::new();
        let mut seen = std::collections::HashSet::new();
        let mut replies = Vec::new();
        let mut steps = timeline().into_iter().peekable();
        let mut t = 0.0;
        while t < LENGTH {
            while let Some((at, _)) = steps.peek() {
                if *at > t {
                    break;
                }
                let out = match steps.next() {
                    Some((_, Step::Event(e))) => m.apply(&e, t),
                    Some((_, Step::Click(c))) => m.click(c, t),
                    None => Vec::new(),
                };
                replies.extend(out);
            }
            replies.extend(m.tick(t, false));
            seen.insert(m.phase);
            t += 0.05;
        }
        for p in [
            Phase::Opening,
            Phase::Listening,
            Phase::Heard,
            Phase::PlanCheck,
            Phase::Working,
            Phase::Approval,
            Phase::Done,
            Phase::Idle,
            Phase::Error,
            Phase::Dismissing,
            Phase::Hidden,
        ] {
            assert!(seen.contains(&p), "{p:?} not shown");
        }
        assert!(replies.contains(&Out::Reply(UiReply::PlanReply { id: 1, ok: true })));
        assert!(replies.contains(&Out::Reply(UiReply::ApprovalReply {
            id: 2,
            allow: true,
            why: None
        })));
        assert_eq!(replies.last(), Some(&Out::Quit));
    }

    #[test]
    fn the_voice_is_a_level() {
        for i in 0..400 {
            let v = voice(f64::from(i) * 0.01);
            assert!((0.0..=1.0).contains(&v));
        }
    }
}
