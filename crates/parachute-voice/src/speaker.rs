//! Speaking in the background: phrases are queued, synthesized and played on a
//! thread of their own, so the agent keeps working while the acknowledgement plays.

use crate::tts::Tts;
use anyhow::Result;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

/// The wall time of the first audible sample, shared between the speaker and its output.
pub type FirstSound = Arc<Mutex<Option<Instant>>>;

/// Where speech goes: a sound card, or nowhere.
pub trait AudioOut {
    /// Queue mono samples at `rate` for playback.
    fn play(&mut self, rate: u32, samples: &[i16]) -> Result<()>;
    /// Block until everything queued has been heard.
    fn drain(&mut self);
}

/// An output that plays nothing. It marks the first sound when samples arrive.
pub struct NullOut(pub FirstSound);

impl AudioOut for NullOut {
    fn play(&mut self, _rate: u32, samples: &[i16]) -> Result<()> {
        if !samples.is_empty()
            && let Ok(mut f) = self.0.lock()
        {
            f.get_or_insert_with(Instant::now);
        }
        Ok(())
    }

    fn drain(&mut self) {}
}

/// Opens the output on the speaker's thread (sound card streams are not `Send`).
pub type Opener = Box<dyn FnOnce(FirstSound) -> Result<Box<dyn AudioOut>> + Send>;

enum Cmd {
    Say(String, Arc<dyn Tts>),
    Wait(Sender<()>),
}

/// A queue of phrases, spoken in order.
pub struct Speaker {
    tx: Option<Sender<Cmd>>,
    first: FirstSound,
    handle: Option<JoinHandle<()>>,
}

impl Speaker {
    /// Start the speaker thread. `open` runs once, on that thread, when the first
    /// phrase arrives; if it fails, speech falls back to [`NullOut`].
    pub fn spawn(open: Opener) -> Self {
        let first: FirstSound = Arc::new(Mutex::new(None));
        let (tx, rx) = channel::<Cmd>();
        let first2 = first.clone();
        let handle = std::thread::spawn(move || {
            let mut open = Some(open);
            let mut out: Option<Box<dyn AudioOut>> = None;
            for cmd in rx {
                match cmd {
                    Cmd::Say(text, tts) => {
                        let out = out.get_or_insert_with(|| {
                            let opener = open.take().expect("opened once");
                            opener(first2.clone()).unwrap_or_else(|e| {
                                eprintln!("parachute: no audio output ({e:#}); speech is muted");
                                Box::new(NullOut(first2.clone()))
                            })
                        });
                        let mut failed = None;
                        let r = tts.speak(&text, &mut |rate, s| match out.play(rate, s) {
                            Ok(()) => true,
                            Err(e) => {
                                failed = Some(e);
                                false
                            }
                        });
                        if let Some(e) = r.err().or(failed) {
                            eprintln!("parachute: could not speak ({}): {e:#}", tts.name());
                        }
                    }
                    Cmd::Wait(done) => {
                        if let Some(o) = out.as_mut() {
                            o.drain();
                        }
                        let _ = done.send(());
                    }
                }
            }
        });
        Self {
            tx: Some(tx),
            first,
            handle: Some(handle),
        }
    }

    /// Queue `text`, spoken with `tts`.
    pub fn say(&self, tts: Arc<dyn Tts>, text: &str) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Say(text.to_string(), tts));
        }
    }

    /// Block until everything queued so far has been spoken.
    pub fn wait(&self) {
        let (done, rx) = channel();
        if let Some(tx) = &self.tx
            && tx.send(Cmd::Wait(done)).is_ok()
        {
            let _ = rx.recv();
        }
    }

    /// When the first sound was played, if any.
    pub fn first_sound(&self) -> Option<Instant> {
        self.first.lock().ok().and_then(|f| *f)
    }

    /// [`first_sound`](Self::first_sound), and re-arm it for the next phrase.
    /// Call after [`wait`](Self::wait) so nothing is playing.
    pub fn take_first_sound(&self) -> Option<Instant> {
        self.first.lock().ok().and_then(|mut f| f.take())
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tts::Sink;

    struct Beep;

    impl Tts for Beep {
        fn name(&self) -> &str {
            "beep"
        }
        fn id(&self) -> String {
            "beep".into()
        }
        fn speak(&self, text: &str, out: Sink) -> Result<()> {
            if text == "fail" {
                anyhow::bail!("no");
            }
            out(16000, &[1; 160]);
            Ok(())
        }
    }

    struct Recorder(Arc<Mutex<Vec<usize>>>, FirstSound);

    impl AudioOut for Recorder {
        fn play(&mut self, _rate: u32, s: &[i16]) -> Result<()> {
            self.1.lock().unwrap().get_or_insert_with(Instant::now);
            self.0.lock().unwrap().push(s.len());
            Ok(())
        }
        fn drain(&mut self) {}
    }

    #[test]
    fn phrases_play_in_order_and_errors_do_not_stop_the_queue() {
        let played = Arc::new(Mutex::new(Vec::new()));
        let p2 = played.clone();
        let sp = Speaker::spawn(Box::new(move |first| Ok(Box::new(Recorder(p2, first)))));
        let t0 = Instant::now();
        sp.say(Arc::new(Beep), "a");
        sp.say(Arc::new(Beep), "fail");
        sp.say(Arc::new(Beep), "b");
        sp.wait();
        assert_eq!(*played.lock().unwrap(), vec![160, 160]);
        assert!(sp.first_sound().unwrap() >= t0);
    }

    #[test]
    fn a_failed_device_falls_back_to_silence() {
        let sp = Speaker::spawn(Box::new(|_| anyhow::bail!("no card")));
        sp.say(Arc::new(Beep), "a");
        sp.wait();
        assert!(sp.first_sound().is_some());
    }
}
