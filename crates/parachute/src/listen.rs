//! `parachute listen`: press a key, speak, Parachute does the task and answers aloud.
//!
//! Capture (mic or WAV) -> end of turn -> transcript -> the same agent loop as
//! `parachute run` -> a short spoken acknowledgement at once and the result at the end.
//!
//! Without `--once` it is a persistent assistant: the microphone stays open for the
//! whole session, each answer is followed by listening for the next request, the user
//! can talk over an answer (it is cut and the request heard), say "stop" while it
//! works, and go on with a request it had already started on ("… and turn on dark
//! mode"). A second invocation, `--stop` or `--send` talks to the running one through
//! the control socket (see `parachute_voice::control`).

use crate::ask_aloud::{self, VoiceStep};
use anyhow::{Context, Result};
use parachute_core::agent::ask::{self, Next, Offer};
use parachute_core::agent::plan::{self, PlanApprover, PlanDecision, PlanRequest};
use parachute_core::agent::say;
use parachute_voice::control::{self, Answer, Claim, Control, Phase};
use parachute_voice::early::EarlyMode;
use parachute_voice::hear::{self, Ended, HearOptions, Heard};
use parachute_voice::session::{Ear, Mode, WorkVerdict};
use parachute_voice::speaker::{Speaker, Voice};
use parachute_voice::tts::{CachedTts, Sink, Tts};
use parachute_voice::turn::TurnConfig;
use parachute_voice::{device, pcm, stt, tts, utterance};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Spoken as soon as the request is understood; cached on disk, so it plays at once.
const ACK: &str = "On it.";
const STOPPED: &str = "Okay.";
const STOPPED_WORK: &str = "Okay, stopped.";
const MISSED: &str = "Sorry, I didn't catch that.";
const YES_OR_NO: &str = "Sorry, yes or no?";
/// The speech server failed: the user was heard, so "I didn't catch that" would be wrong.
const STT_DOWN: &str = "I can't reach the speech server.";
const STT_REFUSED: &str = "The speech server refused my key. Check the voice settings.";
const NOT_DOING: &str = ask_aloud::NO;
/// The answer to "Did that work?" was yes.
const GOOD: &str = "Good.";
/// An offer ("Want me to try again?") stands this long after the run.
const OFFER: Duration = Duration::from_secs(60);
/// How long a plan waits for its answer.
const PLAN_ANSWER: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 30 });

/// Options of `parachute listen`.
pub struct ListenArgs {
    pub once: bool,
    pub audio: Option<PathBuf>,
    pub play_audio: bool,
    pub hold: bool,
    pub stop: bool,
    pub send: Option<String>,
    pub plan: bool,
    pub mic: Option<String>,
    pub list_mics: bool,
    pub quiet: bool,
    pub model: Option<String>,
    pub yes: bool,
    pub max_turns: Option<u32>,
    pub verbose: bool,
    pub json: bool,
    pub save_audio: Option<PathBuf>,
}

/// Plays fixed samples: lets a WAV file go through a [`Speaker`].
struct Clip(Vec<i16>);

impl Tts for Clip {
    fn name(&self) -> &str {
        "clip"
    }
    fn id(&self) -> String {
        "clip".into()
    }
    fn speak(&self, _text: &str, out: Sink) -> Result<()> {
        for c in self.0.chunks(1600) {
            if !out(pcm::RATE, c) {
                break;
            }
        }
        Ok(())
    }
}

/// `PARACHUTE_BARGE_IN=off` drops whatever is heard while Parachute speaks.
fn barge_in_from_env() -> bool {
    std::env::var("PARACHUTE_BARGE_IN")
        .map(|v| !matches!(v.trim().to_lowercase().as_str(), "0" | "off" | "false" | "no"))
        .unwrap_or(true)
}

/// `PARACHUTE_TURN_MERGE_MS`: speech that starts within this long after a request
/// ended continues it (default 2500; 0 turns merging off).
fn merge_window_from_env() -> Result<Duration> {
    match std::env::var("PARACHUTE_TURN_MERGE_MS") {
        Ok(v) if !v.trim().is_empty() => {
            let ms: u64 = v.trim().parse().with_context(|| {
                format!("PARACHUTE_TURN_MERGE_MS must be a number of milliseconds (got {v:?})")
            })?;
            Ok(Duration::from_millis(ms.min(30_000)))
        }
        _ => Ok(Duration::from_millis(2500)),
    }
}

/// Speaks a plan and hears the answer; the pill answers through the socket.
struct VoicePlan<'a> {
    ear: &'a Ear,
    ctl: &'a Control,
    say: &'a dyn Fn(&str, bool),
    /// Called when the plan is approved and the work begins.
    begins: &'a dyn Fn(),
}

