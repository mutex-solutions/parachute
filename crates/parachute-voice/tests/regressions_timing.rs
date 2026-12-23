// SPDX-License-Identifier: Apache-2.0
//! Regressions from the voice bug hunt, mostly in real time.
use parachute_voice::clock::Clock;
use parachute_voice::early::EarlyMode;
use parachute_voice::hear::{Ended, HearOptions, Paced, hear, pace, pace_on};
use parachute_voice::session::{Ear, Mode, WorkVerdict};
use parachute_voice::speaker::{NullOut, Speaker, Voice};
use parachute_voice::stt::{ElevenLabsStt, OpenAiStt, Stt};
use parachute_voice::tts::{CachedTts, ElevenLabsTts, OpenAiTts, Sink, Tts, stream_pcm};
use parachute_voice::turn::{Endpointer, Preset, Sense, TurnConfig, TurnEvent};
use parachute_voice::vad::{EndReason, Vad, VadConfig, VadEvent};
use parachute_voice::{echo, pcm, resample, utterance};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A path for this test's files and sockets (relative: socket paths are limited to 108 bytes).
fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new("../../target/tmp");
    std::fs::create_dir_all(dir).unwrap();
    dir.join(format!("{}-{name}", std::process::id()))
}
fn tone(ms: u32, amp: f32) -> Vec<i16> {
    (0..16 * ms as usize)
        .map(|i| ((i as f32 * 0.07).sin() * amp * 32767.0) as i16)
        .collect()
}
fn speech(ms: u32) -> Vec<i16> {
    let mut o = vec![];
    let mut loud = true;
    for _ in 0..ms / 120 {
        o.extend(tone(120, if loud { 0.3 } else { 0.08 }));
        loud = !loud;
    }
    o
}
/// White noise at about `db` dBFS.
fn noise(ms: u32, db: f32) -> Vec<i16> {
    let amp = 10f32.powf(db / 20.0) * 3f32.sqrt() * 32767.0;
    let mut x = 12345u32;
    (0..16 * ms as usize)
        .map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            ((x >> 16) as i16 as f32 / 32768.0 * amp) as i16
        })
        .collect()
}
fn mix(a: &[i16], b: &[i16]) -> Vec<i16> {
    a.iter().zip(b).map(|(x, y)| x.saturating_add(*y)).collect()
}

struct Says(&'static str, u64, bool, AtomicU32);
fn says(t: &'static str, ms: u64, local: bool) -> Arc<Says> {
    Arc::new(Says(t, ms, local, AtomicU32::new(0)))
}
impl Stt for Says {
    fn name(&self) -> &str {
        "says"
    }
    fn stays_local(&self) -> bool {
        self.2
    }
    fn transcribe(&self, _: &[i16], _: u32) -> anyhow::Result<String> {
        self.3.fetch_add(1, SeqCst);
        std::thread::sleep(Duration::from_millis(self.1));
        if self.0 == "ERR" {
            anyhow::bail!("connection refused")
        }
        Ok(self.0.into())
    }
}
/// How long to wait for what must come: only a hang takes this long.
const PATIENCE: Duration = Duration::from_secs(60);
/// Runs `f` on a thread; None when it is still running after `d`.
fn within<T: Send + 'static>(d: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(d).ok()
}
fn utter() -> Vec<i16> {
    let mut a = tone(200, 0.0);
    a.extend(speech(720));
    a.extend(tone(1800, 0.0));
    a
}

#[test]
fn a01_go_ahead_right_after_the_plan_question_is_heard() {
    for (said, reply) in [
        (
            "Open Settings and turn on dark mode. Shall I go ahead?",
            "Go ahead.",
        ),
        ("Sorry, yes or no?", "Yes."),
        ("Sorry, yes or no?", "No."),
    ] {
        let voice = Voice::silent();
        let clock = Clock::manual();
        let now = clock.now();
        // The question ended 100 ms before the microphone audio below; the user answers 200 ms in.
        voice.note(
            said,
            now - Duration::from_secs(3),
            Some(now - Duration::from_millis(100)),
        );
        let o = HearOptions {
            voice: Some(voice),
            clock: clock.clone(),
            ..Default::default()
        };
        let h = hear(
            &pace_on(&clock, utter()),
            &AtomicBool::new(false),
            says(reply, 20, true),
            &o,
        )
        .unwrap();
        println!(
            "said {said:?} reply {reply:?} -> text {:?} echo_only {}",
            h.text, h.echo_only
        );
        assert_eq!(h.text, reply);
    }
}

