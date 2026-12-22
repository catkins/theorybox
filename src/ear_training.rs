//! Mode 1: Ear Training.
//!
//! Pick a random key, see a chord progression, play it on your MIDI
//! keyboard (or the on-screen piano). The app listens for note events and
//! confirms each chord as you play it, in order.

use std::collections::BTreeSet;

use gpui::{div, prelude::*, px, relative, rgb, Context, FontWeight, MouseButton, Window};

use crate::midi::MidiEvent;
use crate::theme;
use crate::theory::{self, Chord, Key, Mode};

fn progressions_for(key: &Key) -> &'static [theory::Progression] {
    theory::progressions_for(key.mode)
}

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

fn is_black_key(pc: u8) -> bool {
    matches!(pc % 12, 1 | 3 | 6 | 8 | 10)
}

pub struct EarTraining {
    key: Key,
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
        Self::with_key(Key::random(Mode::Major))
    }

    pub fn with_key(key: Key) -> Self {
        let mut this = Self {
            key,
            progression_index: 0,
            chords: Vec::new(),
            detected: 0,
            detected_on: None,
            held: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.chords = this.chords_for(&key);
        this.feedback = this.prompt();
        this
    }

    fn chords_for(&self, key: &Key) -> Vec<Chord> {
        progressions_for(key)[self.progression_index]
            .degrees
            .iter()
            .map(|d| theory::chord_in_key(key, *d))
            .collect()
    }

    fn prompt(&self) -> String {
        format!(
            "Play {} in {}.",
            progressions_for(&self.key)[self.progression_index].name,
            self.key.label()
        )
    }

    fn reset_state(&mut self) {
        self.detected = 0;
        self.detected_on = None;
        self.held.clear();
        self.solved = false;
        self.feedback = self.prompt();
    }

    /// Set a specific key (used by tests and the simulator). Keeps the current
    /// progression when staying in the same mode; when the mode changes, picks
    /// a progression with the same scale degrees if one exists, else the first.
    pub fn set_key(&mut self, key: Key) {
        let old_degrees = progressions_for(&self.key)[self.progression_index].degrees;
        let new_index = if key.mode == self.key.mode {
            self.progression_index
        } else {
            theory::progressions_for(key.mode)
                .iter()
                .position(|p| p.degrees == old_degrees)
                .unwrap_or(0)
        };
        self.key = key;
        self.progression_index = new_index;
        let chords = self.chords_for(&self.key);
        self.chords = chords;
        self.reset_state();
    }

    pub fn new_key(&mut self, cx: &mut Context<Self>) {
        let key = Key::random_other(&self.key);
        self.set_key(key);
        cx.notify();
    }

    /// Switch between major and minor while keeping the same tonic. Keeps the
    /// progression if the new mode has one with matching degrees.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.key.mode {
            return;
        }
        let old_degrees = progressions_for(&self.key)[self.progression_index].degrees;
        let new_index = theory::progressions_for(mode)
            .iter()
            .position(|p| p.degrees == old_degrees)
            .unwrap_or(0);
        self.key.mode = mode;
        self.progression_index = new_index;
        let chords = self.chords_for(&self.key);
        self.chords = chords;
        self.reset_state();
    }

    pub fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        self.set_mode(self.key.mode.other());
        cx.notify();
    }

    pub fn select_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.set_mode(mode);
        cx.notify();
    }

    /// Select a progression by index (pure state update, no notify).
    pub fn set_progression(&mut self, index: usize) {
        let progressions = progressions_for(&self.key);
        if index >= progressions.len() || index == self.progression_index {
            return;
        }
        self.progression_index = index;
        let chords = self.chords_for(&self.key);
        self.chords = chords;
        self.reset_state();
    }

    pub fn select_progression(&mut self, index: usize, cx: &mut Context<Self>) {
        self.set_progression(index);
        cx.notify();
    }

    /// Apply a MIDI event to the training state (pure, no notify).
    pub fn handle_event(&mut self, event: MidiEvent) {
        match event {
            MidiEvent::NoteOn { note, .. } => {
                if !self.held.contains(&note) {
                    self.held.push(note);
                }
            }
            MidiEvent::NoteOff { note } => {
                self.held.retain(|n| *n != note);
            }
        }
        self.try_detect();
    }

    pub fn handle_midi_event(&mut self, event: MidiEvent, cx: &mut Context<Self>) {
        self.handle_event(event);
        cx.notify();
    }

    /// Release all currently held notes (e.g. when a MIDI port disconnects so
    /// notes don't stay stuck in the held state).
    pub fn clear_held(&mut self, cx: &mut Context<Self>) {
        self.held.clear();
        cx.notify();
    }

    /// Check whether the held notes spell the next expected chord.
    fn try_detect(&mut self) {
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
        let roman = expected.roman.clone();
        let name = expected.name.clone();
        self.detected_on = Some(held_pcs);
        self.detected += 1;
        if self.detected >= self.chords.len() {
            self.solved = true;
            self.feedback = format!(
                "Nice! You played {} in {}.",
                progressions_for(&self.key)[self.progression_index].name,
                self.key.label()
            );
        } else {
            self.feedback = format!("{roman} {name} ✓");
        }
    }

    // ---- Read-only accessors (used by rendering, tests, and the simulator) ----

    #[cfg(any(test, feature = "sim"))]
    pub fn key(&self) -> Key {
        self.key
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn progression_index(&self) -> usize {
        self.progression_index
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn chords(&self) -> &[Chord] {
        &self.chords
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn detected(&self) -> usize {
        self.detected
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

    /// The chord that must be played next, if any.
    pub fn expected(&self) -> Option<&Chord> {
        if self.solved {
            None
        } else {
            self.chords.get(self.detected)
        }
    }

    /// Live prompt explaining what's left to play (or celebrating completion).
    pub fn live_hint(&self) -> String {
        if self.solved {
            return "Progression complete — pick a new key or try another progression.".into();
        }
        let Some(expected) = self.expected() else {
            return String::new();
        };
        if self.held.is_empty() {
            return format!(
                "Next up: {} {} — {}",
                expected.roman,
                expected.name,
                expected.note_names.join(" · ")
            );
        }

        let held_pcs = held_pitch_classes(&self.held);
        let expected_pcs: BTreeSet<u8> = expected.pcs.iter().copied().collect();
        let missing: Vec<&str> = expected
            .pcs
            .iter()
            .filter(|pc| !held_pcs.contains(pc))
            .map(|pc| self.key.spell_pc(*pc))
            .collect();
        let extra: Vec<&str> = held_pcs
            .iter()
            .filter(|pc| !expected_pcs.contains(pc))
            .map(|pc| self.key.spell_pc(*pc))
            .collect();
        let held_names: Vec<&str> = held_pcs.iter().map(|pc| self.key.spell_pc(*pc)).collect();

        match (missing.is_empty(), extra.is_empty()) {
            (true, true) => format!("{} {} — perfect!", expected.roman, expected.name),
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

    // ---- Rendering ----

    fn render_chord_card(&self, index: usize, chord: &Chord) -> gpui::AnyElement {
        let done = index < self.detected;
        let current = index == self.detected && !self.solved;

        let (border, bg, badge_bg, badge_fg, state_label, state_color, roman_color, name_color) =
            if done {
                (
                    theme::SUCCESS_BORDER,
                    theme::SUCCESS_DIM,
                    theme::SUCCESS,
                    0x0b1f13,
                    "DONE",
                    theme::SUCCESS_BRIGHT,
                    theme::TEXT_SECONDARY,
                    theme::TEXT_SECONDARY,
                )
            } else if current {
                (
                    theme::ACCENT,
                    theme::ACCENT_DIM,
                    theme::ACCENT,
                    0x0b1126,
                    "PLAY NOW",
                    theme::ACCENT_BRIGHT,
                    theme::TEXT,
                    theme::ACCENT_BRIGHT,
                )
            } else {
                (
                    theme::BORDER,
                    theme::SURFACE,
                    theme::SURFACE_HOVER,
                    theme::TEXT_MUTED,
                    "UP NEXT",
                    theme::TEXT_MUTED,
                    theme::TEXT_SECONDARY,
                    theme::TEXT_SECONDARY,
                )
            };

        let chip_bg = if done {
            theme::SURFACE
        } else if current {
            theme::ACCENT_SOFT
        } else {
            theme::SURFACE_RAISED
        };
        let chip_text = if done {
            theme::TEXT_MUTED
        } else if current {
            theme::TEXT
        } else {
            theme::TEXT_SECONDARY
        };

        div()
            .flex_1()
            .min_w(px(148.0))
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_xl()
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(bg))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .w(px(24.0))
                            .h(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(badge_bg))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(badge_fg))
                            .child(format!("{}", index + 1)),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(state_color))
                            .child(state_label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(roman_color))
                            .child(chord.roman.clone()),
                    )
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(name_color))
                            .child(chord.name.clone()),
                    ),
            )
            .child(div().flex().flex_row().flex_wrap().gap_1().children(
                chord.note_names.iter().map(|name| {
                    div()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(chip_bg))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(chip_text))
                        .child(name.clone())
                }),
            ))
            .into_any()
    }

    fn render_piano(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let expected_pcs: BTreeSet<u8> = if self.solved {
            BTreeSet::new()
        } else {
            self.expected()
                .map(|c| c.pcs.iter().copied().collect())
                .unwrap_or_default()
        };
        let held_pcs = held_pitch_classes(&self.held);
        let has_expected = self.expected().is_some();
        let key = self.key;

        let white_notes: Vec<u8> = (60..=83u8).filter(|n| !is_black_key(n % 12)).collect();
        let white_width = 1.0 / white_notes.len() as f32;
        let black_width = white_width * 0.62;

        let mut black_positions: Vec<(u8, f32)> = Vec::new();
        let mut whites_before = 0usize;
        for note in 60..=83u8 {
            if is_black_key(note % 12) {
                let left = whites_before as f32 * white_width - black_width / 2.0;
                black_positions.push((note, left));
            } else {
                whites_before += 1;
            }
        }

        let white_keys = white_notes.iter().map(|&note| {
            let pc = note % 12;
            let held = held_pcs.contains(&pc);
            let expected = expected_pcs.contains(&pc);
            let wrong = held && !expected && has_expected;

            let bg = if held {
                if wrong {
                    theme::PIANO_HELD_WRONG
                } else {
                    theme::PIANO_HELD
                }
            } else {
                theme::PIANO_WHITE
            };
            let hover_bg = if held { bg } else { theme::PIANO_WHITE_HOVER };
            let label_color = if held {
                if wrong {
                    0x241a02
                } else {
                    theme::PIANO_HELD_TEXT
                }
            } else if expected {
                0x3d54b8
            } else {
                theme::PIANO_LABEL
            };
            let dot_color = if expected {
                if held {
                    theme::PIANO_HELD_TEXT
                } else {
                    theme::ACCENT
                }
            } else {
                bg
            };

            let note_name = key.spell_pc(pc);
            let label = if pc == 0 {
                format!("{note_name}{}", note / 12 - 1)
            } else {
                note_name.to_string()
            };

            let down_entity = cx.entity();
            let up_entity = cx.entity();
            let out_entity = cx.entity();

            div()
                .id(("piano-white", note as usize))
                .debug_selector(move || format!("piano-{note}"))
                .flex()
                .flex_1()
                .flex_col()
                .items_center()
                .justify_end()
                .gap_1()
                .h_full()
                .pb_2()
                .bg(rgb(bg))
                .border_r_1()
                .border_color(rgb(theme::PIANO_WHITE_BORDER))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(hover_bg)))
                .active(|s| s.opacity(0.92))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    down_entity.update(cx, |ear, cx| {
                        ear.handle_midi_event(
                            MidiEvent::NoteOn {
                                note,
                                velocity: 100,
                            },
                            cx,
                        );
                    });
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    up_entity.update(cx, |ear, cx| {
                        ear.handle_midi_event(MidiEvent::NoteOff { note }, cx);
                    });
                })
                .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                    out_entity.update(cx, |ear, cx| {
                        ear.handle_midi_event(MidiEvent::NoteOff { note }, cx);
                    });
                })
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(rgb(dot_color)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(label_color))
                        .child(label),
                )
        });

        let black_keys = black_positions.into_iter().map(|(note, left)| {
            let pc = note % 12;
            let held = held_pcs.contains(&pc);
            let expected = expected_pcs.contains(&pc);
            let wrong = held && !expected && has_expected;

            let bg = if held {
                if wrong {
                    theme::PIANO_HELD_WRONG
                } else {
                    theme::PIANO_HELD
                }
            } else {
                theme::PIANO_BLACK
            };
            let hover_bg = if held { bg } else { theme::PIANO_BLACK_HOVER };
            let label_color = if held {
                if wrong {
                    0x241a02
                } else {
                    theme::PIANO_HELD_TEXT
                }
            } else if expected {
                theme::ACCENT_BRIGHT
            } else {
                theme::PIANO_BLACK_LABEL
            };

            let down_entity = cx.entity();
            let up_entity = cx.entity();
            let out_entity = cx.entity();

            div()
                .id(("piano-black", note as usize))
                .debug_selector(move || format!("piano-{note}"))
                .absolute()
                .top(px(0.0))
                .left(relative(left))
                .w(relative(black_width))
                .h(relative(0.62))
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .pb_2()
                .rounded_b_md()
                .border_1()
                .border_color(rgb(theme::PIANO_BLACK_BORDER))
                .bg(rgb(bg))
                .occlude()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(hover_bg)))
                .active(|s| s.opacity(0.92))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    down_entity.update(cx, |ear, cx| {
                        ear.handle_midi_event(
                            MidiEvent::NoteOn {
                                note,
                                velocity: 100,
                            },
                            cx,
                        );
                    });
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    up_entity.update(cx, |ear, cx| {
                        ear.handle_midi_event(MidiEvent::NoteOff { note }, cx);
                    });
                })
                .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                    out_entity.update(cx, |ear, cx| {
                        ear.handle_midi_event(MidiEvent::NoteOff { note }, cx);
                    });
                })
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(label_color))
                        .child(key.spell_pc(pc)),
                )
        });

        div()
            .relative()
            .w_full()
            .h(px(156.0))
            .flex()
            .flex_row()
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(theme::BORDER_STRONG))
            .children(white_keys)
            .children(black_keys)
    }

    pub fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.chords.len();
        let detected = self.detected;
        let solved = self.solved;
        let key = self.key;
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
                            .child("Ear Training"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(
                            "Play each chord in order on your MIDI keyboard — or the keys below.",
                        ),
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
                            .child(format!("{detected} / {total} chords")),
                    ),
            );

        // ---- Key card ----
        let new_key_entity = entity.clone();
        let scale_notes = key.scale_note_names();
        let key_card = div()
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
                    .child(section_label("KEY"))
                    .child(
                        div()
                            .id("new-key")
                            .debug_selector(|| "new-key".to_string())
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
                                new_key_entity.update(cx, |ear, cx| ear.new_key(cx));
                            })
                            .child("↻ New key"),
                    ),
            )
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT))
                    .child(key.label()),
            )
            .child(div().flex().flex_row().gap_1().children(
                [Mode::Major, Mode::Minor].into_iter().map(|mode| {
                    let selected = mode == key.mode;
                    let mode_entity = entity.clone();
                    div()
                        .id(("mode", if mode == Mode::Major { 0usize } else { 1usize }))
                        .debug_selector(move || format!("mode-{}", mode.label().to_lowercase()))
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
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
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if selected {
                            theme::ACCENT_BRIGHT
                        } else {
                            theme::TEXT_SECONDARY
                        }))
                        .on_click(move |_, _, cx| {
                            mode_entity.update(cx, |ear, cx| ear.select_mode(mode, cx));
                        })
                        .child(mode.label())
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
            ));

        // ---- Progression picker ----
        let progression_index = self.progression_index;
        let progressions = theory::progressions_for(key.mode);
        let progression_card = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(section_label("PROGRESSION"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .children(progressions.iter().enumerate().map(|(i, p)| {
                        let selected = i == progression_index;
                        let pill_entity = entity.clone();
                        div()
                            .id(("progression", i))
                            .debug_selector(move || format!("progression-{i}"))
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
                                pill_entity.update(cx, |ear, cx| {
                                    ear.select_progression(i, cx)
                                });
                            })
                            .child(p.name)
                    })),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Complete each chord in order. Dots on the keyboard mark the tones to play."),
            );

        // ---- Chord progression ----
        let chord_row = div().flex().flex_row().items_stretch().gap_3().children(
            self.chords.iter().enumerate().flat_map(|(i, chord)| {
                let mut items: Vec<gpui::AnyElement> = vec![self.render_chord_card(i, chord)];
                if i + 1 < self.chords.len() {
                    items.push(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .text_lg()
                            .text_color(rgb(theme::TEXT_FAINT))
                            .child("→")
                            .into_any(),
                    );
                }
                items
            }),
        );

        // ---- Feedback panel ----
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
        let piano_card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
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
                            .child("Click and hold keys to play · blue dot = chord tone"),
                    ),
            )
            .child(self.render_piano(cx));

        div()
            .flex()
            .flex_col()
            .gap_5()
            .size_full()
            .p(px(32.0))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_4()
                    .items_stretch()
                    .child(key_card)
                    .child(progression_card),
            )
            .child(chord_row)
            .child(feedback_panel)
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

