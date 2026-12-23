//! The time hearing and speaking go by.
//!
//! Outside tests that is the computer's own clock. A test can hold a clock in its hand
//! instead ([`Clock::manual`]) and move it on by the audio it sends (see
//! [`crate::hear::Paced`]): 20 ms of sound then take 20 ms, however busy the computer
//! is, and "said 300 ms after the request" is exact.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Where "now" comes from. Clones share the same time.
#[derive(Debug, Clone, Default)]
pub struct Clock(Option<Arc<Mutex<Instant>>>);

impl Clock {
    /// A clock that stands still until [`advance`](Self::advance) moves it.
    pub fn manual() -> Self {
        Self(Some(Arc::new(Mutex::new(Instant::now()))))
    }

    pub fn now(&self) -> Instant {
        match &self.0 {
            None => Instant::now(),
            Some(at) => *at.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    /// Move a manual clock on. The computer's clock cannot be moved: nothing happens.
    pub fn advance(&self, by: Duration) {
        if let Some(at) = &self.0 {
            *at.lock().unwrap_or_else(PoisonError::into_inner) += by;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manual_clock_moves_only_by_hand_and_for_every_clone() {
        let c = Clock::manual();
        let other = c.clone();
        let t = c.now();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(other.now(), t);
        c.advance(Duration::from_millis(20));
        assert_eq!(other.now(), t + Duration::from_millis(20));
    }

    #[test]
    fn the_default_clock_is_the_computers() {
        let c = Clock::default();
        let before = Instant::now();
        c.advance(Duration::from_secs(60));
        let now = c.now();
        assert!((before..=Instant::now()).contains(&now));
    }
}
