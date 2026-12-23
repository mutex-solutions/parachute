//! 16-bit PCM helpers: levels, sample conversion and WAV files.
//!
//! Everything above this module works on mono `i16` samples at [`RATE`].

use anyhow::{Context, Result, bail};
use std::path::Path;

/// The rate every recording is converted to before endpointing and speech-to-text.
pub const RATE: u32 = 16_000;

/// Quieter than this, a "yes" does not allow a risky step. Someone who answers their own computer
/// is well above it (-40 to -15 dBFS on average, with louder peaks); the next room is below.
const ANSWER_DBFS: f32 = -38.0;

/// Whether the loudest 120 ms of `samples` were as loud as words said to this microphone. A click
/// or a knock beside a faint word is shorter than that.
pub fn said_to_the_microphone(samples: &[i16]) -> bool {
    let mut windows: Vec<f32> = samples.chunks(RATE as usize * 30 / 1000).map(rms_dbfs).collect();
    windows.sort_by(|a, b| b.total_cmp(a));
    windows.get(3).is_some_and(|db| *db >= ANSWER_DBFS)
}

/// Root-mean-square level in dBFS; -120 for silence or no samples.
pub fn rms_dbfs(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return -120.0;
    }
    let acc: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum::<f64>() / samples.len() as f64;
    if acc <= 0.0 {
        return -120.0;
    }
    (20.0 * (acc.sqrt() / 32768.0).log10()) as f32
}

/// `f32` in [-1, 1] to `i16`, clamped.
pub fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect()
}

/// `i16` to `f32` in [-1, 1].
pub fn to_f32(samples: &[i16]) -> Vec<f32> {
    samples.iter().map(|&s| f32::from(s) / 32768.0).collect()
}

/// Little-endian 16-bit bytes to samples. An odd trailing byte is ignored.
pub fn from_le_bytes(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| i16::from_le_bytes(b))
        .collect()
}

/// A mono 16-bit WAV file in memory.
pub fn wav_bytes(samples: &[i16], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Read a WAV file of any common format as mono `i16` at [`RATE`].
pub fn read_wav(path: &Path) -> Result<Vec<i16>> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("cannot read {}", path.display()))?;
    let spec = reader.spec();
    if !(1_000..=384_000).contains(&spec.sample_rate) {
        bail!("unsupported WAV: a sample rate of {} Hz", spec.sample_rate);
    }
    let channels = usize::from(spec.channels.max(1));
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            if spec.bits_per_sample == 0 || spec.bits_per_sample > 32 {
                bail!("unsupported WAV: {} bits per sample", spec.bits_per_sample);
            }
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 / scale))
                .collect::<Result<_, _>>()?
        }
    };
    let mono: Vec<f32> = interleaved
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect();
    let resampled = crate::resample::resample_buffer(&mono, spec.sample_rate, RATE);
    Ok(to_i16(&resampled))
}

/// Sample rates a speech backend may plausibly send. Anything else is a broken header.
pub const RATES: std::ops::RangeInclusive<u32> = 4_000..=192_000;

/// Whoever writes a WAV file as a stream cannot know its length yet and puts 0,
/// 0xFFFFFFFF, or (`espeak-ng`, `sox`) 0x7FFFF000.
const OPEN_END: u32 = 0x7FFF_0000;

/// What the start of a WAV stream says so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavHeader {
    /// The samples have not begun yet: more bytes are needed.
    Incomplete,
    /// Not a WAV file, or not 16-bit PCM at a usable rate.
    Unsupported,
    Ready {
        rate: u32,
        channels: u16,
        /// Bytes before the samples.
        at: usize,
        /// Bytes of samples; `None` when the server left the length open.
        len: Option<usize>,
    },
}

/// Parse the header of a WAV stream that starts with `RIFF`. Other chunks before the
/// samples are skipped.
pub fn wav_header(bytes: &[u8]) -> WavHeader {
    let word = |at: usize| -> Option<u32> {
        let b = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if bytes.len() < 12 {
        return WavHeader::Incomplete;
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return WavHeader::Unsupported;
    }
    let mut at = 12usize;
    let mut fmt = None;
    while let Some(len) = word(at + 4) {
        let id = &bytes[at..at + 4];
        let body = at + 8;
        if id == b"fmt " {
            let Some(f) = bytes.get(body..body + 16) else {
                return WavHeader::Incomplete;
            };
            let format = u16::from_le_bytes([f[0], f[1]]);
            let channels = u16::from_le_bytes([f[2], f[3]]);
            let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            let bits = u16::from_le_bytes([f[14], f[15]]);
            if format != 1 || bits != 16 || !RATES.contains(&rate) {
                return WavHeader::Unsupported;
            }
            fmt = Some((rate, channels.max(1)));
        } else if id == b"data" {
            let Some((rate, channels)) = fmt else {
                return WavHeader::Unsupported;
            };
            return WavHeader::Ready {
                rate,
                channels,
                at: body,
                len: (1..OPEN_END).contains(&len).then_some(len as usize),
            };
        }
        let len = len as usize;
        at = match body.checked_add(len).and_then(|n| n.checked_add(len & 1)) {
            Some(next) => next,
            None => return WavHeader::Unsupported,
        };
    }
    WavHeader::Incomplete
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_faint_word_is_not_said_to_the_microphone() {
        let word = |amp: i16, ms: usize| -> Vec<i16> {
            (0..ms * 16)
                .map(|i| if i % 80 < 40 { amp } else { -amp })
                .collect()
        };
        assert!(said_to_the_microphone(&word(2000, 300))); // -24 dBFS
        assert!(said_to_the_microphone(&word(600, 300))); // -35 dBFS
        assert!(!said_to_the_microphone(&word(300, 300))); // -41 dBFS
        assert!(!said_to_the_microphone(&word(80, 300))); // -52 dBFS: the review's -30 dB yes
        // A knock does not carry the faint word behind it.
        assert!(!said_to_the_microphone(
            &[word(20000, 60), word(80, 300)].concat()
        ));
        assert!(!said_to_the_microphone(&[]));
    }

    #[test]
    fn levels() {
        assert_eq!(rms_dbfs(&[]), -120.0);
        assert_eq!(rms_dbfs(&[0; 100]), -120.0);
        let full = rms_dbfs(&[32767, -32767, 32767, -32767]);
        assert!(full > -0.1 && full <= 0.0, "{full}");
        let quiet = rms_dbfs(&[328; 100]); // about 1% of full scale
        assert!((quiet + 40.0).abs() < 0.2, "{quiet}");
    }

    #[test]
    fn wav_roundtrip_through_header_parser() {
        let samples: Vec<i16> = (0..100).map(|i| i * 10).collect();
        let bytes = wav_bytes(&samples, 24_000);
        let ready = WavHeader::Ready {
            rate: 24_000,
            channels: 1,
            at: 44,
            len: Some(200),
        };
        assert_eq!(wav_header(&bytes), ready);
        assert_eq!(from_le_bytes(&bytes[44..]), samples);
        assert_eq!(wav_header(b"not a wav file"), WavHeader::Unsupported);
        assert_eq!(wav_header(&bytes[..20]), WavHeader::Incomplete);
    }

    #[test]
    fn conversions_clamp() {
        assert_eq!(to_i16(&[2.0, -2.0, 0.0]), vec![32767, -32767, 0]);
        let back = to_f32(&[16384]);
        assert!((back[0] - 0.5).abs() < 1e-6);
        assert_eq!(from_le_bytes(&[1, 0, 2]), vec![1]);
    }
}