impl Render for EarTraining {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theory::Key;

    fn bb_major() -> Key {
        Key::major(10)
    }

    fn c_maj7() -> Chord {
        theory::chord_in_key(&Key::major(0), 0) // C E G B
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

    #[test]
    fn plays_through_ii_v_i() {
        let mut ear = EarTraining::with_key(bb_major());
        assert_eq!(ear.detected(), 0);
        assert!(!ear.solved());
        assert_eq!(ear.chords().len(), 3);
        assert_eq!(ear.chords()[0].name, "Cm7");

        // ii: C Eb G Bb (one at a time, across octaves).
        for note in [60u8, 63, 67, 70] {
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 1);
        assert_eq!(ear.feedback(), "ii Cm7 ✓");

        // Release and play V: F A C Eb.
        for note in [60u8, 63, 67, 70] {
            ear.handle_event(MidiEvent::NoteOff { note });
        }
        for note in [65u8, 69, 72, 75] {
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 2);

        // Release and play I: Bb D F A.
        for note in [65u8, 69, 72, 75] {
            ear.handle_event(MidiEvent::NoteOff { note });
        }
        for note in [58u8, 62, 65, 69] {
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 3);
        assert!(ear.solved());
        assert!(ear.feedback().starts_with("Nice!"));
    }

    #[test]
    fn legato_advances_when_leftover_note_is_released() {
        let mut ear = EarTraining::with_key(bb_major());
        // Start by holding Cm7 (ii).
        for note in [60u8, 63, 67, 70] {
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 1);
        // Keep C and Eb held (both belong to F7 too), add F and A.
        ear.handle_event(MidiEvent::NoteOff { note: 67 }); // release G
        ear.handle_event(MidiEvent::NoteOff { note: 70 }); // release Bb
        ear.handle_event(MidiEvent::NoteOn {
            note: 65,
            velocity: 90,
        }); // F
        ear.handle_event(MidiEvent::NoteOn {
            note: 69,
            velocity: 90,
        }); // A
            // Still holding G? No, released. Held set is C Eb F A = F7.
        assert_eq!(ear.detected(), 2);
    }

    #[test]
    fn wrong_note_does_not_advance() {
        let mut ear = EarTraining::with_key(bb_major());
        for note in [60u8, 63, 67, 70] {
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 1);
        // Hold the detected chord plus an extra wrong note: must not advance.
        ear.handle_event(MidiEvent::NoteOn {
            note: 73,
            velocity: 90,
        }); // C#
        assert_eq!(ear.detected(), 1);
        assert!(!ear.solved());
    }

    #[test]
    fn switching_progression_resets_progress() {
        let mut ear = EarTraining::with_key(bb_major());
        for note in [60u8, 63, 67, 70] {
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 1);
        ear.set_progression(2);
        assert_eq!(ear.progression_index(), 2);
        assert_eq!(ear.detected(), 0);
        assert!(ear.held().is_empty());
        assert_eq!(ear.chords().len(), 4);
        // Selecting the same progression is a no-op.
        ear.set_progression(2);
        assert_eq!(ear.progression_index(), 2);
    }

    #[test]
    fn every_progression_is_valid_in_every_key() {
        for mode in [Mode::Major, Mode::Minor] {
            let progressions = theory::progressions_for(mode);
            for tonic in 0..12u8 {
                let key = Key { tonic, mode };
                for (i, progression) in progressions.iter().enumerate() {
                    let mut ear = EarTraining::with_key(key);
                    ear.set_progression(i);
                    assert_eq!(ear.chords().len(), progression.degrees.len());
                    for chord in ear.chords() {
                        assert_eq!(chord.pcs.len(), 4);
                        assert_eq!(chord.note_names.len(), 4);
                        assert!(!chord.roman.is_empty());
                    }
                }
            }
        }
    }

    #[test]
    fn a_minor_progression_detects_minor_chords() {
        let mut ear = EarTraining::with_key(Key::minor(9)); // A minor, i – iv – V – i
        assert_eq!(ear.key().label(), "A minor");
        let names: Vec<_> = ear.chords().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Am7", "Dm7", "E7", "Am7"]);
        let romans: Vec<_> = ear.chords().iter().map(|c| c.roman.as_str()).collect();
        assert_eq!(romans, ["i", "iv", "V", "i"]);

        // Play Am7: A C E G.
        for note in [57u8, 60, 64, 67] {
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 1);
        assert_eq!(ear.feedback(), "i Am7 ✓");

        // Release and check the V7 hint includes the harmonic-minor G#.
        for note in [57u8, 60, 64, 67] {
            ear.handle_event(MidiEvent::NoteOff { note });
        }
        for note in [50u8, 53, 57, 60] {
            // D F A C = Dm7 (iv)
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 2);
        for note in [50u8, 53, 57, 60] {
            ear.handle_event(MidiEvent::NoteOff { note });
        }
        assert_eq!(ear.live_hint(), "Next up: V E7 — E · G# · B · D");
    }

    #[test]
    fn toggling_mode_keeps_tonic_and_matches_progression_degrees() {
        let mut ear = EarTraining::with_key(bb_major());
        // ii – V – I (degrees 1,4,0) has a minor counterpart: iiø – V – i.
        ear.set_mode(Mode::Minor);
        assert_eq!(ear.key().label(), "Bb minor");
        assert_eq!(ear.progression_index(), 4);
        assert_eq!(ear.chords()[0].roman, "iiø");
        assert_eq!(ear.chords()[0].name, "Cm7b5");
        assert_eq!(ear.chords()[1].name, "F7");
        assert_eq!(ear.chords()[2].name, "Bbm7");
        assert_eq!(ear.detected(), 0);

        ear.set_mode(Mode::Major);
        assert_eq!(ear.key().label(), "Bb major");
        assert_eq!(ear.progression_index(), 0);
        assert_eq!(ear.chords()[0].name, "Cm7");

        // Same mode is a no-op.
        ear.set_progression(3);
        ear.set_mode(Mode::Major);
        assert_eq!(ear.progression_index(), 3);
    }

    #[test]
    fn clearing_held_notes_releases_stuck_notes() {
        let mut ear = EarTraining::with_key(bb_major());
        assert_eq!(ear.key(), bb_major());
        ear.handle_event(MidiEvent::NoteOn {
            note: 60,
            velocity: 90,
        });
        ear.handle_event(MidiEvent::NoteOn {
            note: 63,
            velocity: 90,
        });
        assert_eq!(ear.held().len(), 2);
        ear.held.clear(); // same state mutation as clear_held (context-free)
        assert!(ear.held().is_empty());
        assert_eq!(ear.detected(), 0);
        // Can still play the chord afterwards.
        for note in [60u8, 63, 67, 70] {
            ear.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(ear.detected(), 1);
    }

    #[test]
    fn live_hint_guides_missing_and_extra_notes() {
        let mut ear = EarTraining::with_key(bb_major());
        assert_eq!(ear.live_hint(), "Next up: ii Cm7 — C · Eb · G · Bb");
        ear.handle_event(MidiEvent::NoteOn {
            note: 60,
            velocity: 90,
        }); // C
        ear.handle_event(MidiEvent::NoteOn {
            note: 63,
            velocity: 90,
        }); // Eb
        assert_eq!(ear.live_hint(), "Held C · Eb — add G · Bb");
        ear.handle_event(MidiEvent::NoteOn {
            note: 61,
            velocity: 90,
        }); // Db (wrong)
        assert_eq!(
            ear.live_hint(),
            "Held C · Db · Eb — add G · Bb · release Db"
        );
    }
}
