//! Microphone: default input device -> mono 16 kHz -> recognition thread. The stream runs only while recording.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::engine::Cmd;

/// RMS of the latest audio block (f32 bits), read by the HUD meter.
pub static LEVEL: AtomicU32 = AtomicU32::new(0);

pub fn level() -> f32 {
    f32::from_bits(LEVEL.load(Ordering::Relaxed))
}

pub struct Mic {
    _stream: cpal::Stream,
}

impl Mic {
    pub fn start(tx: Sender<Cmd>) -> Result<Mic, String> {
        let dev = cpal::default_host().default_input_device().ok_or("No microphone")?;
        let cfg = dev.default_input_config().map_err(|e| format!("Microphone: {e}"))?;
        let stream = match cfg.sample_format() {
            SampleFormat::F32 => build::<f32>(&dev, &cfg, tx),
            SampleFormat::I16 => build::<i16>(&dev, &cfg, tx),
            SampleFormat::I32 => build::<i32>(&dev, &cfg, tx),
            f => return Err(format!("Microphone: unsupported format {f}")),
        }
        .map_err(|e| format!("Microphone: {e}"))?;
        stream.play().map_err(|e| format!("Microphone: {e}"))?;
        Ok(Mic { _stream: stream })
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        LEVEL.store(0, Ordering::Relaxed);
    }
}

fn build<T>(dev: &cpal::Device, cfg: &cpal::SupportedStreamConfig, tx: Sender<Cmd>) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = cfg.channels() as usize;
    let mut rs = Resampler::new(cfg.sample_rate());
    let mut mono = Vec::new();
    dev.build_input_stream(
        cfg.config(),
        move |data: &[T], _| {
            mono.clear();
            mono.extend(data.chunks_exact(ch).map(|f| f.iter().map(|&s| f32::from_sample_(s)).sum::<f32>() / ch as f32));
            let rms = (mono.iter().map(|x| x * x).sum::<f32>() / mono.len().max(1) as f32).sqrt();
            LEVEL.store(rms.to_bits(), Ordering::Relaxed);
            let out = rs.process(&mono);
            if !out.is_empty() {
                let _ = tx.send(Cmd::Audio(out));
            }
        },
        |e| eprintln!("tinyvox: mic error: {e}"),
        None,
    )
}

/// Streaming windowed-sinc resampler to 16 kHz (low-passed, so 44.1/48 kHz input does not alias).
struct Resampler {
    step: f64,
    cut: f64,
    pos: f64,
    buf: Vec<f32>,
}

const HALF: isize = 16;

impl Resampler {
    fn new(rate: u32) -> Resampler {
        let step = rate as f64 / tinyasr::SAMPLE_RATE as f64;
        Resampler { step, cut: (0.95 / step).min(1.0), pos: 0.0, buf: Vec::new() }
    }

    fn process(&mut self, x: &[f32]) -> Vec<f32> {
        if self.step == 1.0 {
            return x.to_vec();
        }
        self.buf.extend_from_slice(x);
        let mut out = Vec::with_capacity((x.len() as f64 / self.step) as usize + 1);
        while (self.pos as isize + HALF) < self.buf.len() as isize {
            let c = self.pos.floor() as isize;
            let frac = self.pos - c as f64;
            let (mut acc, mut wsum) = (0.0f64, 0.0f64);
            for k in -HALF + 1..=HALF {
                let i = c + k;
                if i < 0 {
                    continue;
                }
                let d = k as f64 - frac;
                let a = PI * d * self.cut;
                let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                let win = 0.5 + 0.5 * (PI * d / HALF as f64).cos();
                let w = sinc * win;
                acc += self.buf[i as usize] as f64 * w;
                wsum += w;
            }
            out.push((acc / wsum) as f32);
            self.pos += self.step;
        }
        let drop = (self.pos.floor() as isize - HALF).max(0) as usize;
        self.buf.drain(..drop);
        self.pos -= drop as f64;
        out
    }
}
