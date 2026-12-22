//! The sound card through cpal (ALSA, which PipeWire and PulseAudio serve).
//!
//! The shape follows voxtype's `src/audio/cpal_capture.rs` (MIT): the cpal stream
//! is not `Send`, so it lives on a thread of its own and talks over channels; the
//! stream's start is confirmed before `open` returns; the resampler is shared with
//! the stop path so its delay line can be drained.

use crate::pcm::{self, RATE};
use crate::resample::StreamResampler;
use crate::speaker::{AudioOut, FirstSound};
use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The capture resampler, shared between the audio callback and the stop path.
type SharedResampler = Arc<Mutex<Option<StreamResampler>>>;

/// The only sender of the chunks. It is taken away when the device is gone, so that
/// the receiver closes.
type ChunkSender = Arc<Mutex<Option<Sender<Vec<i16>>>>>;

/// How long `open` waits for the stream to start.
const READY_TIMEOUT: Duration = Duration::from_secs(3);

/// Find an input device: exact name, then case-insensitive, then substring.
fn find_input(host: &cpal::Host, wanted: &str) -> Result<cpal::Device> {
    let devices: Vec<cpal::Device> = host.input_devices()?.collect();
    let names: Vec<String> = devices.iter().map(|d| d.name().unwrap_or_default()).collect();
    let lower = wanted.to_lowercase();
    let pick = names
        .iter()
        .position(|n| n == wanted)
        .or_else(|| names.iter().position(|n| n.to_lowercase() == lower))
        .or_else(|| names.iter().position(|n| n.to_lowercase().contains(&lower)));
    match pick {
        Some(i) => Ok(devices.into_iter().nth(i).expect("index from the same list")),
        None => bail!(
            "no input device matches {wanted:?}; available: {}",
            names.join(", ")
        ),
    }
}

/// An open microphone. Its chunks (mono, 16 kHz) arrive on the receiver given by
/// [`Mic::open`]; dropping the `Mic` or calling [`Mic::stop`] ends the stream and
/// closes that receiver.
pub struct Mic {
    stop: Option<Sender<()>>,
    handle: Option<JoinHandle<()>>,
    /// The device's name and native rate.
    pub name: String,
    pub device_rate: u32,
}

impl Mic {
    /// Open `wanted` (a device name or part of one) or the default input.
    pub fn open(wanted: Option<&str>) -> Result<(Self, Receiver<Vec<i16>>)> {
        let (chunk_tx, chunk_rx) = channel::<Vec<i16>>();
        let chunk_tx: ChunkSender = Arc::new(Mutex::new(Some(chunk_tx)));
        let (stop_tx, stop_rx) = channel::<()>();
        let (ready_tx, ready_rx) = channel::<Result<(String, u32)>>();
        let wanted = wanted.map(str::to_string);
        let handle = std::thread::spawn(move || {
            let opened = (|| -> Result<(cpal::Stream, SharedResampler, String, u32)> {
                let host = cpal::default_host();
                let device = match &wanted {
                    Some(w) => find_input(&host, w)?,
                    None => host.default_input_device().context("no default input device")?,
                };
                let name = device.name().unwrap_or_else(|_| "?".into());
                let supported = device.default_input_config()?;
                let rate = supported.sample_rate().0;
                let channels = usize::from(supported.channels());
                let resampler = Arc::new(Mutex::new(if rate == RATE {
                    None
                } else {
                    Some(StreamResampler::new(rate, RATE).map_err(|e| anyhow!(e))?)
                }));
                let config = supported.config();
                let stream = match supported.sample_format() {
                    cpal::SampleFormat::F32 => {
                        input_stream::<f32>(&device, &config, channels, resampler.clone(), chunk_tx.clone())
                    }
                    cpal::SampleFormat::I16 => {
                        input_stream::<i16>(&device, &config, channels, resampler.clone(), chunk_tx.clone())
                    }
                    cpal::SampleFormat::U16 => {
                        input_stream::<u16>(&device, &config, channels, resampler.clone(), chunk_tx.clone())
                    }
                    f => bail!("unsupported sample format {f:?}"),
                }?;
                stream.play()?;
                Ok((stream, resampler, name, rate))
            })();
            let (stream, resampler) = match opened {
                Ok((s, r, name, rate)) => {
                    let _ = ready_tx.send(Ok((name, rate)));
                    (s, r)
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            let _ = stop_rx.recv();
            let _ = stream.pause();
            drop(stream);
            // The resampler lags by a chunk: drain it, or the last ~20 ms are lost.
            if let Ok(mut r) = resampler.lock()
                && let Some(r) = r.as_mut()
            {
                let tail = r.flush();
                if !tail.is_empty()
                    && let Ok(tx) = chunk_tx.lock()
                    && let Some(tx) = tx.as_ref()
                {
                    let _ = tx.send(pcm::to_i16(&tail));
                }
            }
        });
        let (name, device_rate) = match ready_rx.recv_timeout(READY_TIMEOUT) {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                let _ = handle.join();
                return Err(e.context("cannot open the microphone"));
            }
            Err(_) => bail!("the microphone did not start within {READY_TIMEOUT:?}"),
        };
        Ok((
            Self {
                stop: Some(stop_tx),
                handle: Some(handle),
                name,
                device_rate,
            },
            chunk_rx,
        ))
    }

    /// Stop recording; the receiver gets the last samples, then closes.
    pub fn stop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop();
    }
}

