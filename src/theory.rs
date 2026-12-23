//! Music theory primitives: keys, scales, diatonic chords, progressions.

pub const SHARP_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
pub const FLAT_NAMES: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
];

/// Tonic pitch classes whose major scale is spelled with flats.
const FLAT_KEYS: [u8; 5] = [1, 3, 5, 8, 10]; // Db, Eb, F, Ab, Bb (F# on the sharp side of the circle)

/// Pick the sharp or flat spelling table for a tonic pitch class.
fn spelling_for(tonic: u8) -> &'static [&'static str] {
    if FLAT_KEYS.contains(&(tonic % 12)) {
        &FLAT_NAMES
    } else {
        &SHARP_NAMES
    }
}

/// Render note/key accidentals as proper music glyphs (`♯`/`♭`) instead of
/// ASCII `#`/`b`. Only note-like tokens (an uppercase A–G followed by an
/// accidental and optional chord/scale suffix) are converted, so normal prose
/// and Markdown syntax remain untouched.
pub fn pretty_accidentals(text: &str) -> String {
    const SUFFIXES: &[&str] = &[
        "maj", "min", "dim", "aug", "sus", "add", "alt", "lyd", "dor", "phr", "mix", "loc", "m",
        "M", "ø", "°", "Δ",
    ];
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let is_note_letter = matches!(c, 'A'..='G') && (i == 0 || !chars[i - 1].is_alphanumeric());
        let mut consumed = 0usize;
        let mut converted: Option<&'static str> = None;
        let mut accidental_len = 0usize;
        if is_note_letter && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next == '#' {
                if chars.get(i + 2) == Some(&'#') {
                    converted = Some("♯♯");
                    accidental_len = 2;
                } else {
                    converted = Some("♯");
                    accidental_len = 1;
                }
            } else if next == 'b' {
                if chars.get(i + 2) == Some(&'b') {
                    converted = Some("♭♭");
                    accidental_len = 2;
                } else {
                    converted = Some("♭");
                    accidental_len = 1;
                }
            }
        }
        if let Some(glyph) = converted {
            let after = i + 1 + accidental_len;
            let suffix_ok = match chars.get(after) {
                None => true,
                Some(next) if !next.is_alphabetic() => true,
                Some(_) => {
                    let rest: String = chars[after..].iter().take(6).collect();
                    SUFFIXES.iter().any(|suffix| rest.starts_with(suffix))
                }
            };
            if suffix_ok {
                out.push(c);
                out.push_str(glyph);
                consumed = 1 + accidental_len;
            }
        }
        if consumed > 0 {
            i += consumed;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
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

/// Circle-of-fifths order of the 12 roots, clockwise from C.
pub const CIRCLE_OF_FIFTHS: [u8; 12] = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5];

/// Diatonic letter names in order (C = 0 ... B = 6) and their natural pitch classes.
const LETTER_NAMES: [&str; 7] = ["C", "D", "E", "F", "G", "A", "B"];
const LETTER_PCS: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];

/// Diatonic letter index of a note name (ignoring accidentals).
pub(crate) fn note_letter(name: &str) -> Option<u8> {
    match name.chars().next()? {
        'C' => Some(0),
        'D' => Some(1),
        'E' => Some(2),
        'F' => Some(3),
        'G' => Some(4),
        'A' => Some(5),
        'B' => Some(6),
        _ => None,
    }
}

/// Spell a pitch class on a specific diatonic letter, adding `#`, `##`, `b`,
/// or `bb` as needed (e.g. `spell_letter(B, 0)` -> `"B#"`, `spell_letter(E, 3)` -> `"Eb"`).
pub(crate) fn spell_letter(letter: u8, pc: u8) -> String {
    let idx = (letter % 7) as usize;
    let name = LETTER_NAMES[idx];
    let natural = LETTER_PCS[idx];
    let diff = (pc % 12 + 12 - natural) % 12;
    match diff {
        0 => name.to_string(),
        1 => format!("{name}#"),
        2 => format!("{name}##"),
        10 => format!("{name}bb"),
        11 => format!("{name}b"),
        _ => format!("{name}#"),
    }
}

