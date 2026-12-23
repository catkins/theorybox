#![allow(dead_code)] // test/simulator accessors are compiled conditionally
//! Voice-leading trainer: connect chords in a progression with smooth voices.

use std::collections::BTreeSet;

use gpui_kit::{div, prelude::*, px, rgb, Context, FontWeight, Window};

use crate::exercise::{
    action_button, feedback_panel, page_header, piano_card, pill, section_label,
};
use crate::midi::MidiEvent;
use crate::piano::PianoState;
use crate::staff::{self, NoteState, StaffChord};
use crate::theme;
use crate::theory::{self, pretty_accidentals, Chord, Key};

pub const MAX_VOICE_MOVE: u8 = 2;

pub struct VlProgression {
    pub name: &'static str,
    pub degrees: &'static [usize],
}

pub const VL_PROGRESSIONS: &[VlProgression] = &[
    VlProgression {
        name: "ii – V – I",
        degrees: &[1, 4, 0],
    },
    VlProgression {
        name: "vi – ii – V – I",
        degrees: &[5, 1, 4, 0],
    },
    VlProgression {
        name: "I – vi – ii – V",
        degrees: &[0, 5, 1, 4],
    },
];

fn permute_cost(order: &mut [usize], k: usize, prev: &[u8], next: &[u8], best: &mut (u8, u16)) {
    if k == order.len() {
        let mut max_move = 0u8;
        let mut sum = 0u16;
        for (i, &j) in order.iter().enumerate() {
            let d = (prev[i] as i32 - next[j] as i32).unsigned_abs() as u8;
            max_move = max_move.max(d);
            sum += d as u16;
        }
        if (max_move, sum) < *best {
            *best = (max_move, sum);
        }
        return;
    }
    for i in k..order.len() {
        order.swap(k, i);
        permute_cost(order, k + 1, prev, next, best);
        order.swap(k, i);
    }
}

/// Best matching of voices between two equal-sized chords: (max movement,
/// total movement) in semitones, minimised lexicographically over all voice
/// pairings.
pub fn voice_leading_cost(prev: &[u8], next: &[u8]) -> (u8, u16) {
    let n = prev.len().min(next.len());
    if n == 0 || prev.len() != next.len() {
        return (u8::MAX, u16::MAX);
    }
    let mut order: Vec<usize> = (0..n).collect();
    let mut best = (u8::MAX, u16::MAX);
    permute_cost(&mut order, 0, &prev[..n], &next[..n], &mut best);
    best
}

pub struct VoiceLeading {
    key: Key,
    progression_index: usize,
    chords: Vec<Chord>,
    detected: usize,
    held: Vec<u8>,
    accepted: Vec<Vec<u8>>,
    feedback: String,
    solved: bool,
}