fn input_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    resampler: SharedResampler,
    tx: ChunkSender,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let gone = tx.clone();
    let stream = device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mono: Vec<f32> = data
                .chunks(channels.max(1))
                .map(|f| f.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / f.len() as f32)
                .collect();
            let out = match resampler.lock() {
                Ok(mut r) => match r.as_mut() {
                    Some(r) => r.push(&mono),
                    None => mono,
                },
                Err(_) => mono,
            };
            if !out.is_empty()
                && let Ok(tx) = tx.lock()
                && let Some(tx) = tx.as_ref()
            {
                let _ = tx.send(pcm::to_i16(&out));
            }
        },
        move |e| {
            eprintln!("parachute: microphone stream error: {e}");
            if matches!(e, cpal::StreamError::DeviceNotAvailable)
                && let Ok(mut tx) = gone.lock()
            {
                tx.take();
            }
        },
        None,
    )?;
    Ok(stream)
}

/// The default output device, as an [`AudioOut`].
pub struct Player {
    _stream: cpal::Stream,
    buf: Arc<Mutex<VecDeque<f32>>>,
    device_rate: u32,
    resampler: Option<(u32, StreamResampler)>,
}

impl Player {
    /// Open the default output device. `first` is set when an audible sample
    /// reaches the device and it is unset.
    pub fn open(first: FirstSound) -> Result<Self> {
        let host = cpal::default_host();
        let device = host.default_output_device().context("no default output device")?;
        let supported = device.default_output_config()?;
        let device_rate = supported.sample_rate().0;
        let channels = usize::from(supported.channels());
        let buf: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
        let config = supported.config();
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => output_stream::<f32>(&device, &config, channels, buf.clone(), first),
            cpal::SampleFormat::I16 => output_stream::<i16>(&device, &config, channels, buf.clone(), first),
            cpal::SampleFormat::U16 => output_stream::<u16>(&device, &config, channels, buf.clone(), first),
            f => bail!("unsupported sample format {f:?}"),
        }?;
        stream.play()?;
        Ok(Self {
            _stream: stream,
            buf,
            device_rate,
            resampler: None,
        })
    }

    fn push(&self, samples: &[f32]) {
        if let Ok(mut b) = self.buf.lock() {
            b.extend(samples.iter().copied());
        }
    }

    fn queued(&self) -> usize {
        self.buf.lock().map(|b| b.len()).unwrap_or(0)
    }
}

impl AudioOut for Player {
    fn play(&mut self, rate: u32, samples: &[i16]) -> Result<()> {
        let f = pcm::to_f32(samples);
        if rate == self.device_rate {
            self.push(&f);
            return Ok(());
        }
        if self.resampler.as_ref().map(|(r, _)| *r) != Some(rate) {
            if let Some((_, mut old)) = self.resampler.take() {
                let tail = old.flush();
                self.push(&tail);
            }
            let r = StreamResampler::new(rate, self.device_rate).map_err(|e| anyhow!(e))?;
            self.resampler = Some((rate, r));
        }
        if let Some((_, r)) = self.resampler.as_mut() {
            let out = r.push(&f);
            self.push(&out);
        }
        Ok(())
    }

    fn drain(&mut self) {
        self.drain_while(&|| true);
    }

    fn drain_while(&mut self, go_on: &dyn Fn() -> bool) {
        if let Some((_, mut r)) = self.resampler.take() {
            let tail = r.flush();
            self.push(&tail);
        }
        let deadline = Instant::now()
            + Duration::from_millis(self.queued() as u64 * 1000 / u64::from(self.device_rate.max(1)))
            + Duration::from_secs(2);
        while self.queued() > 0 && Instant::now() < deadline {
            if !go_on() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // What left the buffer is still in the device's own queue.
        std::thread::sleep(Duration::from_millis(150));
    }

    fn clear(&mut self) {
        self.resampler = None;
        if let Ok(mut b) = self.buf.lock() {
            b.clear();
        }
    }
}

fn output_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    buf: Arc<Mutex<VecDeque<f32>>>,
    first: FirstSound,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut b = buf.lock().ok();
            let mut audible = false;
            for frame in data.chunks_mut(channels.max(1)) {
                let v = b.as_mut().and_then(|b| b.pop_front()).unwrap_or(0.0);
                audible |= v != 0.0;
                let s = T::from_sample(v);
                for out in frame.iter_mut() {
                    *out = s;
                }
            }
            // try_lock: never block the audio thread; the next callback marks it.
            if audible && let Ok(mut f) = first.try_lock() {
                f.get_or_insert_with(Instant::now);
            }
        },
        |e| eprintln!("parachute: speaker stream error: {e}"),
        None,
    )?;
    Ok(stream)
}

/// An [`Opener`](crate::speaker::Opener) for the default output device.
pub fn speaker_output() -> crate::speaker::Opener {
    Box::new(|first| Ok(Box::new(Player::open(first)?) as Box<dyn AudioOut>))
}

/// Names of the input devices, for `--list-mics`.
pub fn input_names() -> Result<Vec<String>> {
    let host = cpal::default_host();
    Ok(host
        .input_devices()?
        .map(|d| d.name().unwrap_or_else(|_| "?".into()))
        .collect())
}
