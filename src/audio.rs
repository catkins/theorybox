//! Tiny built-in synth so the app can play notes, chords, scales and
//! progressions without any extra audio crates. Generates a mono 16-bit WAV
//! and plays it through macOS `afplay` (silenced in test/simulator builds).
//! The latest synthesized waveform is also published for the sidebar scope.

use std::f32::consts::TAU;
#[cfg(not(any(test, feature = "sim")))]
use std::path::PathBuf;
#[cfg(not(any(test, feature = "sim")))]
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const SAMPLE_RATE: u32 = 44_100;
const TAIL_SECS: f32 = 0.35;
const SCOPE_TIMEBASE_SECS: f32 = 0.012;

/// Waveform family for the built-in synth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waveform {
    Soft,
    Bright,
    Hollow,
    Pure,
}

impl Waveform {
    pub const ALL: [Waveform; 4] = [
        Waveform::Soft,
        Waveform::Bright,
        Waveform::Hollow,
        Waveform::Pure,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Waveform::Soft => "Soft",
            Waveform::Bright => "Bright",
            Waveform::Hollow => "Hollow",
            Waveform::Pure => "Pure",
        }
    }

    fn base_partials(self) -> &'static [f32] {
        match self {
            Waveform::Soft => &[1.0, 0.33, 0.12, 0.04],
            Waveform::Bright => &[1.0, 0.50, 0.33, 0.25, 0.20, 0.16],
            Waveform::Hollow => &[1.0, 0.0, 0.33, 0.0, 0.20, 0.0, 0.14],
            Waveform::Pure => &[1.0],
        }
    }
}

/// How long notes ring before the release tail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ring {
    Short,
    Natural,
    Long,
}

impl Ring {
    pub const ALL: [Ring; 3] = [Ring::Short, Ring::Natural, Ring::Long];

    pub fn label(self) -> &'static str {
        match self {
            Ring::Short => "Short",
            Ring::Natural => "Natural",
            Ring::Long => "Long",
        }
    }

    fn decay_rate(self) -> f32 {
        match self {
            Ring::Short => 5.2,
            Ring::Natural => 2.6,
            Ring::Long => 1.25,
        }
    }

    fn note_step_secs(self) -> f32 {
        match self {
            Ring::Short => 0.55,
            Ring::Natural => 0.85,
            Ring::Long => 1.35,
        }
    }
}

/// Shared synth settings changed from the sidebar controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SynthSettings {
    pub waveform: Waveform,
    /// 0..=4 harmonic brightness steps.
    pub tone: u8,
    pub ring: Ring,
}

impl SynthSettings {
    fn partials(&self) -> Vec<(f32, f32)> {
        let tone = self.tone.min(4) as i32;
        let brightness = 0.45 + tone as f32 * 0.275;
        let mut partials = Vec::new();
        for (index, base) in self.waveform.base_partials().iter().enumerate() {
            if *base == 0.0 {
                continue;
            }
            let amplitude = if index == 0 {
                *base
            } else {
                *base * brightness.powi(index as i32)
            };
            if amplitude.abs() > 1e-5 {
                partials.push(((index + 1) as f32, amplitude));
            }
        }
        let norm = partials
            .iter()
            .map(|(_, amplitude)| amplitude * amplitude)
            .sum::<f32>()
            .sqrt()
            .max(1.0);
        for (_, amplitude) in &mut partials {
            *amplitude /= norm;
        }
        partials
    }
}

static SETTINGS: Mutex<SynthSettings> = Mutex::new(SynthSettings {
    waveform: Waveform::Soft,
    tone: 2,
    ring: Ring::Natural,
});

pub fn settings() -> SynthSettings {
    SETTINGS.lock().map(|s| *s).unwrap_or(SynthSettings {
        waveform: Waveform::Soft,
        tone: 2,
        ring: Ring::Natural,
    })
}

pub fn set_waveform(waveform: Waveform) {
    if let Ok(mut current) = SETTINGS.lock() {
        current.waveform = waveform;
    }
}

pub fn set_tone(tone: u8) {
    if let Ok(mut current) = SETTINGS.lock() {
        current.tone = tone.min(4);
    }
}

pub fn set_ring(ring: Ring) {
    if let Ok(mut current) = SETTINGS.lock() {
        current.ring = ring;
    }
}

/// A block of notes (MIDI numbers) that sound together. Blocks are played in
/// sequence with `step_secs` between their start times.
pub fn synth_wav(blocks: &[Vec<u8>], step_secs: f32) -> Vec<u8> {
    synth_wav_with_settings(blocks, step_secs, settings())
}

