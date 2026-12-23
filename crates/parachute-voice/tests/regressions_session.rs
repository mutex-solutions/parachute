// SPDX-License-Identifier: Apache-2.0
//! More regressions from the cross-check: keys, echoes and failures around a session.
use anyhow::Result;
use parachute_voice::{
    clock::Clock,
    control::{self, Claim, Control, Phase},
    hear::{self, Ended, HearOptions, Paced, hear},
    pcm::RATE,
    session::{Ear, Mode, WorkVerdict},
    speaker::{AudioOut, Speaker, Voice},
    stt::Stt,
    tts::{self, Tts},
    utterance,
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
/// A path for this test's files and sockets (relative: socket paths are limited to 108 bytes).
fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new("../../target/tmp");
    std::fs::create_dir_all(dir).unwrap();
    dir.join(format!("{}-{name}", std::process::id()))
}
/// How long to wait for what must come: only a hang takes this long.
const PATIENCE: Duration = Duration::from_secs(60);
const ACK: &str = "On it.";
const MISSED: &str = "Sorry, I didn't catch that.";
fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}
fn wait(n: u64) {
    thread::sleep(ms(n))
}
fn flag() -> Arc<AtomicBool> {
    Arc::default()
}
fn sock(name: &str) -> std::path::PathBuf {
    tmp(name)
}
fn owner(name: &str) -> (std::path::PathBuf, Control) {
    let p = sock(name);
    match control::claim(&p, "toggle").unwrap() {
        Claim::Owner(c) => (p, c),
        Claim::Sent(_) => panic!(),
    }
}
fn wave(n: usize, amp: i16) -> Vec<i16> {
    (0..n * 16)
        .map(|i| if i % 32 < 16 { amp } else { -amp })
        .collect()
}
fn clip() -> Vec<i16> {
    [wave(120, 0), wave(300, 9000), wave(1080, 0)].concat()
}
fn feed(tx: &Sender<Vec<i16>>, v: &[i16]) {
    for c in v.chunks(320) {
        let _ = tx.send(c.to_vec());
    }
}
type F = Box<dyn Fn(&[i16]) -> Result<String> + Send + Sync>;
struct Stub(F, AtomicUsize);
impl Stub {
    fn new(f: impl Fn(&[i16]) -> Result<String> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self(Box::new(f), AtomicUsize::new(0)))
    }
}
impl Stt for Stub {
    fn name(&self) -> &str {
        "stub"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, s: &[i16], _: u32) -> Result<String> {
        self.1.fetch_add(1, SeqCst);
        (self.0)(s)
    }
}

// ---- N1: a key press while the last sentence is being transcribed ----
/// (stale empty stops delivered after the work, rounds)
fn key_during_stt(press: bool) -> (usize, usize) {
    let mut stale = 0;
    for i in 0..20 {
        let (p, c) = owner(&format!("n1-{press}-{i}"));
        c.set(Phase::Listening);
        let (go, gate) = channel::<()>();
        let (inn, entered) = channel::<()>();
        let gate = Mutex::new(gate);
        let inn = Mutex::new(inn);
        let stt = Stub::new(move |_| {
            let _ = inn.lock().unwrap().send(());
            let _ = gate.lock().unwrap().recv_timeout(PATIENCE);
            Ok("Open the files app.".into())
        });
        let (source, rx) = Paced::new(&Clock::default());
        let ear = Ear::spawn(
            rx,
            stt,
            HearOptions {
                no_speech_s: None,
                ..Default::default()
            },
            c.stop.clone(),
            c.signals.cancel.clone(),
        );
        assert!(source.play(&clip()));
        entered.recv_timeout(PATIENCE).unwrap(); // the turn has closed by itself
        if press {
            assert_eq!(control::send(&p, "toggle").unwrap().unwrap(), "stopped");
            if i % 2 == 0 {
                assert!(source.settle()); // the ear sees the key before the transcript comes
            }
        }
        go.send(()).unwrap();
        let h = ear.next(&|| false).unwrap().unwrap(); // listen.rs:279
        assert_eq!(h.text, "Open the files app.");
        c.set(Phase::Working); // :295, :339
        ear.work(None); // :340
        assert!(source.settle()); // the work: it lasts until the ear has seen the key
        ear.set_mode(Mode::Request); // :398
        c.set(Phase::Listening);
        drop(source);
        // Everything the ear still hands over, up to the recording the closed source ends.
        let mut stopped = false;
        while let Some(next) = ear.next(&|| false) {
            stopped |= next.is_ok_and(|h| h.ended == Ended::Stopped);
        }
        stale += usize::from(stopped); // listen.rs:307 breaks out of the session here
    }
    (stale, 20)
}
#[test]
fn n1_control_no_press() {
    assert_eq!(key_during_stt(false).0, 0);
}
#[test]
fn n1_key_during_stt_closes_session_after_task() {
    let (stale, n) = key_during_stt(true);
    assert_eq!(
        stale, 0,
        "session would close after the task in {stale} of {n} rounds"
    );
}

