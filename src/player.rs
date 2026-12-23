//! Real-time audio output through `cpal` (CoreAudio on macOS).
//!
//! The synth renders short mono buffers; this module keeps one persistent
//! output stream and mixes every active note/clip in the stream callback.
//! Tests and the offscreen simulator compile the mixer for unit coverage but
//! never open an audio device or play anything.

#![allow(dead_code)] // simulator/test builds skip the playback backend

use std::sync::Arc;

#[cfg(feature = "sim")]
use cpal as _;

#[cfg(any(test, not(feature = "sim")))]
use crate::audio::SAMPLE_RATE;

/// One active mono buffer being mixed into the output stream.
#[cfg(any(test, not(feature = "sim")))]
struct ActiveClip {
    samples: Arc<[f32]>,
    pos: f64,
    step: f64,
    /// Current linear gain; clips replaced by a new clip fade out instead of
    /// cutting off mid-waveform.
    gain: f32,
    fade_step: f32,
}

#[cfg(any(test, not(feature = "sim")))]
pub(crate) struct Mixer {
    clips: Vec<ActiveClip>,
    output_rate: f64,
}

#[cfg(any(test, not(feature = "sim")))]
impl Mixer {
    pub(crate) fn new(output_rate: u32) -> Self {
        Self {
            clips: Vec::new(),
            output_rate: output_rate.max(1) as f64,
        }
    }

    fn clip(&self, samples: Arc<[f32]>) -> ActiveClip {
        ActiveClip {
            samples,
            pos: 0.0,
            step: SAMPLE_RATE as f64 / self.output_rate,
            gain: 1.0,
            fade_step: 0.0,
        }
    }

    /// Add an overlapping note voice.
    pub(crate) fn add_note(&mut self, samples: Arc<[f32]>) {
        if !samples.is_empty() {
            let clip = self.clip(samples);
            self.clips.push(clip);
        }
    }

    /// Replace whatever is playing with a single clip (Hear buttons, quizzes),
    /// fading the old sound out briefly so switching chords never clicks.
    pub(crate) fn play_clip(&mut self, samples: Arc<[f32]>) {
        let fade_frames = (self.output_rate * 0.012).max(1.0) as f32;
        for clip in &mut self.clips {
            if clip.gain > 0.0 {
                clip.fade_step = -clip.gain / fade_frames;
            }
        }
        self.add_note(samples);
    }

    /// Render one mono frame, linearly resampling 44.1 kHz source buffers to
    /// the device rate when needed.
    pub(crate) fn next_sample(&mut self) -> f32 {
        let mut mix = 0.0_f32;
        let mut index = 0usize;
        while index < self.clips.len() {
            let (sample, finished) = {
                let clip = &mut self.clips[index];
                let len = clip.samples.len();
                let pos = clip.pos;
                if pos < 0.0 || pos >= len as f64 {
                    (0.0, true)
                } else {
                    let i = pos as usize;
                    let mut finished = i + 1 >= len;
                    let mut sample = if finished {
                        clip.samples[i]
                    } else {
                        let frac = (pos - i as f64) as f32;
                        clip.samples[i] * (1.0 - frac) + clip.samples[i + 1] * frac
                    };
                    clip.pos += clip.step;
                    sample *= clip.gain;
                    if clip.fade_step < 0.0 {
                        clip.gain += clip.fade_step;
                        if clip.gain <= 0.0 {
                            clip.gain = 0.0;
                            finished = true;
                        }
                    }
                    (sample, finished)
                }
            };
            mix += sample;
            if finished {
                self.clips.swap_remove(index);
            } else {
                index += 1;
            }
        }
        if mix.is_finite() {
            mix.clamp(-1.0, 1.0)
        } else {
            0.0
        }
    }
}