fn synth_wav_with_settings(blocks: &[Vec<u8>], step_secs: f32, settings: SynthSettings) -> Vec<u8> {
    let step = step_secs.max(0.08);
    let tail = TAIL_SECS;
    let total_secs = if blocks.is_empty() {
        0.0
    } else {
        (blocks.len() as f32 - 1.0) * step + step + tail
    };
    let total_samples = (total_secs * SAMPLE_RATE as f32).ceil() as usize;
    let mut samples = vec![0.0_f32; total_samples];
    let partials = settings.partials();
    let decay_rate = settings.ring.decay_rate();

    for (b, notes) in blocks.iter().enumerate() {
        if notes.is_empty() {
            continue;
        }
        let start_s = b as f32 * step;
        let dur = step + tail;
        let amp = 0.34 / (notes.len() as f32).sqrt();
        let start_i = (start_s * SAMPLE_RATE as f32) as usize;
        let count = (dur * SAMPLE_RATE as f32) as usize;
        for &note in notes {
            let freq = 440.0 * 2.0_f32.powf((note as f32 - 69.0) / 12.0);
            for n in 0..count {
                let idx = start_i + n;
                if idx >= samples.len() {
                    break;
                }
                let t = n as f32 / SAMPLE_RATE as f32;
                let attack = (t / 0.012).min(1.0);
                let decay = (-decay_rate * t / dur).exp();
                let release = ((dur - t) / 0.05).clamp(0.0, 1.0);
                let phase = TAU * freq * t;
                let mut wave = 0.0_f32;
                for &(harmonic, amplitude) in &partials {
                    wave += amplitude * (phase * harmonic).sin();
                }
                samples[idx] += amp * attack * decay * release * wave;
            }
        }
    }

    // WAV header + PCM16 samples.
    let data_len = samples.len() * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// One sounding MIDI note within a synthesized clip, with its timing.
#[derive(Clone, Copy, Debug)]
pub struct ScopeNote {
    pub midi: u8,
    pub start_secs: f32,
    pub dur_secs: f32,
    /// How long the note counts as held for chord naming (clip blocks stop
    /// at the next step; piano note voices count for their full ring).
    pub held_secs: f32,
}

/// A phase-locked window into the synthesized waveform.
#[derive(Clone, Copy, Debug)]
pub struct ScopeWindow {
    pub start: usize,
    pub end: usize,
    pub trigger_midi: Option<u8>,
}

/// Waveform snapshot of the most recently synthesized sound.
#[derive(Clone)]
pub struct ScopeFrame {
    pub samples: Arc<[f32]>,
    pub sample_rate: u32,
    pub started_at: Instant,
    pub duration_secs: f32,
    pub notes: Arc<[ScopeNote]>,
}

fn note_frequency(midi: u8) -> f32 {
    440.0 * 2.0_f32.powf((midi as f32 - 69.0) / 12.0)
}

impl ScopeFrame {
    pub fn elapsed_secs(&self) -> f32 {
        self.started_at.elapsed().as_secs_f32()
    }

    pub fn is_active(&self) -> bool {
        self.elapsed_secs() < self.duration_secs
    }

    /// MIDI notes considered held right now, ascending.
    pub fn active_notes(&self) -> Vec<u8> {
        self.active_notes_at(self.elapsed_secs())
    }

    fn active_notes_at(&self, elapsed: f32) -> Vec<u8> {
        let mut notes: Vec<u8> = self
            .notes
            .iter()
            .filter(|note| elapsed >= note.start_secs && elapsed < note.start_secs + note.held_secs)
            .map(|note| note.midi)
            .collect();
        notes.sort_unstable();
        notes.dedup();
        notes
    }

    /// A note-aware trigger window: lock onto the latest sounding block and
    /// the lowest note in it, showing a whole number of that note's cycles
    /// across a roughly fixed timebase. Each frame advances by whole periods
    /// so the trace stays phase-stable instead of rolling through arbitrary
    /// sample offsets.
    pub fn window(&self) -> Option<ScopeWindow> {
        self.window_at(self.elapsed_secs())
    }

    fn window_at(&self, elapsed: f32) -> Option<ScopeWindow> {
        let total = self.samples.len();
        if total < 2 {
            return None;
        }

        // Pick the most recently started block that is still sounding.
        let mut latest_start: Option<f32> = None;
        for note in self.notes.iter() {
            if elapsed >= note.start_secs && elapsed < note.start_secs + note.dur_secs {
                latest_start = Some(match latest_start {
                    Some(current) => current.max(note.start_secs),
                    None => note.start_secs,
                });
            }
        }

        let (trigger_midi, note_start) = match latest_start {
            Some(block_start) => {
                let lowest = self
                    .notes
                    .iter()
                    .filter(|note| {
                        (note.start_secs - block_start).abs() < 1e-4
                            && elapsed >= note.start_secs
                            && elapsed < note.start_secs + note.dur_secs
                    })
                    .map(|note| note.midi)
                    .min();
                (lowest, block_start)
            }
            None => (None, 0.0),
        };

        let freq = trigger_midi.map(note_frequency).unwrap_or(261.63);
        let cycles = (SCOPE_TIMEBASE_SECS * freq).round().clamp(2.0, 16.0);
        let period = 1.0 / freq;
        let display_secs = cycles * period;
        let start_secs = if trigger_midi.is_some() && elapsed >= note_start {
            let cycles_since_start = ((elapsed - note_start) / period).floor();
            let phase_zero = note_start + cycles_since_start * period;
            (phase_zero - display_secs).max(note_start)
        } else {
            0.0
        };

        let window_samples = ((display_secs * self.sample_rate as f32).round() as usize).max(16);
        let mut start = (start_secs * self.sample_rate as f32).round() as usize;
        if start + window_samples > total {
            start = total.saturating_sub(window_samples);
        }
        let end = (start + window_samples).min(total);
        Some(ScopeWindow {
            start,
            end,
            trigger_midi,
        })
    }
}

static SCOPE: Mutex<Option<ScopeFrame>> = Mutex::new(None);

struct NoteVoice {
    midi: u8,
    samples: Arc<[f32]>,
    started_at: Instant,
}

static NOTE_VOICES: Mutex<Vec<NoteVoice>> = Mutex::new(Vec::new());

fn block_notes(blocks: &[Vec<u8>], step_secs: f32) -> Vec<ScopeNote> {
    let step = step_secs.max(0.08);
    let dur_secs = step + TAIL_SECS;
    let mut notes = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        for &midi in block {
            notes.push(ScopeNote {
                midi,
                start_secs: index as f32 * step,
                dur_secs,
                held_secs: step,
            });
        }
    }
    notes
}

