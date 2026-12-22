//! What this computer already has for speech: the dictation tools Omarchy installs
//! (`omarchy default dictation`) and local text-to-speech programs. Used as the defaults
//! when the settings name nothing, and offered by the Settings window.

use std::path::{Path, PathBuf};

/// A dictation tool Parachute can hand a recording to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dictation {
    /// Its Omarchy name, its command and the value of `voice.stt_command`.
    pub id: &'static str,
    pub title: &'static str,
}

/// The tools with an adapter in `parachute-voice`.
pub const DICTATION: &[Dictation] = &[
    Dictation {
        id: "voxtype",
        title: "Voxtype",
    },
    Dictation {
        id: "hex",
        title: "Hex",
    },
    Dictation {
        id: "superwhisper",
        title: "Superwhisper",
    },
];

/// A text-to-speech program on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    pub title: &'static str,
    /// The value of `voice.tts_command`.
    pub command: String,
}

/// Where to look: the parts of the environment the detection reads.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// The directories in `PATH`.
    pub path: Vec<PathBuf>,
    /// `~/.config`.
    pub config: PathBuf,
    /// `~/.local/share`.
    pub data: PathBuf,
    /// `/usr/share`.
    pub share: PathBuf,
}

impl Places {
    /// This user's real places.
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let dir = |var: &str, or: &str| {
            std::env::var_os(var)
                .filter(|v| !v.is_empty())
                .map_or_else(|| home.join(or), PathBuf::from)
        };
        Self {
            path: std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).collect())
                .unwrap_or_default(),
            config: dir("XDG_CONFIG_HOME", ".config"),
            data: dir("XDG_DATA_HOME", ".local/share"),
            share: PathBuf::from("/usr/share"),
        }
    }

    fn has(&self, program: &str) -> bool {
        self.path.iter().any(|d| d.join(program).is_file())
    }

    /// The backend chosen in Omarchy (Setup > Defaults > Dictation).
    fn omarchy_dictation(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.config.join("omarchy/defaults/dictation")).ok()?;
        Some(text.trim().to_string()).filter(|t| !t.is_empty())
    }

    /// The installed dictation tools, the one Omarchy uses first.
    pub fn dictation(&self) -> Vec<Dictation> {
        let chosen = self.omarchy_dictation();
        let is_chosen = |d: &Dictation| chosen.as_deref() == Some(d.id);
        let mut found: Vec<Dictation> = DICTATION
            .iter()
            .copied()
            .filter(|d| self.has(d.id))
            // `hex` is also the name of hex dump programs: only with Omarchy's choice or the
            // app's launcher entry.
            .filter(|d| {
                d.id != "hex" || is_chosen(d) || self.share.join("applications/hex.desktop").is_file()
            })
            .collect();
        found.sort_by_key(|d| !is_chosen(d));
        found
    }

    /// The local voices, best sounding first.
    pub fn voices(&self) -> Vec<Voice> {
        let mut out = Vec::new();
        // `piper` alone is also the name of a mouse settings app, so a voice file must exist.
        let piper = ["piper-tts", "piper"].into_iter().find(|p| self.has(p));
        let model = [
            self.data.join("piper"),
            self.data.join("piper-voices"),
            self.share.join("piper-voices"),
        ]
        .iter()
        .find_map(|d| first_onnx(d, 5));
        if let (Some(piper), Some(model)) = (piper, model) {
            let model = model.display().to_string().replace('\'', "'\\''");
            out.push(Voice {
                title: "Piper",
                command: format!("{piper} --model '{model}' --output_file -"),
            });
        }
        if self.has("espeak-ng") {
            out.push(Voice {
                title: "eSpeak NG",
                command: "espeak-ng --stdin --stdout".into(),
            });
        }
        if self.has("spd-say") {
            out.push(Voice {
                title: "Speech Dispatcher",
                command: "spd-say".into(),
            });
        }
        out
    }
}

