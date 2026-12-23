//! The pill's state machine. Pure: events and clock ticks go in, replies and
//! side effects come out, and the painter reads the fields.
use parachute_core::ui_event::{ActionKind, Refusal, UiEvent, UiReply};

/// What the pill shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    Hidden,
    Opening,
    Listening,
    Heard,
    PlanCheck,
    Working,
    Approval,
    Error,
    Done,
    Idle,
    Dismissing,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Opening => "opening",
            Self::Listening => "listening",
            Self::Heard => "heard",
            Self::PlanCheck => "plan_check",
            Self::Working => "working",
            Self::Approval => "approval",
            Self::Error => "error",
            Self::Done => "done",
            Self::Idle => "idle",
            Self::Dismissing => "dismissing",
        }
    }

    /// Two-row phases with buttons.
    pub fn expanded(self) -> bool {
        matches!(self, Self::PlanCheck | Self::Approval)
    }
}

/// A clickable part of the pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    /// The round control at the right end: Stop while working, Close otherwise.
    End,
    /// Allow / Okay.
    Primary,
    /// Don't allow / Cancel.
    Secondary,
}

/// The screen-edge glow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aura {
    Off,
    /// Parachute is acting.
    Work,
    /// It waits for an approval in the middle of a task.
    Hold,
}

/// A question to the user with a time-out.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub id: u64,
    pub text: String,
    pub total: f32,
    pub left: f32,
    pub shown_at: f64,
    pub plan: bool,
    /// It spends money: a spoken yes is not enough.
    pub payment: bool,
}

/// Something the caller must do after `apply`, `tick` or `click`.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// Send to every connected agent.
    Reply(UiReply),
    /// Show an action mark.
    Mark {
        rect: [i32; 4],
        label: String,
        kind: ActionKind,
    },
    /// The pill is gone: end the process.
    Quit,
}

/// How long a phase stays up before a calmer one may replace it (seconds).
const HOLD_HEARD: f64 = 0.9;
const HOLD_DONE: f64 = 4.0;
const HOLD_ERROR: f64 = 4.0;
/// A yes in the first moments after a question appears is a mis-click.
pub const CLICK_GUARD: f64 = 0.5;
/// After Esc stopped the work, a second Esc within this time closes the assistant.
pub const ESC_GRACE: f64 = 2.5;
/// How the core begins its words for a task that ran but whose end it could not check.
pub const UNSURE: &str = "I think this is done, but I could not confirm it.";
/// The last word after the user's Stop.
pub const STOPPED: &str = "Stopped. I won’t do anything more.";
const DISMISS_TIME: f64 = 0.22;
/// An opened pill with no event yet becomes the idle pill after this long.
const OPEN_REST: f64 = 8.0;
/// A pill nobody opened as an assistant leaves this long after the result.
const LINGER: f64 = 1.0;

#[derive(Debug, Clone)]
pub struct Model {
    pub phase: Phase,
    /// When the phase began.
    pub since: f64,
    /// Opened as an assistant: stays until dismissed.
    pub persistent: bool,
    pub heard: String,
    pub task: String,
    /// The request the pill is sized for: the same from the words heard to the last step.
    pub fit: String,
    /// `fit` is the request just heard, and its task has not ended yet.
    fit_spoken: bool,
    pub step_index: u32,
    pub step_title: String,
    pub actions: u32,
    pub checking: bool,
    /// What the agent says it is doing right now (a model call, a wait), and since when.
    pub status: String,
    pub status_at: f64,
    pub stopping: bool,
    pub work_started: f64,
    /// When the agent last showed progress (a step, an action, a check).
    pub progress_at: f64,
    /// Raw microphone level, 0..1.
    pub level: f32,
    pub ask: Option<Ask>,
    pub result: String,
    pub result_ok: bool,
    pub error: String,
    hold_until: f64,
    pending: Option<Phase>,
    last_tick: f64,
    agent_escape_at: f64,
    esc_grace_until: f64,
    /// The pointer rests on a question: its countdown stands still.
    pub paused: bool,
    /// The question's action does not fit in the card: it cannot be allowed unread.
    pub ask_clipped: bool,
    /// The question's card was laid out, so [`Model::ask_clipped`] is about this question.
    pub ask_measured: bool,
    /// The user said no (or did not answer): no sign of work until the agent's last word.
    pub refused: bool,
    /// The question that was refused ran out of time: nobody answered it.
    pub no_answer: bool,
    /// It was a yes, but the step did not fit on the card.
    too_long: bool,
    /// What the refused question was about ("Delete"); empty when nothing was refused.
    pub refused_verb: &'static str,
    /// The microphone has been open since the pill was opened.
    pub mic_open: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

impl Model {
    pub fn new() -> Self {
        Self {
            phase: Phase::Hidden,
            since: 0.0,
            persistent: false,
            heard: String::new(),
            task: String::new(),
            fit: String::new(),
            fit_spoken: false,
            step_index: 0,
            step_title: String::new(),
            actions: 0,
            checking: false,
            status: String::new(),
            status_at: 0.0,
            stopping: false,
            work_started: 0.0,
            progress_at: 0.0,
            level: 0.0,
            ask: None,
            result: String::new(),
            result_ok: true,
            error: String::new(),
            hold_until: 0.0,
            pending: None,
            last_tick: 0.0,
            agent_escape_at: -10.0,
            esc_grace_until: -10.0,
            paused: false,
            ask_clipped: false,
            ask_measured: false,
            refused: false,
            no_answer: false,
            too_long: false,
            refused_verb: "",
            mic_open: false,
        }
    }