fn decode_wav(wav: &[u8]) -> Vec<f32> {
    if wav.len() <= 44 {
        return Vec::new();
    }
    wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| i16::from_le_bytes(*bytes) as f32 / 32768.0)
        .collect()
}

fn set_scope(samples: Vec<f32>, notes: Vec<ScopeNote>, started_at: Instant) {
    if samples.is_empty() {
        return;
    }
    let duration_secs = samples.len() as f32 / SAMPLE_RATE as f32;
    if let Ok(mut slot) = SCOPE.lock() {
        *slot = Some(ScopeFrame {
            samples: Arc::from(samples.into_boxed_slice()),
            sample_rate: SAMPLE_RATE,
            started_at,
            duration_secs,
            notes: Arc::from(notes.into_boxed_slice()),
        });
    }
}

fn publish_wav(wav: &[u8], notes: &[ScopeNote]) {
    let samples = decode_wav(wav);
    if samples.is_empty() {
        return;
    }
    set_scope(samples, notes.to_vec(), Instant::now());
}

fn rebuild_note_scope(voices: &[NoteVoice]) {
    let Some(earliest) = voices.iter().map(|v| v.started_at).min() else {
        if let Ok(mut slot) = SCOPE.lock() {
            *slot = None;
        }
        return;
    };
    let mut total_samples = 0usize;
    let mut offsets = Vec::with_capacity(voices.len());
    let mut notes = Vec::with_capacity(voices.len());
    for voice in voices {
        let offset_secs = voice.started_at.duration_since(earliest).as_secs_f32();
        let offset_samples = (offset_secs * SAMPLE_RATE as f32).round() as usize;
        total_samples = total_samples.max(offset_samples + voice.samples.len());
        offsets.push(offset_samples);
        let dur_secs = voice.samples.len() as f32 / SAMPLE_RATE as f32;
        notes.push(ScopeNote {
            midi: voice.midi,
            start_secs: offset_secs,
            dur_secs,
            held_secs: dur_secs,
        });
    }
    let mut mix = vec![0.0_f32; total_samples];
    for (voice, offset) in voices.iter().zip(offsets) {
        for (index, sample) in voice.samples.iter().enumerate() {
            let target = offset + index;
            if target >= mix.len() {
                break;
            }
            mix[target] += *sample;
        }
    }
    set_scope(mix, notes, earliest);
}

