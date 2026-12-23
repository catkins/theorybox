#![allow(dead_code)]
//! Shared deterministic music-theory helpers for the Teacher mode.
//!
//! Everything here delegates to the existing theory engine (`crate::theory`,
//! `crate::chord_builder`, `crate::intervals`) so lessons, agent tools and
//! exercises never invent their own note spelling or chord/scale definitions.

use crate::chord_builder::QUALITIES;
use crate::intervals::INTERVALS;
use crate::theory::{self, Key, Scale, FLAT_NAMES, SCALES, SHARP_NAMES};

/// Parse a note name without an octave (e.g. `C`, `F#`, `Bb`, `Ebb`).
pub fn note_pc(name: &str) -> Option<u8> {
    let mut chars = name.trim().chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let mut pc = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    for c in chars {
        match c {
            '#' => pc = (pc + 1) % 12,
            'b' => pc = (pc + 11) % 12,
            _ => return None,
        }
    }
    let accidental_count = name
        .trim()
        .chars()
        .skip(1)
        .filter(|c| *c == '#' || *c == 'b')
        .count();
    if accidental_count > 2 || name.trim().len() != 1 + accidental_count {
        return None;
    }
    Some(pc)
}

/// Parse a note with an octave (`C4`, `Bb3`, `F#5`) into a MIDI note number.
pub fn note_midi(name: &str) -> Option<u8> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let split = name
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_ascii_digit())
        .map(|(i, _)| i)?;
    let (pitch, octave) = name.split_at(split);
    let octave: i32 = octave.parse().ok()?;
    let pc = note_pc(pitch)? as i32;
    let midi = (octave + 1) * 12 + pc;
    if (0..=127).contains(&midi) {
        Some(midi as u8)
    } else {
        None
    }
}

/// Whether a bare note name (no octave) is valid.
pub fn is_note_name(name: &str) -> bool {
    note_pc(name).is_some()
}

/// Parse a tonic from either sharp or flat spelling (`F#` or `Gb`, `Bb` or `A#`).
pub fn tonic_pc(name: &str) -> Option<u8> {
    let lower = name.trim().to_ascii_lowercase();
    for (pc, sharp) in SHARP_NAMES.iter().enumerate() {
        if sharp.to_ascii_lowercase() == lower {
            return Some(pc as u8);
        }
    }
    for (pc, flat) in FLAT_NAMES.iter().enumerate() {
        if flat.to_ascii_lowercase() == lower {
            return Some(pc as u8);
        }
    }
    None
}

/// Canonical tonic spelling for a pitch class (matching `Key::major(pc).name()`).
pub fn tonic_name(pc: u8) -> String {
    Key::major(pc % 12).name()
}

/// Key from a root name and a mode string (`major` / `minor`).
pub fn key_from_parts(root: &str, mode: &str) -> Option<Key> {
    let tonic = tonic_pc(root)?;
    match mode.trim().to_ascii_lowercase().as_str() {
        "major" | "maj" => Some(Key::major(tonic)),
        "minor" | "min" | "m" => Some(Key::minor(tonic)),
        _ => None,
    }
}

/// Find a chord quality by suffix, display name or friendly alias.
pub fn quality_index(name: &str) -> Option<usize> {
    let lower = name.trim().to_ascii_lowercase();
    let compact: String = lower
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .collect();
    let alias = match compact.as_str() {
        "maj" | "major" | "majortriad" | "" => Some("Major triad"),
        "min" | "minor" | "minortriad" | "m" => Some("Minor triad"),
        "dim" | "diminished" | "diminishedtriad" => Some("Diminished triad"),
        "aug" | "augmented" | "augmentedtriad" => Some("Augmented triad"),
        "maj7" | "major7" | "major7th" | "majorseventh" | "majortriad7" => Some("Major 7th"),
        "m7" | "min7" | "minor7" | "minor7th" | "minorseventh" => Some("Minor 7th"),
        "7" | "dom7" | "dominant7" | "dominant7th" | "dominantseventh" => Some("Dominant 7th"),
        "m7b5" | "ø7" | "ø" | "halfdiminished" | "halfdiminished7" | "halfdiminished7th" => {
            Some("Half-diminished 7th")
        }
        "dim7" | "diminished7" | "diminished7th" => Some("Diminished 7th"),
        _ => None,
    };
    if let Some(display) = alias {
        if let Some(i) = QUALITIES.iter().position(|q| q.name == display) {
            return Some(i);
        }
    }
    QUALITIES
        .iter()
        .position(|q| q.suffix.eq_ignore_ascii_case(&lower) || q.name.eq_ignore_ascii_case(&lower))
}