    /// Parachute is acting on the screen (or waits for a yes in the middle of acting).
    pub fn in_charge(&self) -> bool {
        matches!(self.phase, Phase::Working | Phase::Approval)
    }

    pub fn aura(&self) -> Aura {
        match self.phase {
            // Thinking is not acting: the edge lights when the first step or action comes.
            Phase::Working if self.refused => Aura::Off,
            Phase::Working if self.step_index > 0 || self.actions > 0 || self.checking => Aura::Work,
            Phase::Approval => Aura::Hold,
            _ => Aura::Off,
        }
    }

    /// Should the Escape key belong to Parachute right now?
    pub fn wants_escape(&self, now: f64) -> bool {
        self.in_charge()
            || self.phase == Phase::PlanCheck
            // The task already runs while its words are still being read back.
            || (self.phase == Phase::Heard && self.pending == Some(Phase::Working))
            || now < self.esc_grace_until
    }

    /// What a refused question ends in, in plain words: it says who said no and claims nothing
    /// about the steps before it, which may well have run.
    pub fn refusal(&self) -> String {
        let who = match (self.refused, self.no_answer) {
            _ if self.too_long => "Too long to show in full",
            (true, true) => "No answer",
            (true, false) => "You said no",
            _ => "Not approved",
        };
        // What did not happen, for the one action that was asked about.
        let what = match self.refused_verb {
            "Delete" => "it was not deleted",
            "Remove" => "it was not removed",
            "Run" => "it did not run",
            "Send" => "it was not sent",
            "Post" => "it was not posted",
            "Pay" => "nothing was paid",
            "Call" => "no call was made",
            "Install" => "it was not installed",
            _ => "I stopped there",
        };
        format!("{who}, so {what}.")
    }

    /// Seconds since the work began.
    pub fn elapsed(&self, now: f64) -> f64 {
        (now - self.work_started).max(0.0)
    }

    fn enter(&mut self, phase: Phase, now: f64) {
        self.pending = None;
        if self.phase != phase {
            self.phase = phase;
            self.since = now;
        }
        self.hold_until = now
            + match phase {
                // A long request takes longer to read back.
                Phase::Heard => HOLD_HEARD
                    .max(0.12 * self.heard.split_whitespace().count() as f64 + 0.3)
                    .min(2.6),
                // Long enough to read: 4 s and 40 ms a character, at most 10 s.
                Phase::Done => (HOLD_DONE + 0.04 * self.result.chars().count() as f64).min(10.0),
                Phase::Error => (HOLD_ERROR + 0.04 * self.error.chars().count() as f64).min(10.0),
                _ => 0.0,
            };
    }

    /// Enter `phase`, unless the current one has not been up long enough: then it waits its turn.
    fn go(&mut self, phase: Phase, now: f64) {
        if now < self.hold_until && self.phase != phase {
            self.pending = Some(phase);
        } else {
            self.enter(phase, now);
        }
    }

    fn answer_ask(&mut self, answer: Result<(), Refusal>, out: &mut Vec<Out>) {
        let yes = answer.is_ok();
        if let Some(a) = self.ask.take() {
            if !yes && !a.plan {
                self.refused_verb = crate::layout::verb_of(&a.text);
            }
            out.push(Out::Reply(if a.plan {
                UiReply::PlanReply { id: a.id, ok: yes }
            } else {
                UiReply::ApprovalReply {
                    id: a.id,
                    allow: yes,
                    why: answer.err(),
                }
            }));
        }
    }

    /// The agent works, so its plan was answered (by voice, or in another window): take the card
    /// down before its countdown ends the work on screen. The reply is a no nobody waits for.
    fn plan_is_answered(&mut self, out: &mut Vec<Out>) {
        if self.ask.as_ref().is_some_and(|a| a.plan) {
            self.answer_ask(Err(Refusal::NoAnswer), out);
        }
    }

    fn stop(&mut self, now: f64, from_key: bool, out: &mut Vec<Out>) {
        if from_key && now - self.agent_escape_at < 0.4 {
            return; // the agent's own Escape
        }
        if self.in_charge() || matches!(self.phase, Phase::PlanCheck | Phase::Heard) {
            let was_plan = self.phase == Phase::PlanCheck;
            self.answer_ask(Err(Refusal::Stopped), out);
            out.push(Out::Reply(UiReply::Stop));
            if was_plan {
                self.enter(
                    if self.persistent {
                        Phase::Idle
                    } else {
                        Phase::Dismissing
                    },
                    now,
                );
            } else {
                self.stopping = true;
                // "Stopping…" shows at once, also from a question or from the words just heard.
                if self.phase == Phase::Approval || self.pending == Some(Phase::Working) {
                    self.enter(Phase::Working, now);
                }
            }
            if from_key {
                self.esc_grace_until = now + ESC_GRACE;
            }
        } else if from_key && now < self.esc_grace_until && self.phase != Phase::Hidden {
            self.dismiss(now, out);
        }
    }