// ---- N3: "Sorry, I didn't catch that." heard by the open microphone ----
struct Loud(Arc<Mutex<VecDeque<i16>>>, Arc<AtomicBool>);
impl AudioOut for Loud {
    fn play(&mut self, _: u32, s: &[i16]) -> Result<()> {
        self.0.lock().unwrap().extend(s);
        Ok(())
    }
    fn drain(&mut self) {
        while !self.1.load(SeqCst) && !self.0.lock().unwrap().is_empty() {
            wait(5)
        }
    }
    fn clear(&mut self) {
        self.0.lock().unwrap().clear()
    }
}
struct Phrase; // 1.2 s of "speech" at -16 dBFS or so
impl Tts for Phrase {
    fn name(&self) -> &str {
        "phrase"
    }
    fn id(&self) -> String {
        "phrase".into()
    }
    fn speak(&self, _: &str, out: tts::Sink) -> Result<()> {
        out(RATE, &wave(1200, 5000));
        Ok(())
    }
}
/// One user utterance (amp 9000), then only Parachute's own voice (amp 5000) over the
/// loudspeaker. The driver is listen.rs:275-321 for a session. Returns how often it said
/// "Sorry" until `secs` of sound after the first time.
fn sorry_count(stt: Arc<Stub>, secs: u64) -> usize {
    let clock = Clock::manual();
    let air = Arc::new(Mutex::new(VecDeque::new()));
    let a = air.clone();
    let quit = flag();
    let q0 = quit.clone();
    let sp = Speaker::spawn_on(clock.clone(), Box::new(move |_| Ok(Box::new(Loud(a, q0)))));
    let (source, rx) = Paced::new(&clock);
    let q = quit.clone();
    let pump = thread::spawn(move || {
        let user = [wave(200, 0), wave(500, 9000)].concat();
        let mut user = user.chunks(320).map(<[i16]>::to_vec).collect::<VecDeque<_>>();
        while !q.load(SeqCst) {
            let mut c = user.pop_front().unwrap_or_else(|| vec![0; 320]);
            c.resize(320, 0);
            {
                let mut a = air.lock().unwrap();
                for s in c.iter_mut() {
                    *s = s.saturating_add(a.pop_front().unwrap_or(0));
                }
            }
            if !source.send(&c) {
                break;
            }
            // Four times as fast as life. The speech-to-text and the speaker do not go
            // by the clock: this is their share of the time.
            wait(5);
        }
    });
    let ear = Ear::spawn(
        rx,
        stt,
        HearOptions {
            no_speech_s: None,
            voice: Some(sp.voice()),
            clock: clock.clone(),
            ..Default::default()
        },
        flag(),
        flag(),
    );
    let mut first = None;
    let mut n = 0;
    let over = |first: Option<Instant>| first.is_some_and(|t| clock.now() > t + Duration::from_secs(secs));
    let hang = Instant::now() + 3 * PATIENCE;
    while let Some(r) = ear.next(&|| over(first) || Instant::now() > hang) {
        let sorry = match &r {
            Err(_) => true,                                                           // :281-283
            Ok(h) => h.text.is_empty() && h.ended != Ended::NoSpeech && !h.echo_only, // :306-315
        };
        if sorry {
            n += 1;
            first.get_or_insert(clock.now());
            sp.say(Arc::new(Phrase), MISSED);
        }
        if over(first) {
            break;
        }
    }
    quit.store(true, SeqCst);
    pump.join().unwrap();
    n
}
fn is_user(s: &[i16]) -> bool {
    s.iter().any(|v| *v > 8000)
}
#[test]
fn n3_control_echo_transcribed_well() {
    let stt = Stub::new(|s| {
        if is_user(s) {
            anyhow::bail!("HTTP 503")
        } else {
            Ok(MISSED.into())
        }
    });
    assert_eq!(sorry_count(stt, 12), 1);
}
#[test]
fn n3a_stt_down_loops_forever() {
    let stt = Stub::new(|_| anyhow::bail!("HTTP 503"));
    let n = sorry_count(stt.clone(), 20);
    assert_eq!(
        n,
        1,
        "one utterance, server down: said \"Sorry...\" {n} times in 20 s, {} requests",
        stt.1.load(SeqCst)
    );
}
#[test]
fn n3b_echo_as_noise_tag_loops() {
    let stt = Stub::new(|s| Ok(if is_user(s) { "(coughing)" } else { "[BLANK_AUDIO]" }.into()));
    let n = sorry_count(stt.clone(), 20);
    assert_eq!(
        n,
        1,
        "one cough: said \"Sorry...\" {n} times in 20 s, {} requests",
        stt.1.load(SeqCst)
    );
}