#[test]
fn a02_a_dead_microphone_does_not_hang_the_request() {
    let r = within(PATIENCE, || {
        let (_tx, rx) = channel::<Vec<i16>>(); // stream error: device.rs keeps the sender, no more chunks
        let o = HearOptions {
            no_speech_s: Some(1.0),
            max_s: 2.0,
            ..Default::default()
        };
        hear(&rx, &AtomicBool::new(false), says("x", 0, true), &o)
            .unwrap()
            .ended
    });
    assert_eq!(r, Some(Ended::NoSpeech), "no_speech_s = 1, max_s = 2");
}

#[test]
fn a03_early_stt_works_with_quiet_room_noise() {
    for db in [-80.0, -54.0, -50.0, -47.0] {
        let mut a = tone(500, 0.0);
        a.extend(speech(960));
        a.extend(tone(2500, 0.0));
        let a = mix(&a, &noise(a.len() as u32 / 16, db));
        let clock = Clock::manual();
        let h = hear(
            &pace_on(&clock, a),
            &AtomicBool::new(false),
            says("search for", 30, true),
            &HearOptions {
                clock,
                ..Default::default()
            },
        )
        .unwrap();
        println!(
            "noise {db} dBFS: early started {} used {} | ended {:?} after {} ms sense {:?}",
            h.early.started, h.early.used, h.ended, h.silence_ms, h.sense
        );
        assert!(
            h.early.started > 0,
            "room noise {db} dBFS: early speech-to-text never ran; the unfinished \"search for\" was closed after {} ms (1600 wanted)",
            h.silence_ms
        );
    }
}

#[test]
fn a04_a_failed_stop_transcription_does_not_send_an_empty_stop() {
    let (source, rx) = Paced::new(&Clock::default());
    let interrupt = Arc::new(AtomicBool::new(false));
    let e = Ear::spawn(
        rx,
        says("ERR", 100, false),
        HearOptions {
            no_speech_s: None,
            ..Default::default()
        },
        interrupt.clone(),
        Arc::new(AtomicBool::new(false)),
    );
    assert!(source.play(&utter()[..16000]));
    interrupt.store(true, SeqCst); // the talk key, once
    let first = e.next(&|| false).unwrap();
    assert!(first.is_err());
    // What listen.rs does: say "I didn't catch that", set(Listening) (clears the flag), listen on.
    interrupt.store(false, SeqCst);
    assert!(source.settle());
    drop(source);
    // All that comes now is the empty recording the closing source ends.
    let second = e.next(&|| false).map(|h| h.unwrap().ended);
    assert_eq!(
        second,
        Some(Ended::SourceClosed),
        "one key press gave a second, empty Stopped result: listen.rs:304 closes the session on it"
    );
}