    fn dismiss(&mut self, now: f64, out: &mut Vec<Out>) {
        if matches!(self.phase, Phase::Dismissing | Phase::Hidden) {
            return;
        }
        self.answer_ask(Err(Refusal::Stopped), out);
        if self.in_charge() || self.phase == Phase::Heard {
            out.push(Out::Reply(UiReply::Stop));
        }
        out.push(Out::Reply(UiReply::Dismissed));
        self.esc_grace_until = -10.0;
        self.enter(Phase::Dismissing, now);
    }

    /// Feed one event.
    pub fn apply(&mut self, ev: &UiEvent, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        // On the way out, a closing session's last words must not bring the pill back.
        if self.phase == Phase::Dismissing && !matches!(ev, UiEvent::Open | UiEvent::Ping) {
            return out;
        }
        match ev {
            UiEvent::Open => {
                self.persistent = true;
                self.mic_open = false;
                if matches!(self.phase, Phase::Hidden | Phase::Dismissing) {
                    self.enter(Phase::Opening, now);
                }
            }
            UiEvent::Listening => {
                self.level = 0.0;
                self.mic_open = true;
                self.go(Phase::Listening, now);
            }
            UiEvent::Level { level } => self.level = level.clamp(0.0, 1.0),
            UiEvent::Heard { text } => {
                self.heard = text.clone();
                self.fit = text.clone();
                self.fit_spoken = true;
                self.enter(Phase::Heard, now);
            }
            UiEvent::PlanCheck { id, tldr, timeout_ms } => {
                self.answer_ask(Err(Refusal::NoAnswer), &mut out);
                let total = (*timeout_ms as f32 / 1000.0).max(1.0);
                self.ask = Some(Ask {
                    id: *id,
                    text: tldr.clone(),
                    total,
                    left: total,
                    shown_at: now,
                    plan: true,
                    payment: false,
                });
                self.last_tick = now;
                self.enter(Phase::PlanCheck, now);
            }
            UiEvent::Working { task } => {
                self.plan_is_answered(&mut out);
                self.task = task.clone();
                // The task of a spoken request keeps the width the pill already has.
                let spoken = self.fit_spoken && self.fit.chars().count() >= task.chars().count();
                if !spoken {
                    self.fit = task.clone();
                }
                self.status.clear();
                self.status_at = now;
                self.step_index = 0;
                self.step_title.clear();
                self.actions = 0;
                self.checking = false;
                self.stopping = false;
                self.refused = false;
                self.no_answer = false;
                self.too_long = false;
                self.refused_verb = "";
                self.work_started = now;
                self.progress_at = now;
                // New work does not wait for an old result to be read: the result must
                // never stand beside the new task's name. (What was heard keeps its moment.)
                if matches!(self.phase, Phase::Done | Phase::Error) {
                    self.enter(Phase::Working, now);
                } else {
                    self.go(Phase::Working, now);
                }
            }
            UiEvent::Step { index, title } => {
                self.plan_is_answered(&mut out);
                self.step_index = *index;
                self.progress_at = now;
                // The plan for a segment arrives while "Planning the next step" is on show.
                if self.status.starts_with("Planning") || self.status.starts_with("Thinking") {
                    self.status.clear();
                }
                self.step_title = title.clone();
                self.checking = false;
                if !matches!(self.phase, Phase::Working | Phase::Approval)
                    && self.pending != Some(Phase::Working)
                {
                    self.go(Phase::Working, now);
                }
            }
            UiEvent::Action { label, kind, rect } => {
                self.actions += 1;
                self.progress_at = now;
                if let Some(rect) = rect {
                    out.push(Out::Mark {
                        rect: *rect,
                        label: label.clone(),
                        kind: *kind,
                    });
                }
            }
            UiEvent::Doing { text } => {
                self.status = text.clone();
                self.status_at = now;
                self.progress_at = now;
                self.checking = false;
            }
            UiEvent::Checking => {
                self.checking = true;
                self.status.clear();
                self.status_at = now;
                self.progress_at = now;
            }
            UiEvent::Approval {
                id,
                what,
                timeout_ms,
                payment,
            } => {
                self.answer_ask(Err(Refusal::NoAnswer), &mut out);
                let total = (*timeout_ms as f32 / 1000.0).max(1.0);
                self.ask = Some(Ask {
                    id: *id,
                    text: what.clone(),
                    total,
                    left: total,
                    shown_at: now,
                    plan: false,
                    payment: *payment,
                });
                self.ask_measured = false;
                self.last_tick = now;
                self.enter(Phase::Approval, now);
            }
            // Only an approval that is still open: a Stop or a click before it has the last word.
            UiEvent::Answered { id, allow, said }
                if self.ask.as_ref().is_some_and(|a| !a.plan && a.id == *id) =>
            {
                // What does not fit the card cannot be allowed by voice either: nobody could read it.
                let answer = match (allow, said) {
                    (true, _) if self.ask_clipped || !self.ask_measured => Err(Refusal::TooLong),
                    (true, _) => Ok(()),
                    (false, true) => Err(Refusal::Said),
                    (false, false) => Err(Refusal::NoAnswer),
                };
                let allow = answer.is_ok();
                self.refused = !allow;
                self.too_long = answer == Err(Refusal::TooLong);
                self.no_answer = !allow && !said;
                self.answer_ask(answer, &mut out);
                self.progress_at = now;
                self.enter(Phase::Working, now);
            }
            UiEvent::Answered { .. } => {}
            UiEvent::Done {
                ok, summary, text, ..
            } => {
                self.answer_ask(Err(Refusal::NoAnswer), &mut out);
                self.fit_spoken = false;
                // The words for the person, when the sender has them; `summary` only says how it ended.
                let shown = if text.trim().is_empty() { summary } else { text };
                let stopped = self.stopping || summary == parachute_core::agent::STOPPED;
                self.stopping = false;
                self.checking = false;
                // A question nobody answered is a calm "nothing was done", not a failure.
                let plan_refused = !*ok && summary.contains("plan was not approved");
                let unapproved = plan_refused || (!*ok && summary.contains("did not approve"));
                // Not checked is not failed: no red, no "That did not work".
                let unsure = !*ok && shown.starts_with(UNSURE);
                if *ok || stopped || unapproved || unsure {
                    self.result_ok = *ok;
                    self.result = if stopped {
                        STOPPED.into()
                    } else if plan_refused {
                        "Plan cancelled, so nothing was done.".into()
                    } else if unapproved {
                        self.refusal()
                    } else {
                        shown.clone()
                    };
                    self.enter(Phase::Done, now);
                } else {
                    self.error = shown.clone();
                    self.enter(Phase::Error, now);
                }
                self.refused = false;
                self.no_answer = false;
                self.too_long = false;
                self.refused_verb = "";
            }
            UiEvent::Error { message } => {
                self.answer_ask(Err(Refusal::NoAnswer), &mut out);
                self.fit_spoken = false;
                self.error = message.clone();
                self.enter(Phase::Error, now);
            }
            UiEvent::Stopped => self.stopping = true,
            UiEvent::Idle => {
                self.mic_open = true;
                self.go(Phase::Idle, now);
            }
            UiEvent::Dismiss => self.dismiss(now, &mut out),
            UiEvent::StopRequest { from_key } => self.stop(now, *from_key, &mut out),
            UiEvent::AgentKey { chord } => {
                if chord.to_ascii_lowercase().contains("esc") {
                    self.agent_escape_at = now;
                }
            }
            UiEvent::Ping => out.push(Out::Reply(UiReply::Status {
                phase: self.phase.name().into(),
            })),
            UiEvent::Unknown => {}
        }
        out
    }