fn add_note_voice(midi: u8, samples: Vec<f32>, started_at: Instant) {
    if samples.is_empty() {
        return;
    }
    if let Ok(mut voices) = NOTE_VOICES.lock() {
        voices.retain(|voice| {
            voice.started_at.elapsed().as_secs_f32()
                < voice.samples.len() as f32 / SAMPLE_RATE as f32
        });
        voices.push(NoteVoice {
            midi,
            samples: Arc::from(samples.into_boxed_slice()),
            started_at,
        });
        rebuild_note_scope(&voices);
    }
}

fn clear_note_voices() {
    if let Ok(mut voices) = NOTE_VOICES.lock() {
        voices.clear();
    }
}

/// Copy of the latest synthesized waveform and playback timing.
pub fn scope_snapshot() -> Option<ScopeFrame> {
    SCOPE.lock().ok().and_then(|slot| slot.clone())
}

/// Whether the latest synthesized sound is still playing.
pub fn scope_animating() -> bool {
    SCOPE
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(ScopeFrame::is_active))
        .unwrap_or(false)
}

#[cfg(feature = "sim")]
static PLAY_REQUESTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Simulator hook: number of clip playback requests made so far.
#[cfg(feature = "sim")]
pub fn test_play_requests() -> u64 {
    PLAY_REQUESTS.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(any(test, feature = "sim")))]
static CURRENT: Mutex<Option<(Child, PathBuf)>> = Mutex::new(None);
#[cfg(not(any(test, feature = "sim")))]
static NOTE_PLAYERS: Mutex<Vec<(Child, PathBuf)>> = Mutex::new(Vec::new());
#[cfg(not(any(test, feature = "sim")))]
static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(not(any(test, feature = "sim")))]
fn temp_wav_path(kind: &str) -> (u64, PathBuf) {
    let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    (
        id,
        std::env::temp_dir().join(format!("theorybox-{kind}-{}-{id}.wav", std::process::id())),
    )
}