// ---- N4: a misheard acknowledgement restarts the task ----
#[test]
fn n4_misheard_ack_is_a_continuation() {
    let mut bad = vec![];
    for heard in ["On it.", "Onit.", "Own it.", "Audit.", "Honored."] {
        let voice = Voice::silent();
        let cancel = flag();
        let stt = Stub::new(move |_| Ok(heard.into()));
        let clock = Clock::manual();
        let (source, rx) = Paced::new(&clock);
        let ear = Ear::spawn(
            rx,
            stt,
            HearOptions {
                voice: Some(voice.clone()),
                no_speech_s: None,
                clock: clock.clone(),
                ..Default::default()
            },
            flag(),
            cancel.clone(),
        );
        let t = clock.now();
        voice.note(ACK, t, Some(t + ms(560))); // exactly while it sounds
        ear.work(Some(t + ms(1900))); // 2.5 s after the end of speech, 600 ms already gone
        assert!(source.play(&[wave(60, 0), wave(500, 5000), wave(900, 0)].concat()));
        drop(source);
        let _ = ear.next(&|| false);
        if let Some(v) = ear.take_verdict() {
            bad.push(format!("{heard:?} -> {v:?}, cancel {}", cancel.load(SeqCst)));
        }
    }
    assert!(
        bad.is_empty(),
        "Parachute's own \"On it.\" cancelled the run: {bad:#?}"
    );
}

