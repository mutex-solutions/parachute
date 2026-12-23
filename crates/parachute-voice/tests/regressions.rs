// SPDX-License-Identifier: Apache-2.0
//! Regressions from the voice bug hunt. All audio is synthetic, all HTTP is loopback only.
use anyhow::Result;
use parachute_voice::{
    clock::Clock,
    control::{self, Claim, Phase},
    early::EarlyMode,
    hear::{self, Ended, HearOptions, Heard, Paced, hear},
    pcm::{self, RATE},
    resample,
    session::{Ear, Mode},
    speaker::{AudioOut, Speaker, Voice},
    stt::{ElevenLabsStt, OpenAiStt, Stt},
    tts::{self, CachedTts, ElevenLabsTts, OpenAiTts, Tts},
    turn::{Endpointer, Sense, TurnConfig, TurnEvent},
    utterance,
    vad::EndReason,
};
use std::{
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering::SeqCst},
        mpsc::{Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
#[allow(dead_code)]
#[path = "../src/testserver.rs"]
mod server;
use server::{Reply, serve};
fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}
/// How long to wait for what must come: only a hang takes this long.
const PATIENCE: Duration = Duration::from_secs(60);
/// Waits for what must come; false when it does not.
fn comes(what: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while !what() && start.elapsed() < PATIENCE {
        wait(1)
    }
    what()
}
fn wait(n: u64) {
    thread::sleep(ms(n))
}
/// A path for this test's files and sockets (relative: socket paths are limited to 108 bytes).
fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new("../../target/tmp");
    std::fs::create_dir_all(dir).unwrap();
    dir.join(format!("{}-{name}", std::process::id()))
}
fn samples(n: usize, amp: i16) -> Vec<i16> {
    (0..n * 16)
        .map(|i| if i % 32 < 16 { amp } else { -amp })
        .collect()
}
/// Loud speech with the short dips between syllables that a steady noise lacks.
fn talk(n: usize) -> Vec<i16> {
    (0..n.div_ceil(300))
        .flat_map(|_| [samples(240, 9000), samples(60, 900)].concat())
        .take(n * 16)
        .collect()
}
fn clip() -> Vec<i16> {
    [samples(120, 0), samples(300, 9000), samples(1080, 0)].concat()
}
fn feed(tx: &Sender<Vec<i16>>, v: &[i16]) {
    for c in v.chunks(320) {
        tx.send(c.to_vec()).unwrap()
    }
}
struct Fixed(&'static str);
impl Stt for Fixed {
    fn name(&self) -> &str {
        "fake"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, _: &[i16], _: u32) -> Result<String> {
        Ok(self.0.into())
    }
}
fn rec(audio: Vec<i16>, text: &'static str, opts: HearOptions) -> Heard {
    hear(
        &hear::pace(audio, false),
        &AtomicBool::new(false),
        Arc::new(Fixed(text)),
        &opts,
    )
    .unwrap()
}
#[test]
fn fft_tail() {
    let mut peaks = vec![];
    for (src, dst) in [(48000, 16000), (44100, 16000), (16000, 48000), (24000, 48000)] {
        let mut x = vec![0.; src as usize];
        let pos = x.len() - src as usize / 200;
        x[pos] = 1.;
        let y = resample::resample_buffer(&x, src, dst);
        let peak = y.iter().map(|v| v.abs()).fold(0f32, f32::max);
        let mut z = vec![0.; src as usize];
        z[src as usize / 2] = 1.;
        let ctrl = resample::resample_buffer(&z, src, dst);
        let (idx, mid) = ctrl
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap();
        println!(
            "{src}->{dst}: length {}, final 5ms impulse peak {peak:.7}, control peak {mid:.4}, control delay {} frames",
            y.len(),
            idx - dst as usize / 2
        );
        peaks.push(peak)
    }
    assert!(peaks.iter().all(|p| *p > 0.1))
}
#[test]
fn zero_rate_file() {
    let p = tmp("zero.wav");
    fs::write(&p, pcm::wav_bytes(&[400; 512], 0)).unwrap();
    let got = pcm::read_wav(&p);
    fs::remove_file(p).unwrap();
    assert!(
        got.is_err(),
        "invalid WAV reported success with {:?} samples",
        got.map(|v| v.len())
    )
}
#[test]
fn wav_trailer() {
    let mut w = pcm::wav_bytes(&[2, 3], 22050);
    w.extend(b"LIST\x04\0\0\0INFO");
    let size = w.len() as u32 - 8;
    w[4..8].copy_from_slice(&size.to_le_bytes());
    let mut got = vec![];
    tts::stream_pcm(w.as_slice(), 16000, &mut |_, s| {
        got.extend_from_slice(s);
        true
    })
    .unwrap();
    assert_eq!(got, [2, 3])
}
#[test]
fn wav_header_eof() {
    let w = pcm::wav_bytes(&[55; 4], 22050);
    let r = tts::stream_pcm(&w[..30], 16000, &mut |_, _| true);
    assert!(r.is_err(), "truncated header -> {r:?}")
}
#[test]
fn wav_truncated_data() {
    let w = pcm::wav_bytes(&[55; 100], 22050);
    let mut n = 0;
    let r = tts::stream_pcm(&w[..60], 16000, &mut |_, s| {
        n += s.len();
        true
    });
    assert!(r.is_err(), "WAV says 100, got {n}, result {r:?}")
}
#[test]
fn wav_junk_prefix() {
    let mut w = pcm::wav_bytes(&[2, 3], 22050);
    let mut junk = b"JUNK\x00\x10\0\0".to_vec();
    junk.resize(4104, 0);
    w.splice(12..12, junk);
    let size = w.len() as u32 - 8;
    w[4..8].copy_from_slice(&size.to_le_bytes());
    let p = tmp("junk.wav");
    fs::write(&p, &w).unwrap();
    let check = hound::WavReader::open(&p)
        .unwrap()
        .into_samples::<i16>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    fs::remove_file(p).unwrap();
    assert_eq!(check, [2, 3]);
    let mut got = vec![];
    tts::stream_pcm(w.as_slice(), 16000, &mut |_, s| {
        got.extend_from_slice(s);
        true
    })
    .unwrap();
    assert_eq!(got, check)
}
#[test]
fn wrong_mime() {
    let (url, h) = serve(vec![
        Reply::json(200, r#"{"error":"speech unavailable"}"#),
        Reply::json(200, r#"{"error":"speech unavailable"}"#),
    ]);
    let t = OpenAiTts::new(&url, None, "m", "v");
    let mut e = ElevenLabsTts::new("test".into(), "m", "v");
    e.base_url = url;
    let mut got = vec![];
    for backend in [&t as &dyn Tts, &e] {
        let r = backend.speak("hi", &mut |rate, s| {
            got.push((rate, s.len(), s.iter().map(|v| v.unsigned_abs()).max()));
            true
        });
        println!("{} result {r:?}", backend.name());
    }
    h.join().unwrap();
    assert!(got.is_empty(), "JSON played as (rate,samples,peak) {got:?}")
}
#[test]
fn cache_invalid_rate() {
    let (url, h) = serve(vec![Reply::audio(vec![pcm::wav_bytes(&[125; 4], 8)], ms(0))]);
    let dir = tmp("bad-rate");
    let t = CachedTts {
        inner: Arc::new(OpenAiTts::new(&url, None, "m", "v")),
        dir: dir.clone(),
    };
    let first = t.speak("On it.", &mut |_, _| true);
    h.join().unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        t.speak("On it.", &mut |_, _| true)
    }));
    if dir.exists() {
        fs::remove_dir_all(dir).unwrap()
    }
    assert!(result.is_ok(), "first {first:?}, second panicked")
}
#[test]
fn eleven_cache_switch() {
    let (url, h) = serve(vec![Reply::audio(vec![vec![1; 4800]], ms(0))]);
    let mut e = ElevenLabsTts::new("test".into(), "m", "v");
    e.base_url = url;
    let dir = tmp("cache");
    let t = CachedTts {
        inner: Arc::new(e),
        dir: dir.clone(),
    };
    t.speak("On it.", &mut |_, _| true).unwrap();
    h.join().unwrap();
    let mut e = ElevenLabsTts::new("test".into(), "m", "v");
    e.base_url = "http://127.0.0.1:0".into();
    let t2 = CachedTts {
        inner: Arc::new(e),
        dir: dir.clone(),
    };
    let mut stale = 0;
    let r = t2.speak("On it.", &mut |_, s| {
        stale += s.len();
        true
    });
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        stale, 0,
        "new endpoint unavailable; returned {r:?} from old endpoint"
    )
}
#[test]
fn error_redaction() {
    let marker = "synthetic-test-marker";
    let reply = || {
        Reply::json(
            401,
            &format!("{{\"detail\":\"Incorrect API key provided: {marker}\"}}"),
        )
    };
    let (url, h) = serve(vec![reply(), reply(), reply(), reply()]);
    let mut st = ElevenLabsStt::new(marker.into(), "m");
    st.base_url = url.clone();
    let mut tt = ElevenLabsTts::new(marker.into(), "m", "v");
    tt.base_url = url.clone();
    let a = OpenAiStt::new(&url, Some(marker.into()), "m");
    let b = OpenAiTts::new(&url, Some(marker.into()), "m", "v");
    let mut leaks = vec![];
    for e in [
        a.transcribe(&[0], RATE).unwrap_err(),
        st.transcribe(&[0], RATE).unwrap_err(),
        b.speak("hi", &mut |_, _| true).unwrap_err(),
        tt.speak("hi", &mut |_, _| true).unwrap_err(),
    ] {
        leaks.push(format!("{e:#}").contains(marker))
    }
    h.join().unwrap();
    assert_eq!(
        leaks, [false; 4],
        "configured sentinel in CLI-formatted errors: local STT, Eleven STT, local TTS, Eleven TTS"
    )
}
#[test]
fn url_redaction() {
    let marker = "synthetic-test-marker";
    let t = OpenAiStt::new(&format!("http://127.0.0.1:0/?key={marker}"), None, "m");
    let err = t.transcribe(&[0], RATE).unwrap_err();
    assert!(
        !format!("{err:#}").contains(marker),
        "transport error includes query marker"
    )
}
#[test]
fn pre_roll_zero() {
    let h = rec(
        clip(),
        "yes",
        HearOptions {
            turn: TurnConfig {
                pre_roll_ms: 0,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let n = h.pcm.iter().filter(|s| **s != 0).count();
    assert_eq!(n, 4800, "pre-roll=0 should keep 300ms speech; got {}ms", n / 16)
}
#[test]
fn maximum_request() {
    let cfg = TurnConfig::from_lookup(&|k| (k == "PARACHUTE_TURN_MAX_S").then(|| "90".into())).unwrap();
    let h = rec(
        talk(61000),
        "test",
        HearOptions {
            turn: cfg,
            ..Default::default()
        },
    );
    assert_eq!(
        h.ended,
        Ended::SourceClosed,
        "61s uninterrupted, configured 90s; ended at {}ms",
        h.timing.audio_ms
    )
}
#[test]
fn pre_roll_consumes_max() {
    let cfg = TurnConfig {
        pre_roll_ms: 2000,
        max_utterance_s: 2.,
        ..Default::default()
    };
    let h = rec(
        [samples(2400, 0), samples(900, 9000), samples(900, 0)].concat(),
        "yes",
        HearOptions {
            turn: cfg,
            ..Default::default()
        },
    );
    let n = h.pcm.iter().filter(|s| **s != 0).count();
    assert_eq!(
        n,
        14400,
        "2s pre-roll, 2s max, 900ms speech; {:?} after {}ms of speech",
        h.ended,
        n / 16
    )
}
#[test]
fn pending_exceeds_max() {
    let mut ep = Endpointer::new(TurnConfig {
        max_silence_ms: 600,
        ..Default::default()
    });
    ep.feed(&samples(300, 9000));
    ep.feed(&samples(240, 0));
    ep.expect_text(ep.pause().unwrap());
    let ev = ep.feed(&samples(900, 0));
    let TurnEvent::End { at, .. } = ev[0] else {
        panic!()
    };
    assert!(
        at / 16 <= 900,
        "configured max silence 600ms; waited {}ms",
        at / 16 - 300
    )
}
#[test]
fn loses_incomplete_reason() {
    let mut ep = Endpointer::new(TurnConfig::default());
    ep.feed(&samples(300, 9000));
    ep.feed(&samples(240, 0));
    ep.note_text(ep.pause().unwrap(), Sense::Incomplete);
    assert_eq!(ep.sense(), Sense::Incomplete);
    let ev = ep.feed(&samples(1500, 0));
    let TurnEvent::End { sense, .. } = ev[0] else {
        panic!()
    };
    assert_eq!(sense, Sense::Incomplete, "event {ev:?}")
}
#[test]
fn max_reports_fake_silence() {
    let h = rec(
        talk(2400),
        "hi",
        HearOptions {
            turn: TurnConfig {
                max_utterance_s: 2.,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    assert_eq!(h.ended, Ended::Vad(EndReason::MaxLength));
    assert_eq!(h.silence_ms, 0, "no silent samples")
}
#[test]
fn hold_ends_early() {
    let h = rec(
        [samples(10100, 0), samples(300, 9000)].concat(),
        "yes",
        HearOptions {
            vad_end: false,
            ..Default::default()
        },
    );
    assert_eq!(h.ended, Ended::SourceClosed, "still holding past 10s")
}
#[test]
fn stalled_timeout() {
    let (tx, rx) = channel();
    tx.send(samples(20, 0)).unwrap();
    // Nobody stops it, and the source stays open.
    let h = hear(
        &rx,
        &AtomicBool::new(false),
        Arc::new(Fixed("")),
        &HearOptions {
            no_speech_s: Some(0.1),
            ..Default::default()
        },
    )
    .unwrap();
    drop(tx);
    assert_eq!(h.ended, Ended::NoSpeech, "no data after one chunk")
}
#[test]
fn both_silence_gates() {
    let st = Arc::new(Count(AtomicUsize::new(0), false));
    let audio = [samples(1200, 0), samples(600, 50), samples(1080, 0)].concat();
    assert!(!utterance::heard_speech(&audio, RATE));
    let h = hear(
        &hear::pace(audio, false),
        &AtomicBool::new(false),
        st.clone(),
        &HearOptions {
            early: EarlyMode::On,
            turn: TurnConfig {
                sensitivity_db: -65.,
                margin_db: 3.,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    wait(60);
    assert_eq!(
        st.0.load(SeqCst),
        0,
        "peak 50 (-56.3 dBFS), final text {:?}, {:?}",
        h.text,
        h.early
    )
}
struct Count(AtomicUsize, bool);
impl Stt for Count {
    fn name(&self) -> &str {
        "count"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, _: &[i16], _: u32) -> Result<String> {
        self.0.fetch_add(1, SeqCst);
        if self.1 {
            anyhow::bail!("STT offline")
        }
        Ok("test".into())
    }
}
#[test]
fn retry_storm() {
    let st = Arc::new(Count(AtomicUsize::new(0), true));
    let r = hear(
        &hear::pace(clip(), true),
        &AtomicBool::new(false),
        st.clone(),
        &HearOptions {
            early: EarlyMode::On,
            ..Default::default()
        },
    );
    assert!(r.is_err());
    assert!(
        st.0.load(SeqCst) <= 2,
        "single pause, STT calls {}",
        st.0.load(SeqCst)
    )
}
#[test]
fn cleaned_wrong_number() {
    assert_eq!(
        utterance::clean_transcript("Call (415) 555-0123."),
        "Call (415) 555-0123."
    )
}
#[test]
fn control_leak() {
    let p = tmp("ctl.sock");
    for _ in 0..3 {
        let Claim::Owner(c) = control::claim(&p, "toggle").unwrap() else {
            panic!()
        };
        c.set(Phase::Listening);
        assert_eq!(control::send(&p, "status").unwrap().unwrap(), "listening -120");
        drop(c);
        assert!(!p.exists())
    }
    let name = p.file_name().unwrap().to_str().unwrap();
    let open = fs::read_to_string("/proc/net/unix").unwrap();
    let left = open.lines().filter(|l| l.ends_with(name)).count();
    assert_eq!(left, 0, "sockets still open after three drops")
}
#[test]
fn control_collision() {
    let p = tmp("sentinel.sock");
    assert!(!p.exists());
    fs::write(&p, b"sentinel").unwrap();
    let result = control::claim(&p, "toggle");
    drop(result);
    let intact = fs::read(&p).ok().is_some_and(|v| v == b"sentinel");
    if intact {
        fs::remove_file(p).unwrap()
    }
    assert!(intact, "regular-file sentinel deleted by claim")
}
#[test]
fn startup_release() {
    let p = tmp("release.sock");
    let Claim::Owner(c) = control::claim(&p, "toggle").unwrap() else {
        panic!()
    };
    c.set(Phase::Listening);
    let reply = control::send(&p, "stop").unwrap().unwrap();
    assert!(c.stop.load(SeqCst));
    c.set(Phase::Listening);
    assert!(
        c.stop.load(SeqCst),
        "release response={reply}, unconsumed flag cleared on first loop"
    )
}
#[test]
fn working_stop_reset() {
    let p = tmp("cancel.sock");
    let Claim::Owner(c) = control::claim(&p, "toggle").unwrap() else {
        panic!()
    };
    c.set(Phase::Working);
    let reply = control::send(&p, "stop").unwrap().unwrap();
    assert!(c.signals.cancelled());
    c.set(Phase::Working);
    assert!(
        c.signals.cancelled(),
        "response={reply}, no work started yet, cancel erased"
    )
}

struct Gate {
    entered: Sender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
    text: &'static str,
}
impl Stt for Gate {
    fn name(&self) -> &str {
        "gate"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, _: &[i16], _: u32) -> Result<String> {
        // The first to enter is the first to be let go.
        let release = self.release.lock().unwrap();
        self.entered.send(()).unwrap();
        release.recv_timeout(PATIENCE).unwrap();
        Ok(self.text.into())
    }
}
fn gate(text: &'static str) -> (Arc<Gate>, std::sync::mpsc::Receiver<()>, Sender<()>) {
    let (i, o) = channel();
    let (a, b) = channel();
    (
        Arc::new(Gate {
            entered: i,
            release: Mutex::new(b),
            text,
        }),
        o,
        a,
    )
}
fn flag() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}
fn delayed_mode(mode: Mode, text: &'static str) {
    let (st, entered, release) = gate(text);
    let (tx, rx) = channel();
    let ear = Ear::spawn(rx, st, HearOptions::default(), flag(), flag());
    ear.work(None);
    feed(&tx, &clip());
    entered.recv_timeout(PATIENCE).unwrap();
    wait(40);
    ear.set_mode(mode);
    release.send(()).unwrap();
    drop(tx);
    while let Some(next) = ear.next(&|| false) {
        let text = next.unwrap().text;
        assert!(
            text.is_empty(),
            "fully recorded in Work with merge off, delivered to {mode:?}: {text:?}"
        );
    }
}
#[test]
fn stale_work_as_reply() {
    delayed_mode(Mode::Reply, "yes")
}
#[test]
fn stale_work_as_request() {
    delayed_mode(Mode::Request, "open the files app")
}
#[test]
fn future_echo() {
    let (st, entered, release) = gate("Stop.");
    let (tx, rx) = channel();
    let voice = Voice::silent();
    let opts = HearOptions {
        voice: Some(voice.clone()),
        ..Default::default()
    };
    let worker = thread::spawn(move || hear(&rx, &AtomicBool::new(false), st, &opts).unwrap());
    feed(&tx, &clip());
    entered.recv_timeout(PATIENCE).unwrap();
    wait(40);
    voice.note("You can say stop at any time.", Instant::now(), None);
    release.send(()).unwrap();
    let h = worker.join().unwrap();
    assert_eq!(
        h.text, "Stop.",
        "phrase spoken AFTER completed recording made echo_only={}",
        h.echo_only
    )
}
#[test]
fn plan_go_ahead() {
    let voice = Voice::silent();
    let clock = Clock::manual();
    let t = clock.now();
    voice.note("I'll open Files. Shall I go ahead?", t - ms(2200), Some(t));
    let h = hear(
        &hear::pace_on(&clock, clip()),
        &AtomicBool::new(false),
        Arc::new(Fixed("Go ahead.")),
        &HearOptions {
            clock,
            voice: Some(voice),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        h.text, "Go ahead.",
        "user started 120ms after question ended, echo_only={}",
        h.echo_only
    )
}
#[test]
fn ack_hides_stop() {
    let voice = Voice::silent();
    let clock = Clock::manual();
    let t = clock.now();
    voice.note("On it.", t - ms(50), Some(t + ms(350)));
    let h = hear(
        &hear::pace_on(
            &clock,
            [samples(300, 7000), samples(300, 9000), samples(900, 0)].concat(),
        ),
        &AtomicBool::new(false),
        Arc::new(Fixed("On it. Stop!")),
        &HearOptions {
            clock,
            voice: Some(voice),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        utterance::is_stop(&h.text),
        "echo stripped to Stop then share test cleared it: text {:?}, echo_only={}",
        h.text,
        h.echo_only
    )
}
#[test]
fn echo_toggle() {
    let (source, rx) = Paced::new(&Clock::default());
    let interrupt = flag();
    let voice = Voice::silent();
    voice.note("Done.", Instant::now(), None);
    let ear = Ear::spawn(
        rx,
        Arc::new(Fixed("Done.")),
        HearOptions {
            voice: Some(voice),
            ..Default::default()
        },
        interrupt.clone(),
        flag(),
    );
    assert!(source.play(&samples(300, 9000)));
    interrupt.store(true, SeqCst);
    let start = Instant::now();
    let next = ear.next(&|| start.elapsed() > PATIENCE).map(|r| r.unwrap().ended);
    println!(
        "interrupt after processing={}, next={next:?}",
        interrupt.load(SeqCst)
    );
    drop(source);
    assert_eq!(next, Some(Ended::Stopped))
}
#[test]
fn ear_dropped() {
    let (tx, rx) = channel();
    let st = Arc::new(Count(AtomicUsize::new(0), false));
    let level = Arc::new(AtomicI32::new(1));
    let ear = Ear::spawn(
        rx,
        st.clone(),
        HearOptions {
            no_speech_s: None,
            level: Some(level.clone()),
            ..Default::default()
        },
        flag(),
        flag(),
    );
    tx.send(samples(120, 0)).unwrap();
    assert!(comes(|| level.load(SeqCst) != 1));
    drop(ear);
    wait(100);
    let _ = tx.send(samples(480, 9000));
    let _ = tx.send(samples(900, 0));
    drop(tx);
    wait(100);
    assert_eq!(
        st.0.load(SeqCst),
        0,
        "STT calls for speech sent entirely after Ear drop"
    )
}
#[test]
fn once_after_request() {
    let (tx, rx) = channel();
    let st = Arc::new(Count(AtomicUsize::new(0), false));
    let ear = Ear::spawn(
        rx,
        st.clone(),
        HearOptions {
            no_speech_s: Some(10.),
            once: true,
            ..Default::default()
        },
        flag(),
        flag(),
    );
    feed(&tx, &clip());
    let first = ear.next(&|| false).unwrap().unwrap();
    assert_eq!(first.text, "test");
    ear.work(None);
    feed(&tx, &clip());
    drop(tx);
    assert!(ear.next(&|| false).is_none());
    assert_eq!(
        st.0.load(SeqCst),
        1,
        "one-shot still transcribed during work: ignored {:?}",
        ear.take_ignored()
    )
}
#[test]
fn captured_within_merge_lost() {
    let (st, entered, release) = gate("and open Downloads");
    let clock = Clock::manual();
    let (tx, rx) = Paced::new(&clock);
    let cancel = flag();
    let opts = HearOptions {
        clock: clock.clone(),
        ..Default::default()
    };
    let ear = Ear::spawn(rx, st, opts, flag(), cancel.clone());
    ear.work(Some(clock.now() + ms(200)));
    assert!(tx.play(&[samples(300, 9000), samples(750, 0)].concat()));
    entered.recv_timeout(PATIENCE).unwrap();
    release.send(()).unwrap();
    drop(tx);
    let _ = ear.next(&|| false);
    assert!(cancel.load(SeqCst));
}
#[test]
fn queued_continuation() {
    let (st, entered, release) = gate("open files");
    let clock = Clock::manual();
    let (source, rx) = Paced::new(&clock);
    let opts = HearOptions {
        clock: clock.clone(),
        ..Default::default()
    };
    let ear = Ear::spawn(rx, st, opts, flag(), flag());
    assert!(source.play(&clip()));
    entered.recv_timeout(PATIENCE).unwrap();
    // The next one is recorded while the first is still being transcribed.
    assert!(source.play(&clip()));
    drop(source);
    release.send(()).unwrap();
    let h = ear.next(&|| false).unwrap().unwrap();
    assert_eq!(h.text, "open files");
    let end = h.speech_end.unwrap();
    ear.work(Some(end + ms(2500)));
    entered.recv_timeout(PATIENCE).unwrap();
    release.send(()).unwrap();
    let _ = ear.next(&|| false);
    assert!(
        ear.take_verdict().is_some(),
        "second utterance already queued before 2500ms merge deadline but ignored: {:?}",
        ear.take_ignored()
    )
}
#[test]
fn hold_plan_answer() {
    let (tx, rx) = channel();
    let ear = Ear::spawn(
        rx,
        Arc::new(Fixed("Yes.")),
        HearOptions {
            vad_end: false,
            no_speech_s: Some(10.),
            clock: Clock::manual(), // it stands still: the microphone is never taken for gone
            ..Default::default()
        },
        flag(),
        flag(),
    );
    ear.set_mode(Mode::Reply);
    feed(&tx, &clip());
    feed(&tx, &samples(30000, 0));
    let t = Instant::now();
    let reply = ear.next(&|| t.elapsed() > PATIENCE).map(|h| h.unwrap().text);
    drop(tx);
    assert_eq!(
        reply.as_deref(),
        Some("Yes."),
        "held-key options retained in Reply after 30s of audio"
    )
}
#[test]
fn hold_stop_at_work() {
    let (tx, rx) = channel();
    let cancel = flag();
    let ear = Ear::spawn(
        rx,
        Arc::new(Fixed("Stop.")),
        HearOptions {
            vad_end: false,
            no_speech_s: Some(10.),
            clock: Clock::manual(), // it stands still: the microphone is never taken for gone
            ..Default::default()
        },
        flag(),
        cancel.clone(),
    );
    ear.work(None);
    feed(&tx, &clip());
    feed(&tx, &samples(5000, 0));
    let stopped = comes(|| cancel.load(SeqCst));
    drop(tx);
    assert!(
        stopped,
        "spoken Stop still not transcribed after 6s of silence while working"
    )
}
struct Out {
    queued: Arc<AtomicUsize>,
}
impl AudioOut for Out {
    fn play(&mut self, _: u32, s: &[i16]) -> Result<()> {
        self.queued.fetch_add(s.len(), SeqCst);
        Ok(())
    }
    fn drain(&mut self) {
        self.queued.store(0, SeqCst)
    }
    fn clear(&mut self) {
        self.queued.store(0, SeqCst)
    }
}
fn output() -> (Speaker, Arc<AtomicUsize>) {
    let q = Arc::new(AtomicUsize::new(0));
    let a = q.clone();
    (
        Speaker::spawn(Box::new(move |_| Ok(Box::new(Out { queued: a })))),
        q,
    )
}
#[test]
fn delayed_stream_cut() {
    let (url, h) = serve(vec![Reply::audio(vec![vec![1; 32000], vec![2; 20]], ms(2500))]);
    let (sp, q) = output();
    sp.say(Arc::new(OpenAiTts::new(&url, None, "m", "v")), "old");
    assert!(comes(|| q.load(SeqCst) == 16000));
    let cut = Instant::now();
    sp.cut();
    assert!(comes(|| q.load(SeqCst) == 0));
    let took = cut.elapsed();
    sp.wait();
    h.join().unwrap();
    assert!(took < ms(2000), "the cut waited for the server: {took:?}")
}
struct Talk;
impl Tts for Talk {
    fn name(&self) -> &str {
        "fake"
    }
    fn id(&self) -> String {
        "fake".into()
    }
    fn speak(&self, _: &str, sink: tts::Sink) -> Result<()> {
        // Thirty seconds, unless it is cut.
        for _ in 0..1500 {
            if !sink(RATE, &[20; 320]) {
                break;
            }
            wait(20)
        }
        Ok(())
    }
}
struct Slow;
impl Stt for Slow {
    fn name(&self) -> &str {
        "slow"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, _: &[i16], _: u32) -> Result<String> {
        wait(450);
        Ok("Stop.".into())
    }
}
#[test]
fn late_barge() {
    let (sp, _) = output();
    sp.say(Arc::new(Talk), "Here is the answer.");
    assert!(comes(|| sp.voice().playing_since().is_some()));
    let h = hear(
        &hear::pace(clip(), true),
        &AtomicBool::new(false),
        Arc::new(Slow),
        &HearOptions {
            voice: Some(sp.voice()),
            ..Default::default()
        },
    )
    .unwrap();
    // The speaker notices the cut in its own time, but long before the answer would end.
    let start = Instant::now();
    while sp.voice().speaking() && start.elapsed() < Duration::from_secs(10) {
        wait(1)
    }
    let still = sp.voice().speaking();
    sp.cut();
    sp.wait();
    assert_eq!(h.text, "Stop.");
    assert!(
        h.barged && !still,
        "final STT got Stop, barged={}, still speaking={still}",
        h.barged
    )
}
/// Understands the first 300 ms as "Open email.", if they are in what it is given.
struct Emails;
impl Stt for Emails {
    fn name(&self) -> &str {
        "emails"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, pcm: &[i16], _: u32) -> Result<String> {
        let voiced = pcm.iter().filter(|v| v.unsigned_abs() > 5000).count() / 16;
        println!("{voiced} ms of voice sent");
        Ok(match voiced {
            1200.. => "Open email. Open files.",
            _ => "Open files.",
        }
        .into())
    }
}
#[test]
fn off_mixed() {
    let voice = Voice::silent();
    let clock = Clock::manual();
    let t = clock.now();
    voice.note("On it.", t - ms(200), Some(t + ms(400)));
    let audio = [
        samples(120, 0),
        samples(300, 9000),
        samples(300, 0),
        samples(1020, 9000),
        samples(800, 0),
    ]
    .concat();
    let h = hear(
        &hear::pace_on(&clock, audio),
        &AtomicBool::new(false),
        Arc::new(Emails),
        &HearOptions {
            clock,
            voice: Some(voice),
            barge_in: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(h.text, "Open files.", "barge-in off")
}
#[test]
fn speaker_open_failed() {
    let sp = Speaker::spawn(Box::new(|_| anyhow::bail!("test device unavailable")));
    let (url, h) = serve(vec![Reply::audio(vec![vec![1; 64]], ms(0))]);
    let t = Instant::now();
    sp.say(Arc::new(OpenAiTts::new(&url, None, "m", "v")), "Please stop.");
    sp.wait();
    drop(h); // nothing is asked of it any more
    let said = sp.voice().said_since(t, ms(600));
    assert!(
        said.is_empty(),
        "no audio device yet logged {said:?} as heard; first_sound={}",
        sp.first_sound().is_some()
    )
}
#[test]
fn config_mismatch() {
    let mut c = parachute_config::Config::load_from(parachute_config::Paths::in_dir(tmp("config"))).unwrap();
    // The config and the voice side agree on the range: what one refuses, the other never sees,
    // and the largest value the config takes is one the voice side accepts.
    assert!(
        c.set("turn.silence_ms", "12000").is_err(),
        "Config::set accepted 12000"
    );
    c.set("turn.silence_ms", "10000").unwrap();
    let vars = c.env_pairs();
    let r = TurnConfig::from_lookup(&|k| vars.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()));
    assert!(r.is_ok(), "Config::set accepted 10000; TurnConfig returned {r:?}")
}
#[test]
fn explicit_auto() {
    let vals = |k: &str| match k {
        "PARACHUTE_STT" | "PARACHUTE_TTS" => Some("auto".into()),
        "SPEECH_BASE_URL" => Some("http://localhost:8000".into()),
        _ => None,
    };
    for key in ["voice.stt", "voice.tts"] {
        parachute_config::schema::key(key).unwrap().check("auto").unwrap();
    }
    let s = parachute_voice::stt::from_lookup(&vals);
    let t = tts::from_lookup(&vals);
    assert!(s.is_ok() && t.is_ok(), "STT {:?}, TTS {:?}", s.err(), t.err())
}
#[test]
fn lan_addresses() {
    let cases = [
        "http://[fd00::1]:8000",
        "http://[fe80::1]:8000",
        "http://SPEECH.LOCAL:8000",
        "http://localhost.:8000",
    ];
    let results = cases.map(|url| OpenAiStt::new(url, None, "m").stays_local());
    assert_eq!(
        results, [true; 4],
        "private IPv6, link-local, mDNS capitalization, localhost absolute"
    )
}
#[test]
fn eleven_warm() {
    let mut s = ElevenLabsStt::new("fake".into(), "m");
    let mut t = ElevenLabsTts::new("fake".into(), "m", "v");
    s.base_url = "http://127.0.0.1:8000".into();
    t.base_url = s.base_url.clone();
    assert_eq!(
        s.stays_local(),
        t.stays_local(),
        "same loopback base, STT vs TTS locality"
    )
}
#[test]
fn stop_during_continuation() {
    let p = tmp("stop-cont.sock");
    let Claim::Owner(c) = control::claim(&p, "toggle").unwrap() else {
        panic!()
    };
    c.set(Phase::Working);
    let (st, entered, release) = gate("and open Downloads");
    let (tx, rx) = channel();
    let ear = Ear::spawn(
        rx,
        st,
        HearOptions::default(),
        c.stop.clone(),
        c.signals.cancel.clone(),
    );
    ear.work(Some(Instant::now() + ms(2500)));
    feed(&tx, &clip());
    entered.recv_timeout(PATIENCE).unwrap();
    let ack = control::send(&p, "stop").unwrap().unwrap();
    assert!(c.signals.cancelled());
    release.send(()).unwrap();
    drop(tx);
    let _ = ear.next(&|| false);
    let verdict = ear.take_verdict();
    let restart = matches!(
        verdict,
        Some(parachute_voice::session::WorkVerdict::Continuation(_))
    ) && !c.signals.dismissed();
    assert!(
        !restart,
        "socket said {ack}, verdict {verdict:?}, listen.rs:381 restart branch={restart}"
    )
}
#[test]
fn dismiss_transcribes() {
    let p = tmp("dismiss.sock");
    let Claim::Owner(c) = control::claim(&p, "toggle").unwrap() else {
        panic!()
    };
    c.set(Phase::Listening);
    let (source, rx) = Paced::new(&Clock::default());
    let st = Arc::new(Count(AtomicUsize::new(0), false));
    let ear = Ear::spawn(
        rx,
        st.clone(),
        HearOptions::default(),
        c.stop.clone(),
        c.signals.cancel.clone(),
    );
    assert!(source.play(&samples(420, 9000)));
    let ack = control::send(&p, "dismiss").unwrap().unwrap();
    let _ = ear.next(&|| c.signals.dismissed());
    drop(ear);
    drop(source);
    wait(50);
    assert_eq!(
        st.0.load(SeqCst),
        0,
        "{ack}: non-local STT calls for abandoned recording"
    )
}
#[test]
fn hold_resampler_tail() {
    let mut r = resample::StreamResampler::new(48000, RATE).unwrap();
    let mut x = vec![0.25; 48000];
    x[46800..47280].fill(-0.6);
    let streamed = pcm::to_i16(&r.push(&x));
    let clock = Clock::manual();
    let (source, rx) = Paced::new(&clock);
    let flag = flag();
    let f = flag.clone();
    let worker = thread::spawn(move || {
        hear(
            &rx,
            &f,
            Arc::new(Fixed("yes")),
            &HearOptions {
                vad_end: false,
                clock,
                ..Default::default()
            },
        )
        .unwrap()
    });
    assert!(source.play(&streamed));
    flag.store(true, SeqCst);
    // The device goes on calling, and the resampler lets go of what it held.
    while source.send(&pcm::to_i16(&r.push(&vec![0.; 480]))) {}
    let h = worker.join().unwrap();
    assert!(
        h.pcm.iter().any(|v| *v < -10000),
        "10ms marker 25ms before release stranded outside the recording"
    )
}
#[test]
fn low_voice_at_start() {
    let words = [
        samples(150, 470),
        samples(150, 230),
        samples(150, 480),
        samples(150, 250),
    ]
    .concat();
    let no_lead = rec(
        [words.clone(), samples(900, 0)].concat(),
        "stop",
        HearOptions::default(),
    );
    let with_lead = rec(
        [samples(300, 0), words, samples(900, 0)].concat(),
        "stop",
        HearOptions::default(),
    );
    assert_eq!(with_lead.text, "stop");
    assert_eq!(
        no_lead.text, with_lead.text,
        "entire first word lost; speech windows -43.1 .. -36.7dBFS"
    )
}
#[test]
fn barge_near_silence() {
    let (sp, _) = output();
    sp.say(Arc::new(Talk), "Done.");
    let st = Arc::new(Count(AtomicUsize::new(0), false));
    let audio = [samples(300, 0), samples(660, 50), samples(900, 0)].concat();
    assert!(!utterance::heard_speech(&audio, RATE));
    let h = hear(
        &hear::pace(audio, true),
        &AtomicBool::new(false),
        st.clone(),
        &HearOptions {
            early: EarlyMode::Off,
            voice: Some(sp.voice()),
            turn: TurnConfig {
                sensitivity_db: -65.,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    sp.cut();
    sp.wait();
    assert_eq!(
        st.0.load(SeqCst),
        0,
        "-56.3 dBFS, cloud backend, early off, text {:?}",
        h.text
    )
}
#[test]
fn accumulated_early_jobs() {
    struct Jobs {
        active: AtomicUsize,
        high: AtomicUsize,
        finished: AtomicBool,
    }
    impl Stt for Jobs {
        fn name(&self) -> &str {
            "slow"
        }
        fn stays_local(&self) -> bool {
            true
        }
        fn transcribe(&self, _: &[i16], _: u32) -> Result<String> {
            let n = self.active.fetch_add(1, SeqCst) + 1;
            self.high.fetch_max(n, SeqCst);
            let t = Instant::now();
            while !self.finished.load(SeqCst) && t.elapsed() < ms(1500) {
                wait(2)
            }
            self.active.fetch_sub(1, SeqCst);
            Ok("test".into())
        }
    }
    let st = Arc::new(Jobs {
        active: AtomicUsize::new(0),
        high: AtomicUsize::new(0),
        finished: AtomicBool::new(false),
    });
    let mut e = parachute_voice::early::EarlyTranscriber::new(st.clone(), RATE);
    let mut pcm = vec![];
    for _ in 0..5 {
        for v in [samples(210, 9000), samples(300, 0)] {
            pcm.extend(&v);
            e.feed(&v, &pcm)
        }
        wait(10)
    }
    drop(e);
    let alive = st.active.load(SeqCst);
    st.finished.store(true, SeqCst);
    wait(50);
    assert!(
        alive <= 2,
        "one 2.55s recording, {} live workers after drop, peak {}",
        alive,
        st.high.load(SeqCst)
    )
}
#[test]
fn invalidated_text_keeps_short_deadline() {
    let data = [
        samples(120, 0),
        samples(300, 9000),
        samples(270, 0),
        samples(210, 120),
        samples(900, 0),
    ]
    .concat();
    let run = |early| {
        let clock = Clock::manual();
        hear(
            &hear::pace_on(&clock, data.clone()),
            &AtomicBool::new(false),
            Arc::new(Fixed("Open Files.")),
            &HearOptions {
                clock,
                early,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let off = run(EarlyMode::Off);
    let on = run(EarlyMode::On);
    let count = |h: &Heard| h.pcm.iter().filter(|v| v.unsigned_abs() == 120).count() / 16;
    assert_eq!(count(&off), 210);
    assert_eq!(on.early.discarded, 1);
    assert_eq!(
        count(&on),
        count(&off),
        "soft ending kept in ms, early vs off; {:?}, sense {:?}, silence {}",
        on.early,
        on.sense,
        on.silence_ms
    )
}
#[test]
fn contact_during_tail() {
    let one = |step: usize| {
        let v = Voice::silent();
        let clock = Clock::manual();
        let t = clock.now();
        v.note("Done.", t - ms(200), Some(t));
        let (tx, rx) = Paced::new(&clock);
        let source = [
            samples(120, 0),
            samples(300, 9000),
            samples(300, 0),
            samples(420, 9000),
            samples(900, 0),
        ]
        .concat();
        let p = thread::spawn(move || {
            source.chunks(16 * step).all(|c| tx.send(c));
        });
        let h = hear(
            &rx,
            &AtomicBool::new(false),
            Arc::new(Fixed("Stop.")),
            &HearOptions {
                barge_in: false,
                voice: Some(v),
                clock,
                ..Default::default()
            },
        )
        .unwrap();
        drop(rx);
        p.join().unwrap();
        h.text
    };
    let a = one(20);
    let b = one(30);
    assert_eq!(a, b, "same late 420ms clear voice at 20ms vs 30ms input chunks")
}
#[test]
fn decomposed_stop() {
    assert!(utterance::is_stop("Arrête !"));
    assert!(
        utterance::is_stop("Arre\u{302}te !"),
        "NFD equivalent of Arrête not recognized"
    )
}
#[test]
fn model_failure_loop() {
    use parachute_voice::turn::{Smart, TurnModel};
    struct Model(AtomicUsize);
    impl TurnModel for Model {
        fn name(&self) -> &str {
            "fail"
        }
        fn complete_probability(&self, _: &[i16], _: u32) -> Result<f32> {
            self.0.fetch_add(1, SeqCst);
            anyhow::bail!("not available")
        }
    }
    let m = Arc::new(Model(AtomicUsize::new(0)));
    let h = hear(
        &hear::pace(clip(), true),
        &AtomicBool::new(false),
        Arc::new(Fixed("open files")),
        &HearOptions {
            model: Some(m.clone()),
            turn: TurnConfig {
                smart: Smart::Model,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        m.0.load(SeqCst),
        1,
        "one pause, failing model held silence {}ms",
        h.silence_ms
    )
}
#[test]
fn failed_stop_transcription() {
    let (tx, rx) = channel();
    let st = Arc::new(Count(AtomicUsize::new(0), true));
    let cancel = flag();
    let ear = Ear::spawn(rx, st.clone(), HearOptions::default(), flag(), cancel.clone());
    ear.work(None);
    feed(&tx, &clip());
    drop(tx);
    let next = ear.next(&|| false);
    assert_eq!(st.0.load(SeqCst), 1);
    assert!(
        next.is_none() && !cancel.load(SeqCst) && ear.take_failure().is_some(),
        "transcription failed in work; no cancellation, no notification, no ignored log"
    )
}
#[test]
fn old_pause_response_overlaps_new_voice() {
    let (sp, _) = output();
    sp.say(Arc::new(Talk), "First response.");
    assert!(comes(|| sp.voice().playing_since().is_some()));
    let (st, entered, release) = gate("open the browser");
    let (source, rx) = Paced::new(&Clock::default());
    let opts = HearOptions {
        voice: Some(sp.voice()),
        ..Default::default()
    };
    let worker = thread::spawn(move || hear(&rx, &AtomicBool::new(false), st, &opts).unwrap());
    assert!(source.play(&samples(360, 9000)));
    entered.recv_timeout(PATIENCE).unwrap();
    sp.cut();
    sp.say(Arc::new(Talk), "Second response.");
    let start = Instant::now();
    assert!(comes(|| sp.voice().said_since(start, ms(0)).contains("Second")));
    release.send(()).unwrap();
    wait(50);
    assert!(source.play(&samples(120, 0)));
    wait(100);
    let still = sp.voice().speaking();
    drop(source);
    release.send(()).unwrap();
    let h = worker.join().unwrap();
    sp.cut();
    sp.wait();
    assert!(
        still,
        "probe of old generation cut the next generation: barged={}",
        h.barged
    )
}
