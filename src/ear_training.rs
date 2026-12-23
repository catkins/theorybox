#![allow(dead_code)] // test/simulator accessors are compiled conditionally
//! True ear training: listen to synthesized clips and identify what you heard,
//! or play back a melodic pattern on the keyboard.

use std::collections::BTreeSet;

use gpui_kit::{div, prelude::*, px, rgb, Context, FontWeight, Window};

use crate::audio;
use crate::chord_builder::{voiced_midi, QUALITIES};
use crate::exercise::{
    action_button, feedback_panel, page_header, piano_card, pill, section_label,
};
use crate::intervals::INTERVALS;
use crate::midi::MidiEvent;
use crate::piano::PianoState;
use crate::theme;
use crate::theory::{self, Key, SCALES, SHARP_NAMES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuizKind {
    Intervals,
    ChordQuality,
    Inversions,
    Cadences,
    Progressions,
    ScalesModes,
    KeySignatures,
    Playback,
}

impl QuizKind {
    pub const ALL: [QuizKind; 8] = [
        QuizKind::Intervals,
        QuizKind::ChordQuality,
        QuizKind::Inversions,
        QuizKind::Cadences,
        QuizKind::Progressions,
        QuizKind::ScalesModes,
        QuizKind::KeySignatures,
        QuizKind::Playback,
    ];

    pub fn label(self) -> &'static str {
        match self {
            QuizKind::Intervals => "Intervals",
            QuizKind::ChordQuality => "Chord Quality",
            QuizKind::Inversions => "Inversions",
            QuizKind::Cadences => "Cadences",
            QuizKind::Progressions => "Progressions",
            QuizKind::ScalesModes => "Scales & Modes",
            QuizKind::KeySignatures => "Key Signatures",
            QuizKind::Playback => "Playback",
        }
    }

    fn is_playback(self) -> bool {
        matches!(self, QuizKind::Playback)
    }

    fn has_audio(self) -> bool {
        !matches!(self, QuizKind::KeySignatures)
    }
}

#[derive(Clone, Default)]
struct Question {
    prompt: String,
    options: Vec<String>,
    correct: usize,
    explanation: String,
    blocks: Vec<Vec<u8>>,
    step_secs: f32,
    playback: Vec<u8>,
    playback_names: Vec<String>,
}

pub struct EarTraining {
    kind: QuizKind,
    q: Question,
    selected: Option<usize>,
    answered: bool,
    solved: bool,
    correct_count: usize,
    total_count: usize,
    playback_pos: usize,
    held: Vec<u8>,
    feedback: String,
    hint: String,
}

fn shuffle<T>(items: &mut [T]) {
    for i in (1..items.len()).rev() {
        let j = rand::random_range(0..=i);
        items.swap(i, j);
    }
}

fn four_choices(correct: &str, pool: &[String]) -> (Vec<String>, usize) {
    let mut others: Vec<String> = pool
        .iter()
        .filter(|p| p.as_str() != correct)
        .cloned()
        .collect();
    shuffle(&mut others);
    let mut options = vec![correct.to_string()];
    for item in others.into_iter().take(3) {
        options.push(item);
    }
    shuffle(&mut options);
    let correct_index = options.iter().position(|o| o == correct).unwrap_or(0);
    (options, correct_index)
}

fn str_pool(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn signature_text(pc: u8) -> &'static str {
    match pc % 12 {
        0 => "no sharps or flats",
        7 => "1 sharp",
        2 => "2 sharps",
        9 => "3 sharps",
        4 => "4 sharps",
        11 => "5 sharps",
        6 => "6 sharps",
        1 => "5 flats",
        8 => "4 flats",
        3 => "3 flats",
        10 => "2 flats",
        5 => "1 flat",
        _ => "",
    }
}

impl EarTraining {
    pub fn new() -> Self {
        let mut this = Self {
            kind: QuizKind::Intervals,
            q: Question::default(),
            selected: None,
            answered: false,
            solved: false,
            correct_count: 0,
            total_count: 0,
            playback_pos: 0,
            held: Vec::new(),
            feedback: String::new(),
            hint: String::new(),
        };
        this.generate();
        this
    }