    /// Advance the clock. `hover` is true while the pointer rests on the pill (pauses a countdown).
    pub fn tick(&mut self, now: f64, hover: bool) -> Vec<Out> {
        let mut out = Vec::new();
        let dt = (now - self.last_tick).clamp(0.0, 0.25) as f32;
        self.last_tick = now;
        if let Some(p) = self.pending
            && now >= self.hold_until
        {
            self.enter(p, now);
        }
        if let Some(a) = &mut self.ask {
            if !hover {
                a.left -= dt;
            }
            self.paused = hover;
            if a.left <= 0.0 {
                let plan = a.plan;
                self.answer_ask(Err(Refusal::NoAnswer), &mut out);
                // A time-out is a no. The agent says what comes next.
                self.refused = !plan;
                self.no_answer = !plan;
                self.enter(if plan { Phase::Idle } else { Phase::Working }, now);
            }
        }
        if self.ask.is_none() {
            self.paused = false;
        }
        // Someone is reading (the pointer rests on the card): the result stays.
        if hover && matches!(self.phase, Phase::Done | Phase::Error) && self.pending.is_none() {
            self.hold_until = self.hold_until.max(now + 1.0);
        }
        match self.phase {
            Phase::Done | Phase::Error if now >= self.hold_until && self.pending.is_none() => {
                if !self.persistent && now > self.hold_until + LINGER {
                    self.enter(Phase::Dismissing, now);
                } else if self.persistent && now > self.hold_until + LINGER {
                    self.enter(Phase::Idle, now);
                }
            }
            // Opened and nothing asked for yet: rest.
            Phase::Opening if now - self.since > OPEN_REST => self.enter(Phase::Idle, now),
            Phase::Dismissing if now - self.since > DISMISS_TIME => {
                self.enter(Phase::Hidden, now);
                out.push(Out::Quit);
            }
            _ => {}
        }
        out
    }

