//! Music notation on a treble staff for chords and scales.
//!
//! Notes are laid out with pure position math (diatonic steps from E4 on the
//! bottom line) and painted with absolutely-positioned elements, so the
//! staves stay crisp and responsive without any external font or SVG assets.

use gpui::{div, prelude::*, px, relative, rgb, rgba, AnyElement, FontWeight};

use crate::theme;
use crate::theory::Chord;

/// Spacing between adjacent staff lines (logical pixels).
pub const LINE_GAP: f32 = 12.0;
/// Half a line gap: the distance between adjacent diatonic steps.
pub const HALF_GAP: f32 = 6.0;
/// Top staff line (F5) y-offset inside the staff container.
pub const STAFF_TOP: f32 = 18.0;
/// Bottom staff line (E4) y-offset inside the staff container.
pub const STAFF_BOTTOM: f32 = 66.0; // STAFF_TOP + 4 * LINE_GAP
/// Height of the chord-progression staff container.
pub const STAFF_H: f32 = 104.0;
/// Height of the scale staff container (leaves room for note names).
pub const SCALE_STAFF_H: f32 = 128.0;

const CLEF_WIDTH: f32 = 36.0;
/// Diatonic position of the middle line (B4): notes on or above it get stems down.
const MIDDLE_LINE_POS: i32 = 4;
/// Diatonic position of E4, the bottom staff line: `4 * 7 + 2`.
const E4_DIATONIC: i32 = 30;
/// Staff line color, slightly brighter than card borders.
const STAFF_LINE: u32 = 0x374258;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteState {
    Done,
    Current,
    Todo,
}

impl NoteState {
    fn note_color(self) -> u32 {
        match self {
            NoteState::Done => theme::SUCCESS,
            NoteState::Current => theme::ACCENT,
            NoteState::Todo => 0x8a96aa,
        }
    }

    fn label_color(self) -> u32 {
        match self {
            NoteState::Done => theme::SUCCESS_BRIGHT,
            NoteState::Current => theme::ACCENT_BRIGHT,
            NoteState::Todo => theme::TEXT_SECONDARY,
        }
    }
}

/// A pitch positioned on the treble staff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaffPitch {
    /// Note name with optional accidental, e.g. `"Bb"`, `"G#"`, `"D"`.
    pub name: String,
    pub octave: u8,
    /// Diatonic position: 0 = E4 (bottom line), 2 = G4, 4 = B4, 6 = D5, 8 = F5.
    pub pos: i32,
}

/// One chord rendered as a stack of notes in a bar of the progression staff.
#[derive(Debug, Clone)]
pub struct StaffChord {
    pub roman: String,
    pub name: String,
    pub note_names: Vec<String>,
    pub pitches: Vec<StaffPitch>,
    pub state: NoteState,
}

/// One note in the scale staff.
#[derive(Debug, Clone)]
pub struct StaffScaleNote {
    pub name: String,
    pub pitch: StaffPitch,
    pub state: NoteState,
}

/// Diatonic letter index (C = 0, D = 1, ... B = 6) from a note name.
pub fn letter_index(name: &str) -> Option<u8> {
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

/// The accidental symbol(s) in a note name, if any (including double accidentals).
pub fn accidental(name: &str) -> Option<&'static str> {
    let mut chars = name.chars();
    chars.next()?;
    match chars.next()? {
        '#' => {
            if chars.next() == Some('#') {
                Some("♯♯")
            } else {
                Some("♯")
            }
        }
        'b' => {
            if chars.next() == Some('b') {
                Some("♭♭")
            } else {
                Some("♭")
            }
        }
        _ => None,
    }
}

/// Diatonic staff position for a spelled note (0 = E4 on the bottom line).
pub fn pitch_position(name: &str, octave: u8) -> Option<i32> {
    Some(octave as i32 * 7 + letter_index(name)? as i32 - E4_DIATONIC)
}

/// Y coordinate of a diatonic position inside a staff container.
pub fn position_y(pos: i32) -> f32 {
    STAFF_BOTTOM - pos as f32 * HALF_GAP
}

/// Pick a register for a root so a chord/scale stays within the staff's
/// comfortable range (root placed between A3 and F#4, depending on letter).
fn root_position(root_name: &str) -> (i32, u8) {
    let pos4 = pitch_position(root_name, 4).unwrap_or(-2);
    if pos4 > 1 {
        (pos4 - 7, 3)
    } else {
        (pos4, 4)
    }
}

/// Recover the octave of a note from its diatonic staff position.
fn octave_for_pos(pos: i32) -> u8 {
    (pos + E4_DIATONIC).div_euclid(7) as u8
}