    fn play_current(&self) {
        if self.kind.has_audio() && !self.q.blocks.is_empty() {
            audio::play(&self.q.blocks, self.q.step_secs);
        }
    }

    fn generate(&mut self) {
        self.selected = None;
        self.answered = false;
        self.solved = false;
        self.playback_pos = 0;
        self.held.clear();
        self.q = Question::default();
        match self.kind {
            QuizKind::Intervals => self.gen_intervals(),
            QuizKind::ChordQuality => self.gen_chord_quality(),
            QuizKind::Inversions => self.gen_inversions(),
            QuizKind::Cadences => self.gen_cadences(),
            QuizKind::Progressions => self.gen_progressions(),
            QuizKind::ScalesModes => self.gen_scales_modes(),
            QuizKind::KeySignatures => self.gen_key_signatures(),
            QuizKind::Playback => self.gen_playback(),
        }
        match self.kind {
            QuizKind::KeySignatures => {
                self.feedback = "Read the clue and pick the matching key signature.".into();
                self.hint = "Choose one of the four keys.".into();
            }
            QuizKind::Playback => {
                self.feedback = "Listen carefully to the melodic pattern.".into();
                self.hint = "Press R to hear it again, then play the notes in order.".into();
            }
            _ => {
                self.feedback = "Listen, then choose the best answer.".into();
                self.hint = "Press R to hear the clip again.".into();
            }
        }
    }

    fn gen_intervals(&mut self) {
        let idx = rand::random_range(0..INTERVALS.len());
        let (name, semis) = INTERVALS[idx];
        let root = rand::random_range(0..12u8);
        let root_midi = 60 + root;
        self.q.prompt = "Which interval did you hear?".into();
        self.q.blocks = vec![vec![root_midi], vec![root_midi + semis]];
        self.q.step_secs = 0.55;
        let pool: Vec<String> = INTERVALS.iter().map(|(n, _)| n.to_string()).collect();
        let (options, correct) = four_choices(name, &pool);
        self.q.options = options;
        self.q.correct = correct;
        self.q.explanation = format!("That was a {name} ({semis} semitones).");
    }

    fn gen_chord_quality(&mut self) {
        let qi = rand::random_range(0..QUALITIES.len());
        let quality = QUALITIES[qi];
        let root = rand::random_range(0..12u8);
        let notes = voiced_midi(root, quality.intervals, 0);
        self.q.prompt = "Which chord quality did you hear?".into();
        self.q.blocks = vec![notes];
        self.q.step_secs = 1.25;
        let pool = str_pool(&QUALITIES.iter().map(|q| q.name).collect::<Vec<_>>());
        let (options, correct) = four_choices(quality.name, &pool);
        self.q.options = options;
        self.q.correct = correct;
        self.q.explanation = format!(
            "That was a {} on {}.",
            quality.name,
            Key::major(root).name()
        );
    }

    fn gen_inversions(&mut self) {
        let quality_indices = [4usize, 5, 6]; // maj7, m7, dom7
        let quality = QUALITIES[quality_indices[rand::random_range(0..3)]];
        let inversion = rand::random_range(0..4usize);
        let root = rand::random_range(0..12u8);
        let notes = voiced_midi(root, quality.intervals, inversion);
        let labels = [
            "Root position",
            "1st inversion",
            "2nd inversion",
            "3rd inversion",
        ];
        self.q.prompt = "Which inversion did you hear?".into();
        self.q.blocks = vec![notes.clone()];
        self.q.step_secs = 1.25;
        let pool = str_pool(&labels);
        let (options, correct) = four_choices(labels[inversion], &pool);
        self.q.options = options;
        self.q.correct = correct;
        let bass_name = Key::major(root).spell_pc(notes[0] % 12);
        self.q.explanation = format!(
            "{} in {} — {} in the bass.",
            quality.name,
            labels[inversion].to_lowercase(),
            bass_name
        );
    }

