#![allow(dead_code)] // test/simulator accessors are compiled conditionally
//! Mode 2: Scales & Modes.
//!
//! Pick a root and a scale, then play its notes in order from root to octave
//! on your MIDI keyboard, the on-screen piano, or the computer keyboard.

use std::collections::BTreeSet;

use gpui_kit::{div, prelude::*, px, rgb, Context, FontWeight, Window};

use crate::audio;
use crate::circle;
use crate::exercise::{action_button, pill, shortcut_badge};
use crate::midi::MidiEvent;
use crate::piano::{self, PianoState};
use crate::staff::{self, NoteState, StaffScaleNote};
use crate::theme;
use crate::theory::{self, pretty_accidentals, Scale, SCALES};

/// Seven scale degrees plus the octave root.
const STEP_COUNT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleDrill {
    FullScale,
    Degree,
}

pub struct ScalesTraining {
    root: u8,
    scale_index: usize,
    drill: ScaleDrill,
    /// Target degree (0-based, 0..7) for `ScaleDrill::Degree`.
    target_degree: usize,
    /// How many notes of the scale have been played in order so far.
    step: usize,
    held: Vec<u8>,
    feedback: String,
    solved: bool,
}

impl ScalesTraining {
    pub fn new() -> Self {
        Self::with(rand::random_range(0..12), 0)
    }

    pub fn with(root: u8, scale_index: usize) -> Self {
        let scale_index = scale_index.min(SCALES.len() - 1);
        let mut this = Self {
            root: root % 12,
            scale_index,
            drill: ScaleDrill::FullScale,
            target_degree: 0,
            step: 0,
            held: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.feedback = this.prompt();
        this
    }

    fn scale(&self) -> &'static Scale {
        &SCALES[self.scale_index]
    }

    fn root_name(&self) -> String {
        theory::scale_root_name(self.root, self.scale())
    }

    fn note_names(&self) -> Vec<String> {
        theory::scale_note_names(self.root, self.scale())
    }

    fn scale_pc_set(&self) -> BTreeSet<u8> {
        theory::scale_pcs(self.root, self.scale())
            .into_iter()
            .collect()
    }

    /// The pitch class that must be played next, if the scale isn't finished.
    fn expected_pc(&self) -> Option<u8> {
        if self.solved {
            return None;
        }
        let pcs = theory::scale_pcs(self.root, self.scale());
        match self.drill {
            ScaleDrill::FullScale => {
                if self.step >= STEP_COUNT {
                    None
                } else {
                    Some(pcs[self.step % 7])
                }
            }
            ScaleDrill::Degree => Some(pcs[self.target_degree % 7]),
        }
    }

    fn note_name_for_pc(&self, pc: u8) -> String {
        theory::spell_scale_pc(self.root, self.scale(), pc)
    }

    fn prompt(&self) -> String {
        let root = self.root_name();
        match self.drill {
            ScaleDrill::FullScale => format!(
                "Play {} {} from {} to {}.",
                root,
                self.scale().name,
                root,
                root
            ),
            ScaleDrill::Degree => format!(
                "Find degree {} of {} {}.",
                self.target_degree + 1,
                root,
                self.scale().name
            ),
        }
    }

    fn scale_midi_notes(&self) -> Vec<u8> {
        let intervals = self.scale().intervals;
        let root_midi = 60 + self.root;
        (0..STEP_COUNT)
            .map(|i| {
                let semitones = if i < 7 { intervals[i] } else { 12 };
                root_midi + semitones
            })
            .collect()
    }

    /// Play the current scale from root to octave on the synth.
    pub fn play_scale(&self) {
        let blocks: Vec<Vec<u8>> = self
            .scale_midi_notes()
            .into_iter()
            .map(|note| vec![note])
            .collect();
        audio::play(&blocks, 0.42);
    }

    fn reset_state(&mut self) {
        self.step = 0;
        self.held.clear();
        self.solved = false;
        self.feedback = self.prompt();
    }