    /// The user clicked a control.
    pub fn click(&mut self, c: Control, now: f64) -> Vec<Out> {
        let mut out = Vec::new();
        match c {
            Control::End if self.in_charge() && !self.stopping => self.stop(now, false, &mut out),
            Control::End => self.dismiss(now, &mut out),
            Control::Primary => {
                if let Some(a) = &self.ask
                    && now - a.shown_at >= CLICK_GUARD
                    && (a.plan || !self.ask_clipped)
                {
                    self.answer_ask(Ok(()), &mut out);
                    // The wait for the answer is not a stalled step.
                    self.progress_at = now;
                    self.enter(Phase::Working, now);
                }
            }
            Control::Secondary => {
                if let Some(a) = &self.ask {
                    let plan = a.plan;
                    self.answer_ask(Err(Refusal::Said), &mut out);
                    self.refused = !plan;
                    self.progress_at = now;
                    self.enter(
                        match (plan, self.persistent) {
                            (true, true) => Phase::Idle,
                            (true, false) => Phase::Dismissing,
                            (false, _) => Phase::Working,
                        },
                        now,
                    );
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn working(m: &mut Model, now: f64) {
        m.apply(
            &UiEvent::Working {
                task: "Open Files".into(),
            },
            now,
        );
    }

    #[test]
    fn a_spoken_task_walks_through_the_phases() {
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        assert_eq!(m.phase, Phase::Opening);
        assert!(m.persistent);
        m.apply(&UiEvent::Listening, 0.3);
        assert_eq!(m.phase, Phase::Listening);
        m.apply(&UiEvent::Level { level: 3.0 }, 0.4);
        assert_eq!(m.level, 1.0);
        m.apply(
            &UiEvent::Heard {
                text: "open files".into(),
            },
            2.0,
        );
        assert_eq!(m.phase, Phase::Heard);
        // Working arrives at once, but the transcript stays readable for a moment.
        working(&mut m, 2.05);
        assert_eq!(m.phase, Phase::Heard);
        assert_eq!(m.aura(), Aura::Off);
        m.tick(2.5, false);
        assert_eq!(m.phase, Phase::Heard);
        m.tick(3.0, false);
        assert_eq!(m.phase, Phase::Working);
        // Thinking is not acting: no glow before the first step.
        assert_eq!(m.aura(), Aura::Off);
        m.apply(
            &UiEvent::Step {
                index: 1,
                title: "open Files".into(),
            },
            3.5,
        );
        assert_eq!(m.aura(), Aura::Work);
        assert_eq!((m.step_index, m.step_title.as_str()), (1, "open Files"));
        let out = m.apply(
            &UiEvent::Action {
                label: "click Documents".into(),
                kind: ActionKind::Click,
                rect: Some([10, 20, 30, 40]),
            },
            4.0,
        );
        assert!(matches!(
            out[0],
            Out::Mark {
                rect: [10, 20, 30, 40],
                ..
            }
        ));
        m.apply(
            &UiEvent::Done {
                ok: true,
                summary: "Documents is open.".into(),
                text: String::new(),
                ms: 1,
            },
            6.0,
        );
        assert_eq!(m.phase, Phase::Done);
        assert_eq!(m.aura(), Aura::Off);
        // The next listening turn waits until the result has been up for a while.
        m.apply(&UiEvent::Listening, 6.1);
        assert_eq!(m.phase, Phase::Done);
        m.tick(9.6, false);
        assert_eq!(m.phase, Phase::Done);
        // 4 s and 40 ms for each of the 18 characters.
        m.tick(10.8, false);
        assert_eq!(m.phase, Phase::Listening);
    }

    #[test]
    fn an_unapproved_action_ends_calmly() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Done {
                ok: false,
                summary: "stopped before a risky action the user did not approve: run `rm x`".into(),
                text: String::new(),
                ms: 1,
            },
            1.0,
        );
        assert_eq!(m.phase, Phase::Done);
        assert_eq!(m.result, "Not approved, so I stopped there.");
    }

    #[test]
    fn approval_times_out_as_no_and_hover_pauses_it() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Approval {
                id: 9,
                what: "click Send".into(),
                timeout_ms: 2000,
                payment: false,
            },
            1.0,
        );
        assert_eq!(m.phase, Phase::Approval);
        assert_eq!(m.aura(), Aura::Hold);
        m.tick(1.0, false);
        // Hovering: the clock does not run.
        for i in 0..40 {
            assert!(m.tick(1.0 + f64::from(i) * 0.1, true).is_empty());
        }
        assert_eq!(m.ask.as_ref().map(|a| a.left), Some(2.0));
        assert!(m.paused);
        let mut out = Vec::new();
        for i in 0..30 {
            out.extend(m.tick(5.0 + f64::from(i) * 0.1, false));
        }
        assert_eq!(
            out,
            vec![Out::Reply(UiReply::ApprovalReply {
                id: 9,
                allow: false,
                why: Some(Refusal::NoAnswer)
            })]
        );
        assert_eq!(m.phase, Phase::Working);
        assert!(m.ask.is_none());
    }

