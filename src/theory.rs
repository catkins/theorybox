//! Music theory primitives: keys, scales, diatonic chords, progressions.

pub const SHARP_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
pub const FLAT_NAMES: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
];

/// Tonic pitch classes whose major scale is spelled with flats.
const FLAT_KEYS: [u8; 6] = [1, 3, 5, 6, 8, 10]; // Db, Eb, F, Gb, Ab, Bb

/// Pick the sharp or flat spelling table for a tonic pitch class.
fn spelling_for(tonic: u8) -> &'static [&'static str] {
    if FLAT_KEYS.contains(&(tonic % 12)) {
        &FLAT_NAMES
    } else {
        &SHARP_NAMES
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Major,
    Minor,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Major => "Major",
            Mode::Minor => "Minor",
        }
    }

    pub fn other(self) -> Self {
        match self {
            Mode::Major => Mode::Minor,
            Mode::Minor => Mode::Major,
        }
    }

    fn scale_intervals(self) -> [u8; 7] {
        match self {
            Mode::Major => [0, 2, 4, 5, 7, 9, 11],
            Mode::Minor => [0, 2, 3, 5, 7, 8, 10],
        }
    }
}

/// A key, represented by its tonic pitch class (0 = C) and mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub tonic: u8,
    pub mode: Mode,
}

impl Key {
    pub fn major(tonic: u8) -> Self {
        Self {
            tonic: tonic % 12,
            mode: Mode::Major,
        }
    }

    pub fn minor(tonic: u8) -> Self {
        Self {
            tonic: tonic % 12,
            mode: Mode::Minor,
        }
    }

    pub fn random(mode: Mode) -> Self {
        let tonic = rand::random_range(0..12);
        match mode {
            Mode::Major => Self::major(tonic),
            Mode::Minor => Self::minor(tonic),
        }
    }

    /// Pick a random key in the same mode with a different tonic.
    pub fn random_other(previous: &Key) -> Self {
        loop {
            let key = Self::random(previous.mode);
            if key.tonic != previous.tonic {
                return key;
            }
        }
    }

    /// The tonic whose key signature (spelling) this key shares: the key
    /// itself for major, or its relative major for minor.
    fn spelling_tonic(&self) -> u8 {
        match self.mode {
            Mode::Major => self.tonic % 12,
            Mode::Minor => (self.tonic + 3) % 12,
        }
    }

    pub fn name(&self) -> String {
        spelling_for(self.spelling_tonic())[(self.tonic % 12) as usize].to_string()
    }

    /// Human-readable key name, e.g. `"Bb major"` or `"A minor"`.
    pub fn label(&self) -> String {
        format!(
            "{} {}",
            self.name(),
            match self.mode {
                Mode::Major => "major",
                Mode::Minor => "minor",
            }
        )
    }

    /// Spell a pitch class according to this key (flats or sharps).
    pub fn spell_pc(&self, pc: u8) -> &'static str {
        spelling_for(self.spelling_tonic())[(pc % 12) as usize]
    }

    /// Diatonic scale pitch classes (major or natural minor).
    pub fn scale_pcs(&self) -> [u8; 7] {
        let t = self.tonic % 12;
        self.mode.scale_intervals().map(|i| (t + i) % 12)
    }

    /// The seven scale degrees spelled for this key.
    pub fn scale_note_names(&self) -> Vec<&'static str> {
        self.scale_pcs()
            .iter()
            .map(|pc| self.spell_pc(*pc))
            .collect()
    }
}

/// Roman numeral + chord quality + suffix for each scale degree.
type Degree = (&'static str, [u8; 4], &'static str);

const MAJOR_DEGREES: [Degree; 7] = [
    ("I", [0, 4, 7, 11], "maj7"),    // major seventh
    ("ii", [0, 3, 7, 10], "m7"),     // minor seventh
    ("iii", [0, 3, 7, 10], "m7"),    // minor seventh
    ("IV", [0, 4, 7, 11], "maj7"),   // major seventh
    ("V", [0, 4, 7, 10], "7"),       // dominant seventh
    ("vi", [0, 3, 7, 10], "m7"),     // minor seventh
    ("viiø", [0, 3, 6, 10], "m7b5"), // half-diminished
];