#[cfg(not(any(test, feature = "sim")))]
mod backend {
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig, I24, U24};

    use super::Mixer;

    static ENGINE: OnceLock<Option<Arc<Mutex<Mixer>>>> = OnceLock::new();

    pub(super) fn engine() -> Option<Arc<Mutex<Mixer>>> {
        ENGINE
            .get_or_init(|| match start() {
                Ok(mixer) => Some(mixer),
                Err(err) => {
                    eprintln!("TheoryBox audio unavailable: {err}");
                    None
                }
            })
            .clone()
    }

    fn start() -> Result<Arc<Mutex<Mixer>>, String> {
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("theorybox-audio".into())
            .spawn(move || match build_and_play() {
                Ok((mixer, stream)) => {
                    let _ = ready_tx.send(Ok(mixer));
                    // Keep the stream object alive for the lifetime of the process.
                    let _stream = stream;
                    loop {
                        std::thread::park();
                    }
                }
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                }
            })
            .map_err(|err| format!("failed to spawn audio thread: {err}"))?;

        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(result) => result,
            Err(_) => Err("audio device setup timed out".into()),
        }
    }

    fn build_and_play() -> Result<(Arc<Mutex<Mixer>>, cpal::Stream), String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no output device".to_string())?;
        let supported = device
            .default_output_config()
            .map_err(|err| format!("default output config: {err}"))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let mixer = Arc::new(Mutex::new(Mixer::new(config.sample_rate)));

        let stream = match sample_format {
            SampleFormat::I8 => build::<i8>(&device, config, mixer.clone()),
            SampleFormat::I16 => build::<i16>(&device, config, mixer.clone()),
            SampleFormat::I24 => build::<I24>(&device, config, mixer.clone()),
            SampleFormat::I32 => build::<i32>(&device, config, mixer.clone()),
            SampleFormat::I64 => build::<i64>(&device, config, mixer.clone()),
            SampleFormat::U8 => build::<u8>(&device, config, mixer.clone()),
            SampleFormat::U16 => build::<u16>(&device, config, mixer.clone()),
            SampleFormat::U24 => build::<U24>(&device, config, mixer.clone()),
            SampleFormat::U32 => build::<u32>(&device, config, mixer.clone()),
            SampleFormat::U64 => build::<u64>(&device, config, mixer.clone()),
            SampleFormat::F32 => build::<f32>(&device, config, mixer.clone()),
            SampleFormat::F64 => build::<f64>(&device, config, mixer.clone()),
            other => return Err(format!("unsupported output sample format: {other}")),
        }
        .map_err(|err| format!("build output stream: {err}"))?;

        stream
            .play()
            .map_err(|err| format!("start output stream: {err}"))?;
        Ok((mixer, stream))
    }

    fn build<T>(
        device: &cpal::Device,
        config: StreamConfig,
        mixer: Arc<Mutex<Mixer>>,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        T: SizedSample + FromSample<f32>,
    {
        let channels = (config.channels as usize).max(1);
        device.build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let mut mixer = mixer.lock().unwrap_or_else(|err| err.into_inner());
                for frame in data.chunks_mut(channels) {
                    let value: T = T::from_sample(mixer.next_sample());
                    for sample in frame {
                        *sample = value;
                    }
                }
            },
            |err| eprintln!("TheoryBox audio stream error: {err}"),
            None,
        )
    }
}

pub fn init() {
    #[cfg(not(any(test, feature = "sim")))]
    {
        let _ = backend::engine();
    }
}

pub fn play_clip(samples: Arc<[f32]>) {
    #[cfg(not(any(test, feature = "sim")))]
    {
        if let Some(engine) = backend::engine() {
            if let Ok(mut mixer) = engine.lock() {
                mixer.play_clip(samples);
            }
        }
    }
    #[cfg(any(test, feature = "sim"))]
    {
        let _ = samples;
    }
}

pub fn play_note(samples: Arc<[f32]>) {
    #[cfg(not(any(test, feature = "sim")))]
    {
        if let Some(engine) = backend::engine() {
            if let Ok(mut mixer) = engine.lock() {
                mixer.add_note(samples);
            }
        }
    }
    #[cfg(any(test, feature = "sim"))]
    {
        let _ = samples;
    }
}

#[cfg(all(test, not(feature = "sim")))]
mod tests {
    use super::*;

    #[test]
    fn mixer_sums_overlapping_notes_and_drops_finished_clips() {
        let mut mixer = Mixer::new(44_100);
        mixer.add_note(Arc::from(vec![0.3_f32; 4].into_boxed_slice()));
        mixer.add_note(Arc::from(vec![0.4_f32; 4].into_boxed_slice()));
        let first = mixer.next_sample();
        assert!((first - 0.7).abs() < 1e-5);
        for _ in 0..3 {
            let _ = mixer.next_sample();
        }
        assert!(mixer.next_sample().abs() < 1e-6);
        assert!(mixer.clips.is_empty());
    }

    #[test]
    fn mixer_replaces_clips_and_resamples_to_device_rate() {
        let mut mixer = Mixer::new(48_000);
        let source: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
        mixer.play_clip(Arc::from(source.into_boxed_slice()));
        let mut frames = 0usize;
        while !mixer.clips.is_empty() {
            let _ = mixer.next_sample();
            frames += 1;
        }
        let expected = 100.0 * 48_000.0 / 44_100.0;
        assert!((frames as f32 - expected).abs() <= 2.0);
    }

    #[test]
    fn replacing_clip_fades_old_sound_instead_of_cutting_it() {
        let mut mixer = Mixer::new(44_100);
        mixer.play_clip(Arc::from(vec![0.5_f32; 2000].into_boxed_slice()));
        let _ = mixer.next_sample();
        mixer.play_clip(Arc::from(vec![0.0_f32; 2000].into_boxed_slice()));
        assert_eq!(mixer.clips.len(), 2);
        let first = mixer.next_sample();
        let second = mixer.next_sample();
        assert!(first > 0.45 && first <= 0.5);
        assert!(
            second < first && second > 0.45,
            "old clip should fade smoothly, got {second} after {first}"
        );
        for _ in 0..600 {
            let _ = mixer.next_sample();
        }
        assert_eq!(
            mixer.clips.len(),
            1,
            "old clip should be dropped after 12 ms fade"
        );
    }
}