    pub fn set_drill(&mut self, drill: ScaleDrill, cx: &mut Context<Self>) {
        if drill == self.drill {
            return;
        }
        self.drill = drill;
        if drill == ScaleDrill::Degree {
            self.target_degree = rand::random_range(0..7);
        }
        self.reset_state();
        cx.notify();
    }

    pub fn next_degree(&mut self, cx: &mut Context<Self>) {
        let old = self.target_degree;
        let mut degree = rand::random_range(0..7);
        while degree == old {
            degree = rand::random_range(0..7);
        }
        self.target_degree = degree;
        self.reset_state();
        cx.notify();
    }

    /// Set a specific root (used by tests and the simulator).
    pub fn set_root(&mut self, root: u8) {
        self.root = root % 12;
        self.reset_state();
    }

    /// Choose a specific root from the circle of fifths.
    pub fn select_root(&mut self, root: u8, cx: &mut Context<Self>) {
        if root % 12 == self.root {
            return;
        }
        self.set_root(root);
        cx.notify();
    }

    pub fn new_root(&mut self, cx: &mut Context<Self>) {
        let mut root = self.root;
        while root == self.root {
            root = rand::random_range(0..12);
        }
        self.set_root(root);
        cx.notify();
    }

    /// Primary `N` action: next degree in Degree finder, new root otherwise.
    pub fn next_action(&mut self, cx: &mut Context<Self>) {
        if self.drill == ScaleDrill::Degree {
            self.next_degree(cx);
        } else {
            self.new_root(cx);
        }
    }

    /// Select a scale by index (pure state update, no notify).
    pub fn set_scale(&mut self, index: usize) {
        if index >= SCALES.len() || index == self.scale_index {
            return;
        }
        self.scale_index = index;
        self.reset_state();
    }

    pub fn select_scale(&mut self, index: usize, cx: &mut Context<Self>) {
        self.set_scale(index);
        cx.notify();
    }

    /// Apply a MIDI event to the training state (pure, no notify).
    pub fn handle_event(&mut self, event: MidiEvent) {
        match event {
            MidiEvent::NoteOn { note, .. } => {
                let already_held = self.held.contains(&note);
                if !already_held {
                    self.held.push(note);
                    if !self.solved {
                        self.check_note(note);
                    }
                }
            }
            MidiEvent::NoteOff { note } => {
                self.held.retain(|n| *n != note);
            }
        }
    }

    fn check_note(&mut self, note: u8) {
        let played_pc = note % 12;
        let Some(expected_pc) = self.expected_pc() else {
            return;
        };
        if self.drill == ScaleDrill::Degree {
            if played_pc == expected_pc {
                self.solved = true;
                let name = self.note_name_for_pc(played_pc);
                self.feedback = format!("Degree {} is {name} ✓", self.target_degree + 1);
            } else {
                let pcs = theory::scale_pcs(self.root, self.scale());
                let played_degree = pcs.iter().position(|pc| *pc == played_pc);
                self.feedback = match played_degree {
                    Some(idx) if idx < 7 => format!(
                        "That's degree {} — try again for degree {}.",
                        idx + 1,
                        self.target_degree + 1
                    ),
                    _ => format!(
                        "That note isn't in the scale — try degree {}.",
                        self.target_degree + 1
                    ),
                };
            }
            return;
        }
        if played_pc == expected_pc {
            self.step += 1;
            if self.step >= STEP_COUNT {
                self.solved = true;
                self.feedback = format!(
                    "Nice! You played {} {}.",
                    self.root_name(),
                    self.scale().name
                );
            } else {
                let played_name = self.note_name_for_pc(played_pc);
                self.feedback = format!("{played_name} ✓");
            }
        } else {
            let expected_name = self.note_name_for_pc(expected_pc);
            let played_name = self.note_name_for_pc(played_pc);
            self.feedback = format!("Not quite — expected {expected_name}, played {played_name}.");
        }
    }

