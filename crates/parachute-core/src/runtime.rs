use crate::{Action, Backend, DispatchError, Effect, Patch, Predicate, Program, Query, Step, Truth, Ui};
use serde::Serialize;
use serde_json::{Value, json};

const POLL_MS: u64 = 25;
const SESSION_MS: u64 = 120_000;
const MAX_STEPS: u32 = 4096;
const MAX_PATCHES: u32 = 3;

#[derive(Debug, Default, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Stats {
    pub steps: u32,
    pub guards: u32,
    pub acknowledged: u32,
    pub patches: u32,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Assertion,
    Unknown,
    Timeout,
    WrongWindow,
    Missing,
    Ambiguous,
    Disabled,
    Dispatch(DispatchError),
    LoopLimit,
    Budget,
    Clock,
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub failure: u32,
    pub path: String,
    pub clause: Value,
    pub reason: Reason,
    pub observed: Option<Truth>,
    pub at_ms: u64,
    pub elapsed_ms: u64,
    pub stats: Stats,
    pub repairable: bool,
}

#[derive(Debug, Serialize)]
pub struct Hit {
    pub role: String,
    pub name: String,
    pub enabled: bool,
    pub focused: bool,
}

#[derive(Clone, Copy)]
enum Block {
    Steps,
    Then,
    Else,
    Body,
    Patch,
    Replacement,
}

impl Block {
    fn label(self) -> &'static str {
        match self {
            Self::Steps => "steps",
            Self::Then => "then",
            Self::Else => "else",
            Self::Body => "body",
            Self::Patch => "patch",
            Self::Replacement => "replacement",
        }
    }
}

struct Frame<'p> {
    block: Block,
    steps: &'p [Step],
    pc: usize,
    iteration: u32,
}

impl<'p> Frame<'p> {
    fn new(block: Block, steps: &'p [Step]) -> Self {
        Self {
            block,
            steps,
            pc: 0,
            iteration: 0,
        }
    }

    fn next(&mut self) {
        self.pc += 1;
        self.iteration = 0;
    }
}

/// Holds the exact continuation; callers retain the validated program and patches.
pub struct Session<'p, B> {
    backend: B,
    stack: Vec<Frame<'p>>,
    deadline: u64,
    stats: Stats,
    paused: Option<Failure>,
    pulls: u8,
    observed: Option<Truth>,
    /// Index of this program's first step in the whole reply (streamed parts start later).
    offset: usize,
    /// Whether the last top-level step is the goal assertion.
    goal_last: bool,
}

impl<'p, B: Backend> Session<'p, B> {
    pub fn new(program: &'p Program, backend: B) -> Self {
        Self {
            deadline: backend.now().saturating_add(SESSION_MS),
            backend,
            stack: vec![Frame::new(Block::Steps, &program.0)],
            stats: Stats::default(),
            paused: None,
            pulls: 0,
            observed: None,
            offset: 0,
            goal_last: true,
        }
    }