    fn gen_cadences(&mut self) {
        let cadences: [(&str, usize, usize); 4] = [
            ("Authentic cadence", 4, 0),
            ("Plagal cadence", 3, 0),
            ("Half cadence", 0, 4),
            ("Deceptive cadence", 4, 5),
        ];
        let (name, d1, d2) = cadences[rand::random_range(0..cadences.len())];
        let key = Key::major(rand::random_range(0..12u8));
        let c1 = theory::chord_in_key(&key, d1);
        let c2 = theory::chord_in_key(&key, d2);
        self.q.prompt = "Which cadence did you hear?".into();
        self.q.blocks = vec![audio::pcs_to_midi(&c1.pcs), audio::pcs_to_midi(&c2.pcs)];
        self.q.step_secs = 0.95;
        let pool = str_pool(&cadences.iter().map(|c| c.0).collect::<Vec<_>>());
        let (options, correct) = four_choices(name, &pool);
        self.q.options = options;
        self.q.correct = correct;
        self.q.explanation = format!("{name}: {} → {} in {}.", c1.name, c2.name, key.label());
    }

    fn gen_progressions(&mut self) {
        let choices = &theory::MAJOR_PROGRESSIONS[..4];
        let progression = &choices[rand::random_range(0..choices.len())];
        let key = Key::major(rand::random_range(0..12u8));
        let blocks: Vec<Vec<u8>> = progression
            .degrees
            .iter()
            .map(|d| audio::pcs_to_midi(&theory::chord_in_key(&key, *d).pcs))
            .collect();
        self.q.prompt = "Which chord progression did you hear?".into();
        self.q.blocks = blocks;
        self.q.step_secs = 0.72;
        let pool = str_pool(&choices.iter().map(|p| p.name).collect::<Vec<_>>());
        let (options, correct) = four_choices(progression.name, &pool);
        self.q.options = options;
        self.q.correct = correct;
        self.q.explanation = format!("{} in {}.", progression.name, key.label());
    }

    fn gen_scales_modes(&mut self) {
        let si = rand::random_range(0..SCALES.len());
        let scale = &SCALES[si];
        let root = rand::random_range(0..12u8);
        let root_midi = 60 + root;
        let blocks: Vec<Vec<u8>> = scale
            .intervals
            .iter()
            .map(|offset| vec![root_midi + *offset])
            .collect();
        self.q.prompt = "Which scale or mode did you hear?".into();
        self.q.blocks = blocks;
        self.q.step_secs = 0.26;
        let pool = str_pool(&SCALES.iter().map(|s| s.name).collect::<Vec<_>>());
        let (options, correct) = four_choices(scale.name, &pool);
        self.q.options = options;
        self.q.correct = correct;
        self.q.explanation = format!(
            "That was {} starting on {}.",
            scale.name,
            theory::scale_root_name(root, scale)
        );
    }

    fn gen_key_signatures(&mut self) {
        let pc = rand::random_range(0..12u8);
        let key = Key::major(pc);
        let sig = signature_text(pc);
        self.q.prompt = format!("Which major key has {sig}?");
        let pool: Vec<String> = (0..12u8).map(|p| Key::major(p).name()).collect();
        let (options, correct) = four_choices(&key.name(), &pool);
        self.q.options = options;
        self.q.correct = correct;
        self.q.explanation = format!("{} major has {sig}.", key.name());
    }

    fn gen_playback(&mut self) {
        let si = rand::random_range(0..SCALES.len());
        let scale = &SCALES[si];
        let root = rand::random_range(0..12u8);
        let names = theory::scale_note_names(root, scale);
        let mut degrees = Vec::new();
        let mut degree = rand::random_range(0..7usize);
        for _ in 0..4 {
            degrees.push(degree);
            let mut delta = rand::random_range(-2i32..=2);
            if delta == 0 {
                delta = if rand::random_range(0..2) == 0 { 1 } else { -1 };
            }
            degree = (degree as i32 + delta).rem_euclid(7) as usize;
        }
        let root_midi = 60 + root;
        let target: Vec<u8> = degrees
            .iter()
            .map(|d| root_midi + scale.intervals[*d])
            .collect();
        self.q.prompt = "Listen, then play back the 4 notes in order.".into();
        self.q.blocks = target.iter().map(|n| vec![*n]).collect();
        self.q.step_secs = 0.42;
        self.q.playback = target;
        self.q.playback_names = degrees.iter().map(|d| names[*d].clone()).collect();
        self.q.explanation = format!(
            "The notes were {} ({}, {}).",
            self.q.playback_names.join(" · "),
            theory::scale_root_name(root, scale),
            scale.name
        );
    }