impl PlanApprover for VoicePlan<'_> {
    fn review(&mut self, r: &PlanRequest) -> PlanDecision {
        let sig = &self.ctl.signals;
        // Stopped or closed: nothing the user says or clicks after it counts.
        let over = || sig.cancelled() || sig.dismissed();
        if over() {
            return PlanDecision::Reject; // stopped while the plan was made
        }
        self.ctl.set(Phase::Confirming);
        self.ear.set_mode(Mode::Reply);
        eprintln!(
            "parachute listen: plan {}: {} {}",
            r.round,
            parachute_core::agent::risk::printable_lines(r.plan),
            plan::QUESTION
        );
        let _card = crate::ui::show_plan(r.plan);
        (self.say)(&format!("{} {}", say::plan_aloud(r.plan), plan::QUESTION), false);
        let asked = Instant::now();
        let mut reasked = false;
        let decision = loop {
            let answer = std::cell::Cell::new(None);
            let heard = self.ear.next(&|| {
                answer.set(sig.take_answer());
                answer.get().is_some() || over() || asked.elapsed() > PLAN_ANSWER
            });
            // A stop outranks a click that came while it was being read, and "Stop! Don't do that!"
            // is no change to the plan.
            let answer = answer.get().or_else(|| sig.take_answer());
            let approved = answer == Some(Answer::Approve);
            let stop = matches!(&heard, Some(Ok(h)) if !h.over_own_voice && utterance::stops_work(&h.text, true)
                || approved && ask_aloud::refuses(h, plan::QUESTION));
            if over() || stop {
                if let (true, Some(Ok(h))) = (stop, &heard) {
                    eprintln!("parachute listen: plan answer heard: {:?} (stop)", h.text);
                }
                break PlanDecision::Reject;
            }
            if let Some(a) = answer {
                eprintln!("parachute listen: plan answered from the pill: {a:?}");
                break match a {
                    Answer::Approve => PlanDecision::Approve,
                    Answer::Reject => PlanDecision::Reject,
                };
            }
            let text = match heard {
                Some(Ok(h)) => h.text,
                Some(Err(e)) => {
                    eprintln!("parachute listen: could not transcribe the answer: {e:#}");
                    String::new()
                }
                // Dismissed, timed out, or the source closed.
                None => break PlanDecision::Reject,
            };
            if text.is_empty() {
                if reasked {
                    break PlanDecision::Reject;
                }
                reasked = true;
                (self.say)(YES_OR_NO, true);
                continue;
            }
            eprintln!("parachute listen: plan answer heard: {text:?}");
            // Every stop word refuses, not only those the plan check knows.
            break if utterance::is_stop(&text) {
                PlanDecision::Reject
            } else {
                plan::interpret(&text)
            };
        };
        // "Stop" may have begun before a click approved the plan: the work waits for those words.
        let mut taken_back = false;
        if decision == PlanDecision::Approve {
            let heard = self.ear.hear_out(ask_aloud::HEAR_OUT, &over);
            taken_back = heard.failed || heard.said.iter().any(|t| ask::consent(t, "") == ask::Consent::No);
        }
        // Stopped or closed in the meantime: that outranks any answer.
        let decision = if over() || taken_back {
            PlanDecision::Reject
        } else {
            decision
        };
        match &decision {
            _ if over() => {}
            PlanDecision::Approve => (self.say)(ACK, true),
            PlanDecision::Reject => (self.say)(NOT_DOING, true),
            PlanDecision::Change(_) => {}
        }
        // The pill still shows the plan, and its countdown would end the work on screen.
        if decision != PlanDecision::Reject {
            crate::ui::emit(parachute_core::ui_event::UiEvent::Working { task: r.task.into() });
        }
        if decision == PlanDecision::Approve {
            (self.begins)();
        }
        // Back to work: the planner call, or the next plan.
        self.ctl.set(Phase::Working);
        self.ear.set_mode(Mode::Work);
        decision
    }
}

