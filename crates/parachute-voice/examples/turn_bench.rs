//! Measure turn detection on a labelled corpus: how often a setting cuts a speaker
//! off in a mid-sentence pause, and how long it waits after the real end.
//!
//! ```text
//! cargo run --release -p parachute-voice --example turn_bench -- CORPUS_DIR \
//!     [--stt-cache FILE] [--live-stt] [--stt-ms 250] [--model-probs FILE] [--model-ms 30] \
//!     [--csv FILE] [--dump-pauses FILE]
//! ```
//!
//! `CORPUS_DIR/corpus.json` lists WAV files (16 kHz mono) with where each part of
//! the sentence starts and ends, in samples. The audio is fed through the real
//! [`Endpointer`] on a simulated clock (20 ms chunks), so a run takes seconds.
//!
//! The words: at each pause, `probe_ms` in, the recording so far is transcribed
//! (`--live-stt`, with the speech settings of `parachute listen`), the transcript
//! is stored in the cache file, and its judgement reaches the endpointer `--stt-ms`
//! later, as early transcription does in `parachute listen`. Without `--live-stt`
//! only cached transcripts are used.
//!
//! The audio model: `--model-probs` is a JSON map `"file@sample": probability`
//! made for the pauses listed by `--dump-pauses` ("file@pause": samples heard when
//! the pause was probed); it arrives `--model-ms` later.

use parachute_voice::semantic::completeness;
use parachute_voice::turn::{Endpointer, Preset, Sense, Smart, TurnConfig, TurnEvent};
use parachute_voice::{pcm, stt};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const RATE: u64 = 16_000;
const CHUNK: usize = 320;

struct Item {
    file: String,
    kind: String,
    /// The longest labelled pause (0: none), and whether a pause is of the hard kind.
    pause_ms: u64,
    hard: bool,
    speech_end: u64,
    /// (start, end) of each labelled pause.
    pauses: Vec<(u64, u64)>,
    audio: Vec<i16>,
}

#[derive(Default)]
struct Outcome {
    /// The turn closed inside a labelled pause, after this much of its silence.
    cut: bool,
    /// End of speech to the close, when it was not a cut.
    latency_ms: Option<u64>,
    sense: Option<Sense>,
}

struct Bench {
    stt_cache: BTreeMap<String, String>,
    live: Option<std::sync::Arc<dyn stt::Stt>>,
    stt_ms: u64,
    model: BTreeMap<String, f64>,
    model_ms: u64,
    missing_text: usize,
    missing_model: usize,
    /// Every pause probed: "file@pause" -> samples heard when it was probed.
    probed: BTreeMap<String, usize>,
}

impl Bench {
    fn text_at(&mut self, item: &Item, pause: u64, upto: usize) -> Option<String> {
        let key = format!("{}@{pause}", item.file);
        if let Some(t) = self.stt_cache.get(&key) {
            return Some(t.clone());
        }
        let Some(stt) = &self.live else {
            self.missing_text += 1;
            return None;
        };
        match stt.transcribe(&item.audio[..upto], RATE as u32) {
            Ok(t) => {
                self.stt_cache.insert(key, t.clone());
                Some(t)
            }
            Err(e) => {
                eprintln!("stt failed for {key}: {e:#}");
                None
            }
        }
    }