impl VoiceLeading {
    pub fn new() -> Self {
        let mut this = Self {
            key: Key::major(rand::random_range(0..12)),
            progression_index: rand::random_range(0..VL_PROGRESSIONS.len()),
            chords: Vec::new(),
            detected: 0,
            held: Vec::new(),
            accepted: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.rebuild();
        this
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn with_target(key: Key, progression_index: usize) -> Self {
        let mut this = Self {
            key: Key::major(0),
            progression_index: 0,
            chords: Vec::new(),
            detected: 0,
            held: Vec::new(),
            accepted: Vec::new(),
            feedback: String::new(),
            solved: false,
        };
        this.set_exercise(key, progression_index);
        this
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn set_exercise(&mut self, key: Key, progression_index: usize) {
        self.key = Key::major(key.tonic);
        self.progression_index = progression_index.min(VL_PROGRESSIONS.len() - 1);
        self.rebuild();
    }

    fn progression(&self) -> &'static VlProgression {
        &VL_PROGRESSIONS[self.progression_index]
    }

    fn rebuild(&mut self) {
        self.chords = self
            .progression()
            .degrees
            .iter()
            .map(|d| theory::chord_in_key(&self.key, *d))
            .collect();
        self.reset();
    }

    fn prompt(&self) -> String {
        format!(
            "Voice-lead {} in {} — keep every voice within {} semitones.",
            self.progression().name,
            self.key.label(),
            MAX_VOICE_MOVE
        )
    }

    fn reset(&mut self) {
        self.detected = 0;
        self.held.clear();
        self.accepted.clear();
        self.solved = false;
        self.feedback = self.prompt();
    }

    pub fn new_exercise(&mut self, cx: &mut Context<Self>) {
        let old = self.key.tonic;
        let mut tonic = rand::random_range(0..12);
        while tonic == old {
            tonic = rand::random_range(0..12);
        }
        self.key = Key::major(tonic);
        self.progression_index = rand::random_range(0..VL_PROGRESSIONS.len());
        self.rebuild();
        cx.notify();
    }

    pub fn select_progression(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.set_progression_index(index) {
            cx.notify();
        }
    }

    /// Pure progression switch; returns whether progress changed.
    pub fn set_progression_index(&mut self, index: usize) -> bool {
        if index >= VL_PROGRESSIONS.len() || index == self.progression_index {
            return false;
        }
        self.progression_index = index;
        self.rebuild();
        true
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
        let Some(expected) = self.chords.get(self.detected) else {
            return;
        };
        let expected_pcs: BTreeSet<u8> = expected.pcs.iter().copied().collect();
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        if held_pcs != expected_pcs {
            return;
        }
        if self.held.len() != expected.pcs.len() {
            self.feedback = format!(
                "Use four distinct notes — one voice per chord tone of {}.",
                expected.roman
            );
            return;
        }
        let mut notes = self.held.clone();
        notes.sort_unstable();
        if let Some(prev) = self.accepted.last() {
            let (max_move, _) = voice_leading_cost(prev, &notes);
            if max_move > MAX_VOICE_MOVE {
                self.feedback = format!(
                    "Chord tones are right, but the voices jump up to {} semitones — aim for ≤ {} per voice.",
                    max_move, MAX_VOICE_MOVE
                );
                return;
            }
        }
        self.accepted.push(notes);
        let roman = expected.roman.clone();
        let name = expected.name.clone();
        self.detected += 1;
        if self.detected >= self.chords.len() {
            self.solved = true;
            self.feedback = format!(
                "Nice! You voice-led {} in {}.",
                self.progression().name,
                self.key.label()
            );
        } else {
            let next = &self.chords[self.detected];
            self.feedback = format!(
                "{roman} {name} ✓ — move smoothly to {} {}.",
                next.roman, next.name
            );
        }
    }

    pub fn clear_held(&mut self, cx: &mut Context<Self>) {
        self.held.clear();
        cx.notify();
    }

    // ---- Accessors (tests/simulator) ----

    #[cfg(any(test, feature = "sim"))]
    pub fn detected(&self) -> usize {
        self.detected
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
    pub fn target_pcs(&self, index: usize) -> Vec<u8> {
        self.chords
            .get(index)
            .map(|c| c.pcs.clone())
            .unwrap_or_default()
    }

    pub fn live_hint(&self) -> String {
        if self.solved {
            return "Progression complete — try another key or progression.".into();
        }
        let Some(expected) = self.chords.get(self.detected) else {
            return String::new();
        };
        let name_for = |pc: u8| -> String {
            expected
                .pcs
                .iter()
                .position(|p| *p == pc)
                .map(|i| expected.note_names[i].clone())
                .unwrap_or_else(|| self.key.spell_pc(pc).to_string())
        };
        let lead = if self.detected == 0 {
            format!(
                "Start with {} {} — {}",
                expected.roman,
                expected.name,
                expected.note_names.join(" · ")
            )
        } else {
            format!(
                "Next: {} {} — connect each voice within {} semitones",
                expected.roman, expected.name, MAX_VOICE_MOVE
            )
        };
        if self.held.is_empty() {
            return lead;
        }
        let expected_pcs: BTreeSet<u8> = expected.pcs.iter().copied().collect();
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        let missing: Vec<String> = expected
            .pcs
            .iter()
            .filter(|pc| !held_pcs.contains(pc))
            .map(|pc| name_for(*pc))
            .collect();
        let extra: Vec<String> = held_pcs
            .iter()
            .filter(|pc| !expected_pcs.contains(pc))
            .map(|pc| name_for(*pc))
            .collect();
        let held_names: Vec<String> = held_pcs.iter().map(|pc| name_for(*pc)).collect();
        match (missing.is_empty(), extra.is_empty()) {
            (true, true) => format!(
                "Right notes — {} in the voicing (watch the ≤ {} semitone move)",
                held_names.join(" · "),
                MAX_VOICE_MOVE
            ),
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
        let total = self.chords.len();
        let detected = self.detected;
        let key = self.key;
        let prog_index = self.progression_index;

        let header = page_header(
            "Voice Leading",
            "Connect each chord in order — no voice moves more than 2 semitones.",
            format!("{detected} / {total} chords"),
            solved,
        );

        let next_entity = entity.clone();
        let controls = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_4()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(section_label("KEY"))
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(pretty_accidentals(&self.key.label())),
                            ),
                    )
                    .child(div().flex().flex_row().flex_wrap().gap_1().children(
                        VL_PROGRESSIONS.iter().enumerate().map(|(i, p)| {
                            let pill_entity = entity.clone();
                            pill(
                                ("vl-progression", i),
                                p.name,
                                i == prog_index,
                                move |_, _, cx| {
                                    pill_entity.update(cx, |vl, cx| vl.select_progression(i, cx));
                                },
                            )
                        }),
                    )),
            )
            .child(action_button(
                "new-exercise",
                "↻ New key",
                "N",
                true,
                move |_, _, cx| {
                    next_entity.update(cx, |vl, cx| vl.new_exercise(cx));
                },
            ));

        let staff_chords: Vec<StaffChord> = self
            .chords
            .iter()
            .enumerate()
            .map(|(i, chord)| {
                let state = if i < self.detected {
                    NoteState::Done
                } else if i == self.detected && !self.solved {
                    NoteState::Current
                } else {
                    NoteState::Todo
                };
                StaffChord {
                    roman: chord.roman.clone(),
                    name: chord.name.clone(),
                    note_names: chord.note_names.clone(),
                    pitches: staff::voice_chord(chord),
                    state,
                }
            })
            .collect();

        let hint = self.live_hint();
        let feedback = feedback_panel(&self.feedback, &hint, solved);
        let expected_pcs: BTreeSet<u8> = if solved {
            BTreeSet::new()
        } else {
            self.chords
                .get(self.detected)
                .map(|c| c.pcs.iter().copied().collect())
                .unwrap_or_default()
        };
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
            "Click and hold keys · blue dot = next chord tone",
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
            .child(controls)
            .child(staff::render_progression_staff(&staff_chords))
            .child(feedback)
            .child(div().flex_1())
            .child(piano)
    }
}

impl Render for VoiceLeading {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(vl: &mut VoiceLeading, notes: &[u8]) {
        for &note in notes {
            vl.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        for &note in notes {
            vl.handle_event(MidiEvent::NoteOff { note });
        }
    }

