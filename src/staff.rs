//! Music notation on a treble staff for chords and scales.
//!
//! Notes are laid out with pure position math (diatonic steps from E4 on the
//! bottom line) and painted with absolutely-positioned elements, so the
//! staves stay crisp and responsive without any external font or SVG assets.

use gpui_kit::{div, prelude::*, px, relative, rgb, rgba, AnyElement, FontWeight};

use crate::theme;
use crate::theory::{pretty_accidentals, Chord};

/// Register the bundled Bravura SMuFL music engraving font with gpui.
pub fn load_fonts(cx: &gpui_kit::App) {
    let _ = cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(
        &include_bytes!("../assets/fonts/TheoryBoxNotation.otf")[..],
    )]);
}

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
pub const SCALE_STAFF_H: f32 = 120.0;

const CLEF_WIDTH: f32 = 36.0;
/// SMuFL convention: 1 em = 4 staff spaces, and the glyph baseline is the
/// vertical origin of noteheads/accidentals/clefs.
const BRAVURA_SIZE: f32 = LINE_GAP * 4.0;
/// Bravura's OS/2 metrics are symmetric, so with a 1em line box the baseline
/// sits at half the box height.
const BRAVURA_BASELINE: f32 = BRAVURA_SIZE / 2.0;
const CLEF_GLYPH: &str = "\u{E050}";
const NOTEHEAD_BLACK_GLYPH: &str = "\u{E0A4}";
/// Half of the SMuFL noteheadBlack advance width (1.18 staff spaces).
const NOTEHEAD_HALF_WIDTH: f32 = 1.18 * LINE_GAP / 2.0;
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

/// A SMuFL accidental glyph and its bounding box in staff spaces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Accidental {
    pub glyph: &'static str,
    pub width: f32,
    /// Vertical extents relative to the note's baseline (staff spaces).
    pub top: f32,
    pub bottom: f32,
}

/// Parse a spelled note name into its diatonic letter index and accidental
/// alteration (`#` = +1, `b` = -1; double accidentals supported).
pub fn pitch_spelling(name: &str) -> Option<(u8, i8)> {
    let mut chars = name.chars();
    let letter = letter_index(&chars.next()?.to_string())?;
    let mut alteration = 0i8;
    for c in chars {
        match c {
            '#' => alteration += 1,
            'b' => alteration -= 1,
            _ => return None,
        }
    }
    if alteration.abs() > 2 {
        return None;
    }
    Some((letter, alteration))
}

const NATURAL: Accidental = Accidental {
    glyph: "\u{E261}",
    width: 0.98,
    top: 1.4,
    bottom: -1.392,
};
const SHARP: Accidental = Accidental {
    glyph: "\u{E262}",
    width: 0.996,
    top: 1.4,
    bottom: -1.392,
};
const DOUBLE_SHARP: Accidental = Accidental {
    glyph: "\u{E263}",
    width: 0.988,
    top: 0.508,
    bottom: -0.5,
};
const FLAT: Accidental = Accidental {
    glyph: "\u{E260}",
    width: 0.904,
    top: 1.756,
    bottom: -0.7,
};
const DOUBLE_FLAT: Accidental = Accidental {
    glyph: "\u{E264}",
    width: 1.644,
    top: 1.748,
    bottom: -0.7,
};

/// Look up the Bravura glyph for a note name's explicit accidental, if any.
pub fn accidental_info(name: &str) -> Option<Accidental> {
    let (_, alteration) = pitch_spelling(name)?;
    match alteration {
        2 => Some(DOUBLE_SHARP),
        1 => Some(SHARP),
        -1 => Some(FLAT),
        -2 => Some(DOUBLE_FLAT),
        _ => None,
    }
}

/// Key signature state for staff rendering: number of sharps/flats and the
/// resulting alteration for each diatonic letter (C..B).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySignature {
    pub fifths: i8,
    pub alterations: [i8; 7],
}

impl KeySignature {
    pub fn from_fifths(fifths: i8) -> Self {
        let fifths = fifths.clamp(-7, 7);
        Self {
            fifths,
            alterations: crate::theory::key_signature_alterations(fifths),
        }
    }

    pub fn count(&self) -> usize {
        self.fifths.unsigned_abs() as usize
    }

    /// Width reserved between clef and note content for the key-signature
    /// glyphs.
    pub fn width(&self) -> f32 {
        if self.count() == 0 {
            0.0
        } else {
            let spacing = if self.fifths > 0 { 9.2 } else { 10.4 };
            7.0 + self.count() as f32 * spacing
        }
    }