/// Minor-key diatonic chords built on the natural minor scale, using the
/// harmonic-minor dominant (`V7`) and the half-diminished `iiø7`.
const MINOR_DEGREES: [Degree; 7] = [
    ("i", [0, 3, 7, 10], "m7"),     // minor seventh
    ("iiø", [0, 3, 6, 10], "m7b5"), // half-diminished
    ("III", [0, 4, 7, 11], "maj7"), // major seventh
    ("iv", [0, 3, 7, 10], "m7"),    // minor seventh
    ("V", [0, 4, 7, 10], "7"),      // harmonic-minor dominant seventh
    ("VI", [0, 4, 7, 11], "maj7"),  // major seventh
    ("VII", [0, 4, 7, 10], "7"),    // dominant seventh
];

fn degrees_for(mode: Mode) -> &'static [Degree; 7] {
    match mode {
        Mode::Major => &MAJOR_DEGREES,
        Mode::Minor => &MINOR_DEGREES,
    }
}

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
    let (roman, quality, suffix) = degrees_for(key.mode)[degree];
    let pcs: Vec<u8> = quality.iter().map(|i| (root + i) % 12).collect();
    let names = spelling_for(key.spelling_tonic());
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

pub const MAJOR_PROGRESSIONS: &[Progression] = &[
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
    Progression {
        name: "I – ii – IV – V",
        degrees: &[0, 1, 3, 4],
    },
    Progression {
        name: "I – vi – ii – V",
        degrees: &[0, 5, 1, 4],
    },
    Progression {
        name: "iii – vi – ii – V",
        degrees: &[2, 5, 1, 4],
    },
];

pub const MINOR_PROGRESSIONS: &[Progression] = &[
    Progression {
        name: "i – iv – V – i",
        degrees: &[0, 3, 4, 0],
    },
    Progression {
        name: "i – VI – III – VII",
        degrees: &[0, 5, 2, 6],
    },
    Progression {
        name: "i – VII – VI – VII",
        degrees: &[0, 6, 5, 6],
    },
    Progression {
        name: "i – iv – VII – III",
        degrees: &[0, 3, 6, 2],
    },
    Progression {
        name: "iiø – V – i",
        degrees: &[1, 4, 0],
    },
    Progression {
        name: "i – VI – iv – V",
        degrees: &[0, 5, 3, 4],
    },
    Progression {
        name: "i – III – VII – iv",
        degrees: &[0, 2, 6, 3],
    },
    Progression {
        name: "VI – VII – i",
        degrees: &[5, 6, 0],
    },
];

/// The built-in progressions for a mode.
pub fn progressions_for(mode: Mode) -> &'static [Progression] {
    match mode {
        Mode::Major => MAJOR_PROGRESSIONS,
        Mode::Minor => MINOR_PROGRESSIONS,
    }
}

/// A named scale or mode, expressed as semitone intervals from the root.
/// `parent_offset` is where the parent major key's tonic sits relative to the
/// root, which determines whether the scale is spelled with flats or sharps
/// (e.g. C Dorian belongs to the Bb major key signature).
#[derive(Debug, Clone, Copy)]
pub struct Scale {
    pub name: &'static str,
    pub intervals: [u8; 7],
    parent_offset: u8,
}

impl Scale {
    /// Whole/half/ augmented-step pattern, e.g. `"W–W–H–W–W–W–H"`.
    pub fn pattern(&self) -> String {
        let mut parts = Vec::with_capacity(7);
        for i in 0..7 {
            let next = if i < 6 {
                self.intervals[i + 1]
            } else {
                self.intervals[0] + 12
            };
            let delta = next - self.intervals[i];
            parts.push(match delta {
                1 => "H",
                2 => "W",
                3 => "A",
                _ => "?",
            });
        }
        parts.join("–")
    }
}