#[cfg(not(any(test, feature = "sim")))]
fn stop_notes(players: &mut Vec<(Child, PathBuf)>) {
    for (mut child, path) in players.drain(..) {
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(not(any(test, feature = "sim")))]
fn prune_notes(players: &mut Vec<(Child, PathBuf)>) {
    let mut i = 0;
    while i < players.len() {
        let finished = matches!(players[i].0.try_wait(), Ok(Some(_)));
        if finished {
            let (_, path) = players.remove(i);
            let _ = std::fs::remove_file(path);
        } else {
            i += 1;
        }
    }
}

/// Play a single note immediately without interrupting other notes. Used for
/// the on-screen piano and computer keyboard so they sound like an instrument.
pub fn play_note(note: u8) {
    let settings = settings();
    let step_secs = settings.ring.note_step_secs();
    let blocks = [vec![note]];
    let wav = synth_wav_with_settings(&blocks, step_secs, settings);
    let samples = decode_wav(&wav);
    add_note_voice(note, samples, Instant::now());
    #[cfg(not(any(test, feature = "sim")))]
    {
        let (_, path) = temp_wav_path("note");
        if std::fs::write(&path, wav).is_err() {
            return;
        }
        if let Ok(mut players) = NOTE_PLAYERS.lock() {
            prune_notes(&mut players);
            if let Ok(child) = Command::new("afplay").arg(&path).spawn() {
                players.push((child, path));
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Play sequential blocks through `afplay`, interrupting any previous sound.
pub fn play(blocks: &[Vec<u8>], step_secs: f32) {
    #[cfg(feature = "sim")]
    PLAY_REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if blocks.is_empty() {
        return;
    }
    clear_note_voices();
    let wav = synth_wav(blocks, step_secs);
    publish_wav(&wav, &block_notes(blocks, step_secs));
    #[cfg(not(any(test, feature = "sim")))]
    {
        let (_, path) = temp_wav_path("clip");
        if std::fs::write(&path, wav).is_err() {
            return;
        }
        if let Ok(mut players) = NOTE_PLAYERS.lock() {
            stop_notes(&mut players);
        }
        if let Ok(mut guard) = CURRENT.lock() {
            if let Some((mut old, old_path)) = guard.take() {
                let _ = old.kill();
                let _ = old.wait();
                let _ = std::fs::remove_file(old_path);
            }
            if let Ok(child) = Command::new("afplay").arg(&path).spawn() {
                *guard = Some((child, path));
            }
        }
    }
}

/// Convenience: one chord/resonance.
pub fn play_chord(notes: &[u8]) {
    play(&[notes.to_vec()], 1.25);
}

/// Convert set of chord pitch classes to ascending MIDI notes around octave 3/4.
pub fn pcs_to_midi(pcs: &[u8]) -> Vec<u8> {
    let mut notes: Vec<u8> = pcs.iter().map(|pc| 48 + pc % 12).collect();
    notes.sort_unstable();
    notes.dedup();
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_has_valid_header_and_payload() {
        let wav = synth_wav(&[vec![60, 64, 67], vec![65, 69, 72]], 0.4);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert!(wav.len() > 44);
        let stated = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(stated + 44, wav.len());
    }

    #[test]
    fn empty_blocks_make_empty_payload() {
        let wav = synth_wav(&[], 0.3);
        assert_eq!(wav.len(), 44);
    }

    #[test]
    fn pcs_to_midi_sorts_and_dedups() {
        assert_eq!(pcs_to_midi(&[10, 2, 5, 9]), vec![50, 53, 57, 58]);
    }

    fn scope_test_frame(notes: Vec<ScopeNote>) -> ScopeFrame {
        let samples: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
        ScopeFrame {
            samples: Arc::from(samples.into_boxed_slice()),
            sample_rate: SAMPLE_RATE,
            started_at: Instant::now(),
            duration_secs: 1.0,
            notes: Arc::from(notes.into_boxed_slice()),
        }
    }

    #[test]
    fn scope_window_phase_locks_to_trigger_note() {
        let frame = scope_test_frame(vec![ScopeNote {
            midi: 69,
            start_secs: 0.0,
            dur_secs: 1.0,
            held_secs: 1.0,
        }]);
        let a = frame.window_at(0.2).unwrap();
        let b = frame.window_at(0.227).unwrap();
        assert_eq!(a.trigger_midi, Some(69));
        assert_eq!(b.trigger_midi, Some(69));
        assert_eq!(a.end - a.start, b.end - b.start);
        let period_samples = SAMPLE_RATE as f32 / 440.0;
        let cycles = (b.start - a.start) as f32 / period_samples;
        assert!(
            (cycles - cycles.round()).abs() < 0.05,
            "window should advance by whole periods, got {cycles}"
        );
    }

    #[test]
    fn synth_controls_change_generated_audio() {
        let blocks = [vec![60u8]];
        let base = SynthSettings {
            waveform: Waveform::Soft,
            tone: 2,
            ring: Ring::Natural,
        };
        let soft = synth_wav_with_settings(&blocks, 0.4, base);
        let bright = synth_wav_with_settings(
            &blocks,
            0.4,
            SynthSettings {
                waveform: Waveform::Bright,
                ..base
            },
        );
        let low_tone = synth_wav_with_settings(&blocks, 0.4, SynthSettings { tone: 0, ..base });
        let high_tone = synth_wav_with_settings(&blocks, 0.4, SynthSettings { tone: 4, ..base });
        let short = synth_wav_with_settings(
            &blocks,
            0.4,
            SynthSettings {
                ring: Ring::Short,
                ..base
            },
        );
        let long = synth_wav_with_settings(
            &blocks,
            0.4,
            SynthSettings {
                ring: Ring::Long,
                ..base
            },
        );
        assert_ne!(soft, bright);
        assert_ne!(low_tone, high_tone);
        assert_ne!(short, long);
    }

    #[test]
    fn overlapping_note_voices_are_summed_in_scope() {
        clear_note_voices();
        add_note_voice(60, vec![0.25; 2000], Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(3));
        add_note_voice(64, vec![0.25; 2000], Instant::now());
        let frame = scope_snapshot().expect("voice mix should publish a scope frame");
        assert_eq!(frame.notes.len(), 2);
        let peak = frame
            .samples
            .iter()
            .fold(0.0_f32, |max, sample| max.max(sample.abs()));
        assert!(peak > 0.45, "overlapping notes should sum, got peak {peak}");
        clear_note_voices();
    }

    #[test]
    fn scope_window_tracks_chord_bass_and_block_change() {
        let frame = scope_test_frame(vec![
            ScopeNote {
                midi: 48,
                start_secs: 0.0,
                dur_secs: 0.4,
                held_secs: 0.3,
            },
            ScopeNote {
                midi: 52,
                start_secs: 0.0,
                dur_secs: 0.4,
                held_secs: 0.3,
            },
            ScopeNote {
                midi: 72,
                start_secs: 0.3,
                dur_secs: 0.4,
                held_secs: 0.3,
            },
        ]);
        assert_eq!(frame.window_at(0.1).unwrap().trigger_midi, Some(48));
        assert_eq!(frame.window_at(0.35).unwrap().trigger_midi, Some(72));
    }
}