/// The first `.onnx` file under `dir` by name, at most `depth` folders down.
fn first_onnx(dir: &Path, depth: u8) -> Option<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    entries.sort();
    let is_voice = |p: &&PathBuf| p.extension().is_some_and(|x| x == "onnx") && p.is_file();
    if let Some(p) = entries.iter().find(is_voice) {
        return Some(p.clone());
    }
    if depth == 0 {
        return None;
    }
    entries
        .iter()
        .filter(|p| p.is_dir())
        .find_map(|p| first_onnx(p, depth - 1))
}

/// The environment variables that make the detected tools the defaults. Speech to text:
/// only when `is_set` knows no other choice. Text to speech likewise.
pub fn defaults(places: &Places, is_set: &dyn Fn(&str) -> bool) -> Vec<(String, String)> {
    let service = is_set("SPEECH_BASE_URL") || is_set("ELEVENLABS_API_KEY");
    let mut out = Vec::new();
    // `PARACHUTE_STT=command` without a command also means "the tool that is here".
    if !is_set("PARACHUTE_STT_COMMAND")
        && !service
        && let Some(d) = places.dictation().first()
    {
        out.push(("PARACHUTE_STT_COMMAND".into(), d.id.to_string()));
    }
    if !is_set("PARACHUTE_TTS_COMMAND")
        && !service
        && let Some(v) = places.voices().into_iter().next()
    {
        out.push(("PARACHUTE_TTS_COMMAND".into(), v.command));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up computer in a folder of its own under the build directory.
    fn computer(name: &str, programs: &[&str]) -> Places {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-speech")
            .join(name);
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for p in programs {
            std::fs::write(bin.join(p), "").unwrap();
        }
        Places {
            path: vec![bin],
            config: root.join("config"),
            data: root.join("data"),
            share: root.join("share"),
        }
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn omarchys_choice_comes_first() {
        let c = computer("choice", &["voxtype", "superwhisper", "hex"]);
        let ids = |c: &Places| c.dictation().iter().map(|d| d.id).collect::<Vec<_>>();
        // A bare `hex` may be a hex dump program.
        assert_eq!(ids(&c), ["voxtype", "superwhisper"]);
        write(c.config.join("omarchy/defaults/dictation"), "superwhisper\n");
        assert_eq!(ids(&c), ["superwhisper", "voxtype"]);
        write(c.config.join("omarchy/defaults/dictation"), "hex\n");
        assert_eq!(ids(&c), ["hex", "voxtype", "superwhisper"]);
        assert!(computer("none", &[]).dictation().is_empty());
    }

    #[test]
    fn voices_need_what_they_use() {
        let c = computer("voices", &["piper", "espeak-ng", "spd-say"]);
        let titles = |c: &Places| c.voices().iter().map(|v| v.title).collect::<Vec<_>>();
        assert_eq!(titles(&c), ["eSpeak NG", "Speech Dispatcher"]);
        write(c.data.join("piper-voices/en/en_US-amy.onnx"), "");
        assert_eq!(titles(&c), ["Piper", "eSpeak NG", "Speech Dispatcher"]);
        assert!(c.voices()[0].command.ends_with("en_US-amy.onnx' --output_file -"));
    }

    #[test]
    fn defaults_never_replace_a_choice() {
        let c = computer("defaults", &["voxtype", "espeak-ng"]);
        let names = |set: &[&str]| {
            defaults(&c, &|k| set.contains(&k))
                .into_iter()
                .map(|(k, _)| k)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&[]), ["PARACHUTE_STT_COMMAND", "PARACHUTE_TTS_COMMAND"]);
        assert_eq!(names(&["PARACHUTE_STT_COMMAND"]), ["PARACHUTE_TTS_COMMAND"]);
        assert!(names(&["ELEVENLABS_API_KEY"]).is_empty());
        assert!(names(&["SPEECH_BASE_URL"]).is_empty());
    }
}
