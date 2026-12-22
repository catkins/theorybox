//! Mode 1: Ear Training.
//!
//! Pick a random key, see a chord progression, play it on your MIDI
//! keyboard. The app listens for note events and confirms each chord
//! as you play it, in order.

use std::collections::BTreeSet;

use gpui::{div, prelude::*, px, rgb, Context};

use crate::midi::MidiEvent;
use crate::theory::{self, Chord, Key, PROGRESSIONS};

/// Unique pitch classes (0–11) of the notes currently held.
fn held_pitch_classes(held: &[u8]) -> BTreeSet<u8> {
    held.iter().map(|n| n % 12).collect()
}

/// Does the set of held notes spell `chord` exactly?
///
/// Every chord tone must be sounding and no foreign note may be held, so
/// leftover notes from the previous chord (or a wrong note) prevent a match.
/// Octave doublings are ignored because only pitch classes matter.
fn matches_chord(held: &[u8], chord: &Chord) -> bool {
    let expected: BTreeSet<u8> = chord.pcs.iter().copied().collect();
    held_pitch_classes(held) == expected
}

pub struct EarTraining {
    key: Option<Key>,
    progression_index: usize,
    chords: Vec<Chord>,
    /// How many chords of the progression have been detected so far.
    detected: usize,
    /// Pitch classes that were held when the last chord was confirmed.
    /// Used to avoid re-confirming the next chord without a fresh change.
    detected_on: Option<BTreeSet<u8>>,
    /// Notes currently held down (MIDI note numbers).
    held: Vec<u8>,
    feedback: String,
    solved: bool,
}

impl EarTraining {
    pub fn new() -> Self {
        Self {
            key: None,
            progression_index: 0,
            chords: Vec::new(),
            detected: 0,
            detected_on: None,
            held: Vec::new(),
            feedback: "Pick a key, then play the progression.".into(),
            solved: false,
        }
    }

    fn chords_for(&self, key: &Key) -> Vec<Chord> {
        PROGRESSIONS[self.progression_index]
            .degrees
            .iter()
            .map(|d| theory::chord_in_key(key, *d))
            .collect()
    }

    pub fn new_key(&mut self, cx: &mut Context<Self>) {
        let key = Key::random();
        self.chords = self.chords_for(&key);
        self.key = Some(key);
        self.detected = 0;
        self.detected_on = None;
        self.held.clear();
        self.solved = false;
        self.feedback = format!(
            "Play {} in the key of {}.",
            PROGRESSIONS[self.progression_index].name,
            key.name()
        );
        cx.notify();
    }

    pub fn select_progression(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= PROGRESSIONS.len() {
            return;
        }
        self.progression_index = index;
        if let Some(key) = self.key {
            self.chords = self.chords_for(&key);
            self.detected = 0;
            self.detected_on = None;
            self.held.clear();
            self.solved = false;
            self.feedback = format!(
                "Play {} in the key of {}.",
                PROGRESSIONS[self.progression_index].name,
                key.name()
            );
        }
        cx.notify();
    }

    pub fn handle_midi_event(&mut self, event: MidiEvent, cx: &mut Context<Self>) {
        match event {
            MidiEvent::NoteOn { note, .. } => {
                if !self.held.contains(&note) {
                    self.held.push(note);
                }
                self.try_detect();
            }
            MidiEvent::NoteOff { note } => {
                self.held.retain(|n| *n != note);
                // Re-check on release too: letting go of a leftover note from
                // the previous chord can complete the next one (legato).
                self.try_detect();
            }
        }
        cx.notify();
    }

    /// Check whether the held notes spell the next expected chord.
    fn try_detect(&mut self) {
        let Some(key) = self.key else {
            return;
        };
        if self.solved {
            return;
        }
        let held_pcs = held_pitch_classes(&self.held);
        // The notes haven't changed since the last confirmation, so don't
        // advance again off the same chord.
        if self.detected_on.as_ref() == Some(&held_pcs) {
            return;
        }
        let Some(expected) = self.chords.get(self.detected) else {
            return;
        };
        if !matches_chord(&self.held, expected) {
            return;
        }
        self.detected_on = Some(held_pcs);
        self.detected += 1;
        if self.detected >= self.chords.len() {
            self.solved = true;
            self.feedback = format!(
                "Nice! You played {} in the key of {}.",
                PROGRESSIONS[self.progression_index].name,
                key.name()
            );
        } else {
            self.feedback = format!("{} ✓ — next chord", expected.roman);
        }
    }