    pub fn set_kind(&mut self, kind: QuizKind, cx: &mut Context<Self>) {
        if kind == self.kind {
            return;
        }
        self.kind = kind;
        self.generate();
        self.play_current();
        cx.notify();
    }

    pub fn next_question(&mut self, cx: &mut Context<Self>) {
        self.generate();
        self.play_current();
        cx.notify();
    }

    pub fn hear_again(&mut self, _cx: &mut Context<Self>) {
        self.play_current();
    }

    /// Called when this mode becomes active, to play the current question.
    pub fn activate(&mut self, _cx: &mut Context<Self>) {
        self.play_current();
    }

    pub fn select_option(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.select_option_pure(index) {
            cx.notify();
        }
    }

    pub fn select_option_pure(&mut self, index: usize) -> bool {
        if self.kind.is_playback() || self.answered || index >= self.q.options.len() {
            return false;
        }
        self.answered = true;
        self.total_count += 1;
        self.selected = Some(index);
        if index == self.q.correct {
            self.solved = true;
            self.correct_count += 1;
            self.feedback = format!("Correct — {}.", self.q.explanation);
            self.hint = "Press N for the next question.".into();
        } else {
            self.solved = false;
            self.feedback = format!("Not quite — {}.", self.q.explanation);
            self.hint = "The correct answer is highlighted. Press N to continue.".into();
        }
        true
    }

    pub fn handle_midi_event(&mut self, event: MidiEvent, cx: &mut Context<Self>) {
        if !self.kind.is_playback() {
            return;
        }
        if self.handle_event_pure(event) {
            cx.notify();
        }
    }

    pub fn handle_event_pure(&mut self, event: MidiEvent) -> bool {
        match event {
            MidiEvent::NoteOn { note, .. } => {
                if self.held.contains(&note) {
                    return false;
                }
                self.held.push(note);
                if self.solved || self.q.playback.is_empty() {
                    return true;
                }
                let expected = self.q.playback[self.playback_pos];
                let played_pc = note % 12;
                if played_pc == expected % 12 {
                    let name = self
                        .q
                        .playback_names
                        .get(self.playback_pos)
                        .cloned()
                        .unwrap_or_else(|| SHARP_NAMES[played_pc as usize].to_string());
                    self.playback_pos += 1;
                    if self.playback_pos >= self.q.playback.len() {
                        self.solved = true;
                        self.answered = true;
                        self.total_count += 1;
                        self.correct_count += 1;
                        self.feedback =
                            format!("Nice! You played back all {} notes.", self.q.playback.len());
                        self.hint = "Press N for the next question.".into();
                    } else {
                        self.feedback = format!("{name} ✓");
                        self.hint = format!(
                            "Next: {} of {} — press R to hear it again.",
                            self.playback_pos + 1,
                            self.q.playback.len()
                        );
                    }
                } else {
                    let expected_name = self
                        .q
                        .playback_names
                        .get(self.playback_pos)
                        .cloned()
                        .unwrap_or_else(|| SHARP_NAMES[(expected % 12) as usize].to_string());
                    let played_name = SHARP_NAMES[played_pc as usize];
                    self.feedback =
                        format!("Not quite — expected {expected_name}, played {played_name}.");
                    self.hint = format!(
                        "Next: {} of {} — press R to hear it again.",
                        self.playback_pos + 1,
                        self.q.playback.len()
                    );
                }
                true
            }
            MidiEvent::NoteOff { note } => {
                self.held.retain(|n| *n != note);
                true
            }
        }
    }

    pub fn clear_held(&mut self, cx: &mut Context<Self>) {
        self.held.clear();
        cx.notify();
    }