struct Queue(Mutex<Vec<(&'static str, u64)>>);
impl Stt for Queue {
    fn name(&self) -> &str {
        "q"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, _: &[i16], _: u32) -> anyhow::Result<String> {
        let (t, ms) = self.0.lock().unwrap().remove(0);
        std::thread::sleep(Duration::from_millis(ms));
        Ok(t.into())
    }
}
/// Speaks for `ms` in real time.
struct Talk(u64);
impl Tts for Talk {
    fn name(&self) -> &str {
        "talk"
    }
    fn id(&self) -> String {
        "talk".into()
    }
    fn speak(&self, _: &str, out: Sink) -> anyhow::Result<()> {
        for _ in 0..self.0 / 20 {
            std::thread::sleep(Duration::from_millis(20));
            if !out(16000, &[1; 320]) {
                break;
            }
        }
        Ok(())
    }
}

#[test]
fn a07_a_wav_reply_with_a_trailing_chunk_plays_only_its_data() {
    let mut wav = pcm::wav_bytes(&[5i16; 100], 24000);
    wav.extend_from_slice(b"LIST");
    wav.extend_from_slice(&400u32.to_le_bytes());
    wav.extend(std::iter::repeat_n(b'Z', 400));
    let mut got = vec![];
    stream_pcm(std::io::Cursor::new(wav), 24000, &mut |_, s| {
        got.extend_from_slice(s);
        true
    })
    .unwrap();
    assert_eq!(
        got.len(),
        100,
        "samples played; the metadata peaks at {}",
        got.iter().map(|s| s.unsigned_abs()).max().unwrap()
    );
}

#[test]
fn a08_a_short_unsupported_wav_is_an_error() {
    let mut wav = pcm::wav_bytes(&[5i16; 800], 24000);
    wav[20] = 3; // IEEE float
    let mut n = 0;
    let r = stream_pcm(std::io::Cursor::new(wav), 24000, &mut |_, s| {
        n += s.len();
        true
    });
    assert!(
        r.is_err(),
        "Ok(()) with {n} samples: nothing is spoken and nothing is reported"
    );
}

#[test]
fn a09_a_json_body_is_not_played_as_audio() {
    let (url, _) = server(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 38\r\nConnection: close\r\n\r\n{\"error\":\"model tts-1 is not loaded\"} ".to_vec());
    let mut n = 0;
    let r = OpenAiTts::new(&url, None, "tts-1", "v").speak("hi", &mut |_, s| {
        n += s.len();
        true
    });
    assert!(r.is_err(), "a JSON error body was played as {n} samples");
}

fn server(reply: Vec<u8>) -> (String, std::thread::JoinHandle<String>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let h = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(PATIENCE)).unwrap();
        let mut data = vec![];
        let mut b = [0u8; 8192];
        while let Ok(n) = s.read(&mut b) {
            if n == 0 {
                break;
            }
            data.extend_from_slice(&b[..n]);
            // The request came; the rest of it, if any, is right behind.
            s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        }
        let _ = s.write_all(&reply);
        String::from_utf8_lossy(&data).to_string()
    });
    (url, h)
}

#[test]
fn a10_a_key_with_a_stray_character_is_not_printed() {
    // A fake key pasted with an invisible zero-width space.
    let key = "sk-FAKE1234\u{200b}5678".to_string();
    let mut e = ElevenLabsStt::new(key.clone(), "m");
    e.base_url = "http://127.0.0.1:9".into();
    let a = format!("{:#}", e.transcribe(&[0; 10], 16000).unwrap_err());
    let b = format!(
        "{:#}",
        OpenAiStt::new("http://127.0.0.1:9", Some(key.clone()), "m")
            .transcribe(&[0; 10], 16000)
            .unwrap_err()
    );
    let mut t = ElevenLabsTts::new(key.clone(), "m", "v");
    t.base_url = "http://127.0.0.1:9".into();
    let c = format!("{:#}", t.speak("x", &mut |_, _| true).unwrap_err());
    println!("{a}\n{b}\n{c}");
    assert!(
        !a.contains("FAKE1234") && !b.contains("FAKE1234") && !c.contains("FAKE1234"),
        "the key is in the error text"
    );
}

#[test]
fn a11_url_credentials_are_not_printed() {
    let e = format!(
        "{:#}",
        OpenAiStt::new("http://user:hunter2@127.0.0.1:9", None, "m")
            .transcribe(&[0; 10], 16000)
            .unwrap_err()
    );
    assert!(!e.contains("hunter2"), "{e}");
}

