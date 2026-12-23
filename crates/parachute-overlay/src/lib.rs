//! Parachute's on-screen experience on Wayland: the pill at the top centre,
//! the screen-edge glow while Parachute is in charge, and marks where it acts.
//!
//! Layer-shell surfaces drawn on the CPU (smithay-client-toolkit + tiny-skia +
//! cosmic-text). The agent talks to it with the JSON-lines protocol in
//! `parachute_core::ui_event`; see <https://mutex.solutions/docs/parachute/use/the-pill/>.
// Pixel and palette maths index several arrays by the same counter.
#![allow(clippy::needless_range_loop)]

pub mod anim;
pub mod aura;
pub mod client;
pub mod demo;
pub mod drift;
pub mod hypr;
pub mod layout;
pub mod mark;
pub mod paint;
pub mod scene;
pub mod shots;
pub mod spring;
pub mod state;
pub mod text;
pub mod theme;
mod wl;

pub use wl::{Options, run};
