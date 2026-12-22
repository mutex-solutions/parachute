//! Microphones with names people know. ALSA lists every card several times under names such
//! as `surround51:CARD=Generic_1,DEV=0`; a list for people has one line per card.

/// A microphone to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mic {
    /// What `voice.mic` stores: a device name `parachute listen --mic` finds.
    pub id: String,
    /// What the user reads.
    pub label: String,
}

/// `name` without a closing "USB Audio", which says nothing. ALSA cuts names at 31
/// characters, so it can also end in a part of it ("ThinkPad USB-C Dock Gen2 USB Au").
fn short(name: &str) -> &str {
    ["USB Audio", "USB Audi", "USB Aud", "USB Au", "USB A"]
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .map(str::trim_end)
        .filter(|n| !n.is_empty())
        .unwrap_or(name)
}

/// The long name of card `id` in `/proc/asound/cards`, whose entries start with
/// ` 1 [Microphone     ]: USB-Audio - Yeti Stereo Microphone`.
fn card_name(cards: &str, id: &str) -> Option<String> {
    cards.lines().find_map(|l| {
        let (head, name) = l.split_once("]:")?;
        let (_, card) = head.split_once('[')?;
        let name = name.split_once(" - ").map_or(name, |(_, n)| n).trim();
        (card.trim() == id && !name.is_empty()).then(|| short(name).to_string())
    })
}

/// One entry per card from the output of `parachute listen --list-mics`, named from the
/// text of `/proc/asound/cards`. The names that only mean "the default input" are left out;
/// a name that is not ALSA's is kept as it is.
pub fn from_list(names: &str, cards: &str) -> Vec<Mic> {
    let mut seen: Vec<String> = Vec::new();
    let mut mics: Vec<Mic> = Vec::new();
    for name in names.lines().map(str::trim).filter(|n| !n.is_empty()) {
        if ["default", "sysdefault", "pipewire", "pulse", "jack", "null"].contains(&name) {
            continue;
        }
        let card = name
            .split_once("CARD=")
            .map(|(_, rest)| rest.split(',').next().unwrap_or(rest));
        let key = card.unwrap_or(name).to_string();
        if seen.contains(&key) {
            continue;
        }
        let mut label = card
            .and_then(|c| card_name(cards, c))
            .unwrap_or_else(|| key.clone());
        // Two cards of the same model: the card's own id tells them apart.
        if mics.iter().any(|m| m.label == label) {
            label = format!("{label} ({key})");
        }
        // The whole device name: a part of it could match a second card (Generic, Generic_1).
        mics.push(Mic {
            id: name.to_string(),
            label,
        });
        seen.push(key);
    }
    mics
}

/// [`from_list`] with this computer's cards.
pub fn named(names: &str) -> Vec<Mic> {
    from_list(
        names,
        &std::fs::read_to_string("/proc/asound/cards").unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_name_loses_its_stump() {
        assert_eq!(
            short("ThinkPad USB-C Dock Gen2 USB Au"),
            "ThinkPad USB-C Dock Gen2"
        );
        assert_eq!(short("USB Audio"), "USB Audio");
        assert_eq!(short("Yeti Stereo Microphone"), "Yeti Stereo Microphone");
    }

    #[test]
    fn each_card_is_listed_once_by_its_name() {
        let cards = " 0 [Generic_1      ]: HDA-Intel - HD-Audio Generic\n                      HD-Audio at 0xdc\n 1 [Microphone     ]: USB-Audio - Yeti Stereo Microphone\n";
        let names = "sysdefault\npipewire\ndefault\nsysdefault:CARD=Microphone\nfront:CARD=Microphone,DEV=0\nsurround51:CARD=Generic_1,DEV=0\nfront:CARD=Au,DEV=0\nMV7\n";
        let mics = from_list(names, cards);
        let shown: Vec<_> = mics.iter().map(|m| (m.id.as_str(), m.label.as_str())).collect();
        assert_eq!(
            shown,
            [
                ("sysdefault:CARD=Microphone", "Yeti Stereo Microphone"),
                ("surround51:CARD=Generic_1,DEV=0", "HD-Audio Generic"),
                ("front:CARD=Au,DEV=0", "Au"),
                ("MV7", "MV7"),
            ]
        );
        assert!(from_list("default\n", "").is_empty());
    }
}
