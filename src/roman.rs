#![allow(dead_code)] // test/simulator accessors are compiled conditionally
//! Roman numeral trainer: build the diatonic chord for a numeral in a key.

use std::collections::BTreeSet;

use gpui_kit::{div, prelude::*, px, rgb, Context, FontWeight, Window};

use crate::audio;
use crate::exercise::{action_button, feedback_panel, page_header, piano_card, section_label};
use crate::midi::MidiEvent;
use crate::piano::PianoState;
use crate::staff::{self, NoteState, StaffChord};
use crate::theme;
use crate::theory::{self, pretty_accidentals, Chord, Key, Mode};

pub struct RomanTrainer {
    key: Key,
    degree: usize,
    held: Vec<u8>,
    feedback: String,
    solved: bool,
}

impl RomanTrainer {
    pub fn new() -> Self {
        let mut this = Self {
            key: Key::major(rand::random_range(0..12)),
            degree: rand::random_range(0..7),
            held: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        if rand::random_range(0..2) == 0 {
            this.key.mode = Mode::Major;
        } else {
            this.key.mode = Mode::Minor;
        }
        this.reset();
        this
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn with_target(key: Key, degree: usize) -> Self {
        let mut this = Self {
            key,
            degree: 0,
            held: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.set_target(key, degree);
        this
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn set_target(&mut self, key: Key, degree: usize) {
        self.key = key;
        self.degree = degree.min(6);
        self.reset();
    }

    fn chord(&self) -> Chord {
        theory::chord_in_key(&self.key, self.degree)
    }

    fn prompt(&self) -> String {
        format!("Play {} in {}.", self.chord().roman, self.key.label())
    }

    fn reset(&mut self) {
        self.held.clear();
        self.solved = false;
        self.feedback = self.prompt();
    }

    pub fn hear_chord(&self) {
        let chord = self.chord();
        audio::play_chord(&audio::pcs_to_midi(&chord.pcs));
    }

    pub fn new_question(&mut self, cx: &mut Context<Self>) {
        let old_tonic = self.key.tonic;
        let mut tonic = rand::random_range(0..12);
        while tonic == old_tonic {
            tonic = rand::random_range(0..12);
        }
        self.key = Key {
            tonic,
            mode: if rand::random_range(0..2) == 0 {
                Mode::Major
            } else {
                Mode::Minor
            },
        };
        self.degree = rand::random_range(0..7);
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
        let chord = self.chord();
        let expected: BTreeSet<u8> = chord.pcs.iter().copied().collect();
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        if held_pcs == expected {
            self.solved = true;
            self.feedback = format!(
                "{} in {} is {} ✓",
                chord.roman,
                self.key.label(),
                chord.name
            );
        } else {
            self.feedback = self.prompt();
        }
    }

    pub fn clear_held(&mut self, cx: &mut Context<Self>) {
        self.held.clear();
        self.try_detect();
        cx.notify();
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn solved(&self) -> bool {
        self.solved
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn feedback(&self) -> &str {
        &self.feedback
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn target_pcs(&self) -> Vec<u8> {
        self.chord().pcs
    }

    pub fn live_hint(&self) -> String {
        if self.solved {
            return "Press N for the next numeral.".into();
        }
        let chord = self.chord();
        let expected: BTreeSet<u8> = chord.pcs.iter().copied().collect();
        let name_for = |pc: u8| -> String {
            chord
                .pcs
                .iter()
                .position(|p| *p == pc)
                .map(|i| chord.note_names[i].clone())
                .unwrap_or_else(|| self.key.spell_pc(pc).to_string())
        };
        if self.held.is_empty() {
            return format!(
                "Build the chord on {} — play four chord tones.",
                chord.roman
            );
        }
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        let missing: Vec<String> = chord
            .pcs
            .iter()
            .filter(|pc| !held_pcs.contains(pc))
            .map(|pc| name_for(*pc))
            .collect();
        let extra: Vec<String> = held_pcs
            .iter()
            .filter(|pc| !expected.contains(pc))
            .map(|pc| name_for(*pc))
            .collect();
        let held_names: Vec<String> = held_pcs.iter().map(|pc| name_for(*pc)).collect();
        match (missing.is_empty(), extra.is_empty()) {
            (true, true) => format!("{} {} — all chord tones present.", chord.roman, chord.name),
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
        let chord = self.chord();
        let roman = chord.roman.clone();
        let key_label = self.key.label();
        let audio_notes = audio::pcs_to_midi(&chord.pcs);

        let header = page_header(
            "Roman Numerals",
            "Name the function, play the chord: build each Roman numeral in the shown key.",
            key_label.clone(),
            solved,
        );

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
                    .child(section_label("ROMAN NUMERAL"))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child(roman),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::ACCENT_BRIGHT))
                            .child(pretty_accidentals(&format!("in {}", self.key.label()))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(action_button(
                        "hear-roman",
                        "♪ Hear chord",
                        "R",
                        false,
                        move |_, _, _| {
                            audio::play_chord(&audio_notes);
                        },
                    ))
                    .child(action_button(
                        "new-roman",
                        "↻ New numeral",
                        "N",
                        true,
                        move |_, _, cx| {
                            next_entity.update(cx, |trainer, cx| trainer.new_question(cx));
                        },
                    )),
            );

        let stave: gpui_kit::AnyElement = if solved {
            let staff_chord = StaffChord {
                roman: chord.roman.clone(),
                name: chord.name.clone(),
                note_names: chord.note_names.clone(),
                pitches: staff::voice_chord(&chord),
                state: NoteState::Done,
            };
            staff::render_progression_staff(&[staff_chord]).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .rounded_xl()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .child(section_label("REFERENCE STAVE"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .min_h(px(104.0))
                        .text_size(px(12.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Solve the numeral to reveal its chord on the stave."),
                )
                .into_any_element()
        };

        let hint = self.live_hint();
        let feedback = feedback_panel(&self.feedback, &hint, solved);
        let empty_pcs = BTreeSet::new();
        let key = self.key;
        let spell_pc = move |pc: u8| key.spell_pc(pc).to_string();
        let piano = piano_card(
            cx,
            PianoState {
                held: &self.held,
                expected_pcs: &empty_pcs,
                valid_pcs: &empty_pcs,
                spell_pc: &spell_pc,
                mark_wrong: false,
            },
            Self::handle_midi_event,
            "Click and hold keys to play · no hints on the piano",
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
            .child(stave)
            .child(feedback)
            .child(div().flex_1())
            .child(piano)
    }
}

impl Render for RomanTrainer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_ii_in_bb_major() {
        let mut t = RomanTrainer::with_target(Key::major(10), 1); // ii = Cm7
        assert_eq!(t.feedback(), "Play ii in Bb major.");
        for note in [60u8, 63, 67, 70] {
            t.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert!(t.solved());
        assert_eq!(t.feedback(), "ii in Bb major is Cm7 ✓");
    }

    #[test]
    fn builds_minor_dominant_in_a_minor() {
        let mut t = RomanTrainer::with_target(Key::minor(9), 4); // V = E7
        let pcs = t.target_pcs();
        assert_eq!(pcs, vec![4, 8, 11, 2]);
        for note in [64u8, 68, 71, 74] {
            t.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert!(t.solved());
        assert_eq!(t.feedback(), "V in A minor is E7 ✓");
    }

    #[test]
    fn every_degree_has_four_tones() {
        for mode in [Mode::Major, Mode::Minor] {
            for tonic in 0..12u8 {
                for degree in 0..7 {
                    let t = RomanTrainer::with_target(Key { tonic, mode }, degree);
                    assert_eq!(t.target_pcs().len(), 4);
                }
            }
        }
    }
}
