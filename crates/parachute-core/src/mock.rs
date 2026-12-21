//! Deterministic event tape. Nothing here opens a real target or touches a GUI.
use crate::{Action, Backend, DispatchError, Effect, Node, Ui};
use std::collections::{BTreeSet, VecDeque};

#[derive(Debug, Clone)]
pub enum Change {
    Noise,
    Window(String),
    Put(Node),
    Remove(u64),
    Focus(Option<u64>),
    File(String, bool),
    Unavailable(bool),
    /// Remove this generation between resolution and the next node dispatch.
    InvalidateOnAct(u64),
    LoseNextAck,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub at: u64,
    pub notify: bool,
    pub change: Change,
}

impl Event {
    pub fn at(at: u64, change: Change) -> Self {
        Self {
            at,
            notify: true,
            change,
        }
    }
    pub fn silent(at: u64, change: Change) -> Self {
        Self {
            at,
            notify: false,
            change,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Mock {
    ui: Ui,
    now: u64,
    tape: VecDeque<Event>,
    invalidate: Option<u64>,
    lose_ack: bool,
    pub skills: BTreeSet<String>,
    pub log: Vec<(u64, Effect)>,
}

impl Mock {
    pub fn new(ui: Ui, mut events: Vec<Event>) -> Self {
        events.sort_by_key(|e| e.at);
        let mut mock = Self {
            ui,
            tape: events.into(),
            ..Self::default()
        };
        mock.advance(0);
        mock
    }

    fn apply(&mut self, change: Change) {
        let ui = &mut self.ui;
        match change {
            Change::Noise => (),
            Change::Window(title) => {
                ui.window = Some(title);
                ui.nodes.clear();
                ui.focus = None;
            }
            Change::Put(node) => {
                if let Some(old) = ui.nodes.iter_mut().find(|n| n.id == node.id) {
                    *old = node;
                } else {
                    ui.nodes.push(node);
                }
            }
            Change::Remove(id) => {
                ui.nodes.retain(|n| n.id != id);
                if ui.focus == Some(id) {
                    ui.focus = None;
                }
            }
            Change::Focus(id) => ui.focus = id,
            Change::File(path, true) => {
                ui.files.insert(path);
            }
            Change::File(path, false) => {
                ui.files.remove(&path);
            }
            Change::Unavailable(b) => ui.unavailable = b,
            Change::InvalidateOnAct(id) => self.invalidate = Some(id),
            Change::LoseNextAck => self.lose_ack = true,
        }
    }
}

impl Backend for Mock {
    fn now(&self) -> u64 {
        self.now
    }
    fn snapshot(&self) -> &Ui {
        &self.ui
    }

    fn advance(&mut self, until: u64) {
        let mut wake = until.max(self.now);
        while self.tape.front().is_some_and(|e| e.at <= wake) {
            let event = self.tape.pop_front().unwrap();
            if event.notify {
                wake = event.at;
            }
            self.apply(event.change);
        }
        self.now = wake;
    }

    fn dispatch(&mut self, effect: Effect) -> Result<(), DispatchError> {
        use DispatchError::*;
        match &effect {
            Effect::Act { window, id, action } => {
                if let Some(stale) = self.invalidate.take() {
                    self.apply(Change::Remove(stale));
                }
                if self.ui.unavailable || self.ui.window.as_ref() != Some(window) {
                    return Err(Stale);
                }
                let node = self
                    .ui
                    .nodes
                    .iter_mut()
                    .find(|n| n.id == *id)
                    .ok_or(Stale)?;
                if !node.states.contains("enabled") {
                    return Err(Denied);
                }
                match action {
                    Action::Focus => self.ui.focus = Some(*id),
                    Action::SetValue(s) if node.states.contains("editable") => {
                        node.value.clone_from(s)
                    }
                    Action::SetValue(_) => return Err(Denied),
                    Action::Click => (),
                }
            }
            Effect::Key { window, .. } | Effect::Type { window, .. }
                if self.ui.unavailable || self.ui.window.as_ref() != Some(window) =>
            {
                return Err(Stale);
            }
            Effect::Call(name) if !self.skills.contains(name) => return Err(Denied),
            _ => (),
        }
        self.log.push((self.now, effect));
        if std::mem::take(&mut self.lose_ack) {
            Err(Indeterminate)
        } else {
            Ok(())
        }
    }
}