/// Suffix-friendly label for a quality, e.g. `m7`, `maj7`, `7`.
pub fn quality_label(index: usize) -> &'static str {
    QUALITIES
        .get(index)
        .map(|q| {
            if q.suffix.is_empty() {
                "major"
            } else {
                q.suffix
            }
        })
        .unwrap_or("major")
}

/// Find a scale by display name or common alias.
pub fn scale_index(name: &str) -> Option<usize> {
    let lower = name.trim().to_ascii_lowercase();
    let compact: String = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    let alias = match compact.as_str() {
        "major" | "ionian" => Some("Major"),
        "naturalminor" | "natural minor" | "minor" | "aeolian" => Some("Natural Minor"),
        "dorian" => Some("Dorian"),
        "phrygian" => Some("Phrygian"),
        "lydian" => Some("Lydian"),
        "mixolydian" => Some("Mixolydian"),
        "locrian" => Some("Locrian"),
        "harmonicminor" | "harmonic minor" => Some("Harmonic Minor"),
        "melodicminor" | "melodic minor" => Some("Melodic Minor"),
        _ => None,
    };
    if let Some(display) = alias {
        return SCALES.iter().position(|s| s.name == display);
    }
    SCALES
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(name.trim()))
}

pub fn scale(index: usize) -> Option<&'static Scale> {
    SCALES.get(index)
}