// ---- N5: barge-in off, speech still being synthesized (nothing audible) ----
struct Mute(Mutex<Receiver<()>>);
impl Tts for Mute {
    fn name(&self) -> &str {
        "mute"
    }
    fn id(&self) -> String {
        "mute".into()
    }
    fn speak(&self, _: &str, out: tts::Sink) -> Result<()> {
        let _ = self.0.lock().unwrap().recv(); // until the test is over
        out(RATE, &[0; 16]);
        Ok(())
    }
}
struct Nothing;
impl AudioOut for Nothing {
    fn play(&mut self, _: u32, _: &[i16]) -> Result<()> {
        Ok(())
    }
    fn drain(&mut self) {}
}
#[test]
fn n5_barge_off_drops_stop_while_silent() {
    let sp = Speaker::spawn(Box::new(|_| Ok(Box::new(Nothing))));
    let (done, until) = channel();
    sp.say(Arc::new(Mute(Mutex::new(until))), "The answer.");
    let run = |voice: Option<Voice>| {
        let h = hear(
            &hear::pace([wave(120, 0), wave(240, 9000), wave(900, 0)].concat(), true),
            &AtomicBool::new(false),
            Stub::new(|_| Ok("Stop.".into())),
            &HearOptions {
                barge_in: false,
                voice,
                ..Default::default()
            },
        )
        .unwrap();
        (h.text, h.echo_only)
    };
    assert_eq!(run(Some(Voice::silent())).0, "Stop.", "control: idle speaker");
    assert_eq!(
        sp.voice().said_since(Instant::now() - ms(2000), ms(600)),
        "",
        "nothing was audible"
    );
    let got = run(Some(sp.voice()));
    drop(done);
    assert_eq!(
        got.0, "Stop.",
        "240 ms \"Stop.\" in silence while speech is only being synthesized: {got:?}"
    );
}

// ---- N6: --once: close / key during the spoken answer ----
struct Long;
impl Tts for Long {
    fn name(&self) -> &str {
        "long"
    }
    fn id(&self) -> String {
        "long".into()
    }
    fn speak(&self, _: &str, out: tts::Sink) -> Result<()> {
        for _ in 0..1500 {
            if !out(RATE, &[20; 320]) {
                break;
            }
            wait(20)
        }
        Ok(())
    }
}
#[test]
fn n6_once_close_does_not_silence_answer() {
    let (p, c) = owner("n6");
    let sp = Speaker::spawn(Box::new(|_| Ok(Box::new(Nothing))));
    let own = sp.voice();
    let sig = c.signals.clone();
    c.set(Phase::Listening); // listen.rs:399
    sp.say(Arc::new(Long), "A thirty second answer."); // :417
    let q = thread::spawn(move || {
        wait(300);
        (control::send(&p, "dismiss").unwrap().unwrap(), Instant::now())
    });
    sp.wait_while(&|| !sig.dismissed()); // as listen.rs waits for its answer
    assert!(!own.speaking());
    let (reply, at) = q.join().unwrap();
    assert!(
        at.elapsed() < Duration::from_secs(10), // of the 30 it would take
        "socket said {reply:?}; it went on speaking for {:?}",
        at.elapsed()
    );
}