/// Run `parachute listen`. Returns the process exit code.
pub fn run(a: ListenArgs) -> Result<i32> {
    let path = control::socket_path()?;
    if a.stop || a.send.is_some() {
        let msg = a.send.as_deref().unwrap_or("stop");
        match control::send(&path, msg)? {
            Some(reply) if a.send.is_some() => println!("{reply}"),
            Some(reply) => eprintln!("parachute listen: {reply}"),
            None if a.send.is_some() => println!("not running"),
            None => eprintln!("parachute listen: not running"),
        }
        return Ok(0);
    }
    if a.list_mics {
        for n in device::input_names()? {
            println!("{n}");
        }
        return Ok(0);
    }
    // Check the settings before the socket is claimed, so a typo is reported at once.
    let max_turns = crate::turns(a.max_turns)?;
    let turn = TurnConfig::from_env()?;
    let merge = merge_window_from_env()?;
    // Claim the socket first: a quick tap of a push-to-talk key must find us.
    let ctl = match control::claim(&path, "toggle")? {
        Claim::Owner(c) => c,
        Claim::Sent(reply) => {
            eprintln!("parachute listen: {reply}");
            return Ok(0);
        }
    };
    let sig = ctl.signals.clone();
    ctl.set(Phase::Listening);
    // Start capturing before anything slow, so the first words are not lost. The
    // microphone then stays open until the session ends.
    let (source, chunks) = Source::open(&a)?;
    let source_name = source.describe();
    let source = RefCell::new(Some(source));

    let stt = stt::from_env()?;
    let early = EarlyMode::parse(std::env::var("PARACHUTE_STT_EARLY").ok().as_deref())?;
    let voice = if a.quiet { None } else { tts::from_env()? };
    let speaker = voice.as_ref().map(|_| Speaker::spawn(device::speaker_output()));
    let ack: Option<Arc<dyn Tts>> = voice.as_ref().map(|v| {
        let dir = CachedTts::default_dir().unwrap_or_else(|| PathBuf::from(".parachute-tts"));
        Arc::new(CachedTts {
            inner: v.clone(),
            dir,
        }) as Arc<dyn Tts>
    });
    // Fill the phrase cache in the background on first use.
    if let Some(ack) = ack.clone() {
        std::thread::spawn(move || {
            for p in [
                ACK,
                STOPPED,
                STOPPED_WORK,
                MISSED,
                YES_OR_NO,
                NOT_DOING,
                ask_aloud::NO_ANSWER,
                ask_aloud::TOO_LONG,
                GOOD,
                ask::TRY_AGAIN,
                STT_DOWN,
                STT_REFUSED,
            ] {
                let _ = ack.speak(p, &mut |_, _| true);
            }
        });
    }
    warm_local(&stt, voice.as_ref());
    // One request and out, or a session that stays.
    let single = a.once || a.audio.is_some();
    let plan_always = a.plan || crate::plan_check_from_env();
    let own_voice = speaker.as_ref().map_or_else(Voice::silent, Speaker::voice);
    let opts = HearOptions {
        vad_end: !a.hold,
        early,
        turn,
        no_speech_s: single.then_some(10.0),
        model: turn_model(&turn),
        voice: Some(own_voice.clone()),
        barge_in: barge_in_from_env(),
        level: Some(sig.level.clone()),
        once: a.once,
        ..HearOptions::default()
    };
    let mut platform = parachute_linux::LinuxBackend::new(None)?;
    platform.on_effect = crate::ui::effect_hook();
    eprintln!(
        "parachute listen: {} (stt {}, early {}, tts {}, {}{}{}){}",
        source_name,
        stt.name(),
        if early.enabled_for(stt.as_ref()) {
            "on"
        } else {
            "off"
        },
        voice.as_ref().map(|v| v.name()).unwrap_or("off"),
        turn.describe(),
        opts.model
            .as_ref()
            .map(|m| format!(", turn model {}", m.name()))
            .unwrap_or_default(),
        if plan_always { ", plan check on" } else { "" },
        if a.hold {
            ", recording until --stop"
        } else if single {
            ""
        } else {
            ", staying open: talk any time; say \"stop\" or press the key again to close"
        }
    );
    // `cached`: a fixed phrase, played from the cache.
    let say = |text: &str, cached: bool| {
        let tts = if cached { &ack } else { &voice };
        if let (Some(sp), Some(t)) = (&speaker, tts) {
            sp.say(t.clone(), text);
        }
    };
    let chunks = crate::ui::tap_level(chunks);
    let ear = Ear::spawn(chunks, stt.clone(), opts, ctl.stop.clone(), sig.cancel.clone());

    // Speech goes on until the user closes the assistant; the key does it for a single run.
    let go_on = || !sig.dismissed() && !(single && ctl.stop.load(Ordering::SeqCst));

    // Without a pill, a terminal shows the risky steps and takes a typed answer as well.
    let typed =
        (!a.yes && crate::ui::client().is_none() && std::io::IsTerminal::is_terminal(&std::io::stdin()))
            .then(ask_aloud::typed_lines);

    // A single run hears no stop. When it cannot ask about a step either, the microphone closes as
    // soon as the work begins: after the request, or after its plan was approved.
    let nothing_more_to_hear = || {
        if a.once && !can_ask(a.yes, typed.is_some()) {
            source.take();
        }
    };
    let mut code = 0;
    let mut first = true;
    let mut standing: Option<Standing> = None;
    loop {
        ctl.set(Phase::Listening);
        crate::ui::listening(std::mem::take(&mut first));
        ear.set_mode(Mode::Request);
        let heard = match ear.next(&|| sig.dismissed()) {
            Some(Ok(h)) => h,
            Some(Err(e)) => {
                eprintln!("parachute listen: could not transcribe: {e:#}");
                let words = stt_failed(&format!("{e:#}"));
                crate::ui::emit(parachute_core::ui_event::UiEvent::Error {
                    message: words.into(),
                });
                say(words, true);
                if single {
                    code = 1;
                    break;
                }
                continue;
            }
            None => {
                if !sig.dismissed() && !single {
                    eprintln!("parachute listen: the microphone stopped; closing");
                }
                break;
            }
        };
        if sig.dismissed() {
            break;
        }
        ctl.set(Phase::Working);
        report_heard(&heard, stt.name());
        if !heard.text.is_empty() {
            crate::ui::emit(parachute_core::ui_event::UiEvent::Heard {
                text: heard.text.clone(),
            });
        }
        if let Some(path) = &a.save_audio {
            std::fs::write(path, pcm::wav_bytes(&heard.pcm, pcm::RATE))
                .with_context(|| format!("cannot write {}", path.display()))?;
        }
        if heard.text.is_empty() {
            if heard.ended == Ended::Stopped && !a.once {
                break; // an empty toggle ends a session
            }
            if heard.ended == Ended::SourceClosed && !single {
                eprintln!("parachute listen: the microphone stopped; closing");
                break;
            }
            if (heard.ended != Ended::NoSpeech || a.once) && !heard.echo_only {
                say(MISSED, true);
            }
            if single {
                code = 1;
                break;
            }
            continue;
        }
        let mut task = heard.text.clone();
        // "That's all, thanks" ends the session; it is no answer, whatever was asked.
        let offer = standing.take().filter(|o| {
            heard.speech_start.unwrap_or(heard.text_at) < o.until && !utterance::is_goodbye(&heard.text)
        });
        match offer.map(|o| (after_offer(o.offer, &heard.text), o)) {
            Some((Next::Again, o)) => task = o.task,
            Some((Next::Told, o)) => task = ask::told(&o.task, &o.asked, &heard.text),
            Some((Next::Fine, _)) => {
                say(GOOD, true);
                continue;
            }
            Some((Next::No, o)) if o.offer == Offer::DidItWork => {
                standing = Some(Standing {
                    offer: Offer::TryAgain,
                    until: Instant::now() + OFFER,
                    ..o
                });
                say(ask::TRY_AGAIN, true);
                continue;
            }
            // "Um": the answer is still to come.
            Some((Next::Later, o)) => {
                standing = Some(o);
                continue;
            }
            Some((Next::No | Next::Stopped, _)) => {
                say(STOPPED, true);
                continue;
            }
            Some((Next::Request, _)) | None
                if utterance::is_stop(&heard.text) || utterance::is_goodbye(&heard.text) =>
            {
                say(STOPPED, true);
                break;
            }
            // "Yes" after the time was up, or said to somebody else: no request.
            Some((Next::Request, _)) | None if ask::only_an_answer(&heard.text) => {
                eprintln!("parachute listen: nothing was asked, ignored: {:?}", heard.text);
                if single {
                    say(MISSED, true);
                    code = 1;
                    break;
                }
                continue;
            }
            Some((Next::Request, _)) | None => {}
        }
        // Time the first sound of this request, not the end of the last answer.
        if let Some(s) = &speaker {
            s.take_first_sound();
        }
        // With a plan check the first thing said is the plan, not "On it.".
        let planned = plan_always || plan::wants_plan(&task).0;
        if !planned {
            say(ACK, true);
            nothing_more_to_hear();
        }
        let mut merge_until = heard.speech_end.filter(|_| !merge.is_zero()).map(|t| t + merge);
        let stop_said = AtomicBool::new(false);
        let missed_said = AtomicBool::new(false);
        let step_refused = Cell::new(false);
        ctl.set(Phase::Working);
        let (out, plan_report, verdict) = loop {
            ear.work(merge_until);
            let mut plan_approver = VoicePlan {
                ear: &ear,
                ctl: &ctl,
                say: &say,
                begins: &nothing_more_to_hear,
            };
            let mut step_approver = approver(
                a.yes,
                VoiceStep {
                    ear: &ear,
                    ctl: &ctl,
                    say: &say,
                    voice: &own_voice,
                    show: &crate::ui::ask_step,
                    typed,
                    refused: &step_refused,
                    wait: ask_aloud::WAIT,
                },
            );
            // A stop is answered at once, also when the agent is inside a model call
            // that only returns later (no step runs after the flag is set).
            let running = AtomicBool::new(true);
            let watch = ear.watch();
            let (out, report) = std::thread::scope(|scope| {
                scope.spawn(|| {
                    while running.load(Ordering::SeqCst) {
                        if sig.cancelled() && !sig.dismissed() && !watch.continued() {
                            if !stop_said.swap(true, Ordering::SeqCst) {
                                own_voice.cut();
                                say(STOPPED_WORK, true);
                                eprintln!("parachute listen: stop: said so, no further step runs");
                            }
                            return;
                        }
                        // It may have been a "stop": the user must know to say it again.
                        if let Some(why) = watch.take_failure() {
                            eprintln!(
                                "parachute listen: could not transcribe what was said during the work: {why}"
                            );
                            if !missed_said.swap(true, Ordering::SeqCst) {
                                say(stt_failed(&why), true);
                            }
                        }
                        std::thread::sleep(Duration::from_millis(30));
                    }
                });
                let r = crate::run_agent(
                    &mut platform,
                    &task,
                    parachute_core::agent::Mode::Segments,
                    a.model.as_deref(),
                    &mut *step_approver,
                    max_turns,
                    a.verbose,
                    crate::Extras {
                        cancel: Some(sig.cancel.clone()),
                        plan: Some(&mut plan_approver),
                        plan_always,
                    },
                );
                running.store(false, Ordering::SeqCst);
                r
            })?;
            match ear.take_verdict() {
                Some(WorkVerdict::Continuation(more)) if !sig.halted() && !sig.dismissed() => {
                    // The turn was closed too early; nothing is lost: run the whole request.
                    eprintln!(
                        "parachute listen: the request went on: {more:?}; starting again with all of it"
                    );
                    task = format!("{} {more}", task.trim_end_matches(['.', '!', '?', ' ']));
                    merge_until = (!merge.is_zero()).then(|| Instant::now() + merge);
                    ctl.restart_work();
                }
                v => break (out, report, v),
            }
        };
        for text in ear.take_ignored() {
            eprintln!("parachute listen: heard while working, ignored: {text:?} (say \"stop\" to stop)");
        }
        let agent_done = Instant::now();
        // Read before the phase changes, which clears it.
        let halted = sig.halted();
        // From here on speech is the next request, also over the spoken answer. A single
        // run takes no other.
        if !single {
            ear.set_mode(Mode::Request);
        }
        ctl.set(Phase::Listening);
        // Everything queued so far (the acknowledgement, a plan) was short and is over.
        let ack_sound = speaker.as_ref().and_then(|s| {
            s.wait_while(&go_on);
            s.take_first_sound()
        });
        let said_stop = stop_said.load(Ordering::SeqCst);
        let stopped = said_stop || halted || verdict == Some(WorkVerdict::Stopped) || out.stopped();
        let refused_plan = plan_report.as_ref().is_some_and(|p| !p.approved);
        // "Okay, I won't." was said when the answer came; only a planning failure is explained.
        let plan_failed = plan_report
            .as_ref()
            .is_some_and(|p| !p.approved && (p.rounds == 0 || p.plan.is_empty()));
        if stopped && out.ok {
            eprintln!("parachute listen: the stop came when the work was already done");
        }
        // "Okay, I won't." was said when the step was refused.
        let told = step_refused.get() && out.end == parachute_core::agent::End::Refused;
        let mut answer = final_words(&out, stopped, said_stop, refused_plan || told, plan_failed);
        // What the user can say next, so that nothing needs a hand.
        if let (false, false, Some(offer), Some(words)) = (single, stopped, out.offer(), &mut answer) {
            if !offer.question().is_empty() {
                *words = format!("{words} {}", offer.question());
            }
            standing = Some(Standing {
                offer,
                task: task.clone(),
                asked: out.summary.clone(),
                until: Instant::now() + OFFER,
            });
        }
        if let Some(answer) = &answer {
            say(answer, stopped);
        }
        // A single run waits for its answer to be heard, and times it. A session
        // goes straight back to listening, so the user can cut the answer short.
        let answer_sound = speaker.as_ref().and_then(|s| {
            if single {
                s.wait_while(&go_on);
                s.take_first_sound()
            } else {
                None
            }
        });
        // With --json, stdout has the JSON line of each request and nothing else.
        let tell = |line: String| {
            if a.json {
                eprintln!("{line}");
            } else {
                println!("{line}");
            }
        };
        tell(format!(
            "{} {}",
            if out.ok { "DONE:" } else { "NOT DONE:" },
            out.user_text()
        ));
        tell(format!("said: {}", answer.as_deref().unwrap_or("(nothing)")));
        if !out.ok && !out.summary.trim().is_empty() {
            eprintln!("parachute listen: why: {}", out.summary.trim());
        }
        if let Some(p) = &plan_report {
            tell(format!(
                "plan check: {} after {} plan(s); planning {} ms (first plan {} ms), speaking and answer {} ms",
                if p.approved { "approved" } else { "not approved" },
                p.rounds,
                p.model_ms,
                p.first_plan_ms,
                p.wait_ms
            ));
        }
        let t = Timing::new(&heard, &out, ack_sound, agent_done, answer_sound);
        if a.json {
            println!("{}", t.json(&heard, &out, stt.name()));
        } else {
            println!("{}", t.line(&heard, &out));
        }
        code = if out.ok { 0 } else { 1 };
        if single || sig.dismissed() {
            break;
        }
    }
    if sig.dismissed() {
        // Closed by the user: do not finish the sentence.
        own_voice.cut();
        if let Some(Source::File { player: Some(p), .. }) = &*source.borrow() {
            p.cut();
        }
    }
    drop(ear); // nothing is heard or transcribed any more
    if let Some(sp) = &speaker {
        sp.wait_while(&go_on);
    }
    drop(source);
    drop(ctl);
    Ok(code)
}