    #[test]
    fn allow_needs_the_click_guard_and_answers_once() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Approval {
                id: 1,
                what: "x".into(),
                timeout_ms: 20_000,
                payment: false,
            },
            1.0,
        );
        assert!(m.click(Control::Primary, 1.2).is_empty(), "too early");
        assert_eq!(
            m.click(Control::Primary, 1.5),
            vec![Out::Reply(UiReply::ApprovalReply {
                id: 1,
                allow: true,
                why: None
            })]
        );
        assert!(m.click(Control::Primary, 1.6).is_empty());
        assert_eq!(m.phase, Phase::Working);
    }

    #[test]
    fn dont_allow_and_plan_cancel() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Approval {
                id: 2,
                what: "x".into(),
                timeout_ms: 20_000,
                payment: false,
            },
            1.0,
        );
        assert_eq!(
            m.click(Control::Secondary, 1.1),
            vec![Out::Reply(UiReply::ApprovalReply {
                id: 2,
                allow: false,
                why: Some(Refusal::Said)
            })]
        );
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        m.apply(
            &UiEvent::PlanCheck {
                id: 3,
                tldr: "I will…".into(),
                timeout_ms: 20_000,
            },
            1.0,
        );
        assert_eq!(m.phase, Phase::PlanCheck);
        assert_eq!(m.aura(), Aura::Off);
        assert_eq!(
            m.click(Control::Secondary, 2.0),
            vec![Out::Reply(UiReply::PlanReply { id: 3, ok: false })]
        );
        assert_eq!(m.phase, Phase::Idle);
    }

    #[test]
    fn stop_button_stops_then_closes() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        assert_eq!(m.click(Control::End, 1.0), vec![Out::Reply(UiReply::Stop)]);
        assert!(m.stopping);
        m.apply(
            &UiEvent::Done {
                ok: false,
                summary: "stopped by the user".into(),
                text: String::new(),
                ms: 0,
            },
            1.2,
        );
        assert_eq!(m.phase, Phase::Done);
        assert_eq!(m.result, "Stopped. I won’t do anything more.");
        // Now the same control closes.
        assert_eq!(m.click(Control::End, 2.0), vec![Out::Reply(UiReply::Dismissed)]);
        assert_eq!(m.phase, Phase::Dismissing);
        // The session's "listening again" arrives late: the pill still leaves.
        m.apply(&UiEvent::Idle, 100.0);
        assert_eq!(m.phase, Phase::Dismissing);
        assert_eq!(m.tick(2.5, false), vec![Out::Quit]);
        assert_eq!(m.phase, Phase::Hidden);
    }

    #[test]
    fn a_question_that_does_not_fit_cannot_be_allowed_and_a_no_shows_no_work() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Step {
                index: 1,
                title: "Find old files".into(),
            },
            0.5,
        );
        let ask = UiEvent::Approval {
            id: 4,
            what: "run `x`".into(),
            timeout_ms: 9000,
            payment: false,
        };
        m.apply(&ask, 1.0);
        m.ask_clipped = true;
        assert!(m.click(Control::Primary, 3.0).is_empty(), "Run is off");
        assert_eq!(m.phase, Phase::Approval);
        assert_eq!(
            m.click(Control::Secondary, 3.5),
            vec![Out::Reply(UiReply::ApprovalReply {
                id: 4,
                allow: false,
                why: Some(Refusal::Said)
            })]
        );
        assert!(m.refused);
        assert_eq!(m.aura(), Aura::Off);
        let c = crate::layout::Content::of(&m, 3.6);
        assert_eq!(c.title, "You said no, so it did not run.");
        assert_eq!(c.end, crate::layout::End::Close);
    }

    #[test]
    fn new_work_replaces_a_result_that_is_still_held() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Done {
                ok: true,
                summary: "Done".into(),
                text: String::new(),
                ms: 1,
            },
            1.0,
        );
        assert_eq!(m.phase, Phase::Done);
        m.apply(&UiEvent::Working { task: "next".into() }, 1.5);
        assert_eq!(m.phase, Phase::Working);
    }

    #[test]
    fn escape_stops_work_and_a_second_escape_dismisses() {
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        assert!(!m.wants_escape(0.0), "Esc belongs to apps while idle");
        working(&mut m, 0.0);
        assert!(m.wants_escape(0.5));
        let out = m.apply(&UiEvent::StopRequest { from_key: true }, 1.0);
        assert_eq!(out, vec![Out::Reply(UiReply::Stop)]);
        m.apply(
            &UiEvent::Done {
                ok: false,
                summary: "stopped by the user".into(),
                text: String::new(),
                ms: 0,
            },
            1.1,
        );
        assert!(m.wants_escape(2.0));
        let out = m.apply(&UiEvent::StopRequest { from_key: true }, 2.0);
        assert_eq!(out, vec![Out::Reply(UiReply::Dismissed)]);
        assert!(!m.wants_escape(2.1));
    }

    #[test]
    fn escape_grace_ends_and_escape_when_idle_does_nothing() {
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        working(&mut m, 0.0);
        m.apply(&UiEvent::StopRequest { from_key: true }, 1.0);
        m.apply(
            &UiEvent::Done {
                ok: false,
                summary: "stopped by the user".into(),
                text: String::new(),
                ms: 0,
            },
            1.1,
        );
        assert!(!m.wants_escape(1.0 + ESC_GRACE + 0.1));
        assert!(m.apply(&UiEvent::StopRequest { from_key: true }, 9.0).is_empty());
        assert_eq!(m.phase, Phase::Done);
    }

    #[test]
    fn the_agents_own_escape_is_not_a_stop() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::AgentKey {
                chord: "Escape".into(),
            },
            1.0,
        );
        assert!(m.apply(&UiEvent::StopRequest { from_key: true }, 1.1).is_empty());
        assert!(!m.stopping);
        // The Stop button and a later Esc still work.
        assert_eq!(
            m.apply(&UiEvent::StopRequest { from_key: true }, 2.0),
            vec![Out::Reply(UiReply::Stop)]
        );
    }

    #[test]
    fn a_failed_task_is_an_error_and_a_transient_pill_leaves() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Done {
                ok: false,
                summary: "The file is missing.".into(),
                text: String::new(),
                ms: 0,
            },
            1.0,
        );
        assert_eq!(m.phase, Phase::Error);
        assert_eq!(m.error, "The file is missing.");
        m.tick(4.0, false);
        assert_eq!(m.phase, Phase::Error);
        // 4 s and 40 ms for each of the 20 characters, then a second more.
        m.tick(7.0, false);
        assert_eq!(m.phase, Phase::Dismissing);
        assert_eq!(m.tick(7.5, false), vec![Out::Quit]);
    }

    #[test]
    fn a_persistent_pill_goes_idle_after_the_result() {
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Done {
                ok: true,
                summary: "ok".into(),
                text: String::new(),
                ms: 0,
            },
            1.0,
        );
        m.tick(5.0, false);
        assert_eq!(m.phase, Phase::Done);
        m.tick(6.2, false);
        assert_eq!(m.phase, Phase::Idle);
    }

    #[test]
    fn a_spoken_answer_closes_the_question_unless_a_stop_came_first() {
        let ask = UiEvent::Approval {
            id: 4,
            what: "run `x`".into(),
            timeout_ms: 20_000,
            payment: false,
        };
        let answered = |allow, said| UiEvent::Answered { id: 4, allow, said };
        let reply = |why: Option<Refusal>| {
            Out::Reply(UiReply::ApprovalReply {
                id: 4,
                allow: why.is_none(),
                why,
            })
        };
        let asked = || {
            let mut m = Model::new();
            working(&mut m, 0.0);
            m.apply(&ask, 1.0);
            m.ask_measured = true;
            m
        };
        let mut m = asked();
        assert_eq!(m.apply(&answered(true, true), 1.2), vec![reply(None)]);
        assert_eq!((m.phase, m.refused), (Phase::Working, false));
        assert!(m.apply(&answered(true, true), 1.3).is_empty(), "answered once");

        let mut m = asked();
        assert_eq!(
            m.apply(&answered(false, true), 1.2),
            vec![reply(Some(Refusal::Said))]
        );
        assert_eq!(m.refusal(), "You said no, so it did not run.");
        let mut m = asked();
        assert_eq!(
            m.apply(&answered(false, false), 1.2),
            vec![reply(Some(Refusal::NoAnswer))]
        );
        assert_eq!(m.refusal(), "No answer, so it did not run.");

        // Esc, then the yes that was still being transcribed.
        let mut m = asked();
        let out = m.apply(&UiEvent::StopRequest { from_key: true }, 1.1);
        assert_eq!(
            out,
            vec![reply(Some(Refusal::Stopped)), Out::Reply(UiReply::Stop)]
        );
        assert!(m.apply(&answered(true, true), 1.2).is_empty());

        // A command that does not fit the card cannot be allowed at all.
        let mut m = asked();
        m.ask_clipped = true;
        assert_eq!(
            m.apply(&answered(true, true), 1.2),
            vec![reply(Some(Refusal::TooLong))]
        );

        assert_eq!(m.refusal(), "Too long to show in full, so it did not run.");

        // A yes to another run's question, which this one replaced.
        let mut m = asked();
        let other = UiEvent::Answered {
            id: 3,
            allow: true,
            said: true,
        };
        assert!(m.apply(&other, 1.2).is_empty());
        assert_eq!(m.phase, Phase::Approval);
    }

    #[test]
    fn dismiss_answers_an_open_question_with_no() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        m.apply(
            &UiEvent::Approval {
                id: 4,
                what: "x".into(),
                timeout_ms: 20_000,
                payment: false,
            },
            1.0,
        );
        let out = m.apply(&UiEvent::Dismiss, 1.5);
        assert_eq!(
            out,
            vec![
                Out::Reply(UiReply::ApprovalReply {
                    id: 4,
                    allow: false,
                    why: Some(Refusal::Stopped)
                }),
                Out::Reply(UiReply::Stop),
                Out::Reply(UiReply::Dismissed)
            ]
        );
    }

    #[test]
    fn a_question_nobody_answered_says_so_and_claims_nothing_about_earlier_steps() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        let ask = UiEvent::Approval {
            id: 1,
            what: "click \"Send\"".into(),
            timeout_ms: 1000,
            payment: false,
        };
        m.apply(&ask, 1.0);
        for i in 0..20 {
            m.tick(1.0 + f64::from(i) * 0.1, false);
        }
        assert_eq!(m.refusal(), "No answer, so it was not sent.");
        m.apply(
            &UiEvent::Done {
                ok: false,
                summary: "stopped before a risky action the user did not approve: click".into(),
                text: String::new(),
                ms: 1,
            },
            3.0,
        );
        assert_eq!(m.result, "No answer, so it was not sent.");
        working(&mut m, 9.0);
        assert!(!m.refused && !m.no_answer);
    }

    #[test]
    fn escape_stops_a_task_whose_words_are_still_on_show() {
        let mut m = Model::new();
        m.apply(
            &UiEvent::Heard {
                text: "open files".into(),
            },
            0.0,
        );
        assert!(!m.wants_escape(0.1), "nothing runs yet: Esc belongs to the app");
        working(&mut m, 0.2);
        assert_eq!(m.phase, Phase::Heard);
        assert!(m.wants_escape(0.3));
        let out = m.apply(&UiEvent::StopRequest { from_key: true }, 0.4);
        assert_eq!(out, vec![Out::Reply(UiReply::Stop)]);
        assert!(m.stopping);
        assert_eq!(m.phase, Phase::Working);
    }

    #[test]
    fn a_result_stays_while_the_pointer_rests_on_it() {
        let mut m = Model::new();
        m.apply(&UiEvent::Error { message: "x".into() }, 0.0);
        for i in 0..200 {
            m.tick(f64::from(i) * 0.1, true);
        }
        assert_eq!(m.phase, Phase::Error);
        m.tick(23.0, false);
        assert_eq!(m.phase, Phase::Dismissing);
    }

    #[test]
    fn ping_reports_the_phase() {
        let mut m = Model::new();
        working(&mut m, 0.0);
        assert_eq!(
            m.apply(&UiEvent::Ping, 0.1),
            vec![Out::Reply(UiReply::Status {
                phase: "working".into()
            })]
        );
    }
    #[test]
    fn the_words_for_the_person_are_shown_not_the_log_summary() {
        let mut m = Model::new();
        let now = 0.0;
        m.apply(&UiEvent::Working { task: "t".into() }, now);
        m.apply(
            &UiEvent::Done {
                ok: false,
                summary: "three failed segments in a row".into(),
                text: "I got stuck: the app did not react the way I expected.".into(),
                ms: 1,
            },
            now,
        );
        assert_eq!(m.phase, Phase::Error);
        assert_eq!(m.error, "I got stuck: the app did not react the way I expected.");
        m.apply(&UiEvent::Working { task: "t".into() }, now);
        m.apply(
            &UiEvent::Done {
                ok: true,
                summary: String::new(),
                text: "Done.".into(),
                ms: 1,
            },
            now,
        );
        assert_eq!((m.phase, m.result.as_str()), (Phase::Done, "Done."));
    }

    /// A plan is up, and the answer comes by voice: the pill hears of it as new events.
    fn plan_up() -> Model {
        let mut m = Model::new();
        m.apply(&UiEvent::Open, 0.0);
        working(&mut m, 1.0);
        m.apply(
            &UiEvent::PlanCheck {
                id: 7,
                tldr: "Open Writer and write.".into(),
                timeout_ms: 30_000,
            },
            3.0,
        );
        assert_eq!(m.phase, Phase::PlanCheck);
        m
    }

    fn tick_until(m: &mut Model, from: f64, to: f64) {
        let mut t = from;
        while t < to {
            m.tick(t, false);
            t += 0.1;
        }
    }

    #[test]
    fn a_plan_answered_by_voice_does_not_time_out_during_the_work() {
        let step = UiEvent::Step {
            index: 1,
            title: "Open Writer".into(),
        };
        let work = UiEvent::Working {
            task: "Open Writer".into(),
        };
        for ev in [step, work] {
            let mut m = plan_up();
            m.apply(&ev, 6.0);
            tick_until(&mut m, 6.0, 45.0);
            assert_eq!(m.phase, Phase::Working, "{ev:?}");
            assert!(m.wants_escape(45.0), "{ev:?}");
            let out = m.apply(&UiEvent::StopRequest { from_key: true }, 45.0);
            assert!(matches!(out[..], [Out::Reply(UiReply::Stop)]), "{ev:?}");
        }
    }

    #[test]
    fn a_plan_nobody_answers_still_times_out() {
        let mut m = plan_up();
        tick_until(&mut m, 3.0, 45.0);
        assert_eq!(m.phase, Phase::Idle);
    }
}