    pub fn handle_midi_event(&mut self, event: MidiEvent, cx: &mut Context<Self>) {
        self.handle_event(event);
        cx.notify();
    }

    /// Release all held notes (e.g. when a MIDI port disconnects).
    pub fn clear_held(&mut self, cx: &mut Context<Self>) {
        self.held.clear();
        cx.notify();
    }

    // ---- Read-only accessors (used by rendering, tests, and the simulator) ----

    #[cfg(any(test, feature = "sim"))]
    pub fn root(&self) -> u8 {
        self.root
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn scale_index(&self) -> usize {
        self.scale_index
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn drill(&self) -> ScaleDrill {
        self.drill
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn target_degree(&self) -> usize {
        self.target_degree
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn step(&self) -> usize {
        self.step
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn solved(&self) -> bool {
        self.solved
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn held(&self) -> &[u8] {
        &self.held
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn feedback(&self) -> &str {
        &self.feedback
    }

    /// Live prompt explaining what note to play next (or celebrating completion).
    pub fn live_hint(&self) -> String {
        if self.drill == ScaleDrill::Degree {
            if self.solved {
                return "Correct! Press N for another degree, or click New root for a different root."
                    .into();
            }
            return format!(
                "Find degree {} of {} — count up from the root; no target dot on the keys.",
                self.target_degree + 1,
                self.scale().name
            );
        }
        if self.solved {
            return "Scale complete — pick a new root or try another scale.".into();
        }
        let Some(expected_pc) = self.expected_pc() else {
            return String::new();
        };
        format!(
            "Next: {} — {} of {}",
            self.note_name_for_pc(expected_pc),
            self.step + 1,
            STEP_COUNT
        )
    }

    // ---- Rendering ----

    pub fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let root_name = self.root_name();
        let step = self.step;
        let solved = self.solved;
        let drill = self.drill;
        let target_degree = self.target_degree;
        let entity = cx.entity();

        // ---- Header ----
        let header =
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_3xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT))
                                .child("Scales & Modes"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(match drill {
                                    ScaleDrill::FullScale => {
                                        "Play each scale degree in order, from root to octave."
                                    }
                                    ScaleDrill::Degree => {
                                        "Find a named scale degree — count up from the root."
                                    }
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child({
                            let play_entity = entity.clone();
                            action_button(
                                "play-scale",
                                "♪ Play scale",
                                "R",
                                true,
                                move |_, _, cx| {
                                    play_entity.update(cx, |scales, _| scales.play_scale());
                                },
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded_full()
                                .bg(rgb(theme::SURFACE_RAISED))
                                .border_1()
                                .border_color(rgb(theme::BORDER))
                                .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(rgb(
                                    if solved {
                                        theme::SUCCESS
                                    } else {
                                        theme::ACCENT
                                    },
                                )))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::TEXT))
                                        .child(match drill {
                                            ScaleDrill::FullScale => {
                                                format!("{step} / {STEP_COUNT} notes")
                                            }
                                            ScaleDrill::Degree => {
                                                if solved {
                                                    format!("Degree {} ✓", target_degree + 1)
                                                } else {
                                                    format!("Find degree {} / 7", target_degree + 1)
                                                }
                                            }
                                        }),
                                ),
                        ),
                );

        // ---- Root card: circle of fifths ----
        let new_root_entity = entity.clone();
        let scale_notes = self.note_names();
        let circle_widget = circle::render_circle(
            cx,
            self.root,
            circle::LARGE,
            Self::select_root,
            &root_name,
            "ROOT",
        );
        let root_card = div()
            .w(px(248.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(section_label("CIRCLE OF FIFTHS"))
                    .child(
                        div()
                            .id("new-root")
                            .debug_selector(|| "new-root".to_string())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(theme::ACCENT_SOFT))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(0x33426f)))
                            .active(|s| s.opacity(0.85))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT_BRIGHT))
                            .on_click(move |_, _, cx| {
                                new_root_entity.update(cx, |scales, cx| scales.new_root(cx));
                            })
                            .child("↻ New root")
                            .child(shortcut_badge("N", true)),
                    ),
            )
            .child(div().flex().justify_center().w_full().child(circle_widget));

        // ---- Scale picker ----
        let scale_index = self.scale_index;
        let scale_card = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .justify_between()
            .gap_2()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(section_label("SCALE / MODE"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .children(
                                [
                                    (ScaleDrill::FullScale, "Scale run"),
                                    (ScaleDrill::Degree, "Degree finder"),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(i, (kind, label))| {
                                    let entity = entity.clone();
                                    pill(
                                        ("scale-drill", i),
                                        label,
                                        kind == drill,
                                        move |_, _, cx| {
                                            entity.update(cx, |scales, cx| {
                                                scales.set_drill(kind, cx)
                                            });
                                        },
                                    )
                                }),
                            )
                            .when(drill == ScaleDrill::Degree, |this| {
                                let entity = entity.clone();
                                this.child(action_button(
                                    "next-degree",
                                    "↻ Next degree",
                                    "N",
                                    true,
                                    move |_, _, cx| {
                                        entity.update(cx, |scales, cx| scales.next_degree(cx));
                                    },
                                ))
                            }),
                    ),
            )
            .child(div().flex().flex_row().flex_wrap().gap_1().children(
                SCALES.iter().enumerate().map(|(i, scale)| {
                    let selected = i == scale_index;
                    let pill_entity = entity.clone();
                    div()
                        .id(("scale", i))
                        .debug_selector(move || format!("scale-{i}"))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(if selected {
                            theme::ACCENT
                        } else {
                            theme::BORDER
                        }))
                        .bg(rgb(if selected {
                            theme::ACCENT_SOFT
                        } else {
                            theme::SURFACE_RAISED
                        }))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                        .active(|s| s.opacity(0.85))
                        .text_size(px(13.0))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(rgb(if selected {
                            theme::TEXT
                        } else {
                            theme::TEXT_SECONDARY
                        }))
                        .on_click(move |_, _, cx| {
                            pill_entity.update(cx, |scales, cx| {
                                scales.select_scale(i, cx);
                            });
                        })
                        .child(scale.name)
                }),
            ))
            .child(div().flex().flex_row().flex_wrap().gap_1().children(
                scale_notes.into_iter().map(|note| {
                    div()
                        .px(px(6.0))
                        .py_1()
                        .rounded_md()
                        .bg(rgb(theme::SURFACE_RAISED))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(pretty_accidentals(&note))
                }),
            ))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(pretty_accidentals(&format!(
                        "Pattern: {} · Play from {} to {}.",
                        self.scale().pattern(),
                        root_name,
                        root_name
                    ))),
            );

        // ---- Scale on the stave ----
        let names = self.note_names();
        let staff_notes: Vec<StaffScaleNote> = staff::voice_scale(&names)
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| {
                let state = match drill {
                    ScaleDrill::FullScale => {
                        if i < self.step {
                            NoteState::Done
                        } else if i == self.step && !self.solved {
                            NoteState::Current
                        } else {
                            NoteState::Todo
                        }
                    }
                    ScaleDrill::Degree => {
                        if solved && i == target_degree {
                            NoteState::Done
                        } else {
                            NoteState::Todo
                        }
                    }
                };
                StaffScaleNote {
                    name: pitch.name.clone(),
                    pitch,
                    state,
                }
            })
            .collect();

        // ---- Feedback ----
        let hint = self.live_hint();
        let feedback_panel = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_4()
            .p_4()
            .rounded_xl()
            .bg(rgb(if solved {
                theme::SUCCESS_DIM
            } else {
                theme::SURFACE
            }))
            .border_1()
            .border_color(rgb(if solved {
                theme::SUCCESS_BORDER
            } else {
                theme::BORDER
            }))
            .child(
                div()
                    .w(px(40.0))
                    .h(px(40.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(if solved {
                        theme::SUCCESS
                    } else {
                        theme::ACCENT_SOFT
                    }))
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if solved {
                        0x0b1f13
                    } else {
                        theme::ACCENT_BRIGHT
                    }))
                    .child(if solved { "✓" } else { "♪" }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if solved {
                                theme::SUCCESS_BRIGHT
                            } else {
                                theme::TEXT
                            }))
                            .child(pretty_accidentals(&self.feedback)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(pretty_accidentals(&hint)),
                    ),
            );

        // ---- On-screen piano ----
        let expected_pcs: BTreeSet<u8> = if drill == ScaleDrill::FullScale {
            self.expected_pc().into_iter().collect()
        } else {
            BTreeSet::new()
        };
        let valid_pcs = self.scale_pc_set();
        let root = self.root;
        let scale = self.scale();
        let spell_pc = move |pc: u8| theory::spell_scale_pc(root, scale, pc);
        let piano_card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(section_label("ON-SCREEN KEYBOARD"))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(match drill {
                                ScaleDrill::FullScale => {
                                    "Click and hold keys to play · blue dot = next note"
                                }
                                ScaleDrill::Degree => {
                                    "Click and hold keys to play · find the degree, no target dot"
                                }
                            }),
                    ),
            )
            .child(piano::render_piano(
                cx,
                PianoState {
                    held: &self.held,
                    expected_pcs: &expected_pcs,
                    valid_pcs: &valid_pcs,
                    spell_pc: &spell_pc,
                    mark_wrong: true,
                },
                Self::handle_midi_event,
            ));

        div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .px(px(24.0))
            .pb(px(24.0))
            .pt(px(14.0))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_4()
                    .items_stretch()
                    .child(root_card)
                    .child(scale_card),
            )
            .child(staff::render_scale_staff_keyed(
                &staff_notes,
                theory::scale_signature_fifths(self.root, self.scale()),
            ))
            .child(feedback_panel)
            .child(div().flex_1())
            .child(piano_card)
    }
}

