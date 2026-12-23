#![allow(dead_code)] // test/simulator accessors are compiled conditionally
//! Chord Builder: build a named chord quality in a requested inversion.

use std::collections::BTreeSet;

use gpui_kit::{div, prelude::*, px, rgb, Context, FontWeight, Window};

use crate::audio;
use crate::exercise::{action_button, feedback_panel, page_header, piano_card, section_label};
use crate::midi::MidiEvent;
use crate::piano::PianoState;
use crate::staff::{self, NoteState, StaffChord};
use crate::theme;
use crate::theory::{self, pretty_accidentals, Chord, Key};

#[derive(Debug, Clone, Copy)]
pub struct Quality {
    pub name: &'static str,
    pub suffix: &'static str,
    pub intervals: &'static [u8],
}

pub const QUALITIES: &[Quality] = &[
    Quality {
        name: "Major triad",
        suffix: "",
        intervals: &[0, 4, 7],
    },
    Quality {
        name: "Minor triad",
        suffix: "m",
        intervals: &[0, 3, 7],
    },
    Quality {
        name: "Diminished triad",
        suffix: "dim",
        intervals: &[0, 3, 6],
    },
    Quality {
        name: "Augmented triad",
        suffix: "aug",
        intervals: &[0, 4, 8],
    },
    Quality {
        name: "Major 7th",
        suffix: "maj7",
        intervals: &[0, 4, 7, 11],
    },
    Quality {
        name: "Minor 7th",
        suffix: "m7",
        intervals: &[0, 3, 7, 10],
    },
    Quality {
        name: "Dominant 7th",
        suffix: "7",
        intervals: &[0, 4, 7, 10],
    },
    Quality {
        name: "Half-diminished 7th",
        suffix: "m7b5",
        intervals: &[0, 3, 6, 10],
    },
    Quality {
        name: "Diminished 7th",
        suffix: "dim7",
        intervals: &[0, 3, 6, 9],
    },
];

/// Voiced MIDI notes for a chord quality in a given inversion. Rotates chord
/// tones so `inversion` is in the bass and all notes ascend above it.
pub fn voiced_midi(root: u8, intervals: &[u8], inversion: usize) -> Vec<u8> {
    let len = intervals.len();
    if len == 0 {
        return vec![];
    }
    let inv = inversion % len;
    let mut out = Vec::with_capacity(len);
    let mut prev: Option<u8> = None;
    for k in 0..len {
        let idx = (inv + k) % len;
        let pc = (root % 12 + intervals[idx]) % 12;
        let mut midi = 48 + pc;
        if let Some(p) = prev {
            while midi <= p {
                midi += 12;
            }
        }
        prev = Some(midi);
        out.push(midi);
    }
    out
}

/// Try to name a set of sounding MIDI notes as a tertian chord. Exact
/// pitch-class matches only; returns slash notation when the bass isn't root.
pub fn name_pitches(notes: &[u8]) -> Option<String> {
    if notes.len() < 2 {
        return None;
    }
    let pcs: BTreeSet<u8> = notes.iter().map(|note| note % 12).collect();
    if pcs.len() < 2 {
        return None;
    }
    let bass = notes.iter().min().map(|note| note % 12)?;
    let mut roots = vec![bass];
    roots.extend((0..12u8).filter(|root| *root != bass));
    for root in roots {
        for quality in QUALITIES {
            let expected: BTreeSet<u8> = quality
                .intervals
                .iter()
                .map(|interval| (root + interval) % 12)
                .collect();
            if expected == pcs {
                let key = Key::major(root);
                let slash = if bass == root {
                    String::new()
                } else {
                    format!("/{}", key.spell_pc(bass))
                };
                return Some(format!("{}{}{}", key.name(), quality.suffix, slash));
            }
        }
    }
    None
}

pub fn inversion_label(inversion: usize) -> &'static str {
    match inversion {
        0 => "root position",
        1 => "1st inversion",
        2 => "2nd inversion",
        _ => "3rd inversion",
    }
}

fn inversion_short(inversion: usize) -> &'static str {
    match inversion {
        0 => "root",
        1 => "1st inv",
        2 => "2nd inv",
        _ => "3rd inv",
    }
}

pub struct ChordBuilder {
    root: u8,
    quality_index: usize,
    inversion: usize,
    inversions_enabled: bool,
    held: Vec<u8>,
    feedback: String,
    solved: bool,
}

