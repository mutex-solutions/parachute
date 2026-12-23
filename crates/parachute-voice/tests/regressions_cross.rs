// SPDX-License-Identifier: Apache-2.0
//! Regressions from the cross-check of the voice bug hunt. No live devices or services.
use parachute_voice::{
    clock::Clock,
    control::{self, Claim, Control, Phase},
    early::EarlyMode,
    hear::{Ended, HearOptions, Paced, hear, pace},
    pcm,
    semantic::{Sense, completeness},
    session::{Ear, Mode, WorkVerdict},
    speaker::{NullOut, Speaker},
    stt::Stt,
    tts::{CachedTts, Sink, Tts, stream_pcm},
};
use std::time::Duration as D;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc::{self, channel},
    },
};
/// A path for this test's files and sockets (relative: socket paths are limited to 108 bytes).
fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new("../../target/tmp");
    std::fs::create_dir_all(dir).unwrap();
    dir.join(format!("{}-{name}", std::process::id()))
}
const ACK: &str = "On it.";
/// How long to wait for what must come: only a hang takes this long.
const PATIENCE: D = D::from_secs(60);
fn tone(ms: usize, amp: i16) -> Vec<i16> {
    (0..ms * 16)
        .map(|i| if i % 80 < 40 { amp } else { -amp })
        .collect()
}
fn clip(ms: usize) -> Vec<i16> {
    [tone(120, 0), tone(ms, 8000), tone(1900, 0)].concat()
}
fn work_opts() -> HearOptions {
    HearOptions {
        no_speech_s: None,
        early: EarlyMode::Off,
        ..Default::default()
    }
}
struct Words(&'static str);
impl Stt for Words {
    fn name(&self) -> &str {
        "fixture"
    }
    fn stays_local(&self) -> bool {
        true
    }
    fn transcribe(&self, _: &[i16], _: u32) -> anyhow::Result<String> {
        Ok(self.0.to_owned())
    }
}
fn socket(key: &str) -> (PathBuf, Control) {
    let p = tmp(&format!("{key}.sock"));
    let Claim::Owner(c) = control::claim(&p, "toggle").unwrap() else {
        panic!()
    };
    (p, c)
}
fn signal(path: &Path, cmd: &str) -> String {
    control::send(path, cmd).unwrap().unwrap()
}
struct Pending {
    entered: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}
impl Tts for Pending {
    fn name(&self) -> &str {
        "pending"
    }
    fn id(&self) -> String {
        "test".into()
    }
    fn speak(&self, _: &str, out: Sink) -> anyhow::Result<()> {
        self.entered.send(()).unwrap();
        self.release.lock().unwrap().recv_timeout(PATIENCE).unwrap();
        out(16000, &[8; 16]);
        Ok(())
    }
}
#[test]
fn d04_stop_before_any_playback() {
    let sp = Speaker::spawn(Box::new(|f| Ok(Box::new(NullOut(f)))));
    let (started, rx) = channel();
    let (tx, release) = channel();
    sp.say(
        Arc::new(Pending {
            entered: started,
            release: Mutex::new(release),
        }),
        "On it.",
    );
    rx.recv_timeout(PATIENCE).unwrap();
    let mut results = vec![];
    for barge_in in [true, false] {
        let opts = HearOptions {
            voice: Some(sp.voice()),
            barge_in,
            ..work_opts()
        };
        let h = hear(
            &pace(clip(210), true),
            &AtomicBool::new(false),
            Arc::new(Words("Stop.")),
            &opts,
        )
        .unwrap();
        results.push((barge_in, h.text, h.echo_only));
    }
    assert!(sp.first_sound().is_none());
    assert!(sp.voice().playing_since().is_none());
    tx.send(()).unwrap();
    sp.wait();
    assert_eq!(results[1].1, "Stop.", "(barge_in, text, echo_only) = {results:?}");
}
#[test]
fn d05_noise_tag_must_not_change_turn() {
    let mut results = vec![];
    for words in ["Search for.", "Search for [noise]."] {
        let h = hear(
            &pace(clip(510), true),
            &AtomicBool::new(false),
            Arc::new(Words(words)),
            &HearOptions::default(),
        )
        .unwrap();
        assert_eq!(completeness(&h.text), Sense::Incomplete);
        results.push((words, h.text, h.sense, h.silence_ms, h.early.used));
    }
    assert_eq!(results[0].3, results[1].3, "{results:?}");
}
/// Tells the two halves of a request apart by their loudness.
struct Two(AtomicUsize);
impl Stt for Two {
    fn name(&self) -> &str {
        "two"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, pcm: &[i16], _: u32) -> anyhow::Result<String> {
        self.0.fetch_add(1, SeqCst);
        let second = pcm.iter().any(|v| *v > 8500);
        Ok(if second {
            "the notes folder"
        } else {
            "and then open"
        }
        .to_string())
    }
}
#[test]
fn d06_two_continuations_survive_until_work_unwinds() {
    let clock = Clock::manual();
    let (source, rx) = Paced::new(&clock);
    let stt = Arc::new(Two(AtomicUsize::new(0)));
    let ear = Ear::spawn(
        rx,
        stt.clone(),
        HearOptions {
            clock: clock.clone(),
            ..work_opts()
        },
        Default::default(),
        Default::default(),
    );
    ear.work(Some(clock.now() + D::from_millis(2500)));
    // The second half begins 960 ms into the 2500.
    let audio = [tone(300, 8000), tone(660, 0), tone(330, 9000), tone(660, 0)].concat();
    assert!(source.play(&audio));
    drop(source);
    assert!(ear.next(&|| false).is_none());
    assert_eq!(stt.0.load(SeqCst), 2);
    assert!(ear.cancel_flag().load(SeqCst));
    assert!(ear.take_ignored().is_empty());
    assert_eq!(
        ear.take_verdict(),
        Some(WorkVerdict::Continuation("and then open the notes folder".into()))
    );
}
/// What becomes of "with Notes", said after `quiet` ms, when merging ends after 280 ms.
fn said_after(quiet: usize) -> (Option<WorkVerdict>, Vec<String>) {
    let clock = Clock::manual();
    let (source, rx) = Paced::new(&clock);
    let ear = Ear::spawn(
        rx,
        Arc::new(Words("with Notes")),
        HearOptions {
            clock: clock.clone(),
            ..work_opts()
        },
        Default::default(),
        Default::default(),
    );
    ear.work(Some(clock.now() + D::from_millis(280)));
    // One detector window (30 ms) at a time, as finely as it can hear.
    for c in [tone(quiet, 0), tone(330, 8000), tone(700, 0)]
        .concat()
        .chunks(480)
    {
        assert!(source.send(c));
    }
    drop(source);
    assert!(ear.next(&|| false).is_none());
    (ear.take_verdict(), ear.take_ignored())
}
#[test]
fn d07_merge_deadline_is_onset_not_third_window() {
    // The first voiced window ends at 270 ms; the third, which proves it is speech, at 330.
    assert_eq!(
        said_after(240),
        (Some(WorkVerdict::Continuation("with Notes".into())), vec![])
    );
    // Begun after the deadline it is no continuation.
    assert_eq!(said_after(330), (None, vec!["with Notes".to_string()]));
}
struct SlowStt {
    entered: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}
impl Stt for SlowStt {
    fn name(&self) -> &str {
        "blocked"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, _: &[i16], _: u32) -> anyhow::Result<String> {
        self.entered.send(()).unwrap();
        self.release.lock().unwrap().recv_timeout(PATIENCE).unwrap();
        Ok("open files".into())
    }
}
#[test]
fn d08_key_during_successful_stt_does_not_end_next_turn() {
    let (p, ctl) = socket("late");
    ctl.set(Phase::Listening);
    let (entered, wait) = channel();
    let (go, release) = channel();
    let (source, rx) = Paced::new(&Clock::default());
    let ear = Ear::spawn(
        rx,
        Arc::new(SlowStt {
            entered,
            release: Mutex::new(release),
        }),
        work_opts(),
        ctl.stop.clone(),
        ctl.signals.cancel.clone(),
    );
    assert!(source.play(&[tone(300, 8000), tone(600, 0)].concat()));
    wait.recv_timeout(PATIENCE).unwrap();
    println!("status={}, toggle={}", signal(&p, "status"), signal(&p, "toggle"));
    assert!(source.settle()); // the ear sees the key before the transcript comes
    go.send(()).unwrap();
    let first = ear.next(&|| false).unwrap().unwrap();
    assert_eq!(first.text, "open files");
    ctl.set(Phase::Working);
    ear.work(None);
    assert!(source.settle()); // the work lasts until the ear has seen the key
    ear.set_mode(Mode::Request);
    ctl.set(Phase::Listening);
    drop(source);
    // All that comes now is the empty recording the closing source ends.
    let second = ear.next(&|| false).map(|r| {
        let h = r.unwrap();
        (h.ended, h.text)
    });
    assert_eq!(
        second,
        Some((Ended::SourceClosed, String::new())),
        "first result={:?}, second closes session",
        first.ended
    );
}
#[test]
fn d09_noise_stream_restarts_in_production() {
    struct Count(AtomicUsize);
    impl Stt for Count {
        fn name(&self) -> &str {
            "count"
        }
        fn stays_local(&self) -> bool {
            false
        }
        fn transcribe(&self, _: &[i16], _: u32) -> anyhow::Result<String> {
            self.0.fetch_add(1, SeqCst);
            Ok(String::new())
        }
    }
    let mut counts = vec![];
    for (lead, amp) in [(0, 413), (30, 413), (0, 1036)] {
        let stt = Arc::new(Count(AtomicUsize::new(0)));
        let ear = Ear::spawn(
            pace([tone(lead, 0), tone(65_000, amp)].concat(), false),
            stt.clone(),
            work_opts(),
            Default::default(),
            Default::default(),
        );
        let mut ends = vec![];
        while let Some(h) = ear.next(&|| false) {
            ends.push(h.unwrap().ended);
        }
        counts.push((lead, amp, stt.0.load(SeqCst), ends));
    }
    println!("(leading silence ms, amplitude, STT calls, ends)={counts:?}");
    assert_eq!(
        counts.iter().map(|t| t.2).collect::<Vec<_>>(),
        vec![0, 0, 0],
        "a steady noise is nothing to transcribe"
    );
}
#[test]
fn d10_valid_list_chunk() {
    let mut w = pcm::wav_bytes(&[2, 3], 16000);
    w.extend_from_slice(b"LIST\x10\0\0\0INFOINAM\x04\0\0\0abc\0");
    let length = (w.len() - 8) as u32;
    w[4..8].copy_from_slice(&length.to_le_bytes());
    let h = hound::WavReader::new(&w[..]).unwrap();
    assert_eq!(h.duration(), 2);
    let mut data = vec![];
    stream_pcm(&w[..], 16000, &mut |_, p| {
        data.extend_from_slice(p);
        true
    })
    .unwrap();
    assert_eq!(data, vec![2, 3]);
}
#[test]
fn d11_valid_float_short_wav() {
    let mut file = std::io::Cursor::new(Vec::new());
    let mut w = hound::WavWriter::new(
        &mut file,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )
    .unwrap();
    for _ in 0..250 {
        w.write_sample(0.5f32).unwrap();
    }
    w.finalize().unwrap();
    let bytes = file.into_inner();
    assert_eq!(hound::WavReader::new(&bytes[..]).unwrap().duration(), 250);
    let mut count = 0;
    let status = stream_pcm(&bytes[..], 16000, &mut |_, p| {
        count += p.len();
        true
    });
    assert!(
        status.is_err(),
        "bytes={} status={status:?} played={count}",
        bytes.len()
    );
}
struct Billed(AtomicUsize);
impl Tts for Billed {
    fn name(&self) -> &str {
        "billed"
    }
    fn id(&self) -> String {
        "cold".into()
    }
    fn speak(&self, _: &str, out: Sink) -> anyhow::Result<()> {
        self.0.fetch_add(1, SeqCst);
        std::thread::sleep(D::from_millis(150));
        out(16000, &[12; 1600]);
        Ok(())
    }
}
#[test]
fn d12_background_warm_and_playback_bill_twice() {
    let dir = tmp("cold");
    std::fs::create_dir(&dir).unwrap();
    let backend = Arc::new(Billed(AtomicUsize::new(0)));
    let cached = Arc::new(CachedTts {
        dir,
        inner: backend.clone(),
    });
    let warmer = cached.clone();
    let h = std::thread::spawn(move || warmer.speak(ACK, &mut |_, _| true).unwrap());
    while backend.0.load(SeqCst) == 0 {
        std::thread::yield_now();
    }
    cached.speak(ACK, &mut |_, _| true).unwrap();
    h.join().unwrap();
    let after = backend.0.load(SeqCst);
    cached.speak(ACK, &mut |_, _| true).unwrap();
    assert_eq!(
        (after, backend.0.load(SeqCst)),
        (1, 1),
        "(calls after overlapping cold requests, calls after warm hit)"
    );
}

// Backends that run a program on this computer (`parachute_voice::cmd`).

/// Two recordings of the same length are transcribed at the same moment: each command
/// must get its own file.
#[test]
fn e01_two_recordings_of_one_length_do_not_share_a_file() {
    let stt = Arc::new(parachute_voice::cmd::CommandStt::new(
        "sleep 0.3; tail -c 2 {file} | od -An -tu2",
    ));
    let runs: Vec<_> = [11i16, 22, 33, 44]
        .into_iter()
        .map(|v| {
            let stt = stt.clone();
            std::thread::spawn(move || (v.to_string(), stt.transcribe(&[v; 1600], 16_000)))
        })
        .collect();
    for r in runs {
        let (want, got) = r.join().unwrap();
        assert_eq!(got.unwrap(), want);
    }
}

/// `espeak-ng --stdout` and `sox` cannot know the length yet and write 0x7ffff000.
#[test]
fn e02_a_made_up_wav_length_is_an_open_end() {
    let mut wav = pcm::wav_bytes(&[7; 800], 22_050);
    wav[40..44].copy_from_slice(&0x7fff_f000u32.to_le_bytes());
    let mut n = 0;
    let r = stream_pcm(&wav[..], 24_000, &mut |_, s| {
        n += s.len();
        true
    });
    assert_eq!(n, 800);
    assert!(r.is_ok(), "{r:?}");
}

/// `spd-say` plays the sound itself and has to be told to stop, so after a cut the
/// speaker lets the backend end before the process may exit.
#[test]
fn e03_a_cut_lets_the_backend_stop_its_own_sound() {
    struct PlaysItself(Arc<AtomicBool>, mpsc::Sender<()>);
    impl Tts for PlaysItself {
        fn name(&self) -> &str {
            "plays itself"
        }
        fn id(&self) -> String {
            "plays itself".into()
        }
        fn speak(&self, _text: &str, out: Sink) -> anyhow::Result<()> {
            while out(24_000, &[]) {
                let _ = self.1.send(());
                std::thread::sleep(D::from_millis(40));
            }
            std::thread::sleep(D::from_millis(30)); // `spd-say -S`
            self.0.store(true, SeqCst);
            Ok(())
        }
    }
    let stopped = Arc::new(AtomicBool::new(false));
    let sp = Speaker::spawn(Box::new(|first| Ok(Box::new(NullOut(first)))));
    let (playing, plays) = channel();
    sp.say(Arc::new(PlaysItself(stopped.clone(), playing)), "a long answer");
    plays.recv_timeout(PATIENCE).unwrap();
    sp.cut();
    drop(sp);
    assert!(stopped.load(SeqCst), "the voice went on after the exit");
}
