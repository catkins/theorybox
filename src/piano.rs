//! Shared on-screen piano keyboard component used by training modes.

use std::collections::BTreeSet;

use gpui_kit::{div, prelude::*, px, relative, rgb, Context, FontWeight, MouseButton};

use crate::midi::MidiEvent;
use crate::theme;
use crate::theory::pretty_accidentals;

fn is_black_key(pc: u8) -> bool {
    matches!(pc % 12, 1 | 3 | 6 | 8 | 10)
}

/// Visual state for the piano.
pub struct PianoState<'a> {
    /// MIDI notes currently held down.
    pub held: &'a [u8],
    /// Pitch classes to mark with an expected-tone dot.
    pub expected_pcs: &'a BTreeSet<u8>,
    /// Pitch classes considered valid; other held notes are flagged amber.
    pub valid_pcs: &'a BTreeSet<u8>,
    /// Spells a pitch class as a note name (respects key/scale spelling).
    pub spell_pc: &'a dyn Fn(u8) -> String,
    /// Whether held notes outside `valid_pcs` should be flagged as wrong.
    pub mark_wrong: bool,
}

/// Render the interactive two-octave piano (C4–B5). Mouse presses and
/// releases call `handle` on the owning view entity.
pub fn render_piano<T: 'static>(
    cx: &mut Context<T>,
    state: PianoState<'_>,
    handle: fn(&mut T, MidiEvent, &mut Context<T>),
) -> impl IntoElement {
    let held_pcs: BTreeSet<u8> = state.held.iter().map(|n| n % 12).collect();
    let spell_pc = state.spell_pc;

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
        let expected = state.expected_pcs.contains(&pc);
        let wrong = held && state.mark_wrong && !state.valid_pcs.contains(&pc);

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

        let note_name = pretty_accidentals(&spell_pc(pc));
        let label = if pc == 0 {
            format!("{note_name}{}", note / 12 - 1)
        } else {
            note_name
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
                crate::audio::play_note(note);
                down_entity.update(cx, |view, cx| {
                    handle(
                        view,
                        MidiEvent::NoteOn {
                            note,
                            velocity: 100,
                        },
                        cx,
                    );
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_entity.update(cx, |view, cx| {
                    handle(view, MidiEvent::NoteOff { note }, cx);
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                out_entity.update(cx, |view, cx| {
                    handle(view, MidiEvent::NoteOff { note }, cx);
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
        let expected = state.expected_pcs.contains(&pc);
        let wrong = held && state.mark_wrong && !state.valid_pcs.contains(&pc);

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
                crate::audio::play_note(note);
                down_entity.update(cx, |view, cx| {
                    handle(
                        view,
                        MidiEvent::NoteOn {
                            note,
                            velocity: 100,
                        },
                        cx,
                    );
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_entity.update(cx, |view, cx| {
                    handle(view, MidiEvent::NoteOff { note }, cx);
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                out_entity.update(cx, |view, cx| {
                    handle(view, MidiEvent::NoteOff { note }, cx);
                });
            })
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(label_color))
                    .child(pretty_accidentals(&spell_pc(pc))),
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