/// Find an interval by display name, abbreviation or semitone count.
pub fn interval_index(name: &str) -> Option<usize> {
    let lower = name.trim().to_ascii_lowercase();
    let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    if let Ok(semitones) = compact.parse::<u8>() {
        return INTERVALS.iter().position(|(_, semis)| *semis == semitones);
    }
    let alias = match compact.as_str() {
        "m2" | "min2" | "minor2nd" | "minorsecond" => Some("Minor 2nd"),
        "m3" | "min3" | "minor3rd" | "minorthird" => Some("Minor 3rd"),
        "p4" | "perf4" | "perfect4th" | "perfectfourth" => Some("Perfect 4th"),
        "tt" | "tritone" | "aug4" | "dim5" => Some("Tritone"),
        "p5" | "perf5" | "perfect5th" | "perfectfifth" => Some("Perfect 5th"),
        "m6" | "min6" | "minor6th" | "minorsixth" => Some("Minor 6th"),
        "m7" | "min7" | "minor7th" | "minorseventh" => Some("Minor 7th"),
        "p8" | "oct" | "octave" | "perfectoctave" | "perfect8ve" => Some("Perfect octave"),
        "M2" => None, // handled below with case sensitivity
        _ => None,
    };
    // Case-sensitive abbreviations distinguish M3/M2/M6/M7 from m3/m2/m6/m7.
    let exact_alias = match name.trim() {
        "M2" => Some("Major 2nd"),
        "M3" => Some("Major 3rd"),
        "M6" => Some("Major 6th"),
        "M7" => Some("Major 7th"),
        "P4" => Some("Perfect 4th"),
        "P5" => Some("Perfect 5th"),
        "P8" => Some("Perfect octave"),
        _ => None,
    };
    if let Some(display) = exact_alias.or(alias) {
        if let Some(i) = INTERVALS.iter().position(|(n, _)| *n == display) {
            return Some(i);
        }
    }
    INTERVALS
        .iter()
        .position(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
}

/// Interval display name and semitone span.
pub fn interval(index: usize) -> Option<(&'static str, u8)> {
    INTERVALS.get(index).copied()
}

/// Key-signature count for a spelled key (`"Bb"` major, `"G#"` minor, ...).
/// Preserves enharmonic spelling so `Gb` is six flats and `F#` six sharps.
pub fn key_signature_fifths(key: &str, mode: &str) -> Option<i8> {
    theory::key_signature_fifths_for_name(key, mode)
}

/// Strip a trailing octave from a pitched note name (`"Bb4"` -> `"Bb"`).
pub fn pitch_name_from_pitched(note: &str) -> &str {
    note.trim().trim_end_matches(|c: char| c.is_ascii_digit())
}

fn key_candidates() -> [(&'static str, i8); 15] {
    [
        ("Cb", -7),
        ("Gb", -6),
        ("Db", -5),
        ("Ab", -4),
        ("Eb", -3),
        ("Bb", -2),
        ("F", -1),
        ("C", 0),
        ("G", 1),
        ("D", 2),
        ("A", 3),
        ("E", 4),
        ("B", 5),
        ("F#", 6),
        ("C#", 7),
    ]
}

/// Deterministic fallback for a melody that omitted an explicit `key`: pick
/// the major key signature whose scale matches the notes' spellings best.
pub fn infer_major_fifths_for_notes(notes: &[String]) -> i8 {
    if notes.is_empty() {
        return 0;
    }
    let parsed: Vec<(String, Option<u8>)> = notes
        .iter()
        .map(|note| {
            let name = pitch_name_from_pitched(note).to_string();
            let pc = note_pc(&name).or_else(|| note_midi(note).map(|midi| midi % 12));
            (name, pc)
        })
        .collect();
    let first_pc = parsed.first().and_then(|(_, pc)| *pc);
    let last_pc = parsed.last().and_then(|(_, pc)| *pc);
    let mut best = (f32::NEG_INFINITY, 0i8);
    for (tonic, fifths) in key_candidates() {
        let Some(scale) = theory::major_scale_from_name(tonic) else {
            continue;
        };
        let scale_pcs: Vec<u8> = scale.iter().filter_map(|name| note_pc(name)).collect();
        let tonic_pc = note_pc(tonic).unwrap_or(0);
        let mut score = 0.0f32;
        for (name, pc) in &parsed {
            if scale.iter().any(|degree| degree == name) {
                score += 2.0;
            } else if pc.map(|pc| scale_pcs.contains(&pc)).unwrap_or(false) {
                score += 0.25;
            } else {
                score -= 1.5;
            }
        }
        if first_pc == Some(tonic_pc) {
            score += 0.6;
        }
        if last_pc == Some(tonic_pc) {
            score += 0.6;
        }
        let tie = |f: i8| -((f.abs() as f32) * 0.01);
        if score + tie(fifths) > best.0 {
            best = (score + tie(fifths), fifths);
        }
    }
    best.1
}

/// Deterministic fallback for a chord staff that omitted an explicit `key`:
/// score major/minor keys by how well their diatonic chords fit the supplies
/// chords, preferring the first chord as tonic, then smaller key signatures.
/// `chords` holds `(root_name, quality_index)`.
pub fn infer_fifths_for_chords(chords: &[(String, usize)]) -> i8 {
    if chords.is_empty() {
        return 0;
    }
    let first_root_pc = chords
        .first()
        .and_then(|(root, _)| tonic_pc(root).or_else(|| note_pc(root)));
    let infos: Vec<(u8, Vec<u8>)> = chords
        .iter()
        .map(|(root, q)| {
            let root_pc = tonic_pc(root).or_else(|| note_pc(root)).unwrap_or(0);
            let pcs = chord_info(root, *q)
                .map(|(pcs, _, _)| pcs)
                .unwrap_or_default();
            (root_pc, pcs)
        })
        .collect();
    let mut best = (f32::NEG_INFINITY, 0i8);
    let mut candidates: Vec<(Key, bool)> = Vec::new();
    for pc in 0..12u8 {
        candidates.push((Key::major(pc), true));
        candidates.push((Key::minor(pc), false));
    }
    for (key, is_major) in candidates {
        let scale_pcs = key.scale_pcs();
        let mut score = 0.0f32;
        for (root_pc, pcs) in &infos {
            if let Some(degree) = scale_pcs.iter().position(|pc| pc == root_pc) {
                let expected = theory::chord_in_key(&key, degree);
                let expected_set: std::collections::BTreeSet<u8> =
                    expected.pcs.iter().copied().collect();
                let input_set: std::collections::BTreeSet<u8> = pcs.iter().copied().collect();
                if expected_set == input_set {
                    score += 3.0;
                } else if pcs.iter().all(|pc| scale_pcs.contains(pc)) {
                    score += 1.5;
                } else {
                    score += 0.2;
                }
            } else {
                score -= 2.0;
            }
        }
        if let Some(first_pc) = first_root_pc {
            if first_pc == key.tonic {
                score += 1.0;
            }
            if is_major {
                score += 0.05;
            }
        }
        let fifths = theory::key_signature_fifths(key);
        let adjusted = score - (fifths.abs() as f32) * 0.01;
        if adjusted > best.0 {
            best = (adjusted, fifths);
        }
    }
    let mut fifths = best.1;
    // Canonical `Key` only stores pitch classes; recover flat/sharp direction
    // when the caller's chord names are consistently spelled one way.
    let has_flat = chords.iter().any(|(root, _)| root.contains('b'));
    let has_sharp = chords.iter().any(|(root, _)| root.contains('#'));
    if has_flat && !has_sharp && fifths > 0 {
        fifths = -fifths;
    } else if has_sharp && !has_flat && fifths < 0 {
        fifths = -fifths;
    }
    fifths
}

/// Note spelling for a pitch class in a key (e.g. `Eb` in Bb major).
pub fn spell_in_key(key: Key, pc: u8) -> String {
    key.spell_pc(pc).to_string()
}

/// Spell a pitch class with a generic sharp/flat choice.
pub fn spell_pc(pc: u8, prefer_flats: bool) -> String {
    if prefer_flats {
        FLAT_NAMES[(pc % 12) as usize].to_string()
    } else {
        SHARP_NAMES[(pc % 12) as usize].to_string()
    }
}

/// Whether a key uses flats, so generated feedback matches the key spelling.
pub fn key_prefers_flats(key: Key) -> bool {
    key.spell_pc(1) == "Db"
}

/// Root note letter index and root display name for a tonic + spelling.
fn root_letter_and_name(root: &str) -> Option<(u8, String)> {
    let trimmed = root.trim();
    let letter = match trimmed.chars().next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 1,
        'E' => 2,
        'F' => 3,
        'G' => 4,
        'A' => 5,
        'B' => 6,
        _ => return None,
    };
    // Keep the caller's spelling (so Db stays Db, not C#).
    let pc = note_pc(trimmed)?;
    let canonical = tonic_name(pc);
    // If the supplied spelling differs from the app's canonical key spelling,
    // still preserve a valid single-accidental spelling for diagrams.
    let name = if is_note_name(trimmed) {
        let mut chars = trimmed.chars();
        let first = chars.next()?.to_ascii_uppercase();
        let rest: String = chars.collect();
        format!("{first}{rest}")
    } else {
        canonical
    };
    Some((letter, name))
}

/// Chord tones (pitch classes, spelled note names, root/suffix name) from a
/// root note name and quality index. Uses diatonic third spelling.
pub fn chord_info(root: &str, quality_index: usize) -> Option<(Vec<u8>, Vec<String>, String)> {
    let quality = QUALITIES.get(quality_index)?;
    let root_pc = tonic_pc(root).or_else(|| note_pc(root))?;
    let (root_letter, root_name) = root_letter_and_name(root)?;
    let pcs: Vec<u8> = quality
        .intervals
        .iter()
        .map(|i| (root_pc + *i) % 12)
        .collect();
    let note_names = pcs
        .iter()
        .enumerate()
        .map(|(i, pc)| theory::spell_letter((root_letter + i as u8 * 2) % 7, *pc))
        .collect::<Vec<_>>();
    let name = format!("{root_name}{}", quality.suffix);
    Some((pcs, note_names, name))
}

/// Short interval formula labels for chord diagrams, e.g. `1, ♭3, 5, ♭7`.
pub fn chord_formula(quality_index: usize) -> Vec<&'static str> {
    const LABELS: [&str; 13] = [
        "1", "♭2", "2", "♭3", "3", "4", "♭5", "5", "♯5", "6", "♭7", "7", "8",
    ];
    QUALITIES
        .get(quality_index)
        .map(|q| {
            q.intervals
                .iter()
                .map(|i| LABELS[(*i as usize).min(12)])
                .collect()
        })
        .unwrap_or_default()
}