    fn run(&mut self, item: &Item, cfg: TurnConfig) -> Outcome {
        let mut ep = Endpointer::new(cfg);
        let mut out = Outcome::default();
        let mut t = 0u64;
        // Judgements on their way: (arrives at sample, pause, value).
        let mut text_due: Option<(u64, u64, Sense)> = None;
        let mut model_due: Option<(u64, u64, Option<f32>)> = None;
        let mut asked_text: Option<u64> = None;
        for (i, chunk) in item.audio.chunks(CHUNK).enumerate() {
            t += chunk.len() as u64;
            for ev in ep.feed(chunk) {
                if let TurnEvent::End { at, sense, .. } = ev {
                    out.sense = Some(sense);
                    if at < item.speech_end && item.pauses.iter().any(|(s, _)| at > *s) {
                        out.cut = true;
                    } else {
                        out.latency_ms = Some(at.saturating_sub(item.speech_end) * 1000 / RATE);
                    }
                    return out;
                }
            }
            if let Some((due, pause, sense)) = text_due
                && t >= due
            {
                ep.note_text(pause, sense);
                text_due = None;
            }
            if let Some((due, pause, p)) = model_due
                && t >= due
            {
                ep.note_model(pause, p);
                model_due = None;
            }
            let Some(pause) = ep.probe() else { continue };
            self.probed
                .entry(format!("{}@{pause}", item.file))
                .or_insert(((i + 1) * CHUNK).min(item.audio.len()));
            if cfg.smart.uses_text() && asked_text != Some(pause) && text_due.is_none() {
                asked_text = Some(pause);
                let upto = (i + 1) * CHUNK;
                if let Some(text) = self.text_at(item, pause, upto.min(item.audio.len())) {
                    ep.expect_text(pause);
                    text_due = Some((t + self.stt_ms * RATE / 1000, pause, completeness(&text)));
                }
            }
            if cfg.smart.uses_model()
                && !self.model.is_empty()
                && !ep.model_asked(pause)
                && model_due.is_none()
            {
                let p = self
                    .model
                    .get(&format!("{}@{pause}", item.file))
                    .map(|p| *p as f32);
                if p.is_none() {
                    self.missing_model += 1;
                }
                ep.expect_model(pause);
                model_due = Some((t + self.model_ms * RATE / 1000, pause, p));
            }
        }
        out
    }
}