    /// Accidental that should be printed next to a note in this key, or `None`
    /// when the key signature already implies the note's pitch.
    pub fn displayed_accidental(&self, name: &str) -> Option<Accidental> {
        let (letter, alteration) = pitch_spelling(name)?;
        let key_alteration = self.alterations[letter as usize];
        if alteration == key_alteration {
            return None;
        }
        // A natural in a key that alters that letter cancels the signature.
        if alteration == 0 && key_alteration != 0 {
            return Some(NATURAL);
        }
        let delta = alteration - key_alteration;
        match delta {
            2 => Some(DOUBLE_SHARP),
            1 => Some(SHARP),
            -1 => Some(FLAT),
            -2 => Some(DOUBLE_FLAT),
            _ => accidental_info(name),
        }
    }
}

fn render_key_signature(key: KeySignature) -> (f32, Vec<AnyElement>) {
    let count = key.count();
    if count == 0 {
        return (0.0, Vec::new());
    }
    // Standard treble-clef positions for the sharp and flat orders.
    const SHARP_POSITIONS: [i32; 7] = [8, 5, 9, 6, 3, 7, 4];
    const FLAT_POSITIONS: [i32; 7] = [4, 7, 3, 6, 2, 5, 1];
    let (glyph, positions, spacing) = if key.fifths > 0 {
        (SHARP.glyph, SHARP_POSITIONS, 9.2)
    } else {
        (FLAT.glyph, FLAT_POSITIONS, 10.4)
    };
    let glyphs = positions
        .iter()
        .take(count)
        .enumerate()
        .map(|(i, pos)| {
            div()
                .absolute()
                .left(px(CLEF_WIDTH + 4.0 + i as f32 * spacing))
                .top(px(position_y(*pos) - BRAVURA_BASELINE))
                .child(music_glyph(glyph, theme::TEXT_SECONDARY))
                .into_any()
        })
        .collect();
    (count as f32 * spacing + 6.0, glyphs)
}

/// Lay out and render key signature glyphs at the start of a staff.
fn key_signature_layer(key: KeySignature) -> Vec<AnyElement> {
    render_key_signature(key).1
}