    // ---- Accessors for tests/simulator ----

    #[cfg(any(test, feature = "sim"))]
    pub fn kind(&self) -> QuizKind {
        self.kind
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn prompt(&self) -> &str {
        &self.q.prompt
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn options(&self) -> &[String] {
        &self.q.options
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn correct_index(&self) -> usize {
        self.q.correct
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn answered(&self) -> bool {
        self.answered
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
    pub fn playback_target(&self) -> &[u8] {
        &self.q.playback
    }

    #[cfg(any(test, feature = "sim"))]
    pub fn score(&self) -> (usize, usize) {
        (self.correct_count, self.total_count)
    }

    pub fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let kind = self.kind;
        let solved = self.solved;
        let answered = self.answered;
        let playback = kind.is_playback();
        let can_hear = kind.has_audio() && !self.q.blocks.is_empty();

        let header = page_header(
            "Ear Training",
            "Listen to the clip and identify it — or play back the pattern you hear.",
            format!("{} / {} correct", self.correct_count, self.total_count),
            solved,
        );

        let kind_card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(section_label("QUIZ TYPE"))
            .child(div().flex().flex_row().flex_wrap().gap_1().children(
                QuizKind::ALL.into_iter().enumerate().map(|(i, k)| {
                    let entity = entity.clone();
                    pill(("quiz-kind", i), k.label(), k == kind, move |_, _, cx| {
                        entity.update(cx, |quiz, cx| quiz.set_kind(k, cx));
                    })
                }),
            ));

        let next_entity = entity.clone();
        let hear_entity = entity.clone();
        let actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .when(can_hear, |this| {
                this.child(action_button(
                    "hear-again",
                    "♪ Hear again",
                    "R",
                    false,
                    move |_, _, cx| {
                        hear_entity.update(cx, |quiz, cx| quiz.hear_again(cx));
                    },
                ))
            })
            .child(action_button(
                "next-question",
                "↻ Next question",
                "N",
                true,
                move |_, _, cx| {
                    next_entity.update(cx, |quiz, cx| quiz.next_question(cx));
                },
            ));

        let mut question_card = div()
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
                    .gap_4()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child(theory::pretty_accidentals(&self.q.prompt)),
                    )
                    .child(actions),
            );

        if playback {
            question_card = question_card.child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(format!(
                        "Notes played back: {} of {} — listen, then play them on your MIDI keyboard or the piano below.",
                        self.playback_pos,
                        self.q.playback.len()
                    )),
            );
        } else {
            let options = self.q.options.clone();
            question_card =
                question_card.child(div().flex().flex_row().flex_wrap().gap_2().children(
                    options.iter().enumerate().map(|(i, label)| {
                        let is_correct = answered && i == self.q.correct;
                        let is_wrong_pick =
                            answered && self.selected == Some(i) && i != self.q.correct;
                        let (border, bg, text_color) = if is_correct {
                            (theme::SUCCESS, theme::SUCCESS_DIM, theme::SUCCESS_BRIGHT)
                        } else if is_wrong_pick {
                            (theme::DANGER, theme::DANGER_DIM, theme::DANGER)
                        } else if answered {
                            (theme::BORDER, theme::SURFACE_RAISED, theme::TEXT_MUTED)
                        } else {
                            (theme::BORDER, theme::SURFACE_RAISED, theme::TEXT)
                        };
                        let option_entity = entity.clone();
                        div()
                            .id(("quiz-option", i))
                            .debug_selector(move || format!("quiz-option-{i}"))
                            .flex_1()
                            .min_w(px(280.0))
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(border))
                            .bg(rgb(bg))
                            .when(!answered, |this| {
                                this.cursor_pointer()
                                    .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                    .active(|s| s.opacity(0.85))
                            })
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(text_color))
                            .on_click(move |_, _, cx| {
                                option_entity.update(cx, |quiz, cx| quiz.select_option(i, cx));
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .px(px(4.0))
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .border_1()
                                            .border_color(rgb(theme::BORDER_STRONG))
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT_MUTED))
                                            .child(format!("{}", i + 1)),
                                    )
                                    .child(theory::pretty_accidentals(label)),
                            )
                    }),
                ));
        }

        let feedback = feedback_panel(&self.feedback, &self.hint, self.solved);

        let mut root = div()
            .flex()
            .flex_col()
            .gap_4()
            .size_full()
            .px(px(24.0))
            .pb(px(24.0))
            .pt(px(14.0))
            .child(header)
            .child(kind_card)
            .child(question_card)
            .child(feedback);

        if playback {
            let empty = BTreeSet::new();
            let spell_pc = |pc: u8| SHARP_NAMES[(pc % 12) as usize].to_string();
            root = root.child(piano_card(
                cx,
                PianoState {
                    held: &self.held,
                    expected_pcs: &empty,
                    valid_pcs: &empty,
                    spell_pc: &spell_pc,
                    mark_wrong: false,
                },
                Self::handle_midi_event,
                "Play back what you hear · no hints on the keys",
            ));
        } else {
            root = root.child(div().flex_1());
        }
        root
    }
}