    #[test]
    fn voice_leading_cost_minimises_over_pairings() {
        // Cm7 -> F7 close voicing: C→C, Eb→Eb, G→F, Bb→A.
        let (max_move, sum) = voice_leading_cost(&[60, 63, 67, 70], &[60, 63, 65, 69]);
        assert_eq!(max_move, 2);
        assert_eq!(sum, 3);
        let (max_move, _) = voice_leading_cost(&[60, 63, 67, 70], &[77, 81, 84, 87]);
        assert_eq!(max_move, 18);
    }

    #[test]
    fn plays_ii_v_i_with_smooth_voice_leading() {
        let mut vl = VoiceLeading::with_target(Key::major(10), 0); // Bb major ii–V–I
        play(&mut vl, &[60, 63, 67, 70]); // Cm7
        assert_eq!(vl.detected(), 1);
        play(&mut vl, &[60, 63, 65, 69]); // F7 (C Eb F A)
        assert_eq!(vl.detected(), 2);
        play(&mut vl, &[58, 62, 65, 69]); // Bbmaj7
        assert!(vl.solved());
        assert_eq!(vl.detected(), 3);
        assert!(vl.feedback().starts_with("Nice!"));
    }

    #[test]
    fn rejects_jumping_voices_and_doubled_notes() {
        let mut vl = VoiceLeading::with_target(Key::major(10), 0);
        // Doubled notes: five held notes covering the right pitch classes.
        for note in [48u8, 60, 63, 67, 70] {
            vl.handle_event(MidiEvent::NoteOn { note, velocity: 90 });
        }
        assert_eq!(vl.detected(), 0);
        assert!(vl.feedback().contains("four distinct notes"));
        for note in [48u8, 60, 63, 67, 70] {
            vl.handle_event(MidiEvent::NoteOff { note });
        }
        play(&mut vl, &[60, 63, 67, 70]); // Cm7 accepted
        assert_eq!(vl.detected(), 1);
        // F7 voiced far away — right tones, too much motion.
        play(&mut vl, &[77, 81, 84, 87]);
        assert_eq!(vl.detected(), 1);
        assert!(vl.feedback().contains("jump up to"));
        // Retry smoothly.
        play(&mut vl, &[60, 63, 65, 69]);
        assert_eq!(vl.detected(), 2);
    }

    #[test]
    fn changing_progression_resets_progress() {
        let mut vl = VoiceLeading::with_target(Key::major(10), 0);
        play(&mut vl, &[60, 63, 67, 70]);
        assert_eq!(vl.detected(), 1);
        assert!(vl.set_progression_index(1));
        assert_eq!(vl.detected(), 0);
        assert!(vl.held.is_empty());
        assert!(!vl.solved());
        assert!(!vl.set_progression_index(1));
    }
}
