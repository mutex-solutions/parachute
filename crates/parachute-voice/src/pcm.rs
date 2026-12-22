//! 16-bit PCM helpers: levels, sample conversion and WAV files.
//!
//! Everything above this module works on mono `i16` samples at [`RATE`].

use anyhow::{Context, Result, bail};
use std::path::Path;

/// The rate every recording is converted to before endpointing and speech-to-text.
pub const RATE: u32 = 16_000;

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

/// Parse the header of a WAV stream that starts with `RIFF`: (sample rate, channels,
/// bytes before the samples). Only 16-bit PCM is accepted; `None` when the header is
/// incomplete or not that format.
pub fn wav_header(bytes: &[u8]) -> Option<(u32, u16, usize)> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut at = 12;
    let mut fmt = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        let body = at + 8;
        if id == b"fmt " {
            let f = bytes.get(body..body + 16)?;
            let format = u16::from_le_bytes([f[0], f[1]]);
            let channels = u16::from_le_bytes([f[2], f[3]]);
            let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            let bits = u16::from_le_bytes([f[14], f[15]]);
            if format != 1 || bits != 16 {
                return None;
            }
            fmt = Some((rate, channels));
        } else if id == b"data" {
            let (rate, channels) = fmt?;
            return Some((rate, channels, body));
        }
        // Streaming servers write 0 or 0xFFFFFFFF as the length of an open-ended chunk.
        at = body.checked_add(len + (len & 1))?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let (rate, channels, at) = wav_header(&bytes).unwrap();
        assert_eq!((rate, channels, at), (24_000, 1, 44));
        assert_eq!(from_le_bytes(&bytes[at..]), samples);
        assert!(wav_header(b"not a wav").is_none());
        assert!(wav_header(&bytes[..20]).is_none());
    }

    #[test]
    fn conversions_clamp() {
        assert_eq!(to_i16(&[2.0, -2.0, 0.0]), vec![32767, -32767, 0]);
        let back = to_f32(&[16384]);
        assert!((back[0] - 0.5).abs() < 1e-6);
        assert_eq!(from_le_bytes(&[1, 0, 2]), vec![1]);
    }
}
