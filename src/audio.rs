//! Tiny built-in synth so the app can play notes, chords, scales and
//! progressions without any extra audio crates. Generates a mono 16-bit WAV
//! and plays it through macOS `afplay` (silenced in test/simulator builds).

#[cfg(any(test, not(feature = "sim")))]
use std::f32::consts::TAU;
#[cfg(not(any(test, feature = "sim")))]
use std::path::PathBuf;
#[cfg(not(any(test, feature = "sim")))]
use std::process::{Child, Command};
#[cfg(not(any(test, feature = "sim")))]
use std::sync::Mutex;

/// A block of notes (MIDI numbers) that sound together. Blocks are played in
/// sequence with `step_secs` between their start times.
#[cfg(any(test, not(feature = "sim")))]
pub fn synth_wav(blocks: &[Vec<u8>], step_secs: f32) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    let step = step_secs.max(0.08);
    let tail = 0.35_f32;
    let total_secs = if blocks.is_empty() {
        0.0
    } else {
        (blocks.len() as f32 - 1.0) * step + step + tail
    };
    let total_samples = (total_secs * SAMPLE_RATE as f32).ceil() as usize;
    let mut samples = vec![0.0_f32; total_samples];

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
                let decay = (-2.6 * t / dur).exp();
                let release = ((dur - t) / 0.05).clamp(0.0, 1.0);
                let phase = TAU * freq * t;
                let wave = phase.sin() + 0.33 * (2.0 * phase).sin() + 0.12 * (3.0 * phase).sin();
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

#[cfg(not(any(test, feature = "sim")))]
static CURRENT: Mutex<Option<(Child, PathBuf)>> = Mutex::new(None);
#[cfg(not(any(test, feature = "sim")))]
static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Play sequential blocks through `afplay`, interrupting any previous sound.
pub fn play(blocks: &[Vec<u8>], step_secs: f32) {
    #[cfg(any(test, feature = "sim"))]
    {
        let _ = (blocks, step_secs);
    }
    #[cfg(not(any(test, feature = "sim")))]
    {
        if blocks.is_empty() {
            return;
        }
        let wav = synth_wav(blocks, step_secs);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("theorybox-{}-{}.wav", std::process::id(), id));
        if std::fs::write(&path, wav).is_err() {
            return;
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
}