/// Scale root name, notes and degrees.
pub fn scale_info(root: &str, scale_index: usize) -> Option<(String, Vec<String>)> {
    let scale = SCALES.get(scale_index)?;
    let root_pc = tonic_pc(root).or_else(|| note_pc(root))?;
    let root_name = theory::scale_root_name(root_pc, scale);
    let names = theory::scale_note_names(root_pc, scale);
    Some((root_name, names))
}

/// Find a built-in progression by name or index in a mode.
pub fn progression_index(
    mode: theory::Mode,
    name_or_index: &str,
    index_hint: Option<usize>,
) -> Option<usize> {
    let list = theory::progressions_for(mode);
    if let Some(index) = index_hint {
        if index < list.len() {
            return Some(index);
        }
        return None;
    }
    let value = name_or_index.trim();
    if let Ok(index) = value.parse::<usize>() {
        if index < list.len() {
            return Some(index);
        }
    }
    let normalize = |s: &str| {
        s.to_ascii_lowercase()
            .replace('–', "-")
            .replace('—', "-")
            .replace(' ', "")
            .replace('·', "-")
    };
    let wanted = normalize(value);
    list.iter().position(|p| {
        let candidate = normalize(p.name);
        candidate == wanted || candidate.replace('-', "") == wanted.replace('-', "")
    })
}