fn section_label(text: &'static str) -> impl IntoElement {
    div()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::TEXT_MUTED))
        .child(text)
}

impl Render for ScalesTraining {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d_dorian() -> ScalesTraining {
        ScalesTraining::with(2, 2)
    }

    #[test]
    fn d_dorian_prompt_and_hints() {
        let scales = d_dorian();
        assert_eq!(scales.root(), 2);
        assert_eq!(scales.scale_index(), 2);
        assert_eq!(scales.feedback(), "Play D Dorian from D to D.");
        assert_eq!(scales.live_hint(), "Next: D — 1 of 8");
        assert_eq!(scales.step(), 0);
        assert!(!scales.solved());
        assert_eq!(scales.note_names(), ["D", "E", "F", "G", "A", "B", "C"]);
    }

    #[test]
    fn plays_d_dorian_in_order() {
        let mut scales = d_dorian();
        // Wrong note first: E instead of D.
        scales.handle_event(MidiEvent::NoteOn {
            note: 64,
            velocity: 90,
        });
        assert_eq!(scales.step(), 0);
        assert_eq!(scales.feedback(), "Not quite — expected D, played E.");
        scales.handle_event(MidiEvent::NoteOff { note: 64 });

        let d_dorian = [62u8, 64, 65, 67, 69, 71, 72, 74]; // D4 E4 F4 G4 A4 B4 C5 D5
        for (i, &note) in d_dorian.iter().enumerate() {
            scales.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
            assert_eq!(scales.step(), i + 1);
            scales.handle_event(MidiEvent::NoteOff { note });
        }
        assert!(scales.solved());
        assert_eq!(scales.feedback(), "Nice! You played D Dorian.");
        assert_eq!(
            scales.live_hint(),
            "Scale complete — pick a new root or try another scale."
        );
    }

