//! Music theory primitives: keys, scales, diatonic chords, progressions.

pub const SHARP_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
pub const FLAT_NAMES: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
];

/// Tonic pitch classes whose major scale is spelled with flats.
const FLAT_KEYS: [u8; 6] = [1, 3, 5, 6, 8, 10]; // Db, Eb, F, Gb, Ab, Bb

/// Pick the sharp or flat spelling table for a key.
fn spelling_for(tonic: u8) -> &'static [&'static str] {
    if FLAT_KEYS.contains(&(tonic % 12)) {
        &FLAT_NAMES
    } else {
        &SHARP_NAMES
    }
}

/// A key, represented by its tonic pitch class (0 = C).
/// Only major keys for now — minor keys are a later mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub tonic: u8,
}

impl Key {
    pub fn random() -> Self {
        Self {
            tonic: rand::random_range(0..12),
        }
    }

    /// Pick a random key other than the one given.
    pub fn random_other(previous_tonic: u8) -> Self {
        loop {
            let key = Self::random();
            if key.tonic != previous_tonic % 12 {
                return key;
            }
        }
    }

    pub fn name(&self) -> String {
        spelling_for(self.tonic)[(self.tonic % 12) as usize].to_string()
    }

    /// Human-readable key name, e.g. `"Bb major"`.
    pub fn label(&self) -> String {
        format!("{} major", self.name())
    }

    /// Spell a pitch class according to this key (flats or sharps).
    pub fn spell_pc(&self, pc: u8) -> &'static str {
        spelling_for(self.tonic)[(pc % 12) as usize]
    }

    /// Diatonic scale pitch classes (major: 0 2 4 5 7 9 11).
    pub fn scale_pcs(&self) -> [u8; 7] {
        let t = self.tonic % 12;
        [0, 2, 4, 5, 7, 9, 11].map(|i| (t + i) % 12)
    }

    /// The seven scale degrees spelled for this key.
    pub fn scale_note_names(&self) -> Vec<&'static str> {
        self.scale_pcs()
            .iter()
            .map(|pc| self.spell_pc(*pc))
            .collect()
    }
}

/// Roman numeral + chord quality + suffix for each scale degree of a major key.
const DEGREES: [(&str, [u8; 4], &str); 7] = [
    ("I", [0, 4, 7, 11], "maj7"),    // major seventh
    ("ii", [0, 3, 7, 10], "m7"),     // minor seventh
    ("iii", [0, 3, 7, 10], "m7"),    // minor seventh
    ("IV", [0, 4, 7, 11], "maj7"),   // major seventh
    ("V", [0, 4, 7, 10], "7"),       // dominant seventh
    ("vi", [0, 3, 7, 10], "m7"),     // minor seventh
    ("viiø", [0, 3, 6, 10], "m7b5"), // half-diminished
];

/// A chord spelled within a key.
#[derive(Debug, Clone)]
pub struct Chord {
    pub roman: String,
    pub name: String,
    /// Pitch classes of the chord tones, e.g. [5, 9, 0, 4].
    pub pcs: Vec<u8>,
    /// Note names of the chord tones, e.g. ["F", "A", "C", "E"].
    pub note_names: Vec<String>,
}

/// Build the diatonic chord for a scale degree (0-based) in a key.
pub fn chord_in_key(key: &Key, degree: usize) -> Chord {
    let scale = key.scale_pcs();
    let root = scale[degree];
    let (roman, quality, suffix) = DEGREES[degree];
    let pcs: Vec<u8> = quality.iter().map(|i| (root + i) % 12).collect();
    let names = spelling_for(key.tonic);
    Chord {
        roman: roman.to_string(),
        name: format!("{}{}", names[root as usize], suffix),
        note_names: pcs.iter().map(|p| names[*p as usize].to_string()).collect(),
        pcs,
    }
}

/// A named chord progression expressed as scale degrees (0-based).
pub struct Progression {
    pub name: &'static str,
    pub degrees: &'static [usize],
}

pub const PROGRESSIONS: &[Progression] = &[
    Progression {
        name: "ii – V – I",
        degrees: &[1, 4, 0],
    },
    Progression {
        name: "I – vi – IV – V",
        degrees: &[0, 5, 3, 4],
    },
    Progression {
        name: "I – V – vi – IV",
        degrees: &[0, 4, 5, 3],
    },
    Progression {
        name: "vi – IV – I – V",
        degrees: &[5, 3, 0, 4],
    },
    Progression {
        name: "I – IV – V",
        degrees: &[0, 3, 4],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ii_v_i_in_b_flat() {
        // Bb major: tonic = 10. Scale: Bb C D Eb F G A.
        // ii = Cm7, V = F7, I = Bbmaj7.
        let key = Key { tonic: 10 };
        assert_eq!(key.name(), "Bb");
        assert_eq!(key.label(), "Bb major");
        assert_eq!(
            key.scale_note_names(),
            ["Bb", "C", "D", "Eb", "F", "G", "A"]
        );
        let ii = chord_in_key(&key, 1);
        let v = chord_in_key(&key, 4);
        let i = chord_in_key(&key, 0);
        assert_eq!(ii.name, "Cm7");
        assert_eq!(v.name, "F7");
        assert_eq!(i.name, "Bbmaj7");
        assert_eq!(i.note_names, ["Bb", "D", "F", "A"]);
    }

    #[test]
    fn sharp_keys_still_use_sharps() {
        // E major: tonic = 4. Scale: E F# G# A B C# D#.
        let key = Key { tonic: 4 };
        assert_eq!(key.name(), "E");
        let i = chord_in_key(&key, 0);
        assert_eq!(i.name, "Emaj7");
        assert_eq!(i.note_names, ["E", "G#", "B", "D#"]);
        let v = chord_in_key(&key, 4);
        assert_eq!(v.name, "B7");
    }

    #[test]
    fn flat_keys_spell_notes_with_flats() {
        let key = Key { tonic: 10 };
        assert_eq!(key.spell_pc(10), "Bb");
        assert_eq!(key.spell_pc(3), "Eb");
        assert_eq!(key.spell_pc(1), "Db");
    }

    #[test]
    fn random_other_avoids_previous_key() {
        for _ in 0..100 {
            let key = Key::random_other(10);
            assert_ne!(key.tonic, 10);
            assert!(key.tonic < 12);
        }
    }

    #[test]
    fn progression_degrees_are_valid() {
        for p in PROGRESSIONS {
            assert!(p.degrees.iter().all(|d| *d < 7));
        }
    }
}