/// The audio model that judges pauses, when this build has one and the settings ask for it.
fn turn_model(_turn: &TurnConfig) -> Option<Arc<dyn parachute_voice::turn::TurnModel>> {
    None
}

/// A local speech server loads its models on the first request, which can take
/// a second or more. While the user is still talking, send it one tiny request of
/// each kind so the real ones find the models loaded. Cloud backends are left alone.
fn warm_local(stt: &Arc<dyn stt::Stt>, voice: Option<&Arc<dyn Tts>>) {
    if stt.stays_local() {
        let stt = stt.clone();
        std::thread::spawn(move || {
            // A short tone: some servers skip pure silence before loading anything.
            let tone: Vec<i16> = (0..8000)
                .map(|i| ((i as f32 * 0.05).sin() * 3000.0) as i16)
                .collect();
            let _ = stt.transcribe(&tone, pcm::RATE);
        });
    }
    if let Some(v) = voice
        && v.stays_local()
    {
        let v = v.clone();
        std::thread::spawn(move || {
            let _ = v.speak("Ready.", &mut |_, _| false);
        });
    }
}

/// What to show and say when speech-to-text failed with `error`.
fn stt_failed(error: &str) -> &'static str {
    if error.contains("HTTP 401") || error.contains("HTTP 403") {
        STT_REFUSED
    } else {
        STT_DOWN
    }
}

