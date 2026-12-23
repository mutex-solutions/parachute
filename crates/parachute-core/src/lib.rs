//! Parachute core: the program language, its runtime and the UI model.
//! No OS code lives here, so it builds for Linux and Android alike. See SPEC.md.
mod language;
mod model;
mod runtime;

pub mod agent;
pub mod mock;
pub mod ui_event;
pub mod view;

pub use language::{Action, MAX_PROGRAM_STEPS, Patch, Predicate, Program, Query, Step};
pub use model::{Backend, DispatchError, Effect, Node, Truth, UNREADABLE, Ui};
pub use runtime::{Failure, Hit, Reason, Session, Stats};