    pub fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let key_label = match self.key {
            Some(key) => format!("Key of {}", key.name()),
            None => "No key picked yet".to_string(),
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .p_6()
            .child(
                div()
                    .text_3xl()
                    .text_color(rgb(0xffffff))
                    .child("Ear Training"),
            )
            .child(
                div()
                    .text_xl()
                    .text_color(if self.key.is_some() {
                        rgb(0x7fd78a)
                    } else {
                        rgb(0x8a8a8a)
                    })
                    .child(key_label),
            )
            // Progression picker
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_lg()
                            .text_color(rgb(0xb0b0b0))
                            .child("Progression"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(PROGRESSIONS.iter().enumerate().map(|(i, p)| {
                                let selected = i == self.progression_index;
                                let entity = this.clone();
                                div()
                                    .id(("progression", i))
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(if selected {
                                        rgb(0x3b6fb6)
                                    } else {
                                        rgb(0x2a2d32)
                                    })
                                    .text_color(rgb(0xffffff))
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.select_progression(i, cx)
                                        });
                                    })
                                    .child(p.name)
                            })),
                    ),
            )
            // Chord row
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .children(self.chords.iter().enumerate().map(|(i, chord)| {
                        let state = if i < self.detected {
                            "done"
                        } else if i == self.detected && self.key.is_some() {
                            "current"
                        } else {
                            "todo"
                        };
                        let (border, bg) = match state {
                            "done" => (rgb(0x7fd78a), rgb(0x24382a)),
                            "current" => (rgb(0x3b6fb6), rgb(0x232a35)),
                            _ => (rgb(0x3a3d42), rgb(0x23262b)),
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_4()
                            .rounded_md()
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .min_w(px(120.))
                            .child(
                                div()
                                    .text_xl()
                                    .text_color(rgb(0xffffff))
                                    .child(chord.roman.clone()),
                            )
                            .child(
                                div()
                                    .text_lg()
                                    .text_color(rgb(0xd0d0d0))
                                    .child(chord.name.clone()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0x9a9a9a))
                                    .child(chord.note_names.join(" ")),
                            )
                    })),
            )
            // Feedback + held notes
            .child(
                div()
                    .text_lg()
                    .text_color(if self.solved {
                        rgb(0x7fd78a)
                    } else {
                        rgb(0xb0b0b0)
                    })
                    .child(self.feedback.clone()),
            )
            .child(
                div()
                    .text_base()
                    .text_color(rgb(0x8a8a8a))
                    .child(if self.held.is_empty() {
                        "Held notes: —".to_string()
                    } else {
                        format!(
                            "Held notes: {}",
                            self.held
                                .iter()
                                .map(|n| theory::note_name(*n))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    }),
            )
            // New key button
            .child({
                div()
                    .id("btn-new-key")
                    .px_4()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(0x3b6fb6))
                    .active(|this| this.opacity(0.85))
                    .text_lg()
                    .text_color(rgb(0xffffff))
                    .on_click(move |_, _, cx| {
                        this.clone().update(cx, |this, cx| this.new_key(cx));
                    })
                    .child("Pick a new key")
            })
    }
}

impl Render for EarTraining {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c_maj7() -> Chord {
        theory::chord_in_key(&Key { tonic: 0 }, 0) // C E G B
    }

    #[test]
    fn detects_exact_chord_in_any_voicing() {
        let chord = c_maj7();
        // Root-position Cmaj7: C4 E4 G4 B4.
        assert!(matches_chord(&[60, 64, 67, 71], &chord));
        // Inverted + octave doublings collapse to the same pitch classes.
        assert!(matches_chord(&[47, 59, 64, 67, 72], &chord));
    }

    #[test]
    fn rejects_incomplete_chord() {
        let chord = c_maj7();
        // Triad only (missing the 7th) doesn't spell the displayed 7th chord.
        assert!(!matches_chord(&[60, 64, 67], &chord));
        assert!(!matches_chord(&[], &chord));
    }

    #[test]
    fn rejects_extra_or_wrong_notes() {
        let chord = c_maj7();
        // Leftover note from a previous chord / wrong note.
        assert!(!matches_chord(&[60, 64, 67, 71, 70], &chord)); // extra Bb
        assert!(!matches_chord(&[60, 62, 64, 67, 71], &chord)); // extra D
        assert!(!matches_chord(&[60, 64, 67, 70], &chord)); // Bb instead of B
    }
}