/// What `text` means while `offer` stands. A stop comes before everything else: as the answer to
/// "Which Anna?" it would start the task again. When nothing was asked it closes the session.
fn after_offer(offer: Offer, text: &str) -> Next {
    if utterance::stops_work(text, true) {
        if offer.asks() {
            Next::Stopped
        } else {
            Next::Request
        }
    } else {
        ask::after_offer(offer, text)
    }
}

/// Whether the user can be asked about a risky step: it is shown in the pill or in the terminal.
fn can_ask(yes: bool, typed: bool) -> bool {
    !yes && (typed || crate::ui::client().is_some())
}

/// Who answers for a risky step: nobody has to with `--yes`; the user, by voice or by hand,
/// where the step can be shown; and else it is refused.
fn approver<'a>(yes: bool, step: VoiceStep<'a>) -> Box<dyn parachute_core::agent::policy::Approver + 'a> {
    use parachute_core::agent::policy;
    if yes {
        Box::new(policy::AllowAll)
    } else if can_ask(yes, step.typed.is_some()) {
        Box::new(step)
    } else {
        // Started from a key binding without a pill: the user cannot see what a yes would allow.
        Box::new(policy::DenyRisky)
    }
}

/// What Parachute offered after a run that did not end well, until `until`.
struct Standing {
    offer: Offer,
    task: String,
    /// What the planner asked for ([`Offer::Tell`]).
    asked: String,
    until: Instant,
}