    #[test]
    fn repeated_held_note_does_not_double_advance() {
        let mut scales = ScalesTraining::with(0, 0); // C major
        scales.handle_event(MidiEvent::NoteOn {
            note: 60,
            velocity: 90,
        });
        assert_eq!(scales.step(), 1);
        // Auto-repeat while the key is still held shouldn't advance or complain.
        scales.handle_event(MidiEvent::NoteOn {
            note: 60,
            velocity: 90,
        });
        assert_eq!(scales.step(), 1);
        assert_eq!(scales.feedback(), "C ✓");
        scales.handle_event(MidiEvent::NoteOff { note: 60 });
        assert!(scales.held().is_empty());
    }

    #[test]
    fn changing_scale_or_root_resets_progress() {
        let mut scales = d_dorian();
        for note in [62u8, 64, 65] {
            scales.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(scales.step(), 3);

        scales.set_scale(1); // Natural Minor
        assert_eq!(scales.scale_index(), 1);
        assert_eq!(scales.step(), 0);
        assert!(scales.held().is_empty());
        assert!(!scales.solved());
        assert_eq!(scales.feedback(), "Play D Natural Minor from D to D.");

        // Same scale is a no-op.
        scales.set_scale(1);
        assert_eq!(scales.scale_index(), 1);

        scales.set_root(10); // Bb
        assert_eq!(scales.root(), 10);
        assert_eq!(scales.step(), 0);
        assert!(!scales.solved());
    }

    #[test]
    fn degree_drill_checks_named_degree() {
        let mut scales = ScalesTraining::with(2, 2); // D Dorian: D E F G A B C
        scales.drill = ScaleDrill::Degree;
        scales.target_degree = 4; // degree 5 = A
        scales.reset_state();
        assert_eq!(scales.feedback(), "Find degree 5 of D Dorian.");
        assert_eq!(scales.expected_pc(), Some(9)); // A
                                                   // Playing E (degree 2) explains which degree it was.
        scales.handle_event(MidiEvent::NoteOn {
            note: 64,
            velocity: 90,
        });
        assert!(!scales.solved());
        assert!(scales.feedback().contains("degree 2"));
        scales.handle_event(MidiEvent::NoteOff { note: 64 });
        // Playing A solves it.
        scales.handle_event(MidiEvent::NoteOn {
            note: 69,
            velocity: 90,
        });
        assert!(scales.solved());
        assert_eq!(scales.feedback(), "Degree 5 is A ✓");
        // Changing drill resets.
        scales.drill = ScaleDrill::FullScale;
        scales.reset_state();
        assert_eq!(scales.feedback(), "Play D Dorian from D to D.");
        assert_eq!(scales.expected_pc(), Some(2));
    }

    #[test]
    fn every_scale_can_be_played_from_every_root() {
        for scale_index in 0..SCALES.len() {
            for root in 0..12u8 {
                let mut scales = ScalesTraining::with(root, scale_index);
                let names = scales.note_names();
                assert_eq!(names.len(), 7);
                let notes: Vec<u8> = (0..STEP_COUNT)
                    .map(|i| 60 + theory::scale_pcs(root, scales.scale())[i % 7])
                    .collect();
                assert_eq!(notes[0] % 12, root);
                assert_eq!(notes[7] % 12, root);
                for &note in &notes {
                    scales.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
                    scales.handle_event(MidiEvent::NoteOff { note });
                }
                assert!(scales.solved());
                assert_eq!(scales.step(), STEP_COUNT);
            }
        }
    }

    #[test]
    fn play_scale_sends_root_to_octave_notes() {
        let scales = ScalesTraining::with(10, 0); // Bb major
        assert_eq!(
            scales.scale_midi_notes(),
            vec![70, 72, 74, 75, 77, 79, 81, 82]
        );
        let d_dorian = ScalesTraining::with(2, 2);
        assert_eq!(
            d_dorian.scale_midi_notes(),
            vec![62, 64, 65, 67, 69, 71, 72, 74]
        );
    }
}