fn load(dir: &Path) -> anyhow::Result<Vec<Item>> {
    let text = std::fs::read_to_string(dir.join("corpus.json"))?;
    let v: serde_json::Value = serde_json::from_str(&text)?;
    let list = v
        .as_array()
        .or_else(|| v["items"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for e in list {
        let file = e["file"].as_str().unwrap_or_default().to_string();
        let audio = pcm::read_wav(&dir.join(&file))?;
        let pauses: Vec<(u64, u64)> = e["pauses"]
            .as_array()
            .map(|p| {
                p.iter()
                    .map(|x| {
                        (
                            x["start_sample"].as_u64().unwrap_or(0),
                            x["end_sample"].as_u64().unwrap_or(0),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(Item {
            kind: e["kind"].as_str().unwrap_or("clean").to_string(),
            pause_ms: e["pauses"]
                .as_array()
                .and_then(|p| p.iter().filter_map(|x| x["ms"].as_u64()).max())
                .unwrap_or(0),
            hard: e["pauses"]
                .as_array()
                .is_some_and(|p| p.iter().any(|x| x["hard"].as_bool().unwrap_or(false))),
            speech_end: e["speech_end_sample"].as_u64().unwrap_or(audio.len() as u64),
            pauses,
            audio,
            file,
        });
    }
    Ok(out)
}

fn pct(v: &mut [u64], p: f64) -> u64 {
    if v.is_empty() {
        return 0;
    }
    v.sort_unstable();
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dir) = args.first().map(PathBuf::from) else {
        anyhow::bail!("usage: turn_bench CORPUS_DIR [options]");
    };
    let opt = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let cache_path = opt("--stt-cache").map(PathBuf::from);
    let read_map = |p: &Path| -> BTreeMap<String, serde_json::Value> {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    };
    let mut bench = Bench {
        stt_cache: cache_path
            .as_deref()
            .map(read_map)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
            .collect(),
        live: if args.iter().any(|a| a == "--live-stt") {
            Some(stt::from_env()?)
        } else {
            None
        },
        stt_ms: opt("--stt-ms").and_then(|v| v.parse().ok()).unwrap_or(250),
        model: opt("--model-probs")
            .map(|p| read_map(Path::new(&p)))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(k, v)| v.as_f64().map(|p| (k, p)))
            .collect(),
        model_ms: opt("--model-ms").and_then(|v| v.parse().ok()).unwrap_or(30),
        missing_text: 0,
        missing_model: 0,
        probed: BTreeMap::new(),
    };
    let items = load(&dir)?;
    let with = |preset, smart| TurnConfig {
        smart,
        ..TurnConfig::preset(preset)
    };
    let mut configs: Vec<(String, TurnConfig)> = [300, 400, 500, 700, 1000, 1500, 2000]
        .iter()
        .map(|ms| (format!("fixed {ms} ms"), TurnConfig::fixed(*ms)))
        .collect();
    for preset in [Preset::Fast, Preset::Normal, Preset::Patient] {
        for smart in [Smart::Text, Smart::Model, Smart::Auto] {
            if smart.uses_model() && bench.model.is_empty() {
                continue;
            }
            configs.push((
                format!("{} + {}", preset.name(), smart.name()),
                with(preset, smart),
            ));
        }
    }
    let gaps: Vec<u64> = {
        let mut g: Vec<u64> = items.iter().map(|i| i.pause_ms).filter(|m| *m > 0).collect();
        g.sort_unstable();
        g.dedup();
        g
    };
    println!(
        "{} files ({} with a pause; gaps {:?} ms); early transcript after {} ms, model after {} ms",
        items.len(),
        items.iter().filter(|i| i.pause_ms > 0).count(),
        gaps,
        bench.stt_ms,
        bench.model_ms
    );
    let mut header = format!("{:<18}", "setting");
    for g in &gaps {
        header.push_str(&format!(" cut@{g:<5}"));
    }
    header.push_str(
        "  cut easy   cut hard   cut all  | wait after the real end: median  p90   max (ms) | no end",
    );
    println!("{header}");
    let mut csv = String::from("setting,file,kind,pause_ms,hard,cut,latency_ms,sense\n");
    for (name, cfg) in &configs {
        let mut cut: BTreeMap<u64, (u32, u32)> = BTreeMap::new();
        let (mut easy, mut hard) = ((0u32, 0u32), (0u32, 0u32));
        let mut lat = Vec::new();
        let mut open = 0;
        for item in &items {
            let o = bench.run(item, *cfg);
            csv.push_str(&format!(
                "{name},{},{},{},{},{},{},{:?}\n",
                item.file,
                item.kind,
                item.pause_ms,
                item.hard,
                o.cut,
                o.latency_ms.map(|l| l.to_string()).unwrap_or_default(),
                o.sense
            ));
            if item.pause_ms > 0 {
                let e = cut.entry(item.pause_ms).or_default();
                e.1 += 1;
                e.0 += u32::from(o.cut);
                let side = if item.hard { &mut hard } else { &mut easy };
                side.1 += 1;
                side.0 += u32::from(o.cut);
            }
            match o.latency_ms {
                Some(l) => lat.push(l),
                None if !o.cut => open += 1,
                None => {}
            }
        }
        let mut row = format!("{name:<18}");
        for g in &gaps {
            let (c, n) = cut.get(g).copied().unwrap_or_default();
            row.push_str(&format!(" {:<9}", format!("{c}/{n}")));
        }
        let all = (easy.0 + hard.0, easy.1 + hard.1);
        row.push_str(&format!(
            "  {:<10} {:<10} {:<8} | {:>30}  {:>4}  {:>4}      | {open}",
            format!("{}/{}", easy.0, easy.1),
            format!("{}/{}", hard.0, hard.1),
            format!(
                "{}/{} {:.0}%",
                all.0,
                all.1,
                100.0 * f64::from(all.0) / f64::from(all.1.max(1))
            ),
            pct(&mut lat, 0.5),
            pct(&mut lat, 0.9),
            lat.iter().max().copied().unwrap_or(0),
        ));
        println!("{row}");
    }
    if bench.missing_text + bench.missing_model > 0 {
        println!(
            "note: {} pauses had no cached transcript and {} no model probability (they were judged unknown)",
            bench.missing_text, bench.missing_model
        );
    }
    if let Some(p) = cache_path {
        let map: BTreeMap<&String, &String> = bench.stt_cache.iter().collect();
        std::fs::write(&p, serde_json::to_string_pretty(&map)?)?;
    }
    if let Some(p) = opt("--dump-pauses") {
        std::fs::write(p, serde_json::to_string(&bench.probed)?)?;
    }
    if let Some(p) = opt("--csv") {
        std::fs::write(p, csv)?;
    }
    Ok(())
}