pub const SCALES: &[Scale] = &[
    Scale {
        name: "Major",
        intervals: [0, 2, 4, 5, 7, 9, 11],
        parent_offset: 0,
    },
    Scale {
        name: "Natural Minor",
        intervals: [0, 2, 3, 5, 7, 8, 10],
        parent_offset: 3,
    },
    Scale {
        name: "Dorian",
        intervals: [0, 2, 3, 5, 7, 9, 10],
        parent_offset: 10,
    },
    Scale {
        name: "Phrygian",
        intervals: [0, 1, 3, 5, 7, 8, 10],
        parent_offset: 8,
    },
    Scale {
        name: "Lydian",
        intervals: [0, 2, 4, 6, 7, 9, 11],
        parent_offset: 7,
    },
    Scale {
        name: "Mixolydian",
        intervals: [0, 2, 4, 5, 7, 9, 10],
        parent_offset: 5,
    },
    Scale {
        name: "Locrian",
        intervals: [0, 1, 3, 5, 6, 8, 10],
        parent_offset: 1,
    },
    Scale {
        name: "Harmonic Minor",
        intervals: [0, 2, 3, 5, 7, 8, 11],
        parent_offset: 3,
    },
    Scale {
        name: "Melodic Minor",
        intervals: [0, 2, 3, 5, 7, 9, 11],
        parent_offset: 3,
    },
];

/// Pitch classes of a scale for a given root.
pub fn scale_pcs(root: u8, scale: &Scale) -> [u8; 7] {
    scale.intervals.map(|i| (root % 12 + i) % 12)
}

fn scale_spelling_key(root: u8, scale: &Scale) -> u8 {
    (root % 12 + scale.parent_offset) % 12
}

/// Spell a pitch class using the scale's parent major key signature.
pub fn spell_scale_pc(root: u8, scale: &Scale, pc: u8) -> &'static str {
    spelling_for(scale_spelling_key(root, scale))[(pc % 12) as usize]
}

/// Spelled root name for a scale (e.g. `"Db"` rather than `"C#"`).
pub fn scale_root_name(root: u8, scale: &Scale) -> String {
    spell_scale_pc(root, scale, root).to_string()
}

