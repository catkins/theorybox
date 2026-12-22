//! Mode 2: Scales & Modes.
//!
//! Pick a root and a scale, then play its notes in order from root to octave
//! on your MIDI keyboard, the on-screen piano, or the computer keyboard.

use std::collections::BTreeSet;

use gpui::{div, prelude::*, px, rgb, Context, FontWeight, Window};

use crate::midi::MidiEvent;
use crate::piano::{self, PianoState};
use crate::staff::{self, NoteState, StaffScaleNote};
use crate::theme;
use crate::theory::{self, Scale, SCALES};

/// Seven scale degrees plus the octave root.
const STEP_COUNT: usize = 8;

pub struct ScalesTraining {
    root: u8,
    scale_index: usize,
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
        if self.solved || self.step >= STEP_COUNT {
            None
        } else {
            Some(theory::scale_pcs(self.root, self.scale())[self.step % 7])
        }
    }

    fn note_name_for_pc(&self, pc: u8) -> String {
        theory::spell_scale_pc(self.root, self.scale(), pc)
    }

    fn prompt(&self) -> String {
        let root = self.root_name();
        format!(
            "Play {} {} from {} to {}.",
            root,
            self.scale().name,
            root,
            root
        )
    }

    fn reset_state(&mut self) {
        self.step = 0;
        self.held.clear();
        self.solved = false;
        self.feedback = self.prompt();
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
        let entity = cx.entity();

        // ---- Header ----
        let header = div()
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
                            .child("Play each scale degree in order, from root to octave."),
                    ),
            )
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
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .bg(rgb(if solved {
                                theme::SUCCESS
                            } else {
                                theme::ACCENT
                            })),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::TEXT))
                            .child(format!("{step} / {STEP_COUNT} notes")),
                    ),
            );

        // ---- Root card: circle of fifths ----
        let new_root_entity = entity.clone();
        let root_entity = entity.clone();
        let root_pc = self.root;
        let scale_notes = self.note_names();
        let mut circle_nodes: Vec<gpui::AnyElement> = Vec::with_capacity(12);
        for (i, &pc) in theory::CIRCLE_OF_FIFTHS.iter().enumerate() {
            let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 12.0;
            let node_size = 26.0_f32;
            let left = 68.0 + 52.0 * angle.cos() - node_size / 2.0;
            let top = 68.0 + 52.0 * angle.sin() - node_size / 2.0;
            let selected = pc == root_pc;
            let node_entity = root_entity.clone();
            let text_color = if selected {
                theme::ACCENT_BRIGHT
            } else {
                theme::TEXT_SECONDARY
            };
            let natural = matches!(pc, 0 | 2 | 4 | 5 | 7 | 9 | 11);
            let label: gpui::AnyElement = if natural {
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(text_color))
                    .child(theory::SHARP_NAMES[pc as usize])
                    .into_any()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .text_size(px(8.5))
                    .line_height(px(9.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(text_color))
                    .child(theory::SHARP_NAMES[pc as usize])
                    .child(theory::FLAT_NAMES[pc as usize])
                    .into_any()
            };
            circle_nodes.push(
                div()
                    .id(("circle-root", pc as usize))
                    .debug_selector(move || format!("circle-root-{pc}"))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(node_size))
                    .h(px(node_size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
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
                    .on_click(move |_, _, cx| {
                        node_entity.update(cx, |scales, cx| scales.select_root(pc, cx));
                    })
                    .child(label)
                    .into_any(),
            );
        }

        let root_card = div()
            .w(px(248.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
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
                            .child("↻ New root"),
                    ),
            )
            .child(
                div().flex().justify_center().w_full().child(
                    div()
                        .relative()
                        .w(px(136.0))
                        .h(px(136.0))
                        .child(
                            div()
                                .absolute()
                                .left(px(16.0))
                                .top(px(16.0))
                                .w(px(104.0))
                                .h(px(104.0))
                                .rounded_full()
                                .border_1()
                                .border_color(rgb(theme::BORDER_STRONG))
                                .bg(rgb(0x121720)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(0.0))
                                .top(px(0.0))
                                .w(px(136.0))
                                .h(px(136.0))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT))
                                        .child(root_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(9.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child("ROOT"),
                                ),
                        )
                        .children(circle_nodes),
                ),
            );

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
            .child(section_label("SCALE / MODE"))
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
                        .child(note)
                }),
            ))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(format!(
                        "Pattern: {} · Play from {} to {}.",
                        self.scale().pattern(),
                        root_name,
                        root_name
                    )),
            );

        // ---- Scale on the stave ----
        let names = self.note_names();
        let staff_notes: Vec<StaffScaleNote> = staff::voice_scale(&names)
            .into_iter()
            .enumerate()
            .map(|(i, pitch)| {
                let state = if i < self.step {
                    NoteState::Done
                } else if i == self.step && !self.solved {
                    NoteState::Current
                } else {
                    NoteState::Todo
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
                            .child(self.feedback.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(hint),
                    ),
            );

        // ---- On-screen piano ----
        let expected_pcs: BTreeSet<u8> = self.expected_pc().into_iter().collect();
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
                            .child("Click and hold keys to play · blue dot = next note"),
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
            .p(px(24.0))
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
            .child(staff::render_scale_staff(&staff_notes))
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
}
