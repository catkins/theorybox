#![allow(dead_code)] // test/simulator accessors are compiled conditionally
//! Interval trainer: play a named interval above or below a root.

use std::collections::BTreeSet;

use gpui_kit::{div, prelude::*, px, rgb, Context, FontWeight, Window};

use crate::audio;
use crate::exercise::{action_button, feedback_panel, page_header, piano_card, section_label};
use crate::midi::MidiEvent;
use crate::piano::PianoState;
use crate::staff::{self, NoteState, StaffChord};
use crate::theme;
use crate::theory::{pretty_accidentals, Key};

pub const INTERVALS: &[(&str, u8)] = &[
    ("Minor 2nd", 1),
    ("Major 2nd", 2),
    ("Minor 3rd", 3),
    ("Major 3rd", 4),
    ("Perfect 4th", 5),
    ("Tritone", 6),
    ("Perfect 5th", 7),
    ("Minor 6th", 8),
    ("Major 6th", 9),
    ("Minor 7th", 10),
    ("Major 7th", 11),
    ("Perfect octave", 12),
];

pub struct IntervalTrainer {
    root: u8,
    interval_index: usize,
    up: bool,
    held: Vec<u8>,
    feedback: String,
    solved: bool,
}

impl IntervalTrainer {
    pub fn new() -> Self {
        let mut this = Self {
            root: 0,
            interval_index: 0,
            up: true,
            held: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.randomize();
        this
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn with_target(root: u8, interval_index: usize, up: bool) -> Self {
        let mut this = Self {
            root: 0,
            interval_index: 0,
            up: true,
            held: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.set_target(root, interval_index, up);
        this
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn set_target(&mut self, root: u8, interval_index: usize, up: bool) {
        self.root = root % 12;
        self.interval_index = interval_index.min(INTERVALS.len() - 1);
        self.up = up;
        self.reset();
    }

    fn interval(&self) -> (&'static str, u8) {
        INTERVALS[self.interval_index]
    }

    fn root_name(&self) -> String {
        Key::major(self.root).name()
    }

    fn target_pc(&self) -> u8 {
        let semis = self.interval().1;
        if self.up {
            (self.root + semis) % 12
        } else {
            (self.root + 12 - semis % 12) % 12
        }
    }

    fn lower_pc(&self) -> u8 {
        if self.up {
            self.root
        } else {
            self.target_pc()
        }
    }

    fn key(&self) -> Key {
        Key::major(self.root)
    }

    fn target_name(&self) -> String {
        self.key().spell_pc(self.target_pc()).to_string()
    }

    fn lower_name(&self) -> String {
        self.key().spell_pc(self.lower_pc()).to_string()
    }

    fn direction(&self) -> &'static str {
        if self.up {
            "above"
        } else {
            "below"
        }
    }

    fn prompt(&self) -> String {
        format!(
            "Play a {} {} {}.",
            self.interval().0,
            self.direction(),
            self.root_name()
        )
    }

    fn reset(&mut self) {
        self.held.clear();
        self.solved = false;
        self.feedback = self.prompt();
    }

    fn randomize(&mut self) {
        self.root = rand::random_range(0..12);
        self.interval_index = rand::random_range(0..INTERVALS.len());
        self.up = rand::random_range(0..2) == 0;
        self.reset();
    }

    pub fn new_interval(&mut self, cx: &mut Context<Self>) {
        self.randomize();
        cx.notify();
    }

    fn audio_blocks(&self) -> Vec<Vec<u8>> {
        let root_midi = 60 + self.root;
        let semis = self.interval().1;
        let target_midi = if self.up {
            root_midi + semis
        } else {
            root_midi - semis
        };
        vec![vec![root_midi], vec![target_midi]]
    }

    pub fn hear_interval(&self) {
        audio::play(&self.audio_blocks(), 0.55);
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
        let expected: BTreeSet<u8> = [self.root, self.target_pc()].into_iter().collect();
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        if held_pcs != expected {
            self.feedback = self.prompt();
            return;
        }
        let lowest = self.held.iter().min().map(|n| n % 12);
        if lowest == Some(self.lower_pc()) {
            self.solved = true;
            self.feedback = format!(
                "{} {} {} ✓",
                self.interval().0,
                self.direction(),
                self.root_name()
            );
        } else {
            self.feedback = format!(
                "Right notes, wrong bass — {} must be the lowest note for a {} {} {}.",
                self.lower_name(),
                self.interval().0,
                self.direction(),
                self.root_name()
            );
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

    pub fn live_hint(&self) -> String {
        if self.solved {
            return "Press N for the next interval.".into();
        }
        let key = self.key();
        let root_name = self.root_name();
        let target_name = self.target_name();
        let interval = self.interval().0;
        if self.held.is_empty() {
            return format!("Play {root_name} plus the {interval} {}.", self.direction());
        }
        let expected: BTreeSet<u8> = [self.root, self.target_pc()].into_iter().collect();
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        let name = |pc: u8| {
            if pc == self.root {
                root_name.clone()
            } else if pc == self.target_pc() {
                target_name.clone()
            } else {
                key.spell_pc(pc).to_string()
            }
        };
        let missing: Vec<String> = expected
            .iter()
            .filter(|pc| !held_pcs.contains(pc))
            .map(|pc| name(*pc))
            .collect();
        let extra: Vec<String> = held_pcs
            .iter()
            .filter(|pc| !expected.contains(pc))
            .map(|pc| name(*pc))
            .collect();
        let held_names: Vec<String> = held_pcs.iter().map(|pc| name(*pc)).collect();
        match (missing.is_empty(), extra.is_empty()) {
            (true, true) => format!("Right notes — make {} the lowest note.", self.lower_name()),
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
        let audio_blocks = self.audio_blocks();
        let interval_name = self.interval().0;
        let direction = self.direction();

        let header = page_header(
            "Intervals",
            "Play the root and the requested interval above or below it.",
            if solved {
                "Solved ✓".into()
            } else {
                "Play the interval".into()
            },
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
                    .child(section_label("TARGET INTERVAL"))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child(interval_name),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::ACCENT_BRIGHT))
                            .child(pretty_accidentals(&format!("{direction} {root_name}"))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(action_button(
                        "hear-interval",
                        "♪ Hear interval",
                        "R",
                        false,
                        move |_, _, _| {
                            audio::play(&audio_blocks, 0.55);
                        },
                    ))
                    .child(action_button(
                        "new-interval",
                        "↻ New interval",
                        "N",
                        true,
                        move |_, _, cx| {
                            next_entity.update(cx, |trainer, cx| trainer.new_interval(cx));
                        },
                    )),
            );

        let root_pitch = staff::single_pitch(&root_name).unwrap_or(staff::StaffPitch {
            name: root_name.clone(),
            octave: 4,
            pos: 0,
        });
        let staff_chord = StaffChord {
            roman: "root".to_string(),
            name: root_name.clone(),
            note_names: vec![root_name.clone()],
            pitches: vec![root_pitch],
            state: if solved {
                NoteState::Done
            } else {
                NoteState::Current
            },
        };

        let hint = self.live_hint();
        let feedback = feedback_panel(&self.feedback, &hint, solved);
        let expected_pcs: BTreeSet<u8> = std::iter::once(self.root).collect();
        let valid_pcs: BTreeSet<u8> = [self.root, self.target_pc()].into_iter().collect();
        let key = self.key();
        let spell_pc = move |pc: u8| key.spell_pc(pc).to_string();
        let piano = piano_card(
            cx,
            PianoState {
                held: &self.held,
                expected_pcs: &expected_pcs,
                valid_pcs: &valid_pcs,
                spell_pc: &spell_pc,
                mark_wrong: !solved,
            },
            Self::handle_midi_event,
            "Click and hold keys to play · blue dot = root",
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

impl Render for IntervalTrainer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn major_third_above_c() {
        let mut t = IntervalTrainer::with_target(0, 3, true); // Major 3rd above C
        assert_eq!(t.feedback(), "Play a Major 3rd above C.");
        t.handle_event(MidiEvent::NoteOn {
            note: 60,
            velocity: 90,
        });
        t.handle_event(MidiEvent::NoteOn {
            note: 64,
            velocity: 90,
        });
        assert!(t.solved());
        assert_eq!(t.feedback(), "Major 3rd above C ✓");
    }

    #[test]
    fn perfect_fifth_below_c_needs_lower_f() {
        let mut t = IntervalTrainer::with_target(0, 6, false); // Perfect 5th below C = F
                                                               // Wrong bass: C4 below F4 (that's the interval above, not below).
        for note in [60u8, 65] {
            t.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert!(!t.solved());
        assert!(t.feedback().contains("F must be the lowest note"));
        // Correct: F3 below C4.
        t.handle_event(MidiEvent::NoteOff { note: 60 });
        t.handle_event(MidiEvent::NoteOff { note: 65 });
        for note in [53u8, 60] {
            t.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert!(t.solved());
    }

    #[test]
    fn all_intervals_produce_correct_pitch_classes() {
        for (idx, &(_, semis)) in INTERVALS.iter().enumerate() {
            for root in 0..12u8 {
                let up = IntervalTrainer::with_target(root, idx, true);
                assert_eq!(up.target_pc(), (root + semis) % 12);
                assert_eq!(up.lower_pc(), root);
                let down = IntervalTrainer::with_target(root, idx, false);
                assert_eq!(down.target_pc(), (root + 12 - semis % 12) % 12);
                assert_eq!(down.lower_pc(), down.target_pc());
            }
        }
    }
}