/// Build a Playback command's MIDI blocks from string notes/chords.
pub fn parse_note_blocks(notes: &[String], chords: &[Vec<String>]) -> Result<Vec<Vec<u8>>, String> {
    let mut blocks = Vec::new();
    if !chords.is_empty() {
        for chord in chords {
            let mut block = Vec::new();
            for note in chord {
                block
                    .push(note_midi(note).ok_or_else(|| format!("invalid pitched note '{note}'"))?);
            }
            if block.is_empty() {
                return Err("chord blocks must contain at least one note".into());
            }
            blocks.push(block);
        }
    } else {
        for note in notes {
            let midi = note_midi(note).ok_or_else(|| format!("invalid pitched note '{note}'"))?;
            blocks.push(vec![midi]);
        }
    }
    Ok(blocks)
}

/// Resolve a note token used in `Piano.highlightedNotes`: pitch class names are
/// returned as pitch classes; an optional octave is accepted and reduced.
pub fn highlighted_pcs(notes: &[String]) -> Result<Vec<u8>, String> {
    notes
        .iter()
        .map(|n| {
            note_pc(n)
                .or_else(|| note_midi(n).map(|m| m % 12))
                .ok_or_else(|| format!("invalid highlighted note '{n}'"))
        })
        .collect()
}