#[test]
fn a12_a_redirect_does_not_forward_the_elevenlabs_key() {
    let (other, seen) = server(
        b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\n{\"text\":\"hi\"}".to_vec(),
    );
    let other = other.replace("127.0.0.1", "localhost"); // another host name
    let (url, _) = server(
        format!(
            "HTTP/1.1 302 Found\r\nLocation: {other}/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes(),
    );
    let mut e = ElevenLabsStt::new("FAKEKEY".into(), "m");
    e.base_url = url;
    let r = e.transcribe(&[0; 10], 16000);
    std::thread::sleep(Duration::from_millis(400));
    // Best is never to ask the other host at all.
    let req = if seen.is_finished() {
        seen.join().unwrap()
    } else {
        String::new()
    };
    println!("result {r:?}\n{req}");
    assert!(
        !req.contains("FAKEKEY"),
        "xi-api-key was sent to the redirect target"
    );
}

#[test]
fn a13_the_resampler_keeps_the_end_of_the_audio() {
    for (from, to) in [
        (48000u32, 16000u32),
        (44100, 16000),
        (8000, 16000),
        (16000, 48000),
        (24000, 48000),
        (16000, 44100),
    ] {
        // Silence, with a tone in the last 20 ms only.
        let n = from as usize;
        let tail = n / 50;
        let input: Vec<f32> = (0..n)
            .map(|i| {
                if i >= n - tail {
                    (i as f32 * 1000.0 * std::f32::consts::TAU / from as f32).sin()
                } else {
                    0.0
                }
            })
            .collect();
        let out = resample::resample_buffer(&input, from, to);
        let e = |x: &[f32], r: u32| x.iter().map(|v| v * v).sum::<f32>() / r as f32;
        println!(
            "{from} -> {to}: {} samples out, energy of the last 20 ms kept: {:.0}%",
            out.len(),
            100.0 * e(&out, to) / e(&input, from)
        );
    }
    let n = 16000usize;
    let input: Vec<f32> = (0..n)
        .map(|i| if i >= n - 320 { (i as f32 * 0.4).sin() } else { 0.0 })
        .collect();
    let out = resample::resample_buffer(&input, 16000, 48000);
    let peak = out.iter().fold(0f32, |a, b| a.max(b.abs()));
    assert!(
        peak > 0.5,
        "a full-scale tone in the last 20 ms of a phrase comes out with peak {peak}"
    );
}

#[test]
fn a14_a_damaged_cache_file_does_not_kill_the_speaker() {
    let dir = tmp("c14");
    let _ = std::fs::remove_dir_all(&dir);
    let t = Arc::new(CachedTts {
        inner: Arc::new(Talk(100)),
        dir: dir.clone(),
    });
    t.speak("On it.", &mut |_, _| true).unwrap();
    let f = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    let len = std::fs::metadata(&f).unwrap().len() as usize;
    std::fs::write(&f, vec![0u8; len]).unwrap(); // zero-filled, as after a power cut
    let sp = Speaker::spawn(Box::new(|f| Ok(Box::new(NullOut(f)))));
    sp.say(t, "On it.");
    sp.wait();
    sp.say(Arc::new(Talk(40)), "Done.");
    sp.wait();
    assert!(
        !sp.voice().speaking() && sp.first_sound().is_some(),
        "speaking() stuck at {}, later phrases played: {}",
        sp.voice().speaking(),
        sp.first_sound().is_some()
    );
}

/// Hangs like a stalled server until ureq's 60 s timeout.
struct Stall;
impl Tts for Stall {
    fn name(&self) -> &str {
        "stall"
    }
    fn id(&self) -> String {
        "stall".into()
    }
    fn speak(&self, _: &str, _: Sink) -> anyhow::Result<()> {
        std::thread::sleep(Duration::from_secs(60));
        Ok(())
    }
}

#[test]
fn a15_a_cut_ends_a_stalled_synthesis() {
    let sp = Speaker::spawn(Box::new(|f| Ok(Box::new(NullOut(f)))));
    sp.say(Arc::new(Stall), "x");
    std::thread::sleep(Duration::from_millis(100));
    let t0 = Instant::now();
    sp.cut();
    sp.wait();
    assert!(
        t0.elapsed() < Duration::from_secs(10),
        "wait() after cut() took {:?}",
        t0.elapsed()
    );
}

#[test]
fn a16_a_stalled_tts_server_real_client() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        let c = l.accept();
        std::thread::sleep(Duration::from_secs(90));
        drop(c);
    });
    let sp = Speaker::spawn(Box::new(|f| Ok(Box::new(NullOut(f)))));
    sp.say(Arc::new(OpenAiTts::new(&url, None, "m", "v")), "Done.");
    std::thread::sleep(Duration::from_millis(200));
    let t0 = Instant::now();
    sp.cut();
    drop(sp);
    assert!(
        t0.elapsed() < Duration::from_secs(10),
        "closing the speaker after cut() took {:?}",
        t0.elapsed()
    );
}

fn events(cfg: VadConfig, a: &[i16]) -> Vec<(char, u64, Option<EndReason>)> {
    Vad::new(cfg)
        .feed(a)
        .into_iter()
        .map(|e| match e {
            VadEvent::Start { at } => ('S', at / 16, None),
            VadEvent::End { at, reason, .. } => ('E', at / 16, Some(reason)),
        })
        .collect()
}