fn report_heard(h: &Heard, stt: &str) {
    eprintln!(
        "parachute listen: heard {:?} ({} ms of audio, ended: {:?} after {} ms of silence, it sounded {:?}{}, stt {stt}{})",
        h.text,
        h.timing.audio_ms,
        h.ended,
        h.silence_ms,
        h.sense,
        if h.barged { ", talked over the answer" } else { "" },
        if h.early_enabled {
            format!(", early used {} discarded {}", h.early.used, h.early.discarded)
        } else {
            String::new()
        }
    );
}

/// Where the audio comes from. Dropping it closes the microphone.
enum Source {
    Mic {
        mic: device::Mic,
    },
    File {
        path: PathBuf,
        /// Kept alive so the file keeps playing while it is heard.
        player: Option<Speaker>,
    },
}

impl Source {
    fn open(a: &ListenArgs) -> Result<(Self, std::sync::mpsc::Receiver<Vec<i16>>)> {
        match &a.audio {
            Some(path) => {
                let samples = pcm::read_wav(path)?;
                let player = a.play_audio.then(|| {
                    let sp = Speaker::spawn(device::speaker_output());
                    sp.say(Arc::new(Clip(samples.clone())), "");
                    sp
                });
                Ok((
                    Self::File {
                        path: path.clone(),
                        player,
                    },
                    hear::pace(samples, true),
                ))
            }
            None => {
                let (mic, rx) = device::Mic::open(a.mic.as_deref())?;
                Ok((Self::Mic { mic }, rx))
            }
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Mic { mic } => format!("listening on {:?} ({} Hz)", mic.name, mic.device_rate),
            Self::File { path, .. } => format!("listening to {}", path.display()),
        }
    }
}

/// The timing line: where the time went from the end of speech to the spoken answer.
struct Timing {
    endpoint_ms: Option<u64>,
    stt_ms: u64,
    text_to_ack_ms: Option<u64>,
    speech_to_ack_ms: Option<u64>,
    agent_ms: u64,
    answer_after_agent_ms: Option<u64>,
    speech_to_answer_ms: Option<u64>,
    actions: usize,
}

impl Timing {
    fn new(
        h: &Heard,
        out: &parachute_core::agent::Outcome,
        ack: Option<Instant>,
        agent_done: Instant,
        answer: Option<Instant>,
    ) -> Self {
        let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_millis() as u64;
        Self {
            endpoint_ms: h.timing.endpoint_ms,
            stt_ms: h.timing.stt_ms,
            text_to_ack_ms: ack.map(|t| ms(h.text_at, t)),
            speech_to_ack_ms: h.speech_end.zip(ack).map(|(s, t)| ms(s, t)),
            agent_ms: out.ms,
            answer_after_agent_ms: answer.map(|t| ms(agent_done, t)),
            speech_to_answer_ms: h.speech_end.zip(answer).map(|(s, t)| ms(s, t)),
            actions: out.turns.iter().map(|t| t.actions.len()).sum(),
        }
    }

    fn line(&self, h: &Heard, out: &parachute_core::agent::Outcome) -> String {
        let opt = |v: Option<u64>| v.map(|v| format!("{v} ms")).unwrap_or_else(|| "-".into());
        format!(
            "timing: end of speech -> transcript {} (endpoint {} + stt {} ms{}) | first audio {} after transcript ({} after speech) | agent {:.1} s: {} model calls {} ms, {} actions {} ms, observe {} ms, check {} ms | answer audio {} after agent | total {} from end of speech",
            opt(h.timing.speech_end_to_text_ms),
            opt(self.endpoint_ms),
            self.stt_ms,
            if h.early_enabled {
                if h.early.used > 0 {
                    ", early stt used"
                } else {
                    ", early stt not used"
                }
            } else {
                ""
            },
            opt(self.text_to_ack_ms),
            opt(self.speech_to_ack_ms),
            self.agent_ms as f64 / 1000.0,
            out.model_calls,
            out.timing.model_ms,
            self.actions,
            out.timing.run_ms,
            out.timing.observe_ms,
            out.timing.check_ms,
            opt(self.answer_after_agent_ms),
            opt(self.speech_to_answer_ms),
        )
    }

    fn json(&self, h: &Heard, out: &parachute_core::agent::Outcome, stt: &str) -> String {
        serde_json::json!({
            "transcript": h.text,
            "stt": stt,
            "early": {"enabled": h.early_enabled, "used": h.early.used, "discarded": h.early.discarded},
            "audio_ms": h.timing.audio_ms,
            "endpoint_ms": self.endpoint_ms,
            "stt_ms": self.stt_ms,
            "speech_end_to_transcript_ms": h.timing.speech_end_to_text_ms,
            "transcript_to_first_audio_ms": self.text_to_ack_ms,
            "speech_end_to_first_audio_ms": self.speech_to_ack_ms,
            "agent_ms": self.agent_ms,
            "model_calls": out.model_calls,
            "actions": self.actions,
            "timing": out.timing,
            "answer_audio_after_agent_ms": self.answer_after_agent_ms,
            "speech_end_to_answer_audio_ms": self.speech_to_answer_ms,
            "ok": out.ok,
            "summary": out.summary,
            "user_text": out.user_text(),
            "turn": {"silence_ms": h.silence_ms, "sense": format!("{:?}", h.sense), "barged": h.barged},
        })
        .to_string()
    }
}