/// Name of a pitch class for display in a particular key.
pub fn pc_name_for_key(key: Key, pc: u8) -> String {
    key.spell_pc(pc % 12).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_note_names_and_midi() {
        assert_eq!(note_pc("C"), Some(0));
        assert_eq!(note_pc("F#"), Some(6));
        assert_eq!(note_pc("Bb"), Some(10));
        assert_eq!(note_pc("Ebb"), Some(2));
        assert_eq!(note_pc("H"), None);
        assert_eq!(note_pc("C###"), None);
        assert_eq!(note_midi("C4"), Some(60));
        assert_eq!(note_midi("A4"), Some(69));
        assert_eq!(note_midi("C#5"), Some(73));
        assert_eq!(note_midi("Bb3"), Some(58));
    }

    #[test]
    fn quality_scale_and_interval_lookup() {
        assert_eq!(quality_index("minor7").map(quality_label), Some("m7"));
        assert_eq!(quality_index("dominant 7th").map(quality_label), Some("7"));
        assert_eq!(quality_index("maj7").map(quality_label), Some("maj7"));
        assert_eq!(
            scale_index("natural minor").map(|i| SCALES[i].name),
            Some("Natural Minor")
        );
        assert_eq!(
            interval_index("M3").map(|i| INTERVALS[i].0),
            Some("Major 3rd")
        );
        assert_eq!(
            interval_index("m3").map(|i| INTERVALS[i].0),
            Some("Minor 3rd")
        );
        assert_eq!(
            interval_index("7").map(|i| INTERVALS[i].0),
            Some("Perfect 5th")
        );
    }

    #[test]
    fn chord_info_spells_diatonically() {
        let minor7 = quality_index("m7").unwrap();
        let (pcs, names, name) = chord_info("C", minor7).unwrap();
        assert_eq!(pcs, vec![0, 3, 7, 10]);
        assert_eq!(names, ["C", "Eb", "G", "Bb"]);
        assert_eq!(name, "Cm7");

        let maj7 = quality_index("maj7").unwrap();
        let (_, names, name) = chord_info("C", maj7).unwrap();
        assert_eq!(names, ["C", "E", "G", "B"]);
        assert_eq!(name, "Cmaj7");

        let dom7 = quality_index("7").unwrap();
        let (pcs, names, name) = chord_info("C", dom7).unwrap();
        assert_eq!(pcs, vec![0, 4, 7, 10]);
        assert_eq!(names, ["C", "E", "G", "Bb"]);
        assert_eq!(name, "C7");
    }

    #[test]
    fn key_signatures_and_fallbacks_preserve_spelling() {
        assert_eq!(key_signature_fifths("Gb", "major"), Some(-6));
        assert_eq!(key_signature_fifths("F#", "major"), Some(6));
        assert_eq!(key_signature_fifths("Bb", "major"), Some(-2));
        assert_eq!(key_signature_fifths("G#", "minor"), Some(5));
        assert_eq!(
            infer_major_fifths_for_notes(&[
                "Bb3".into(),
                "C4".into(),
                "D4".into(),
                "Eb4".into(),
                "F4".into(),
                "G4".into(),
                "A4".into(),
                "Bb4".into()
            ]),
            -2
        );
        assert_eq!(
            infer_major_fifths_for_notes(&[
                "D4".into(),
                "E4".into(),
                "F#4".into(),
                "G4".into(),
                "A4".into(),
                "B4".into(),
                "C#5".into(),
                "D5".into()
            ]),
            2
        );
        let bb_ii_v_i = vec![
            ("C".to_string(), quality_index("m7").unwrap()),
            ("F".to_string(), quality_index("7").unwrap()),
            ("Bb".to_string(), quality_index("maj7").unwrap()),
        ];
        assert_eq!(infer_fifths_for_chords(&bb_ii_v_i), -2);
        let c_i_iv_v = vec![
            ("C".to_string(), quality_index("maj7").unwrap()),
            ("F".to_string(), quality_index("maj7").unwrap()),
            ("G".to_string(), quality_index("7").unwrap()),
        ];
        assert_eq!(infer_fifths_for_chords(&c_i_iv_v), 0);
    }
}