#[test]
fn a17_steady_noise_after_a_silent_first_window() {
    let plain = events(VadConfig::default(), &noise(50_000, -38.0));
    let mut a = vec![0i16; 480];
    a.extend(noise(50_000, -38.0));
    let ev = events(VadConfig::default(), &a);
    println!("noise only: {plain:?}\n30 ms of zeros first: {ev:?}");
    // It may open one, which is recognised as noise and thrown away.
    assert!(
        ev.len() <= 2 && ev.iter().all(|e| e.0 == 'S' || e.2 == Some(EndReason::OnlyNoise)),
        "{ev:?}"
    );
}

#[test]
fn a18_steady_loud_noise_is_learned() {
    let ev = events(VadConfig::default(), &noise(65_000, -30.0));
    assert!(
        ev.len() <= 2,
        "a steady -30 dBFS fan opens utterance after utterance: {ev:?}"
    );
}

#[test]
fn a19_max_silence_reports_why_it_waited() {
    let cfg = TurnConfig::preset(Preset::Normal);
    let mut ep = Endpointer::new(cfg);
    let mut a = speech(960);
    a.extend(tone(3000, 0.0));
    for c in a.chunks(320) {
        if let Some(p) = ep.probe() {
            ep.note_text(p, Sense::Incomplete);
        }
        for e in ep.feed(c) {
            if let TurnEvent::End {
                sense, silence_ms, ..
            } = e
            {
                assert_eq!(sense, Sense::Incomplete, "closed after {silence_ms} ms");
                return;
            }
        }
    }
}

#[test]
fn a20_a_failing_early_run_is_not_retried_in_the_same_pause() {
    let stt = says("ERR", 1, true);
    let _ = hear(
        &pace(utter(), true),
        &AtomicBool::new(false),
        stt.clone(),
        &HearOptions::default(),
    );
    let n = stt.3.load(SeqCst);
    assert!(n <= 2, "{n} requests to a failing server for one short utterance");
}

#[test]
fn a21_transcripts_keep_real_parentheses_and_stars() {
    assert_eq!(
        utterance::clean_transcript("Call (555) 123-4567."),
        "Call (555) 123-4567."
    );
}
#[test]
fn a22_transcripts_keep_stars() {
    assert_eq!(
        utterance::clean_transcript("calculate 2 * 3 * 4"),
        "calculate 2 * 3 * 4"
    );
}

#[test]
fn a23_echo_with_a_hyphen_or_a_dot_is_removed() {
    for s in ["Wi-Fi is off.", "Opened index.html.", "It is 3.5 degrees."] {
        println!("{s:?} -> {:?}", echo::strip(s, s));
    }
    assert_eq!(echo::strip("Wi-Fi is off.", "Wi-Fi is off."), "");
}
#[test]
fn a24_hyphen_echo_followed_by_a_request() {
    assert_eq!(
        echo::strip("Opened index.html. Now close the window.", "Opened index.html."),
        "Now close the window."
    );
}

#[test]
fn a25_a_request_that_starts_like_the_answer_is_kept_whole() {
    let said = "Done. I opened the files app. Open the settings app?";
    assert_eq!(echo::strip("Open the calculator.", said), "Open the calculator.");
}