/// Voice a chord in ascending root-position order near middle C. Chord
/// tones are stacked as diatonic thirds, matching their spelled names.
pub fn voice_chord(chord: &Chord) -> Vec<StaffPitch> {
    let Some(root_name) = chord.note_names.first() else {
        return Vec::new();
    };
    let (root_pos, _) = root_position(root_name);
    chord
        .note_names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let pos = root_pos + i as i32 * 2;
            StaffPitch {
                name: name.clone(),
                octave: octave_for_pos(pos),
                pos,
            }
        })
        .collect()
}

/// Voice a seven-note scale plus its octave root ascending from the root,
/// one diatonic step per degree as spelled by `theory::scale_note_names`.
pub fn voice_scale(names: &[String]) -> Vec<StaffPitch> {
    let Some(root_name) = names.first() else {
        return Vec::new();
    };
    let (root_pos, _) = root_position(root_name);
    (0..8)
        .map(|i| {
            let pos = root_pos + i as i32;
            let name = if i < 7 {
                names.get(i).cloned().unwrap_or_default()
            } else {
                root_name.clone()
            };
            StaffPitch {
                name,
                octave: octave_for_pos(pos),
                pos,
            }
        })
        .collect()
}

fn staff_lines() -> Vec<AnyElement> {
    (0..5)
        .map(|i| {
            div()
                .absolute()
                .left(px(0.0))
                .top(px(STAFF_TOP + i as f32 * LINE_GAP))
                .w_full()
                .h(px(1.0))
                .bg(rgb(STAFF_LINE))
                .into_any()
        })
        .collect()
}

fn clef() -> impl IntoElement {
    div()
        .absolute()
        .left(px(2.0))
        .top(px(-4.0))
        .text_size(px(54.0))
        .line_height(px(52.0))
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(theme::TEXT_SECONDARY))
        .child("𝄞")
}

/// Draw a single note head (with accidental, ledger lines, halo, and optional stem).
fn render_pitch(
    pitch: &StaffPitch,
    x_ratio: f32,
    state: NoteState,
    stem_up: Option<bool>,
    halo: bool,
) -> AnyElement {
    let color = state.note_color();
    let label_color = state.label_color();
    let mut children: Vec<AnyElement> = Vec::new();

    if halo && state == NoteState::Current {
        children.push(
            div()
                .absolute()
                .left(px(-15.0))
                .top(px(-15.0))
                .w(px(30.0))
                .h(px(30.0))
                .rounded_full()
                .bg(rgba(0x6d8cff33))
                .into_any(),
        );
    }

    // Ledger lines below or above the five-line staff.
    if pitch.pos < 0 {
        let mut ledger = -2;
        while ledger >= pitch.pos {
            let dy = (pitch.pos - ledger) as f32 * HALF_GAP;
            children.push(
                div()
                    .absolute()
                    .left(px(-12.0))
                    .top(px(dy - 0.5))
                    .w(px(24.0))
                    .h(px(1.0))
                    .bg(rgb(STAFF_LINE))
                    .into_any(),
            );
            ledger -= 2;
        }
    } else if pitch.pos > 8 {
        let mut ledger = 10;
        while ledger <= pitch.pos {
            let dy = (pitch.pos - ledger) as f32 * HALF_GAP;
            children.push(
                div()
                    .absolute()
                    .left(px(-12.0))
                    .top(px(dy - 0.5))
                    .w(px(24.0))
                    .h(px(1.0))
                    .bg(rgb(STAFF_LINE))
                    .into_any(),
            );
            ledger += 2;
        }
    }

    if let Some(acc) = accidental(&pitch.name) {
        let double = acc.chars().count() > 1;
        children.push(
            div()
                .absolute()
                .left(px(if double { -26.0 } else { -18.0 }))
                .top(px(if double { -8.0 } else { -9.0 }))
                .line_height(px(14.0))
                .text_size(px(if double { 12.0 } else { 14.0 }))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(label_color))
                .child(acc)
                .into_any(),
        );
    }

    if let Some(up) = stem_up {
        let (sx, sy, sh) = if up {
            (5.5, -25.0, 25.0)
        } else {
            (-7.0, 0.0, 25.0)
        };
        children.push(
            div()
                .absolute()
                .left(px(sx))
                .top(px(sy))
                .w(px(1.5))
                .h(px(sh))
                .bg(rgb(color))
                .into_any(),
        );
    }

    children.push(
        div()
            .absolute()
            .left(px(-6.0))
            .top(px(-4.5))
            .w(px(12.0))
            .h(px(9.0))
            .rounded_full()
            .bg(rgb(color))
            .into_any(),
    );

    div()
        .absolute()
        .left(relative(x_ratio))
        .top(px(position_y(pitch.pos)))
        .w(px(0.0))
        .h(px(0.0))
        .children(children)
        .into_any()
}