/// What is said when a run ends, or nothing when it was said already. Always the outcome's own
/// words for the person ([`Outcome::spoken_text`]): never the planner's step note, never the log.
fn final_words(
    out: &parachute_core::agent::Outcome,
    stopped: bool,
    said_stop: bool,
    refused_plan: bool,
    plan_failed: bool,
) -> Option<String> {
    if stopped {
        // A spoken "stop" was answered when it was heard.
        (!said_stop).then(|| STOPPED_WORK.to_string())
    } else if refused_plan {
        plan_failed.then(|| format!("Sorry. {}", out.spoken_text()))
    } else if out.ok || matches!(out.offer(), Some(Offer::DidItWork | Offer::Tell)) {
        Some(out.spoken_text())
    } else {
        Some(format!("Sorry. {}", out.spoken_text()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parachute_core::agent::{End, Outcome, Timing};
    use parachute_voice::clock::Clock;
    use parachute_voice::hear::Paced;

    fn outcome(end: End, summary: &str) -> Outcome {
        Outcome {
            ok: end == End::Done,
            end,
            private: false,
            summary: summary.into(),
            verdict: None,
            turns: Vec::new(),
            model_calls: 0,
            input_tokens: 0,
            output_tokens: 0,
            ms: 0,
            model_calls_ms: Vec::new(),
            model_first_text_ms: Vec::new(),
            timing: Timing::default(),
        }
    }

    #[test]
    fn the_session_says_an_answer_or_done_never_a_step() {
        let words = |end, summary: &str| final_words(&outcome(end, summary), false, false, false, false);
        assert_eq!(words(End::Done, "").as_deref(), Some("Done."));
        assert_eq!(
            words(
                End::Done,
                "Open Display settings and enable dark theme if it is off."
            )
            .as_deref(),
            Some("Done.")
        );
        assert_eq!(
            words(End::Done, "Today is Tuesday, December 22, 2026.").as_deref(),
            Some("Today is Tuesday, December 22, 2026.")
        );
        assert_eq!(
            words(End::Failed, "three failed segments in a row").as_deref(),
            Some("Sorry. I got stuck: the app did not react the way I expected.")
        );
    }

    #[test]
    fn a_run_nobody_could_check_is_no_failure_to_be_sorry_for() {
        let words = |end, summary: &str| final_words(&outcome(end, summary), false, false, false, false);
        assert_eq!(
            words(End::Unverified, "").as_deref(),
            Some("I think this is done, but I could not confirm it.")
        );
        assert_eq!(outcome(End::Unverified, "").offer(), Some(Offer::DidItWork));
        assert_eq!(outcome(End::Failed, "x").offer(), Some(Offer::TryAgain));
        assert_eq!(
            outcome(End::GaveUp, "Which Anna should I write to?").offer(),
            Some(Offer::Tell)
        );
        // Bug M4 of the first-run test: "try again" was a new request after this end.
        assert_eq!(
            outcome(End::GaveUp, "The app called Zebra Planner was not found.").offer(),
            Some(Offer::Retry)
        );
        // Never after a no, a stop, or a key that is refused again.
        assert_eq!(outcome(End::Refused, "x").offer(), None);
        assert_eq!(outcome(End::Stopped, "x").offer(), None);
        assert_eq!(outcome(End::ModelError, "HTTP 401: no").offer(), None);
    }

    #[test]
    fn a_stop_is_never_the_answer_to_an_offer() {
        for stop in [
            "Stop.",
            "Stop now.",
            "Stop that.",
            "Halt!",
            "Dừng lại.",
            "Stop! Don't do that!",
        ] {
            for offer in [Offer::Tell, Offer::TryAgain, Offer::DidItWork] {
                assert_eq!(after_offer(offer, stop), Next::Stopped, "{offer:?} {stop}");
            }
        }
        assert_eq!(after_offer(Offer::Tell, "Anna Schmidt"), Next::Told);
        assert_eq!(after_offer(Offer::Tell, "The next bus stop."), Next::Told);
        assert_eq!(after_offer(Offer::TryAgain, "yes"), Next::Again);
        assert_eq!(after_offer(Offer::DidItWork, "no"), Next::No);
        // Nothing was asked: a stop closes the session, as without an offer.
        for stop in ["Stop.", "Cancel.", "Never mind."] {
            assert_eq!(after_offer(Offer::Retry, stop), Next::Request, "{stop}");
        }
        assert_eq!(after_offer(Offer::Retry, "Try again."), Next::Again);
    }

    #[test]
    fn a_failed_speech_server_is_not_a_request_nobody_heard() {
        assert_eq!(stt_failed("transcribe: Connection Failed: refused"), STT_DOWN);
        assert_eq!(stt_failed("HTTP 500: the speech server has a problem"), STT_DOWN);
        assert_eq!(
            stt_failed("HTTP 401: the speech server refused the key"),
            STT_REFUSED
        );
    }

    #[test]
    fn a_stop_or_a_refused_plan_is_not_answered_twice() {
        let out = outcome(End::Stopped, parachute_core::agent::STOPPED);
        assert_eq!(
            final_words(&out, true, false, false, false).as_deref(),
            Some(STOPPED_WORK)
        );
        assert_eq!(final_words(&out, true, true, false, false), None);
        let out = outcome(End::Refused, "nothing was done: the plan was not approved");
        assert_eq!(final_words(&out, false, false, true, false), None);
        let out = outcome(End::ModelError, "nothing was done: the model gave no plan");
        assert!(
            final_words(&out, false, false, true, true)
                .is_some_and(|w| w.starts_with("Sorry. I could not reach")),
        );
    }

    /// Hears the same words in every recording.
    struct Words(&'static str);
    impl stt::Stt for Words {
        fn name(&self) -> &str {
            "words"
        }
        fn stays_local(&self) -> bool {
            true
        }
        fn transcribe(&self, _: &[i16], _: u32) -> Result<String> {
            Ok(self.0.into())
        }
    }

    fn sound(ms: usize, amp: i16) -> Vec<i16> {
        (0..ms * 16)
            .map(|i| if i % 80 < 40 { amp } else { -amp })
            .collect()
    }

    /// Ask about a plan. The microphone hears `before` during the work and `after`
    /// once the question was asked; `asked` runs at that moment.
    fn review(
        opts: HearOptions,
        words: &'static str,
        before: Vec<i16>,
        after: Vec<i16>,
        asked: &dyn Fn(&std::path::Path),
    ) -> (PlanDecision, Vec<String>) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::path::Path::new("../../target/tmp"); // short: a socket path
        std::fs::create_dir_all(dir).unwrap();
        let n = N.fetch_add(1, Ordering::SeqCst);
        let p = dir.join(format!("plan-{}-{n}.sock", std::process::id()));
        let Claim::Owner(ctl) = control::claim(&p, "toggle").unwrap() else {
            panic!("the socket is taken")
        };
        let (source, rx) = Paced::new(&Clock::default());
        let ear = Ear::spawn(
            rx,
            Arc::new(Words(words)),
            opts,
            ctl.stop.clone(),
            ctl.signals.cancel.clone(),
        );
        ctl.set(Phase::Working);
        ear.work(None);
        assert!(source.play(&before));
        let said = std::cell::RefCell::new(Vec::new());
        let say = |text: &str, _: bool| {
            if text.ends_with(plan::QUESTION) {
                asked(&p);
                assert!(source.play(&after));
            }
            said.borrow_mut().push(text.to_string());
        };
        let decision = VoicePlan {
            ear: &ear,
            ctl: &ctl,
            say: &say,
            begins: &|| {},
        }
        .review(&PlanRequest {
            task: "open notes",
            plan: "I'll open Notes.",
            round: 1,
        });
        drop(ear);
        (decision, said.into_inner())
    }

    fn answer() -> Vec<i16> {
        [sound(120, 0), sound(360, 8000), sound(900, 0)].concat()
    }

    fn send(p: &std::path::Path, msg: &str) -> String {
        control::send(p, msg).unwrap().unwrap()
    }

    #[test]
    fn closing_outranks_an_approval_that_comes_after_it() {
        let (d, said) = review(HearOptions::default(), "", vec![], vec![], &|p| {
            assert_eq!(send(p, "dismiss"), "dismissed");
            assert_eq!(send(p, "approve"), "dismissed");
        });
        assert_eq!(d, PlanDecision::Reject);
        assert_eq!(said.len(), 1, "nothing is said after the close: {said:?}");
    }

    #[test]
    fn a_no_is_not_turned_into_a_yes() {
        let (d, _) = review(HearOptions::default(), "", vec![], vec![], &|p| {
            assert_eq!(send(p, "reject"), "rejected");
            assert_eq!(send(p, "approve"), "rejected");
        });
        assert_eq!(d, PlanDecision::Reject);
    }

    #[test]
    fn every_stop_word_refuses_a_plan() {
        for w in [
            "Stop now.",
            "Please stop that.",
            "Halt.",
            "Freeze.",
            "Arrête.",
            "Stopp.",
            "Stop, stop.",
            "Never mind.",
        ] {
            assert!(utterance::is_stop(w), "{w}");
            let (d, _) = review(HearOptions::default(), w, vec![], answer(), &|_| {});
            assert_eq!(d, PlanDecision::Reject, "{w}");
        }
    }

    #[test]
    fn a_stop_outranks_a_click_that_approves_the_plan() {
        for w in ["Stop.", "Stop! Don't do that!", "No.", "Wait!"] {
            let (d, said) = review(HearOptions::default(), w, vec![], answer(), &|p| {
                assert_eq!(send(p, "approve"), "approved");
            });
            assert_eq!(d, PlanDecision::Reject, "{w}");
            assert!(!said.contains(&ACK.to_string()), "{w}: {said:?}");
        }
    }

    #[test]
    fn a_plan_waits_for_its_answer_longer_than_a_request_does() {
        // A single run gives a request 10 s to begin; this answer comes after 21 s of quiet.
        let opts = HearOptions {
            no_speech_s: Some(10.0),
            once: true,
            ..HearOptions::default()
        };
        let late = [sound(21_000, 0), answer()].concat();
        let (d, said) = review(opts, "Yes.", vec![], late, &|_| {});
        assert_eq!(d, PlanDecision::Approve, "{said:?}");
    }

    #[test]
    fn a_yes_said_before_the_question_is_no_answer() {
        // Still being said when the question comes: it began before it.
        let before = [sound(120, 0), sound(360, 8000)].concat();
        let (d, _) = review(HearOptions::default(), "Yes.", before, sound(900, 0), &|_| {});
        assert_ne!(d, PlanDecision::Approve);
    }
}