#[test]
fn a26_turn_max_s_above_60_is_respected() {
    let turn =
        TurnConfig::from_lookup(&|k: &str| (k == "PARACHUTE_TURN_MAX_S").then(|| "120".into())).unwrap();
    // As listen.rs builds it: everything else from the default.
    let h = hear(
        &pace(speech(90_000), false),
        &AtomicBool::new(false),
        says("x", 0, false),
        &HearOptions {
            turn,
            no_speech_s: None,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(h.ended, Ended::SourceClosed, "cut at {} ms", h.timing.audio_ms);
}

#[test]
fn a27_a_continuation_heard_late_is_still_a_continuation() {
    // Inside the merge window by the clock, but the ear is still transcribing something else.
    let mut a = tone(100, 0.0);
    a.extend(speech(240)); // a cough, closed at about 0.95 s
    a.extend(tone(700, 0.0));
    a.extend(speech(720)); // starts at 1.04 s: inside the 2 s window
    a.extend(tone(900, 0.0));
    let stt = Arc::new(Queue(Mutex::new(vec![
        ("[cough]", 2500),
        ("and turn on dark mode.", 50),
    ])));
    let clock = Clock::manual();
    let until = clock.now() + Duration::from_secs(2);
    let e = Ear::spawn(
        pace_on(&clock, a),
        stt,
        HearOptions {
            no_speech_s: None,
            clock,
            ..Default::default()
        },
        Default::default(),
        Default::default(),
    );
    e.work(Some(until));
    assert!(e.next(&|| false).is_none());
    let v = e.take_verdict();
    assert_eq!(
        v,
        Some(WorkVerdict::Continuation("and turn on dark mode.".into())),
        "ignored: {:?}",
        e.take_ignored()
    );
}

#[test]
fn a28_pre_roll_zero_still_keeps_the_first_word() {
    let turn =
        TurnConfig::from_lookup(&|k: &str| (k == "PARACHUTE_TURN_PRE_ROLL_MS").then(|| "0".into())).unwrap();
    let h = hear(
        &pace(utter(), true),
        &AtomicBool::new(false),
        says("x", 0, false),
        &HearOptions {
            turn,
            early: EarlyMode::Off,
            ..Default::default()
        },
    )
    .unwrap();
    let last = h.pcm.iter().rposition(|s| s.unsigned_abs() > 100).unwrap();
    assert!(
        last / 16 >= 700,
        "720 ms were spoken, {} ms are in the recording",
        last / 16
    );
}

#[test]
fn a29_elevenlabs_base_url_with_v1() {
    let (url, seen) = server(
        b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nConnection: close\r\n\r\n{\"text\":\"hi\"}".to_vec(),
    );
    let mut e = ElevenLabsStt::new("k".into(), "m");
    e.base_url = format!("{url}/v1");
    let _ = e.transcribe(&[0; 10], 16000);
    let r = seen.join().unwrap();
    assert!(
        r.starts_with("POST /v1/speech-to-text"),
        "{}",
        r.lines().next().unwrap()
    );
}

#[test]
fn a30_stop_said_during_a_slow_transcription_is_heard_in_time() {
    // Work mode; side talk is being transcribed (for a minute) when the user says "stop".
    let mut a = speech(480);
    a.extend(tone(800, 0.0));
    a.extend(speech(480));
    a.extend(tone(6000, 0.0));
    let cancel = Arc::new(AtomicBool::new(false));
    let stt = Arc::new(Queue(Mutex::new(vec![
        ("hello mum", 60_000),
        ("Wait, stop.", 50),
    ])));
    let e = Ear::spawn(
        pace(a, true),
        stt,
        HearOptions {
            no_speech_s: None,
            ..Default::default()
        },
        Default::default(),
        cancel.clone(),
    );
    e.work(None);
    let t0 = Instant::now();
    while !cancel.load(SeqCst) && t0.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(cancel.load(SeqCst), "\"stop\" waits for what was said before it");
}

#[test]
fn a31_talking_again_uses_speech_start_of_the_recording_in_hold_mode() {
    let mut a = speech(480);
    a.extend(tone(2200, 0.0));
    a.extend(speech(480));
    a.extend(tone(300, 0.0));
    let clock = Clock::manual();
    let t0 = clock.now();
    let h = hear(
        &pace_on(&clock, a),
        &AtomicBool::new(false),
        says("x", 0, false),
        &HearOptions {
            vad_end: false,
            clock,
            ..Default::default()
        },
    )
    .unwrap();
    let s = h.speech_start.unwrap().duration_since(t0);
    assert!(
        s < Duration::from_millis(500),
        "speech_start is {s:?} after the start; the first word was at 0"
    );
}

fn answer_window(said: &str, reply: &'static str, gap_ms: u64) -> (String, bool) {
    let voice = Voice::silent();
    let clock = Clock::manual();
    let now = clock.now();
    voice.note(said, now - Duration::from_secs(3), Some(now));
    let mut a = tone(gap_ms as u32, 0.0);
    a.extend(speech(480));
    a.extend(tone(1800, 0.0));
    let o = HearOptions {
        voice: Some(voice),
        clock: clock.clone(),
        ..Default::default()
    };
    let h = hear(
        &pace_on(&clock, a),
        &AtomicBool::new(false),
        says(reply, 20, true),
        &o,
    )
    .unwrap();
    (h.text, h.echo_only)
}

#[test]
fn b01_answers_to_the_prompts_by_delay() {
    let p = "Open Settings and turn on dark mode. Shall I go ahead?";
    let y = "Sorry, yes or no?";
    let mut hs = vec![];
    for (said, reply) in [(p, "Go ahead."), (p, "Yes."), (y, "Yes."), (y, "No.")] {
        for gap in [100, 300, 450, 600, 1000] {
            hs.push(std::thread::spawn(move || {
                (said, reply, gap, answer_window(said, reply, gap))
            }));
        }
    }
    let mut lost = 0;
    for h in hs {
        let (said, reply, gap, (text, echo)) = h.join().unwrap();
        println!("{said:?} | {reply:?} {gap} ms after it ended -> {text:?} echo_only {echo}");
        lost += u32::from(text.is_empty());
    }
    assert_eq!(lost, 0, "answers dropped as echo");
}

#[test]
fn b04_failed_stop_twenty_times() {
    let mut extra = 0;
    for _ in 0..20 {
        let (source, rx) = Paced::new(&Clock::default());
        let int = Arc::new(AtomicBool::new(false));
        let e = Ear::spawn(
            rx,
            says("ERR", 30, false),
            HearOptions {
                no_speech_s: None,
                ..Default::default()
            },
            int.clone(),
            Default::default(),
        );
        assert!(source.play(&utter()[..16000]));
        int.store(true, SeqCst);
        assert!(e.next(&|| false).unwrap().is_err());
        int.store(false, SeqCst); // Control::set(Phase::Listening), as early as it can come
        assert!(source.settle());
        drop(source);
        while let Some(h) = e.next(&|| false) {
            extra += u32::from(h.unwrap().ended == Ended::Stopped);
        }
    }
    assert_eq!(extra, 0, "of 20 presses");
}

#[test]
fn b05_early_stt_by_room_noise() {
    let hs: Vec<_> = [-60.0f32, -54.0, -52.0, -51.0, -50.0, -48.0, -46.0]
        .into_iter()
        .map(|db| {
            std::thread::spawn(move || {
                let mut a = tone(500, 0.0);
                a.extend(speech(960));
                a.extend(tone(2500, 0.0));
                let a = mix(&a, &noise(a.len() as u32 / 16, db));
                let level = pcm::rms_dbfs(&a[..8000]);
                let clock = Clock::manual();
                let h = hear(
                    &pace_on(&clock, a),
                    &AtomicBool::new(false),
                    says("search for", 30, true),
                    &HearOptions {
                        clock,
                        ..Default::default()
                    },
                )
                .unwrap();
                (level, h.early.started, h.silence_ms, h.timing.stt_ms)
            })
        })
        .collect();
    let r: Vec<_> = hs.into_iter().map(|h| h.join().unwrap()).collect();
    for x in &r {
        println!(
            "room {:.1} dBFS: early runs {}, closed after {} ms, stt wait {} ms",
            x.0, x.1, x.2, x.3
        );
    }
    assert!(r.iter().all(|x| x.1 > 0));
}

#[test]
fn b06_an_8khz_headset_in_a_noisy_room() {
    // 8 kHz noise through the capture resampler, as device.rs does it.
    let n: Vec<f32> = pcm::to_f32(&noise(12_500, -38.0)); // 200000 samples = 25 s at 8 kHz
    let mut r = resample::StreamResampler::new(8000, 16000).unwrap();
    let mut out = vec![];
    for c in n.chunks(160) {
        out.extend(pcm::to_i16(&r.push(c)));
    }
    println!(
        "first four 30 ms windows: {:?} dBFS",
        out.chunks(480).take(4).map(pcm::rms_dbfs).collect::<Vec<_>>()
    );
    let ev = events(VadConfig::default(), &out);
    assert!(
        ev.len() <= 2 && ev.iter().all(|e| e.0 == 'S' || e.2 == Some(EndReason::OnlyNoise)),
        "steady noise only, at 8 kHz: {ev:?}; control, same noise at 16 kHz: {:?}",
        events(VadConfig::default(), &noise(25_000, -38.0))
    );
}

#[test]
fn b07_two_starts_over_a_stale_socket() {
    use parachute_voice::control::{Claim, claim};
    let mut both = 0;
    for i in 0..500 {
        let p = tmp(&format!("s{i}.sock"));
        drop(std::os::unix::net::UnixListener::bind(&p).unwrap());
        let b = Arc::new(std::sync::Barrier::new(2));
        let hs: Vec<_> = (0..2)
            .map(|_| {
                let (p, b) = (p.clone(), b.clone());
                std::thread::spawn(move || {
                    b.wait();
                    claim(&p, "toggle")
                })
            })
            .collect();
        let r: Vec<_> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        both += u32::from(r.iter().all(|c| matches!(c, Ok(Claim::Owner(_)))));
        drop(r);
        let _ = std::fs::remove_file(&p);
    }
    assert_eq!(both, 0, "of 500 simultaneous starts gave two owners");
}
#[test]
fn b08_two_starts_without_a_stale_socket() {
    use parachute_voice::control::{Claim, claim};
    let (mut both, mut err) = (0, 0);
    for i in 0..500 {
        let p = tmp(&format!("t{i}.sock"));
        let b = Arc::new(std::sync::Barrier::new(2));
        let hs: Vec<_> = (0..2)
            .map(|_| {
                let (p, b) = (p.clone(), b.clone());
                std::thread::spawn(move || {
                    b.wait();
                    claim(&p, "toggle")
                })
            })
            .collect();
        let r: Vec<_> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        both += u32::from(r.iter().all(|c| matches!(c, Ok(Claim::Owner(_)))));
        err += r.iter().filter(|c| c.is_err()).count();
        drop(r);
        let _ = std::fs::remove_file(&p);
    }
    assert_eq!((both, err), (0, 0), "(two owners, errors) of 500");
}

#[test]
fn b09_a_request_right_after_the_answer_keeps_its_first_words() {
    let (t, _) = answer_window(
        "I opened the files app. Should I open the settings app too?",
        "Open the calculator.",
        300,
    );
    assert_eq!(t, "Open the calculator.");
}
/// Side talk is loud (0.9), the echo soft (0.3): the text follows the level, whatever the number of calls.
struct ByLevel(u64);
impl Stt for ByLevel {
    fn name(&self) -> &str {
        "level"
    }
    fn stays_local(&self) -> bool {
        false
    }
    fn transcribe(&self, p: &[i16], _: u32) -> anyhow::Result<String> {
        let side = p.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) > 20000;
        std::thread::sleep(Duration::from_millis(if side { self.0 } else { 100 }));
        Ok(if side {
            "hello mum"
        } else {
            "Done. The folder is open."
        }
        .into())
    }
}
/// Speaks until its clock has gone on by so many ms.
struct TalkOn(Clock, u64);
impl Tts for TalkOn {
    fn name(&self) -> &str {
        "talk on"
    }
    fn id(&self) -> String {
        "talk on".into()
    }
    fn speak(&self, _: &str, out: Sink) -> anyhow::Result<()> {
        let end = self.0.now() + Duration::from_millis(self.1);
        while out(16000, &[1; 320]) && self.0.now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
}
fn run(slow: u64) -> (Vec<String>, Vec<String>) {
    let mut a = tone(100, 0.0);
    a.extend(speech(720).iter().map(|s| s * 3)); // ends 0.82 s, closed 1.4 s
    a.extend(tone(1300, 0.0));
    a.extend(speech(960)); // echo of the answer, 2.12 - 3.08 s
    a.extend(tone(1500, 0.0));
    let clock = Clock::manual();
    let sp = Speaker::spawn_on(clock.clone(), Box::new(|f| Ok(Box::new(NullOut(f)))));
    let o = HearOptions {
        voice: Some(sp.voice()),
        no_speech_s: None,
        clock: clock.clone(),
        ..Default::default()
    };
    let (source, rx) = Paced::new(&clock);
    let e = Ear::spawn(
        rx,
        Arc::new(ByLevel(slow)),
        o,
        Default::default(),
        Default::default(),
    );
    e.work(None);
    let (work, after) = a.split_at(16 * 2000);
    assert!(source.play(work)); // the agent is done: as listen.rs:398
    e.set_mode(Mode::Request);
    sp.say(Arc::new(TalkOn(clock, 1000)), "Done. The folder is open.");
    while sp.voice().playing_since().is_none() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(source.play(after));
    drop(source);
    let mut got = vec![];
    while let Some(r) = e.next(&|| false) {
        let h = r.unwrap();
        if !h.text.is_empty() {
            got.push(h.text)
        }
    }
    (got, e.take_ignored())
}
#[test]
fn c01_control_fast() {
    let r = run(100);
    println!("{r:?}");
    assert!(r.0.is_empty());
    assert_eq!(r.1, ["hello mum"]);
}
#[test]
fn c02_slow_transcription() {
    let r = run(3500);
    assert!(r.0.is_empty(), "requests {:?}, ignored {:?}", r.0, r.1);
}