impl Render for EarTraining {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_content(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_quiz_kind_generates_a_valid_question() {
        for kind in QuizKind::ALL {
            for _ in 0..20 {
                let mut quiz = EarTraining::new();
                quiz.kind = kind;
                quiz.generate();
                assert!(!quiz.q.prompt.is_empty());
                if kind == QuizKind::Playback {
                    assert!(quiz.q.options.is_empty());
                    assert_eq!(quiz.q.playback.len(), 4);
                    assert_eq!(quiz.q.blocks.len(), 4);
                } else {
                    assert_eq!(quiz.q.options.len(), 4);
                    assert!(quiz.q.correct < quiz.q.options.len());
                    assert!(!quiz.q.options[quiz.q.correct].is_empty());
                }
                if kind.has_audio() {
                    assert!(!quiz.q.blocks.is_empty(), "{:?}", kind);
                } else {
                    assert!(quiz.q.blocks.is_empty());
                }
            }
        }
    }

    #[test]
    fn choosing_an_option_scores_correctly_and_locks_answers() {
        let mut quiz = EarTraining::new();
        let correct = quiz.correct_index();
        assert!(quiz.select_option_pure(correct));
        assert!(quiz.solved());
        assert_eq!(quiz.score(), (1, 1));
        // Further clicks ignored until next question.
        assert!(!quiz.select_option_pure(correct));
        assert_eq!(quiz.score(), (1, 1));

        quiz.generate();
        let wrong = (quiz.correct_index() + 1) % quiz.options().len();
        assert!(quiz.select_option_pure(wrong));
        assert!(quiz.answered());
        assert!(!quiz.solved());
        assert_eq!(quiz.score(), (1, 2));
        assert!(quiz.feedback().starts_with("Not quite"));
    }

    #[test]
    fn playback_accepts_correct_sequence_and_rejects_wrong_note() {
        let mut quiz = EarTraining::new();
        quiz.kind = QuizKind::Playback;
        quiz.generate();
        let target = quiz.playback_target().to_vec();
        assert_eq!(target.len(), 4);
        // Play wrong pitch class first.
        let wrong = target[0] + 1;
        quiz.handle_event_pure(MidiEvent::NoteOn {
            note: wrong,
            velocity: 90,
        });
        assert_eq!(quiz.playback_pos, 0);
        quiz.handle_event_pure(MidiEvent::NoteOff { note: wrong });
        // Play target sequence (any octave).
        for &note in &target {
            quiz.handle_event_pure(MidiEvent::NoteOn { note, velocity: 90 });
            quiz.handle_event_pure(MidiEvent::NoteOff { note });
        }
        assert!(quiz.solved());
        assert_eq!(quiz.playback_pos, 4);
        assert_eq!(quiz.score(), (1, 1));
    }

    #[test]
    fn key_signature_answers_match_theory() {
        assert_eq!(signature_text(6), "6 sharps");
        assert_eq!(signature_text(1), "5 flats");
        assert_eq!(Key::major(6).name(), "F#");
        assert_eq!(Key::major(1).name(), "Db");
    }
}