/// Spell a heptatonic scale degree-by-degree from a root name and intervals.
fn spell_scale(root_name: &str, root_pc: u8, intervals: &[u8]) -> Vec<String> {
    let start_letter = note_letter(root_name).unwrap_or(0);
    intervals
        .iter()
        .enumerate()
        .map(|(i, interval)| {
            let pc = (root_pc % 12 + *interval) % 12;
            let letter = (start_letter + i as u8) % 7;
            spell_letter(letter, pc)
        })
        .collect()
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

    /// The seven scale degrees spelled diatonically for this key.
    #[allow(dead_code)] // kept as public theory API; exercised by unit tests
    pub fn scale_note_names(&self) -> Vec<String> {
        let root_name = self.name();
        spell_scale(&root_name, self.tonic % 12, &self.mode.scale_intervals())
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

/// Scale-degree intervals for the major scale.
const MAJOR_INTERVALS: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];

/// Parse a spelled tonic name (e.g. `"Bb"`, `"F#"`) into its letter index,
/// pitch class and accidental alteration, accepting at most double accidentals.
fn parse_spelled_tonic(name: &str) -> Option<(u8, u8, i8)> {
    let trimmed = name.trim();
    let mut chars = trimmed.chars();
    let letter = match chars.next()? {
        'C' | 'c' => 0,
        'D' | 'd' => 1,
        'E' | 'e' => 2,
        'F' | 'f' => 3,
        'G' | 'g' => 4,
        'A' | 'a' => 5,
        'B' | 'b' => 6,
        _ => return None,
    };
    let natural = LETTER_PCS[letter as usize] as i32;
    let mut alteration = 0i32;
    for c in chars {
        match c {
            '#' => alteration += 1,
            'b' => alteration -= 1,
            _ => return None,
        }
    }
    if alteration.abs() > 2 {
        return None;
    }
    let pc = (natural + alteration).rem_euclid(12) as u8;
    Some((letter as u8, pc, alteration as i8))
}

/// Key-signature count for a major tonic name, preserving flat/sharp spelling
/// (so `Gb` is six flats while `F#` is six sharps).
fn major_key_fifths_by_name(name: &str) -> Option<i8> {
    match name {
        "Cb" => Some(-7),
        "Gb" => Some(-6),
        "Db" => Some(-5),
        "Ab" => Some(-4),
        "Eb" => Some(-3),
        "Bb" => Some(-2),
        "F" => Some(-1),
        "C" => Some(0),
        "G" => Some(1),
        "D" => Some(2),
        "A" => Some(3),
        "E" => Some(4),
        "B" => Some(5),
        "F#" => Some(6),
        "C#" => Some(7),
        _ => None,
    }
}

/// Key-signature count for a spelled tonic and mode (`major` or `minor`),
/// e.g. `("Bb", "major") -> -2` and `("G#", "minor") -> 5`. Preserves harmonic
/// spelling (`Gb` vs `F#`) rather than collapsing enharmonic tonics.
pub fn key_signature_fifths_for_name(tonic: &str, mode: &str) -> Option<i8> {
    let (letter, mut pc, _) = parse_spelled_tonic(tonic)?;
    let is_minor = match mode.trim().to_ascii_lowercase().as_str() {
        "major" | "maj" => false,
        "minor" | "min" | "m" => true,
        _ => return None,
    };
    let mut major_letter = letter;
    if is_minor {
        // Relative major sits a minor third above the tonic (and a third up
        // letter-wise); spell it from the tonic's letter so direction is kept.
        major_letter = (letter + 2) % 7;
        pc = (pc + 3) % 12;
    }
    let major_name = spell_letter(major_letter, pc);
    Some(
        major_key_fifths_by_name(&major_name)
            .unwrap_or_else(|| signature_fifths_for_major_tonic(pc)),
    )
}

/// Which seven letters are altered by a key signature (`fifths > 0` sharps,
/// `fifths < 0` flats), expressed as alteration per C..B letter index.
pub fn key_signature_alterations(fifths: i8) -> [i8; 7] {
    let mut alterations = [0i8; 7];
    let count = fifths.clamp(-7, 7).unsigned_abs() as usize;
    if fifths > 0 {
        const SHARP_ORDER: [usize; 7] = [3, 0, 4, 1, 5, 2, 6]; // F C G D A E B
        for &letter in SHARP_ORDER.iter().take(count) {
            alterations[letter] = 1;
        }
    } else if fifths < 0 {
        const FLAT_ORDER: [usize; 7] = [6, 2, 5, 1, 4, 0, 3]; // B E A D G C F
        for &letter in FLAT_ORDER.iter().take(count) {
            alterations[letter] = -1;
        }
    }
    alterations
}

/// Spelled notes of the major scale for an explicit tonic name (e.g. `"Gb"`),
/// preserving useful double accidentals for far keys.
pub fn major_scale_from_name(tonic: &str) -> Option<Vec<String>> {
    let (letter, pc, alteration) = parse_spelled_tonic(tonic)?;
    let spelled_tonic = {
        let mut name = String::new();
        name.push(LETTER_NAMES[letter as usize].chars().next().unwrap());
        for _ in 0..alteration.abs() {
            name.push(if alteration > 0 { '#' } else { 'b' });
        }
        name
    };
    Some(
        MAJOR_INTERVALS
            .iter()
            .enumerate()
            .map(|(i, interval)| {
                if i == 0 {
                    spelled_tonic.clone()
                } else {
                    let degree_pc = (pc + *interval) % 12;
                    let degree_letter = (letter + i as u8) % 7;
                    spell_letter(degree_letter, degree_pc)
                }
            })
            .collect(),
    )
}

/// Key-signature count for a major tonic (`-7..=7`, negative = flats).
pub fn signature_fifths_for_major_tonic(tonic: u8) -> i8 {
    const TABLE: [i8; 12] = [0, -5, 2, -3, 4, -1, 6, 1, -4, 3, -2, 5];
    TABLE[(tonic % 12) as usize]
}

/// Key-signature count for a key (minor shares its relative major).
pub fn key_signature_fifths(key: Key) -> i8 {
    match key.mode {
        Mode::Major => signature_fifths_for_major_tonic(key.tonic),
        Mode::Minor => signature_fifths_for_major_tonic((key.tonic + 3) % 12),
    }
}

/// Key-signature count for a scale, using its parent-major spelling key.
pub fn scale_signature_fifths(root: u8, scale: &Scale) -> i8 {
    signature_fifths_for_major_tonic((root % 12 + scale.parent_offset) % 12)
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

/// Build the diatonic chord for a scale degree (0-based) in a key, spelling
/// every chord tone on its own diatonic letter (e.g. `Bb D F A`, `C Eb G Bb`).
pub fn chord_in_key(key: &Key, degree: usize) -> Chord {
    let scale = key.scale_pcs();
    let root_pc = scale[degree];
    let (roman, quality, suffix) = degrees_for(key.mode)[degree];
    let pcs: Vec<u8> = quality.iter().map(|i| (root_pc + i) % 12).collect();
    let key_letter = note_letter(&key.name()).unwrap_or(0);
    let root_letter = (key_letter + degree as u8) % 7;
    let root_name = spell_letter(root_letter, root_pc);
    let note_names = pcs
        .iter()
        .enumerate()
        .map(|(i, pc)| spell_letter((root_letter + i as u8 * 2) % 7, *pc))
        .collect();
    Chord {
        roman: roman.to_string(),
        name: format!("{root_name}{suffix}"),
        note_names,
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
        name: "i – iiø – V – i",
        degrees: &[0, 1, 4, 0],
    },
    Progression {
        name: "i – VI – iiø – V",
        degrees: &[0, 5, 1, 4],
    },
    Progression {
        name: "III – VI – iiø – V",
        degrees: &[2, 5, 1, 4],
    },
    Progression {
        name: "iiø – V – i",
        degrees: &[1, 4, 0],
    },
    Progression {
        name: "iiø – V – i – VI",
        degrees: &[1, 4, 0, 5],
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

/// Spelled root name for a scale (e.g. `"Db"` rather than `"C#"`).
pub fn scale_root_name(root: u8, scale: &Scale) -> String {
    spelling_for(scale_spelling_key(root, scale))[(root % 12) as usize].to_string()
}

/// Spelled note names for the seven degrees of a scale, one per diatonic letter
/// (e.g. C Dorian -> C D Eb F G A Bb, G# harmonic minor -> G# A# B C# D# E F##).
pub fn scale_note_names(root: u8, scale: &Scale) -> Vec<String> {
    let root_name = scale_root_name(root, scale);
    spell_scale(&root_name, root % 12, &scale.intervals)
}

/// Spell any pitch class in the context of a scale: scale tones use their proper
/// degree spelling; other pitch classes fall back to the parent key signature.
pub fn spell_scale_pc(root: u8, scale: &Scale, pc: u8) -> String {
    let pc = pc % 12;
    if let Some(i) = scale_pcs(root, scale).iter().position(|p| *p == pc) {
        return scale_note_names(root, scale)[i].clone();
    }
    spelling_for(scale_spelling_key(root, scale))[pc as usize].to_string()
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
    fn circle_of_fifths_roots_are_consistent() {
        let names: Vec<String> = CIRCLE_OF_FIFTHS
            .iter()
            .map(|pc| Key::major(*pc).name())
            .collect();
        assert_eq!(
            names,
            ["C", "G", "D", "A", "E", "B", "F#", "Db", "Ab", "Eb", "Bb", "F"]
        );
        for i in 0..12 {
            assert_eq!(
                (CIRCLE_OF_FIFTHS[i] + 7) % 12,
                CIRCLE_OF_FIFTHS[(i + 1) % 12]
            );
        }
    }

    #[test]
    fn progressions_are_valid_for_their_mode() {
        for mode in [Mode::Major, Mode::Minor] {
            let progressions = progressions_for(mode);
            assert_eq!(progressions.len(), if mode == Mode::Major { 8 } else { 12 });
            for p in progressions {
                assert!(!p.degrees.is_empty());
                assert!(p.degrees.iter().all(|d| *d < 7));
            }
        }
        // The minor library has several iiø–V variants, not just one.
        let minor_ii_v = progressions_for(Mode::Minor)
            .iter()
            .filter(|p| p.degrees.windows(2).any(|w| w == [1, 4]))
            .count();
        assert!(minor_ii_v >= 4);
    }

    #[test]
    fn pretty_accidentals_renders_music_glyphs_without_mangling_prose() {
        assert_eq!(
            pretty_accidentals("Bb major · F# harmonic minor"),
            "B♭ major · F♯ harmonic minor"
        );
        assert_eq!(
            pretty_accidentals("Cmaj7 → F#m7b5 → Bbmaj7"),
            "Cmaj7 → F♯m7b5 → B♭maj7"
        );
        assert_eq!(
            pretty_accidentals("Eb/G and Ebb and F##"),
            "E♭/G and E♭♭ and F♯♯"
        );
        assert_eq!(
            pretty_accidentals("Absolute basics, a bad habit, # heading"),
            "Absolute basics, a bad habit, # heading"
        );
        assert_eq!(pretty_accidentals("Already B♭ and F♯"), "Already B♭ and F♯");
    }

    #[test]
    fn key_signatures_follow_relative_major_and_scale_parents() {
        assert_eq!(key_signature_fifths(Key::major(0)), 0);
        assert_eq!(key_signature_fifths(Key::major(10)), -2); // Bb major
        assert_eq!(key_signature_fifths(Key::major(6)), 6); // F# major
        assert_eq!(key_signature_fifths(Key::minor(9)), 0); // A minor
        assert_eq!(key_signature_fifths(Key::minor(2)), -1); // D minor
        assert_eq!(key_signature_fifths(Key::minor(8)), 5); // G# minor
        let dorian = SCALES.iter().find(|s| s.name == "Dorian").unwrap();
        let harmonic = SCALES.iter().find(|s| s.name == "Harmonic Minor").unwrap();
        assert_eq!(scale_signature_fifths(2, dorian), 0); // D Dorian -> C major
        assert_eq!(scale_signature_fifths(8, harmonic), 5); // G# harmonic minor -> B major
    }

    #[test]
    fn named_key_signatures_keep_enharmonic_spelling_and_alterations() {
        assert_eq!(key_signature_fifths_for_name("Bb", "major"), Some(-2));
        assert_eq!(key_signature_fifths_for_name("Gb", "major"), Some(-6));
        assert_eq!(key_signature_fifths_for_name("F#", "major"), Some(6));
        assert_eq!(key_signature_fifths_for_name("Ab", "minor"), Some(-7));
        assert_eq!(key_signature_fifths_for_name("G#", "minor"), Some(5));
        assert_eq!(key_signature_fifths_for_name("D", "minor"), Some(-1));
        assert_eq!(key_signature_fifths_for_name("H", "major"), None);
        assert_eq!(key_signature_alterations(-2), [0, 0, -1, 0, 0, 0, -1]);
        assert_eq!(key_signature_alterations(2), [1, 0, 0, 1, 0, 0, 0]);
        assert_eq!(
            major_scale_from_name("Gb").unwrap(),
            ["Gb", "Ab", "Bb", "Cb", "Db", "Eb", "F"]
        );
    }
}