fn music_glyph(glyph: &'static str, color: u32) -> impl IntoElement {
    div()
        .font_family("TheoryBox Notation")
        .text_size(px(BRAVURA_SIZE))
        .line_height(px(BRAVURA_SIZE))
        .text_color(rgb(color))
        .child(glyph)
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

/// Position a single spelled note on the staff (nice octave for a reference).
pub fn single_pitch(name: &str) -> Option<StaffPitch> {
    let (pos, _) = root_position(name);
    Some(StaffPitch {
        name: name.to_string(),
        octave: octave_for_pos(pos),
        pos,
    })
}

fn staff_lines() -> Vec<AnyElement> {
    (0..5)
        .map(|i| {
            div()
                .absolute()
                .left(px(0.0))
                .top(px(STAFF_TOP + i as f32 * LINE_GAP - 0.6))
                .w_full()
                .h(px(1.2))
                .bg(rgb(STAFF_LINE))
                .into_any()
        })
        .collect()
}

fn clef() -> impl IntoElement {
    // The SMuFL treble clef origin sits on the G4 line (second line up).
    let g4_line_y = STAFF_BOTTOM - 2.0 * HALF_GAP;
    div()
        .absolute()
        .left(px(2.0))
        .top(px(g4_line_y - BRAVURA_BASELINE))
        .w(px(40.0))
        .child(music_glyph(CLEF_GLYPH, theme::TEXT_SECONDARY))
}

/// Draw a single note head (with accidental, ledger lines, halo, and optional stem).
fn render_pitch(
    pitch: &StaffPitch,
    x_ratio: f32,
    state: NoteState,
    stem_up: Option<bool>,
    halo: bool,
    accidental_left: Option<f32>,
    key: KeySignature,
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
                    .top(px(dy - 0.6))
                    .w(px(24.0))
                    .h(px(1.2))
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
                    .top(px(dy - 0.6))
                    .w(px(24.0))
                    .h(px(1.2))
                    .bg(rgb(STAFF_LINE))
                    .into_any(),
            );
            ledger += 2;
        }
    }

    if let Some(info) = key.displayed_accidental(&pitch.name) {
        let left =
            accidental_left.unwrap_or_else(|| -NOTEHEAD_HALF_WIDTH - 2.0 - info.width * LINE_GAP);
        children.push(
            div()
                .absolute()
                .left(px(left))
                .top(px(-BRAVURA_BASELINE))
                .child(music_glyph(info.glyph, label_color))
                .into_any(),
        );
    }

    if let Some(up) = stem_up {
        let (sx, sy, sh) = if up {
            (6.3, -28.0, 26.0)
        } else {
            (-7.1, 2.0, 26.0)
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
            .left(px(-NOTEHEAD_HALF_WIDTH))
            .top(px(-BRAVURA_BASELINE))
            .child(music_glyph(NOTEHEAD_BLACK_GLYPH, color))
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

/// Lay out and render one bar's chord notes, staggering accidentals into
/// separate columns when their glyphs would collide vertically.
fn render_chord_pitches(bar: &StaffChord, x_ratio: f32, key: KeySignature) -> Vec<AnyElement> {
    let mut order: Vec<(usize, f32, f32)> = bar
        .pitches
        .iter()
        .enumerate()
        .filter_map(|(i, pitch)| {
            let info = key.displayed_accidental(&pitch.name)?;
            let y = position_y(pitch.pos);
            Some((i, y - info.top * LINE_GAP, y - info.bottom * LINE_GAP))
        })
        .collect();
    order.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

    let mut columns: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut column_of: Vec<Option<usize>> = vec![None; bar.pitches.len()];
    for (i, top, bottom) in order {
        let mut col = 0;
        loop {
            while columns.len() <= col {
                columns.push(Vec::new());
            }
            let clash = columns[col]
                .iter()
                .any(|(t, b)| !(bottom + 1.0 < *t || top - 1.0 > *b));
            if !clash {
                columns[col].push((top, bottom));
                column_of[i] = Some(col);
                break;
            }
            col += 1;
        }
    }

    let mut column_widths: Vec<f32> = vec![0.0; columns.len()];
    for (i, pitch) in bar.pitches.iter().enumerate() {
        if let (Some(col), Some(info)) = (column_of[i], key.displayed_accidental(&pitch.name)) {
            column_widths[col] = column_widths[col].max(info.width * LINE_GAP);
        }
    }

    bar.pitches
        .iter()
        .enumerate()
        .map(|(i, pitch)| {
            let accidental_left = column_of[i].map(|col| {
                let info = key.displayed_accidental(&pitch.name).unwrap();
                let prior: f32 = column_widths.iter().take(col).map(|w| w + 2.0).sum();
                -NOTEHEAD_HALF_WIDTH - 2.0 - prior - info.width * LINE_GAP
            });
            render_pitch(pitch, x_ratio, bar.state, None, false, accidental_left, key)
        })
        .collect()
}

fn staff_prefix(key: KeySignature, time_signature: Option<&str>) -> (f32, Vec<AnyElement>) {
    let mut layers = key_signature_layer(key);
    let mut content_left = CLEF_WIDTH + key.width() + 2.0;
    if let Some(sig) = time_signature {
        let (numerator, denominator) = sig.split_once('/').unwrap_or((sig, "4"));
        let ts_left = CLEF_WIDTH + key.width() + 2.0;
        layers.push(
            div()
                .absolute()
                .left(px(ts_left))
                .top(px(STAFF_TOP))
                .w(px(23.0))
                .h(px(4.0 * LINE_GAP))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(numerator.to_string()),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(denominator.to_string()),
                )
                .into_any(),
        );
        content_left += 25.0;
    }
    (content_left, layers)
}

/// Render the staff body for chord bars (without an outer card), including key
/// signature glyphs and note names. Used by both the shared progression staff
/// and Teacher `Staff` components.
pub fn render_progression_staff_body(
    bars: &[StaffChord],
    fifths: i8,
    time_signature: Option<&str>,
) -> AnyElement {
    let key = KeySignature::from_fifths(fifths);
    let (content_left, prefix) = staff_prefix(key, time_signature);
    let bar_count = bars.len().max(1);
    let note_ratio = if bar_count == 1 { 0.5 } else { 0.44 };

    let notes_and_symbols: Vec<AnyElement> = bars
        .iter()
        .enumerate()
        .map(|(i, bar)| {
            let is_last = i + 1 == bar_count;
            let notes: Vec<AnyElement> = render_chord_pitches(bar, note_ratio, key);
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
                    let top = min_y - 28.0;
                    (6.3, top, max_y + 1.0 - top)
                } else {
                    (-7.1, min_y - 1.0, max_y + 28.0 - (min_y - 1.0))
                };
                Some(
                    div()
                        .absolute()
                        .left(relative(note_ratio))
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
                        .child(pretty_accidentals(&format!("{} · {}", bar.roman, bar.name))),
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
        .children(prefix)
        .child(
            div()
                .absolute()
                .left(px(content_left))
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
        .pl(px(content_left))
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
                .child(pretty_accidentals(&bar.note_names.join(" · ")))
        }));

    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(staff)
        .child(note_names)
        .into_any_element()
}

fn render_progression_card(body: AnyElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_4()
        .rounded_xl()
        .bg(rgb(theme::SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .child(body)
}

/// Render a full progression as stacked chords on a treble staff, one chord
/// per bar, with chord symbols above and note names below.
pub fn render_progression_staff(bars: &[StaffChord]) -> impl IntoElement {
    render_progression_card(render_progression_staff_body(bars, 0, None))
}

/// Progression staff with explicit key-signature glyphs.
#[allow(dead_code)]
pub fn render_progression_staff_keyed(
    bars: &[StaffChord],
    fifths: i8,
    time_signature: Option<&str>,
) -> impl IntoElement {
    render_progression_card(render_progression_staff_body(bars, fifths, time_signature))
}

/// Render a melody/scale note staff body (without an outer card), with key
/// signature glyphs, optional time signature and optional note-name labels.
pub fn render_note_staff_body(
    notes: &[StaffScaleNote],
    fifths: i8,
    time_signature: Option<&str>,
    show_labels: bool,
) -> AnyElement {
    let key = KeySignature::from_fifths(fifths);
    let (content_left, prefix) = staff_prefix(key, time_signature);
    let count = notes.len().max(1);
    let labels_visible = show_labels && notes.len() <= 16;

    let rendered_notes: Vec<AnyElement> = notes
        .iter()
        .enumerate()
        .map(|(i, note)| {
            let x = (i as f32 + 0.5) / count as f32;
            let stem_up = note.pitch.pos < MIDDLE_LINE_POS;
            render_pitch(&note.pitch, x, note.state, Some(stem_up), true, None, key)
        })
        .collect();

    let labels: Vec<AnyElement> = if labels_visible {
        notes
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
                    .top(px(104.0))
                    .w(px(44.0))
                    .ml(px(-22.0))
                    .flex()
                    .justify_center()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(color))
                    .child(pretty_accidentals(&note.name))
                    .into_any()
            })
            .collect()
    } else {
        Vec::new()
    };

    let staff = div()
        .relative()
        .w_full()
        .h(px(SCALE_STAFF_H))
        .children(staff_lines())
        .child(clef())
        .children(prefix)
        .child(
            div()
                .absolute()
                .left(px(content_left))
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

    staff.into_any_element()
}

/// Render an ascending scale (seven notes + octave root) on a treble staff,
/// with explicit key signature glyphs and note names.
pub fn render_scale_staff_keyed(notes: &[StaffScaleNote], fifths: i8) -> impl IntoElement {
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
        .child(render_note_staff_body(notes, fifths, None, true))
}

/// Render an ascending scale (seven notes + octave root) on a treble staff.
#[allow(dead_code)]
pub fn render_scale_staff(notes: &[StaffScaleNote]) -> impl IntoElement {
    render_scale_staff_keyed(notes, 0)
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
    fn accidentals_map_to_smufl_glyphs() {
        assert_eq!(accidental_info("Bb").unwrap().glyph, "\u{E260}");
        assert_eq!(accidental_info("G#").unwrap().glyph, "\u{E262}");
        assert_eq!(accidental_info("F##").unwrap().glyph, "\u{E263}");
        assert_eq!(accidental_info("Dbb").unwrap().glyph, "\u{E264}");
        assert!(accidental_info("D").is_none());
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

    #[test]
    fn key_signatures_suppress_diatonic_accidentals_and_show_chromatic_ones() {
        let bb = KeySignature::from_fifths(-2);
        assert_eq!(bb.alterations, [0, 0, -1, 0, 0, 0, -1]);
        assert!(bb.displayed_accidental("Bb").is_none());
        assert!(bb.displayed_accidental("Eb").is_none());
        assert_eq!(bb.displayed_accidental("B").unwrap().glyph, "\u{E261}");
        assert_eq!(bb.displayed_accidental("E").unwrap().glyph, "\u{E261}");
        assert_eq!(bb.displayed_accidental("F#").unwrap().glyph, "\u{E262}");
        assert!(bb.width() > 0.0);

        let d = KeySignature::from_fifths(2);
        assert!(d.displayed_accidental("F#").is_none());
        assert!(d.displayed_accidental("C#").is_none());
        assert_eq!(d.displayed_accidental("F").unwrap().glyph, "\u{E261}");
        assert_eq!(d.displayed_accidental("G#").unwrap().glyph, "\u{E262}");

        let gb = KeySignature::from_fifths(-6);
        assert!(gb.displayed_accidental("Gb").is_none());
        assert!(gb.displayed_accidental("Cb").is_none());
        assert_eq!(gb.displayed_accidental("C").unwrap().glyph, "\u{E261}");
        assert_eq!(gb.displayed_accidental("F#").unwrap().glyph, "\u{E262}");

        let c = KeySignature::from_fifths(0);
        assert_eq!(c.width(), 0.0);
        assert_eq!(c.displayed_accidental("F#").unwrap().glyph, "\u{E262}");
        assert_eq!(c.displayed_accidental("Bb").unwrap().glyph, "\u{E260}");
    }
}