    /// A session for one part of a streamed program: its steps start at `offset` in the whole
    /// program, and its last step is the goal only if `goal_last`. Failure paths use these.
    pub fn part(program: &'p Program, backend: B, offset: usize, goal_last: bool) -> Self {
        let mut s = Self::new(program, backend);
        s.offset = offset;
        s.goal_last = goal_last;
        s
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn into_backend(self) -> B {
        self.backend
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// No implicit retry: a second run while paused returns the same failure.
    pub fn run(&mut self) -> Result<Stats, &Failure> {
        while self.paused.is_none() {
            let Some(frame) = self.stack.last() else {
                return Ok(self.stats);
            };
            let Some(step) = frame.steps.get(frame.pc) else {
                let done = self.stack.pop().unwrap();
                match done.block {
                    Block::Then | Block::Else | Block::Replacement => self.stack.last_mut().unwrap().next(),
                    // Re-evaluate the loop header or retry the repaired step.
                    Block::Body | Block::Patch | Block::Steps => (),
                }
                continue;
            };
            let start = self.backend.now();
            self.observed = None;
            let result = if self.stats.steps == MAX_STEPS || start > self.deadline {
                Err(Reason::Budget)
            } else {
                self.stats.steps += 1;
                self.execute(step)
            };
            if let Err(reason) = result {
                self.paused = Some(self.failure(step, reason, start));
            }
        }
        Err(self.paused.as_ref().unwrap())
    }

    fn execute(&mut self, step: &'p Step) -> Result<(), Reason> {
        match step {
            Step::Assert(p) => {
                if !self.test(p)? {
                    return Err(Reason::Assertion);
                }
            }
            Step::WaitUntil {
                test,
                timeout_ms,
                stable_ms,
            } => self.wait(test, *timeout_ms, *stable_ms)?,
            Step::If {
                test,
                then,
                otherwise,
            } => {
                let branch = if self.test(test)? {
                    Frame::new(Block::Then, then)
                } else {
                    Frame::new(Block::Else, otherwise)
                };
                self.stack.push(branch);
                return Ok(());
            }
            Step::While { test, body, max } => {
                if self.test(test)? {
                    let frame = self.stack.last_mut().unwrap();
                    if frame.iteration == *max {
                        return Err(Reason::LoopLimit);
                    }
                    frame.iteration += 1;
                    self.stack.push(Frame::new(Block::Body, body));
                    return Ok(());
                }
            }
            _ => {
                self.backend.refresh();
                let mut effect = resolve(self.backend.snapshot(), step);
                if effect.is_err() && self.backend.snapshot().partial {
                    // Something in the window gave no answer; often it does a moment later.
                    self.backend.refresh();
                    effect = resolve(self.backend.snapshot(), step);
                }
                let effect = effect?;
                self.backend.dispatch(effect).map_err(Reason::Dispatch)?;
                self.stats.acknowledged += 1;
            }
        }
        self.stack.last_mut().unwrap().next();
        Ok(())
    }

    fn test(&mut self, p: &Predicate) -> Result<bool, Reason> {
        self.stats.guards += 1;
        self.backend.refresh();
        let truth = p.eval(self.backend.snapshot());
        self.observed = Some(truth);
        match truth {
            Truth::True => Ok(true),
            Truth::False => Ok(false),
            Truth::Unknown => Err(Reason::Unknown),
        }
    }

    fn wait(&mut self, test: &Predicate, timeout: u64, stable: u64) -> Result<(), Reason> {
        let start = self.backend.now();
        if start > self.deadline {
            return Err(Reason::Budget);
        }
        let end = start.saturating_add(timeout).min(self.deadline);
        let (mut previous, mut current) = (Vec::new(), Vec::new());
        let mut since = start;
        let mut entry = true;
        loop {
            // Read first, then take the time: a slow read must not overshoot the wake-up.
            self.backend.refresh();
            let now = self.backend.now();
            self.stats.guards += 1;
            current.clear();
            let truth = test.observe(self.backend.snapshot(), &mut |t, id| {
                if stable != 0 {
                    current.push((t, id));
                }
            });
            self.observed = Some(truth);
            let mut wake = now.saturating_add(POLL_MS).min(end);
            // What a slow read shows only after the deadline came too late. The read at entry
            // counts however long it took.
            if truth == Truth::True && (now <= end || entry) {
                if current != previous {
                    since = now;
                }
                if now - since >= stable {
                    return Ok(());
                }
                wake = wake.min(since.saturating_add(stable));
            }
            if now >= end {
                return Err(if end - start < timeout {
                    Reason::Budget
                } else {
                    Reason::Timeout
                });
            }
            entry = false;
            std::mem::swap(&mut previous, &mut current);
            self.backend.advance(wake);
            if self.backend.now() <= now || self.backend.now() > wake {
                return Err(Reason::Clock);
            }
        }
    }

    fn failure(&self, step: &Step, reason: Reason, start: u64) -> Failure {
        let mut path = String::new();
        for (i, frame) in self.stack.iter().enumerate() {
            if i == 0 && self.goal_last && frame.pc + 1 == frame.steps.len() {
                path.push_str("/goal");
            } else {
                let pc = if i == 0 { frame.pc + self.offset } else { frame.pc };
                path.push_str(&format!("/{}/{pc}", frame.block.label()));
            }
            if frame.iteration > 0 {
                path.push_str(&format!("#{}", frame.iteration));
            }
        }
        let clause = match step {
            Step::If { test, .. } => json!({"if": {"test": test}}),
            Step::While { test, max, .. } => json!({"while": {"test": test, "max": max}}),
            Step::Act {
                target,
                window,
                action: Action::SetValue(_),
            } => {
                json!({"act": {"window":window, "target":target, "action":{"set_value":"[redacted]"}}})
            }
            Step::Type { window, .. } => json!({"type": {"window": window, "text": "[redacted]"}}),
            _ => json!(step),
        };
        Failure {
            failure: self.stats.patches + 1,
            path,
            clause,
            reason,
            observed: self.observed,
            at_ms: self.backend.now(),
            elapsed_ms: self.backend.now().saturating_sub(start),
            stats: self.stats,
            repairable: self.stats.patches < MAX_PATCHES
                && self.stats.steps < MAX_STEPS
                && !matches!(
                    reason,
                    Reason::LoopLimit
                        | Reason::Budget
                        | Reason::Clock
                        | Reason::Dispatch(DispatchError::Indeterminate)
                ),
        }
    }

    fn pull(&mut self) -> Result<&Ui, String> {
        if self.paused.is_none() || self.pulls >= 8 {
            return Err("not paused or pull budget exhausted".into());
        }
        self.pulls += 1;
        self.backend.refresh();
        Ok(self.backend.snapshot())
    }

    pub fn probe(&mut self, predicate: &str) -> Result<Truth, String> {
        Ok(Predicate::parse(predicate)?.eval(self.pull()?))
    }

    pub fn find(&mut self, query: &str) -> Result<Vec<Hit>, String> {
        let query = Query::parse(query)?;
        let ui = self.pull()?;
        if ui.unavailable {
            return Err("unknown".into());
        }
        Ok(ui
            .nodes
            .iter()
            .filter(|n| n.matches(&query))
            .take(3)
            .map(|n| Hit {
                name: n.name.chars().take(64).collect(),
                role: n.role.chars().take(32).collect(),
                enabled: n.states.contains("enabled"),
                focused: ui.focus == Some(n.id),
            })
            .collect())
    }

    /// Repair only the failed dynamic occurrence, never the completed prefix.
    pub fn patch(&mut self, patch: &'p Patch) -> Result<(), &'static str> {
        let failure = self.paused.as_ref().ok_or("not paused")?;
        let (id, replace, steps) = patch.parts();
        if !failure.repairable || id != failure.failure {
            return Err("terminal or stale failure");
        }
        if replace {
            let frame = self.stack.last_mut().unwrap();
            if !matches!(
                frame.steps[frame.pc],
                Step::Act { .. }
                    | Step::Key { .. }
                    | Step::Type { .. }
                    | Step::Open(_)
                    | Step::Switch(_)
                    | Step::Call(_)
                    | Step::Shell(_)
            ) {
                return Err("cannot replace a contract or control step");
            }
        }
        let block = if replace { Block::Replacement } else { Block::Patch };
        self.stack.push(Frame::new(block, steps));
        self.stats.patches += 1;
        self.paused = None;
        self.pulls = 0;
        Ok(())
    }
}

fn resolve(ui: &Ui, step: &Step) -> Result<Effect, Reason> {
    match step {
        Step::Act { window, .. } | Step::Key { window, .. } | Step::Type { window, .. } => {
            if ui.unavailable {
                return Err(Reason::Unknown);
            }
            if !ui.in_window(window) {
                return Err(Reason::WrongWindow);
            }
        }
        _ => (),
    }
    Ok(match step {
        Step::Act {
            window,
            target,
            action,
        } => {
            let missing = if ui.partial {
                Reason::Unknown
            } else {
                Reason::Missing
            };
            // A name that is on screen as given ("Open File…") is that node, not also every
            // longer one that starts like it.
            let exact = ui
                .nodes
                .iter()
                .any(|n| n.matches(target) && n.has_exact_name(target));
            let mut hits = ui
                .nodes
                .iter()
                .filter(|n| n.matches(target) && (!exact || n.has_exact_name(target)));
            let node = match target.nth {
                // The planner chose one of several identical nodes by its place in the view.
                Some(n) => hits.nth(n as usize - 1).ok_or(missing)?,
                None => {
                    let node = hits.next().ok_or(missing)?;
                    // Part of the window was not read: a twin may be there.
                    if ui.partial || hits.next().is_some() {
                        return Err(Reason::Ambiguous);
                    }
                    node
                }
            };
            if !node.states.contains("enabled") {
                return Err(Reason::Disabled);
            }
            Effect::Act {
                window: window.clone(),
                id: node.id,
                action: action.clone(),
            }
        }
        Step::Key { window, chord } => Effect::Key {
            window: window.clone(),
            chord: chord.clone(),
        },
        Step::Type { window, text } => Effect::Type {
            window: window.clone(),
            text: text.clone(),
        },
        Step::Call(name) => Effect::Call(name.clone()),
        Step::Shell(cmd) => Effect::Shell(cmd.clone()),
        Step::Open(target) => Effect::Open(target.clone()),
        Step::Switch(target) => Effect::Switch(target.clone()),
        _ => unreachable!("only effect steps are resolved"),
    })
}