impl ChordBuilder {
    pub fn new() -> Self {
        let mut this = Self {
            root: 0,
            quality_index: 0,
            inversion: 0,
            inversions_enabled: false,
            held: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.new_target();
        this
    }

    /// Deterministic target (used by tests and the simulator).
    #[cfg(any(test, feature = "sim"))]
    pub fn with_target(root: u8, quality_index: usize, inversion: usize) -> Self {
        let mut this = Self {
            root: 0,
            quality_index: 0,
            inversion: 0,
            inversions_enabled: false,
            held: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.set_target(root, quality_index, inversion);
        this
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn set_target(&mut self, root: u8, quality_index: usize, inversion: usize) {
        self.root = root % 12;
        self.quality_index = quality_index.min(QUALITIES.len() - 1);
        let max_inv = self.quality().intervals.len() - 1;
        self.inversion = inversion.min(max_inv);
        self.inversions_enabled = self.inversion > 0;
        self.reset();
    }

    fn quality(&self) -> &'static Quality {
        &QUALITIES[self.quality_index]
    }

    fn root_name(&self) -> String {
        Key::major(self.root).name()
    }

    fn pcs(&self) -> Vec<u8> {
        self.quality()
            .intervals
            .iter()
            .map(|i| (self.root + i) % 12)
            .collect()
    }

    fn note_names(&self) -> Vec<String> {
        let root_name = self.root_name();
        let root_letter = theory::note_letter(&root_name).unwrap_or(0);
        self.pcs()
            .iter()
            .enumerate()
            .map(|(i, pc)| theory::spell_letter((root_letter + i as u8 * 2) % 7, *pc))
            .collect()
    }

    fn target_label(&self) -> String {
        format!("{} {}", self.root_name(), self.quality().name)
    }

    fn bass_pc(&self) -> u8 {
        self.pcs()[self.inversion]
    }

    fn bass_name(&self) -> String {
        self.note_names()[self.inversion].clone()
    }

    fn reset(&mut self) {
        self.held.clear();
        self.solved = false;
        self.feedback = format!(
            "Play all {} chord tones for {} in {}.",
            self.quality().intervals.len(),
            self.target_label(),
            inversion_label(self.inversion)
        );
    }

    fn new_target(&mut self) {
        self.root = rand::random_range(0..12);
        self.quality_index = rand::random_range(0..QUALITIES.len());
        self.inversion = if self.inversions_enabled {
            rand::random_range(0..self.quality().intervals.len())
        } else {
            0
        };
        self.reset();
    }

    pub fn new_chord(&mut self, cx: &mut Context<Self>) {
        self.new_target();
        cx.notify();
    }

    pub fn hear_chord(&self) {
        let notes = voiced_midi(self.root, self.quality().intervals, self.inversion);
        audio::play_chord(&notes);
    }

    pub fn toggle_inversions(&mut self, cx: &mut Context<Self>) {
        self.inversions_enabled = !self.inversions_enabled;
        if !self.inversions_enabled {
            self.inversion = 0;
        } else if self.inversion == 0 {
            self.inversion = rand::random_range(1..self.quality().intervals.len());
        }
        self.reset();
        cx.notify();
    }

    pub fn handle_event(&mut self, event: MidiEvent) {
        match event {
            MidiEvent::NoteOn { note, .. } => {
                if !self.held.contains(&note) {
                    self.held.push(note);
                }
            }
            MidiEvent::NoteOff { note } => self.held.retain(|n| *n != note),
        }
        self.try_detect();
    }

    pub fn handle_midi_event(&mut self, event: MidiEvent, cx: &mut Context<Self>) {
        self.handle_event(event);
        cx.notify();
    }

    fn try_detect(&mut self) {
        if self.solved {
            return;
        }
        let expected: BTreeSet<u8> = self.pcs().into_iter().collect();
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        if held_pcs != expected {
            self.feedback = format!(
                "Play all {} chord tones for {} in {}.",
                self.quality().intervals.len(),
                self.target_label(),
                inversion_label(self.inversion)
            );
            return;
        }
        let lowest_pc = self.held.iter().min().map(|n| n % 12);
        if lowest_pc == Some(self.bass_pc()) {
            self.solved = true;
            self.feedback = format!(
                "{} ✓ — {} in the bass.",
                self.target_label(),
                self.bass_name()
            );
        } else {
            let actual = lowest_pc
                .map(|pc| Key::major(self.root).spell_pc(pc).to_string())
                .unwrap_or_default();
            self.feedback = format!(
                "Right chord tones, but {} is in the bass — use {} for {}.",
                actual,
                self.bass_name(),
                inversion_label(self.inversion)
            );
        }
    }

    pub fn clear_held(&mut self, cx: &mut Context<Self>) {
        self.held.clear();
        self.try_detect();
        cx.notify();
    }

    // ---- Accessors (tests/simulator) ----

    #[cfg(any(test, feature = "sim"))]
    pub fn feedback(&self) -> &str {
        &self.feedback
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn solved(&self) -> bool {
        self.solved
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn target_pcs(&self) -> Vec<u8> {
        self.pcs()
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn target_midi(&self) -> Vec<u8> {
        voiced_midi(self.root, self.quality().intervals, self.inversion)
    }

    pub fn live_hint(&self) -> String {
        if self.solved {
            return "Press N for the next chord.".into();
        }
        let expected = self.pcs();
        let expected_names = self.note_names();
        let key = Key::major(self.root);
        let name_for = |pc: u8| -> String {
            expected
                .iter()
                .position(|p| *p == pc)
                .map(|i| expected_names[i].clone())
                .unwrap_or_else(|| key.spell_pc(pc).to_string())
        };
        let bass = self.bass_name();
        if self.held.is_empty() {
            return format!(
                "Play {} — {} in the bass.",
                expected_names.join(" · "),
                bass
            );
        }
        let expected_set: BTreeSet<u8> = expected.iter().copied().collect();
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        let missing: Vec<String> = expected
            .iter()
            .filter(|pc| !held_pcs.contains(pc))
            .map(|pc| name_for(*pc))
            .collect();
        let extra: Vec<String> = held_pcs
            .iter()
            .filter(|pc| !expected_set.contains(pc))
            .map(|pc| name_for(*pc))
            .collect();
        let held_names: Vec<String> = held_pcs.iter().map(|pc| name_for(*pc)).collect();
        match (missing.is_empty(), extra.is_empty()) {
            (true, true) => {
                let lowest = self.held.iter().min().map(|n| n % 12);
                if lowest == Some(self.bass_pc()) {
                    format!(
                        "{} {} ✓",
                        self.target_label(),
                        inversion_label(self.inversion)
                    )
                } else {
                    format!("Right tones — put {} in the bass.", bass)
                }
            }
            (false, true) => format!(
                "Held {} — add {}",
                held_names.join(" · "),
                missing.join(" · ")
            ),
            (true, false) => format!(
                "Held {} — release {}",
                held_names.join(" · "),
                extra.join(" · ")
            ),
            (false, false) => format!(
                "Held {} — add {} · release {}",
                held_names.join(" · "),
                missing.join(" · "),
                extra.join(" · ")
            ),
        }
    }

    pub fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let solved = self.solved;
        let root_name = self.root_name();
        let quality = self.quality();
        let inversion = self.inversion;
        let audio_notes = voiced_midi(self.root, quality.intervals, inversion);
        let target_label = self.target_label();
        let inversion_text = inversion_label(inversion);
        let inv_enabled = self.inversions_enabled;

        let header = page_header(
            "Chord Builder",
            "Build the named chord and inversion on your keyboard — the stave shows its spelling.",
            if solved {
                "Built ✓".into()
            } else {
                "Your turn".into()
            },
            solved,
        );

        let toggle_entity = entity.clone();
        let next_entity = entity.clone();
        let target_card = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_4()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(if solved {
                theme::SUCCESS_BORDER
            } else {
                theme::BORDER
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(section_label("TARGET CHORD"))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child(pretty_accidentals(&target_label)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::ACCENT_BRIGHT))
                            .child(pretty_accidentals(&format!(
                                "{} · {} in the bass",
                                inversion_text,
                                self.bass_name()
                            ))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(action_button(
                        "hear-chord",
                        "♪ Hear chord",
                        "R",
                        false,
                        move |_, _, _| {
                            audio::play_chord(&audio_notes);
                        },
                    ))
                    .child(action_button(
                        "toggle-inversions",
                        if inv_enabled {
                            "Inversions: On"
                        } else {
                            "Inversions: Off"
                        },
                        "I",
                        inv_enabled,
                        move |_, _, cx| {
                            toggle_entity.update(cx, |builder, cx| builder.toggle_inversions(cx));
                        },
                    ))
                    .child(action_button(
                        "new-chord",
                        "↻ New chord",
                        "N",
                        true,
                        move |_, _, cx| {
                            next_entity.update(cx, |builder, cx| builder.new_chord(cx));
                        },
                    )),
            );

        let chord = Chord {
            roman: String::new(),
            name: format!("{}{}", root_name, quality.suffix),
            pcs: self.pcs(),
            note_names: self.note_names(),
        };
        let staff_chord = StaffChord {
            roman: inversion_short(inversion).to_string(),
            name: target_label.clone(),
            note_names: chord.note_names.clone(),
            pitches: staff::voice_chord(&chord),
            state: if solved {
                NoteState::Done
            } else {
                NoteState::Current
            },
        };

        let hint = self.live_hint();
        let feedback = feedback_panel(&self.feedback, &hint, solved);
        let expected_pcs: BTreeSet<u8> = self.pcs().into_iter().collect();
        let key = Key::major(self.root);
        let spell_pc = move |pc: u8| key.spell_pc(pc).to_string();
        let piano = piano_card(
            cx,
            PianoState {
                held: &self.held,
                expected_pcs: &expected_pcs,
                valid_pcs: &expected_pcs,
                spell_pc: &spell_pc,
                mark_wrong: !solved,
            },
            Self::handle_midi_event,
            "Click and hold keys to play · blue dot = chord tone",
        );

        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .px(px(24.0))
            .pb(px(24.0))
            .pt(px(14.0))
            .child(header)
            .child(target_card)
            .child(staff::render_progression_staff(&[staff_chord]))
            .child(feedback)
            .child(div().flex_1())
            .child(piano)
    }
}

impl Render for ChordBuilder {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_major_triad_root_and_inversions() {
        let mut b = ChordBuilder::with_target(0, 0, 0); // C major root
        assert_eq!(b.target_pcs(), vec![0, 4, 7]);
        // Wrong bass: C in bass for 1st inversion.
        let mut first_inv = ChordBuilder::with_target(0, 0, 1);
        for note in [60u8, 64, 67] {
            first_inv.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert!(!first_inv.solved());
        assert!(first_inv.feedback().contains("use E for 1st inversion"));
        // Correct first inversion E3 G3 C4 (bass E).
        first_inv.handle_event(MidiEvent::NoteOff { note: 60 });
        first_inv.handle_event(MidiEvent::NoteOff { note: 64 });
        first_inv.handle_event(MidiEvent::NoteOff { note: 67 });
        for note in [52u8, 55, 60] {
            first_inv.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert!(first_inv.solved());
        // Root position plays fine too.
        for note in [60u8, 64, 67] {
            b.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert!(b.solved());
    }

    #[test]
    fn every_quality_and_inversion_voicing_ascends_with_bass() {
        for (qi, q) in QUALITIES.iter().enumerate() {
            for inv in 0..q.intervals.len() {
                let mut b = ChordBuilder::with_target(10, qi, inv);
                let midi = b.target_midi();
                assert_eq!(midi.len(), q.intervals.len());
                assert!(midi.windows(2).all(|w| w[0] < w[1]));
                assert_eq!(midi[0] % 12, b.target_pcs()[inv]);
                let pcs: BTreeSet<u8> = midi.iter().map(|n| n % 12).collect();
                assert_eq!(pcs, b.target_pcs().into_iter().collect());
                for note in midi.clone() {
                    b.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
                }
                assert!(b.solved(), "{} inv {}", q.name, inv);
                for note in midi {
                    b.handle_event(MidiEvent::NoteOff { note });
                }
            }
        }
    }

    #[test]
    fn quality_names_and_spellings_are_consistent() {
        let b = ChordBuilder::with_target(1, 0, 0); // Db major
        assert_eq!(b.note_names(), ["Db", "F", "Ab"]);
        let q = ChordBuilder::with_target(11, 3, 0); // B augmented
        assert_eq!(q.note_names(), ["B", "D#", "F##"]);
    }
    #[test]
    fn names_chords_from_sounding_notes() {
        assert_eq!(name_pitches(&[60, 64, 67]).as_deref(), Some("C"));
        assert_eq!(name_pitches(&[64, 67, 72]).as_deref(), Some("C/E"));
        assert_eq!(name_pitches(&[60, 63, 67, 70]).as_deref(), Some("Cm7"));
        assert_eq!(name_pitches(&[60, 64, 67, 71]).as_deref(), Some("Cmaj7"));
        assert_eq!(name_pitches(&[58, 62, 65, 69]).as_deref(), Some("Bbmaj7"));
        assert_eq!(name_pitches(&[60]).as_deref(), None);
        assert_eq!(name_pitches(&[60, 61, 64]).as_deref(), None);
    }
}