// ---- counter-tests ----
/// Rival #5: in the CLI drop(source) follows drop(ear) at once. What happens then?
#[test]
fn r5_drop_ear_then_source() {
    let stt = Stub::new(|_| Ok("x".into()));
    let (tx, rx) = channel();
    let ear = Ear::spawn(
        rx,
        stt.clone(),
        HearOptions {
            no_speech_s: None,
            ..Default::default()
        },
        flag(),
        flag(),
    );
    feed(&tx, &wave(300, 0));
    wait(100);
    drop(ear);
    drop(tx); // listen.rs:466-467
    wait(300);
    assert_eq!(stt.1.load(SeqCst), 0, "idle ear, CLI order of drops");
}
/// Rival #11 with a real Speaker (so the barge-in check can run) instead of Voice::note.
#[test]
fn r11_ack_then_stop_real_speaker() {
    let mut lost = vec![];
    for gap in [0usize, 150, 300] {
        let clock = Clock::manual();
        let sp = Speaker::spawn_on(clock.clone(), Box::new(|_| Ok(Box::new(Nothing))));
        /// Half a second long.
        struct Ack(Clock);
        impl Tts for Ack {
            fn name(&self) -> &str {
                "ack"
            }
            fn id(&self) -> String {
                "ack".into()
            }
            fn speak(&self, _: &str, out: tts::Sink) -> Result<()> {
                let end = self.0.now() + ms(500);
                while out(RATE, &[20; 320]) && self.0.now() < end {
                    wait(1)
                }
                Ok(())
            }
        }
        sp.say(Arc::new(Ack(clock.clone())), ACK);
        while sp.voice().playing_since().is_none() {
            wait(1)
        }
        let stt = Stub::new(move |s| {
            // the transcript follows how much was recorded
            Ok(if s.iter().any(|v| *v > 8000) {
                "On it. Stop!"
            } else {
                "On it."
            }
            .into())
        });
        let h = hear(
            &hear::pace_on(
                &clock,
                [wave(500, 5000), wave(gap, 0), wave(280, 9000), wave(900, 0)].concat(),
            ),
            &AtomicBool::new(false),
            stt,
            &HearOptions {
                clock: clock.clone(),
                voice: Some(sp.voice()),
                ..Default::default()
            },
        )
        .unwrap();
        if !utterance::is_stop(&h.text) {
            lost.push(format!(
                "stop {gap} ms after the ack: text {:?} echo_only {} barged {}",
                h.text, h.echo_only, h.barged
            ));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}
/// Rival #24: can sound under -55 dBFS open a recording with the default sensitivity?
#[test]
fn r24_default_sensitivity() {
    let stt = Stub::new(|_| Ok("x".into()));
    let h = hear(
        &hear::pace([wave(1200, 0), wave(600, 50), wave(1080, 0)].concat(), false),
        &AtomicBool::new(false),
        stt.clone(),
        &HearOptions {
            early: parachute_voice::early::EarlyMode::On,
            ..Default::default()
        },
    )
    .unwrap();
    wait(60);
    assert_eq!((stt.1.load(SeqCst), h.speech_start.is_some()), (0, false));
}
/// Rival #35 continued: what the restarted run then says.
#[test]
fn r35_stop_then_restart() {
    let (p, c) = owner("r35");
    c.set(Phase::Working);
    let (go, gate) = channel::<()>();
    let (inn, entered) = channel::<()>();
    let (gate, inn) = (Mutex::new(gate), Mutex::new(inn));
    let stt = Stub::new(move |_| {
        let _ = inn.lock().unwrap().send(());
        let _ = gate.lock().unwrap().recv_timeout(PATIENCE);
        Ok("and turn on dark mode".into())
    });
    let (tx, rx) = channel();
    let ear = Ear::spawn(
        rx,
        stt,
        HearOptions::default(),
        c.stop.clone(),
        c.signals.cancel.clone(),
    );
    ear.work(Some(Instant::now() + ms(2500)));
    feed(&tx, &clip());
    entered.recv_timeout(PATIENCE).unwrap();
    assert_eq!(control::send(&p, "stop").unwrap().unwrap(), "cancelled");
    wait(60);
    // listen.rs:353: the watcher thread looks every 30 ms
    let announced = c.signals.cancelled() && !c.signals.dismissed() && !ear.watch().continued();
    go.send(()).unwrap();
    wait(100);
    let restarts = matches!(ear.take_verdict(), Some(WorkVerdict::Continuation(_)));
    assert!(
        !(announced && restarts),
        "it says \"Okay, stopped.\" ({announced}) and then starts again ({restarts})"
    );
}

#[allow(dead_code)]
#[path = "../src/testserver.rs"]
mod server;
/// N8: one bad reply for a fixed phrase is kept on disk and replayed for ever.
#[test]
fn n8_error_body_is_cached_for_good() {
    use server::{Reply, serve};
    let good = vec![7u8; 4800];
    let (url, h) = serve(vec![
        Reply::json(200, r#"{"error":"model is loading"}"#),
        Reply::audio(vec![good.clone()], ms(0)),
    ]);
    let dir = sock("n8-cache");
    let t = tts::CachedTts {
        inner: Arc::new(tts::OpenAiTts::new(&url, None, "m", "v")),
        dir: dir.clone(),
    };
    let mut n = vec![];
    for _ in 0..3 {
        let mut got = 0;
        t.speak("Okay, stopped.", &mut |_, s| {
            got += s.len();
            true
        })
        .ok();
        n.push(got);
    }
    let direct = good.len() / 2;
    h.join().unwrap(); // both replies were asked for
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        n[2], direct,
        "server healthy again gives {direct} samples; the phrase still plays {n:?}"
    );
}