/// Spelled note names for the seven degrees of a scale.
pub fn scale_note_names(root: u8, scale: &Scale) -> Vec<&'static str> {
    scale_pcs(root, scale)
        .iter()
        .map(|pc| spell_scale_pc(root, scale, *pc))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ii_v_i_in_b_flat_major() {
        // Bb major: tonic = 10. Scale: Bb C D Eb F G A.
        // ii = Cm7, V = F7, I = Bbmaj7.
        let key = Key::major(10);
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
        let key = Key::major(4);
        assert_eq!(key.name(), "E");
        let i = chord_in_key(&key, 0);
        assert_eq!(i.name, "Emaj7");
        assert_eq!(i.note_names, ["E", "G#", "B", "D#"]);
        let v = chord_in_key(&key, 4);
        assert_eq!(v.name, "B7");
    }

    #[test]
    fn flat_keys_spell_notes_with_flats() {
        let key = Key::major(10);
        assert_eq!(key.spell_pc(10), "Bb");
        assert_eq!(key.spell_pc(3), "Eb");
        assert_eq!(key.spell_pc(1), "Db");
    }

    #[test]
    fn a_minor_diatonic_chords() {
        // A minor: A B C D E F G, relative major is C (no accidentals).
        let key = Key::minor(9);
        assert_eq!(key.label(), "A minor");
        assert_eq!(key.scale_note_names(), ["A", "B", "C", "D", "E", "F", "G"]);
        let expected = [
            ("i", "Am7", ["A", "C", "E", "G"]),
            ("iiø", "Bm7b5", ["B", "D", "F", "A"]),
            ("III", "Cmaj7", ["C", "E", "G", "B"]),
            ("iv", "Dm7", ["D", "F", "A", "C"]),
            ("V", "E7", ["E", "G#", "B", "D"]),
            ("VI", "Fmaj7", ["F", "A", "C", "E"]),
            ("VII", "G7", ["G", "B", "D", "F"]),
        ];
        for (degree, (roman, name, notes)) in expected.iter().enumerate() {
            let chord = chord_in_key(&key, degree);
            assert_eq!(chord.roman, *roman);
            assert_eq!(chord.name, *name);
            assert_eq!(chord.note_names, notes);
        }
    }

    #[test]
    fn minor_keys_use_relative_major_spelling() {
        // D minor shares the key signature of F major -> Bb, not A#.
        let d_minor = Key::minor(2);
        assert_eq!(d_minor.spell_pc(10), "Bb");
        assert_eq!(
            d_minor.scale_note_names(),
            ["D", "E", "F", "G", "A", "Bb", "C"]
        );
        // Bb minor shares the key signature of Db major -> flats.
        let bb_minor = Key::minor(10);
        assert_eq!(
            bb_minor.scale_note_names(),
            ["Bb", "C", "Db", "Eb", "F", "Gb", "Ab"]
        );
        assert_eq!(chord_in_key(&bb_minor, 4).name, "F7");
        // E minor shares the key signature of G major -> F#, with D# in V7.
        let e_minor = Key::minor(4);
        assert_eq!(
            e_minor.scale_note_names(),
            ["E", "F#", "G", "A", "B", "C", "D"]
        );
        let v = chord_in_key(&e_minor, 4);
        assert_eq!(v.name, "B7");
        assert_eq!(v.note_names, ["B", "D#", "F#", "A"]);
    }

    #[test]
    fn random_other_avoids_previous_key_and_keeps_mode() {
        for _ in 0..100 {
            let key = Key::random_other(&Key::major(10));
            assert_ne!(key.tonic, 10);
            assert_eq!(key.mode, Mode::Major);
            let key = Key::random_other(&Key::minor(9));
            assert_ne!(key.tonic, 9);
            assert_eq!(key.mode, Mode::Minor);
        }
    }

    #[test]
    fn scale_spellings_follow_parent_major_key_signature() {
        let dorian = &SCALES[2];
        // C Dorian has two flats (from Bb major).
        assert_eq!(
            scale_note_names(0, dorian),
            ["C", "D", "Eb", "F", "G", "A", "Bb"]
        );
        // D Dorian is the C major scale starting on D (no accidentals).
        assert_eq!(
            scale_note_names(2, dorian),
            ["D", "E", "F", "G", "A", "B", "C"]
        );
        assert_eq!(scale_root_name(2, dorian), "D");

        // A harmonic minor needs the raised leading tone G#.
        let harmonic_minor = &SCALES[7];
        assert_eq!(
            scale_note_names(9, harmonic_minor),
            ["A", "B", "C", "D", "E", "F", "G#"]
        );
        // C harmonic minor has Eb/Ab from its key signature plus B natural.
        assert_eq!(
            scale_note_names(0, harmonic_minor),
            ["C", "D", "Eb", "F", "G", "Ab", "B"]
        );

        let lydian = &SCALES[4];
        assert_eq!(
            scale_note_names(5, lydian),
            ["F", "G", "A", "B", "C", "D", "E"]
        );
        let locrian = &SCALES[6];
        assert_eq!(
            scale_note_names(11, locrian),
            ["B", "C", "D", "E", "F", "G", "A"]
        );
        assert_eq!(
            scale_note_names(10, &SCALES[0]),
            ["Bb", "C", "D", "Eb", "F", "G", "A"]
        );
        assert_eq!(scale_root_name(1, &SCALES[0]), "Db");
    }

    #[test]
    fn scales_are_well_formed() {
        assert_eq!(SCALES.len(), 9);
        let names: Vec<_> = SCALES.iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "Major",
                "Natural Minor",
                "Dorian",
                "Phrygian",
                "Lydian",
                "Mixolydian",
                "Locrian",
                "Harmonic Minor",
                "Melodic Minor",
            ]
        );
        for scale in SCALES {
            assert_eq!(scale.intervals[0], 0);
            assert!(scale.intervals.windows(2).all(|w| w[0] < w[1]));
            assert!(*scale.intervals.last().unwrap() < 12);
            assert_eq!(scale.pattern().split('–').count(), 7);
            for root in 0..12u8 {
                let pcs = scale_pcs(root, scale);
                assert_eq!(pcs[0], root % 12);
                let unique: std::collections::BTreeSet<_> = pcs.iter().collect();
                assert_eq!(unique.len(), 7);
            }
        }
        assert_eq!(SCALES[0].pattern(), "W–W–H–W–W–W–H");
        assert_eq!(SCALES[1].pattern(), "W–H–W–W–H–W–W");
        assert_eq!(SCALES[7].pattern(), "W–H–W–W–H–A–H");
    }

    #[test]
    fn progressions_are_valid_for_their_mode() {
        for mode in [Mode::Major, Mode::Minor] {
            let progressions = progressions_for(mode);
            assert!(progressions.len() >= 8);
            for p in progressions {
                assert!(!p.degrees.is_empty());
                assert!(p.degrees.iter().all(|d| *d < 7));
            }
        }
    }
}