/// Render a full progression as stacked chords on a treble staff, one chord
/// per bar, with chord symbols above and note names below.
pub fn render_progression_staff(bars: &[StaffChord]) -> impl IntoElement {
    let bar_count = bars.len().max(1);

    let notes_and_symbols: Vec<AnyElement> = bars
        .iter()
        .enumerate()
        .map(|(i, bar)| {
            let is_last = i + 1 == bar_count;
            let notes: Vec<AnyElement> = bar
                .pitches
                .iter()
                .map(|pitch| render_pitch(pitch, 0.44, bar.state, None, false))
                .collect();
            let chord_stem: Option<AnyElement> = if bar.pitches.is_empty() {
                None
            } else {
                let min_y = bar
                    .pitches
                    .iter()
                    .map(|p| position_y(p.pos))
                    .fold(f32::MAX, f32::min);
                let max_y = bar
                    .pitches
                    .iter()
                    .map(|p| position_y(p.pos))
                    .fold(f32::MIN, f32::max);
                let highest_pos = bar.pitches.iter().map(|p| p.pos).max().unwrap_or(0);
                let stem_up = highest_pos <= MIDDLE_LINE_POS;
                let (x, top, height) = if stem_up {
                    let top = min_y - 26.0;
                    (5.5, top, max_y - top)
                } else {
                    (-7.0, min_y, max_y + 26.0 - min_y)
                };
                Some(
                    div()
                        .absolute()
                        .left(relative(0.44))
                        .top(px(0.0))
                        .w(px(0.0))
                        .h(px(0.0))
                        .child(
                            div()
                                .absolute()
                                .left(px(x))
                                .top(px(top))
                                .w(px(1.5))
                                .h(px(height))
                                .bg(rgb(bar.state.note_color())),
                        )
                        .into_any(),
                )
            };
            div()
                .relative()
                .flex_1()
                .h_full()
                .child(
                    div()
                        .absolute()
                        .right(px(0.0))
                        .top(px(STAFF_TOP))
                        .w(px(1.0))
                        .h(px(4.0 * LINE_GAP))
                        .bg(rgb(STAFF_LINE)),
                )
                .when(is_last, |this| {
                    this.child(
                        div()
                            .absolute()
                            .right(px(4.0))
                            .top(px(STAFF_TOP))
                            .w(px(1.0))
                            .h(px(4.0 * LINE_GAP))
                            .bg(rgb(STAFF_LINE)),
                    )
                })
                .children(notes)
                .children(chord_stem)
                .child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(1.0))
                        .w_full()
                        .flex()
                        .justify_center()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(bar.state.label_color()))
                        .child(format!("{} · {}", bar.roman, bar.name)),
                )
                .into_any()
        })
        .collect();

    let staff = div()
        .relative()
        .w_full()
        .h(px(STAFF_H))
        .children(staff_lines())
        .child(clef())
        .child(
            div()
                .absolute()
                .left(px(CLEF_WIDTH))
                .right(px(0.0))
                .top(px(0.0))
                .h(px(STAFF_H))
                .flex()
                .flex_row()
                .children(notes_and_symbols),
        );

    let note_names = div()
        .flex()
        .flex_row()
        .pl(px(CLEF_WIDTH))
        .children(bars.iter().map(|bar| {
            div()
                .flex_1()
                .flex()
                .justify_center()
                .text_size(px(11.0))
                .text_color(rgb(match bar.state {
                    NoteState::Current => theme::ACCENT_BRIGHT,
                    NoteState::Done => theme::SUCCESS_BRIGHT,
                    NoteState::Todo => theme::TEXT_MUTED,
                }))
                .child(bar.note_names.join(" · "))
        }));

    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .rounded_xl()
        .bg(rgb(theme::SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .child(staff)
        .child(note_names)
}

/// Render an ascending scale (seven notes + octave root) on a treble staff.
pub fn render_scale_staff(notes: &[StaffScaleNote]) -> impl IntoElement {
    let count = notes.len().max(1);

    let rendered_notes: Vec<AnyElement> = notes
        .iter()
        .enumerate()
        .map(|(i, note)| {
            let x = (i as f32 + 0.5) / count as f32;
            let stem_up = note.pitch.pos < MIDDLE_LINE_POS;
            render_pitch(&note.pitch, x, note.state, Some(stem_up), true)
        })
        .collect();

    let labels: Vec<AnyElement> = notes
        .iter()
        .enumerate()
        .map(|(i, note)| {
            let x = (i as f32 + 0.5) / count as f32;
            let color = match note.state {
                NoteState::Current => theme::ACCENT_BRIGHT,
                NoteState::Done => theme::SUCCESS_BRIGHT,
                NoteState::Todo => theme::TEXT_MUTED,
            };
            div()
                .absolute()
                .left(relative(x))
                .top(px(108.0))
                .w(px(44.0))
                .ml(px(-22.0))
                .flex()
                .justify_center()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(color))
                .child(note.name.clone())
                .into_any()
        })
        .collect();

    let staff = div()
        .relative()
        .w_full()
        .h(px(SCALE_STAFF_H))
        .children(staff_lines())
        .child(clef())
        .child(
            div()
                .absolute()
                .left(px(CLEF_WIDTH))
                .right(px(0.0))
                .top(px(0.0))
                .h(px(SCALE_STAFF_H))
                .child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(STAFF_TOP))
                        .w(px(1.0))
                        .h(px(4.0 * LINE_GAP))
                        .bg(rgb(STAFF_LINE)),
                )
                .children(rendered_notes)
                .children(labels),
        );

    div()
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
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("SCALE ON THE STAVE"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Follow the notes left to right, root to octave"),
                ),
        )
        .child(staff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theory::{self, Key, SCALES};

    #[test]
    fn pitch_positions_anchor_on_treble_staff() {
        assert_eq!(pitch_position("E", 4), Some(0)); // bottom line
        assert_eq!(pitch_position("G", 4), Some(2));
        assert_eq!(pitch_position("B", 4), Some(4));
        assert_eq!(pitch_position("D", 5), Some(6));
        assert_eq!(pitch_position("F", 5), Some(8)); // top line
        assert_eq!(pitch_position("C", 4), Some(-2)); // middle C ledger
        assert_eq!(position_y(0), STAFF_BOTTOM);
        assert_eq!(position_y(8), STAFF_TOP);
    }

    #[test]
    fn accidentals_are_extracted() {
        assert_eq!(accidental("Bb"), Some("♭"));
        assert_eq!(accidental("G#"), Some("♯"));
        assert_eq!(accidental("F##"), Some("♯♯"));
        assert_eq!(accidental("Dbb"), Some("♭♭"));
        assert_eq!(accidental("D"), None);
        assert_eq!(letter_index("Eb"), Some(2));
        assert_eq!(letter_index("F#"), Some(3));
    }

    #[test]
    fn chord_voicings_stay_on_the_staff_and_ascend() {
        // Bb major ii–V–I.
        let key = Key::major(10);
        for degree in [0usize, 1, 3, 4, 5] {
            let chord = theory::chord_in_key(&key, degree);
            let pitches = voice_chord(&chord);
            assert_eq!(pitches.len(), 4);
            for (i, pitch) in pitches.iter().enumerate() {
                assert!(
                    (-5..=8).contains(&pitch.pos),
                    "{} out of range: pos {}",
                    chord.name,
                    pitch.pos
                );
                if i > 0 {
                    assert!(
                        pitch.pos > pitches[i - 1].pos,
                        "{} should ascend",
                        chord.name
                    );
                }
            }
        }
    }

    #[test]
    fn minor_chord_voicing_places_accidentals_correctly() {
        // A minor i (Am7): A3 C4 E4 G4.
        let key = Key::minor(9);
        let chord = theory::chord_in_key(&key, 0);
        let pitches = voice_chord(&chord);
        let names: Vec<_> = pitches.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["A", "C", "E", "G"]);
        assert_eq!(
            pitches.iter().map(|p| p.pos).collect::<Vec<_>>(),
            vec![-4, -2, 0, 2]
        );
        // E7 (V): E4 G#4 B4 D5 — G# accidental sits on the G4 line.
        let v = theory::chord_in_key(&key, 4);
        let v_pitches = voice_chord(&v);
        assert_eq!(v_pitches[1].name, "G#");
        assert_eq!(v_pitches[1].pos, 2);
    }

    #[test]
    fn scale_voicing_is_ascending_root_to_root() {
        for scale in SCALES {
            for root in 0..12u8 {
                let names = theory::scale_note_names(root, scale);
                let pitches = voice_scale(&names);
                assert_eq!(pitches.len(), 8);
                assert_eq!(pitches[7].pos, pitches[0].pos + 7);
                for pair in pitches.windows(2) {
                    assert!(pair[1].pos > pair[0].pos);
                    assert!(pair[1].octave >= pair[0].octave);
                }
                for pitch in &pitches {
                    assert!(
                        (-5..=8).contains(&pitch.pos),
                        "{} {} pos {} out of range",
                        scale.name,
                        pitch.name,
                        pitch.pos
                    );
                }
            }
        }
    }
}
