#![allow(dead_code)]
//! Local, deterministic exercise engine for Teacher mode lessons.
//!
//! The agent configures exercises; theory, MIDI validation, scoring and
//! mistake capture all happen locally in this module. MIDI events never call
//! the model — only a completed/skipped `ExerciseResult` is forwarded to the
//! agent runtime as a semantic event.

use std::collections::BTreeSet;
use std::time::Instant;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audio;
use crate::chord_builder::QUALITIES;
use crate::intervals::INTERVALS;
use crate::midi::MidiEvent;
use crate::teacher::music;
use crate::theory::{self, Key, Mode, Progression};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExerciseSpec {
    /// Play two notes forming the requested interval above/below a root.
    Interval {
        root: String,
        interval: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    /// Play all chord tones (exact pitch classes) with the requested bass.
    Chord {
        root: String,
        quality: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inversion: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    /// Play a scale from root to octave, or find a single scale degree.
    Scale {
        root: String,
        scale: String,
        /// `scale` (default) or `degree`
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drill: Option<String>,
        /// 0-based scale degree for degree drill.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        degree: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    /// Play the chords of a built-in progression in order.
    Progression {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progression: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progression_index: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    /// Listen to a clip and identify an interval or chord quality.
    EarTraining {
        /// `interval` or `chord_quality`
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
}

impl ExerciseSpec {
    pub fn show_hints(&self) -> bool {
        match self {
            Self::Interval { show_hints, .. }
            | Self::Chord { show_hints, .. }
            | Self::Scale { show_hints, .. }
            | Self::Progression { show_hints, .. }
            | Self::EarTraining { show_hints, .. } => show_hints.unwrap_or(false),
        }
    }

    pub fn prompt(&self) -> Option<&str> {
        match self {
            Self::Interval { prompt, .. }
            | Self::Chord { prompt, .. }
            | Self::Scale { prompt, .. }
            | Self::Progression { prompt, .. }
            | Self::EarTraining { prompt, .. } => prompt.as_deref(),
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::Interval { .. } => "interval",
            Self::Chord { .. } => "chord",
            Self::Scale { .. } => "scale",
            Self::Progression { .. } => "progression",
            Self::EarTraining { .. } => "ear_training",
        }
    }

    /// Validate the spec against the authoritative theory tables.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Interval {
                root,
                interval,
                direction,
                ..
            } => {
                if music::note_pc(root).is_none() {
                    return Err(format!("invalid interval root '{root}'"));
                }
                if music::interval_index(interval).is_none() {
                    return Err(format!("unknown interval '{interval}'"));
                }
                if let Some(dir) = direction {
                    if !matches!(dir.as_str(), "above" | "below") {
                        return Err("direction must be 'above' or 'below'".into());
                    }
                }
            }
            Self::Chord {
                root,
                quality,
                inversion,
                ..
            } => {
                if music::note_pc(root).is_none() {
                    return Err(format!("invalid chord root '{root}'"));
                }
                let Some(q) = music::quality_index(quality) else {
                    return Err(format!("unknown chord quality '{quality}'"));
                };
                if let Some(inv) = inversion {
                    if *inv >= QUALITIES[q].intervals.len() {
                        return Err(format!("inversion {inv} is out of range"));
                    }
                }
            }
            Self::Scale {
                root,
                scale,
                drill,
                degree,
                ..
            } => {
                if music::note_pc(root).is_none() {
                    return Err(format!("invalid scale root '{root}'"));
                }
                if music::scale_index(scale).is_none() {
                    return Err(format!("unknown scale '{scale}'"));
                }
                if let Some(drill) = drill {
                    if !matches!(drill.as_str(), "scale" | "degree" | "full_scale") {
                        return Err("drill must be 'scale' or 'degree'".into());
                    }
                }
                if let Some(degree) = degree {
                    if *degree > 7 {
                        return Err("degree must be 0–7".into());
                    }
                }
            }
            Self::Progression {
                key,
                mode,
                progression,
                progression_index,
                ..
            } => {
                if music::note_pc(key).is_none() {
                    return Err(format!("invalid progression key '{key}'"));
                }
                let mode = mode_for(mode.as_deref())?;
                if progression.is_none() && progression_index.is_none() {
                    return Err("progression or progressionIndex is required".into());
                }
                if music::progression_index(
                    mode,
                    progression.as_deref().unwrap_or(""),
                    *progression_index,
                )
                .is_none()
                {
                    return Err("unknown progression for this mode".into());
                }
            }
            Self::EarTraining {
                kind, root, target, ..
            } => {
                let kind = kind.trim().to_ascii_lowercase();
                if let Some(root) = root {
                    if music::note_pc(root).is_none() {
                        return Err(format!("invalid ear training root '{root}'"));
                    }
                }
                match kind.as_str() {
                    "interval" | "intervals" => {
                        if let Some(target) = target {
                            if music::interval_index(target).is_none() {
                                return Err(format!("unknown interval target '{target}'"));
                            }
                        }
                    }
                    "chord_quality" | "chordquality" | "chord-quality" | "chords" => {
                        if let Some(target) = target {
                            if music::quality_index(target).is_none() {
                                return Err(format!("unknown chord quality target '{target}'"));
                            }
                        }
                    }
                    _ => {
                        return Err("ear training kind must be 'interval' or 'chord_quality'".into())
                    }
                }
            }
        }
        Ok(())
    }
}

fn mode_for(mode: Option<&str>) -> Result<Mode, String> {
    match mode.unwrap_or("major") {
        "major" => Ok(Mode::Major),
        "minor" => Ok(Mode::Minor),
        other => Err(format!("mode must be 'major' or 'minor', got '{other}'")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExerciseStatus {
    Pending,
    Completed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mistake {
    pub played: Vec<String>,
    pub unexpected: Vec<String>,
    pub missing: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExerciseResult {
    pub exercise_id: String,
    pub kind: String,
    pub status: ExerciseStatus,
    pub expected: Vec<String>,
    pub attempts: u32,
    pub elapsed_ms: u64,
    pub mistakes: Vec<Mistake>,
}

/// A configured exercise and its live interaction state.
#[derive(Debug, Clone)]
pub struct Exercise {
    id: String,
    spec: ExerciseSpec,
    status: ExerciseStatus,
    held: Vec<u8>,
    attempts: u32,
    mistakes: Vec<Mistake>,
    feedback: String,
    show_hints: bool,
    started: Instant,
    finished_elapsed_ms: Option<u64>,
    inner: Inner,
}

#[derive(Debug, Clone)]
enum Inner {
    Interval {
        key: Key,
        root_pc: u8,
        root_name: String,
        interval_name: &'static str,
        semitones: u8,
        up: bool,
        target_pc: u8,
        target_name: String,
        expected: BTreeSet<u8>,
        lower_pc: u8,
        counted_gesture: bool,
    },
    Chord {
        root_pc: u8,
        key: Key,
        prefer_flats: bool,
        chord_name: String,
        quality_index: usize,
        inversion: usize,
        expected_pcs: Vec<u8>,
        expected_names: Vec<String>,
        bass_pc: u8,
        bass_name: String,
        last_counted_sig: Option<Vec<u8>>,
        gesture_counted: bool,
    },
    Scale {
        root_pc: u8,
        scale_index: usize,
        root_name: String,
        scale_name: &'static str,
        note_names: Vec<String>,
        expected_pcs: Vec<u8>,
        degree_drill: bool,
        target_degree: usize,
        step: usize,
        counted_on_held: BTreeSet<u8>,
    },
    Progression {
        key: Key,
        prefer_flats: bool,
        progression_name: String,
        chords: Vec<theory::Chord>,
        detected: usize,
        detected_on: Option<BTreeSet<u8>>,
        last_counted_sig: Option<Vec<u8>>,
        gesture_counted: bool,
    },
    EarTraining {
        kind: EarQuestionKind,
        target_index: usize,
        target_label: String,
        root_pc: u8,
        root_name: String,
        options: Vec<String>,
        correct_option: usize,
        blocks: Vec<Vec<u8>>,
        step_ms: u32,
        answered: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EarQuestionKind {
    Interval,
    ChordQuality,
}

const STEP_COUNT: usize = 8;

fn spell_chord_extra(pc: u8, root_pc: u8, key: Key, chord_has_flats: bool) -> String {
    let interval = (pc % 12 + 12 - root_pc % 12) % 12;
    let prefer_flats = chord_has_flats
        || key.spell_pc(1) == "Db"
        || matches!(interval, 1 | 3 | 10)
        || (interval == 8 && chord_has_flats);
    music::spell_pc(pc, prefer_flats)
}

fn stable_index(seed: &str, modulo: usize) -> usize {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in seed.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (hash % modulo.max(1) as u64) as usize
}

impl Exercise {
    pub fn new(id: impl Into<String>, spec: ExerciseSpec) -> Result<Self, String> {
        spec.validate()?;
        let id = id.into();
        let show_hints = spec.show_hints();
        let prompt = spec.prompt().map(str::to_string);
        let started = Instant::now();
        let mut exercise = Self {
            id,
            spec,
            status: ExerciseStatus::Pending,
            held: Vec::new(),
            attempts: 0,
            mistakes: Vec::new(),
            feedback: String::new(),
            show_hints,
            started,
            finished_elapsed_ms: None,
            inner: Inner::Interval {
                key: Key::major(0),
                root_pc: 0,
                root_name: "C".into(),
                interval_name: "Major 3rd",
                semitones: 4,
                up: true,
                target_pc: 4,
                target_name: "E".into(),
                expected: BTreeSet::new(),
                lower_pc: 0,
                counted_gesture: false,
            },
        };
        exercise.inner = exercise.build_inner();
        exercise.feedback = prompt.unwrap_or_else(|| exercise.initial_prompt());
        Ok(exercise)
    }

    fn build_inner(&self) -> Inner {
        match &self.spec {
            ExerciseSpec::Interval {
                root,
                interval,
                direction,
                ..
            } => {
                let root_pc = music::note_pc(root).unwrap_or(0);
                let interval_index = music::interval_index(interval).unwrap_or(2);
                let (interval_name, semitones) = INTERVALS[interval_index];
                let up = direction.as_deref() != Some("below");
                let key = Key::major(root_pc);
                let root_name = key.spell_pc(root_pc).to_string();
                let target_pc = if up {
                    (root_pc + semitones) % 12
                } else {
                    (root_pc + 12 - semitones % 12) % 12
                };
                let target_name = key.spell_pc(target_pc).to_string();
                Inner::Interval {
                    key,
                    root_pc,
                    root_name,
                    interval_name,
                    semitones: semitones % 12,
                    up,
                    target_pc,
                    target_name,
                    expected: [root_pc, target_pc].into_iter().collect(),
                    lower_pc: if up { root_pc } else { target_pc },
                    counted_gesture: false,
                }
            }
            ExerciseSpec::Chord {
                root,
                quality,
                inversion,
                ..
            } => {
                let q = music::quality_index(quality).unwrap_or(0);
                let root_pc = music::note_pc(root).unwrap_or(0);
                let inv = inversion.unwrap_or(0) % QUALITIES[q].intervals.len();
                let quality_info = &QUALITIES[q];
                let (expected_pcs, expected_names, chord_name) = music::chord_info(root, q)
                    .unwrap_or_else(|| (vec![root_pc], vec![root.to_string()], root.to_string()));
                let bass_pc = expected_pcs[inv % expected_pcs.len()];
                let bass_name = if inv == 0 {
                    expected_names[0].clone()
                } else {
                    expected_names[inv % expected_names.len()].clone()
                };
                let key = Key::major(root_pc);
                let prefer_flats =
                    expected_names.iter().any(|n| n.contains('b')) || key.spell_pc(1) == "Db";
                let _ = quality_info;
                Inner::Chord {
                    root_pc,
                    key,
                    prefer_flats,
                    chord_name,
                    quality_index: q,
                    inversion: inv,
                    expected_pcs,
                    expected_names,
                    bass_pc,
                    bass_name,
                    last_counted_sig: None,
                    gesture_counted: false,
                }
            }
            ExerciseSpec::Scale {
                root,
                scale,
                drill,
                degree,
                ..
            } => {
                let scale_index = music::scale_index(scale).unwrap_or(0);
                let scale_obj = &theory::SCALES[scale_index];
                let root_pc = music::note_pc(root).unwrap_or(0);
                let root_name = theory::scale_root_name(root_pc, scale_obj);
                let note_names = theory::scale_note_names(root_pc, scale_obj);
                let pcs = theory::scale_pcs(root_pc, scale_obj);
                let mut expected_pcs: Vec<u8> = pcs.to_vec();
                expected_pcs.push(pcs[0]);
                let degree_drill = drill.as_deref() == Some("degree");
                Inner::Scale {
                    root_pc,
                    scale_index,
                    root_name,
                    scale_name: scale_obj.name,
                    note_names,
                    expected_pcs,
                    degree_drill,
                    target_degree: degree.unwrap_or(0) % 7,
                    step: 0,
                    counted_on_held: BTreeSet::new(),
                }
            }
            ExerciseSpec::Progression {
                key,
                mode,
                progression,
                progression_index,
                ..
            } => {
                let key_pc = music::note_pc(key).unwrap_or(0);
                let mode_value = mode_for(mode.as_deref()).unwrap_or(Mode::Major);
                let key = match mode_value {
                    Mode::Major => Key::major(key_pc),
                    Mode::Minor => Key::minor(key_pc),
                };
                let p_index = music::progression_index(
                    mode_value,
                    progression.as_deref().unwrap_or(""),
                    *progression_index,
                )
                .unwrap_or(0);
                let progression: &Progression = &theory::progressions_for(mode_value)[p_index];
                let chords: Vec<theory::Chord> = progression
                    .degrees
                    .iter()
                    .map(|d| theory::chord_in_key(&key, *d))
                    .collect();
                let prefer_flats = key.spell_pc(1) == "Db";
                Inner::Progression {
                    key,
                    prefer_flats,
                    progression_name: progression.name.to_string(),
                    chords,
                    detected: 0,
                    detected_on: None,
                    last_counted_sig: None,
                    gesture_counted: false,
                }
            }
            ExerciseSpec::EarTraining {
                kind, root, target, ..
            } => {
                let root_pc = root.as_deref().and_then(music::note_pc).unwrap_or(0);
                let root_name = Key::major(root_pc).spell_pc(root_pc).to_string();
                let kind_norm = kind.trim().to_ascii_lowercase();
                if kind_norm == "interval" || kind_norm == "intervals" {
                    let target_index = target
                        .as_deref()
                        .and_then(music::interval_index)
                        .unwrap_or(3);
                    let (target_label, semis) = INTERVALS[target_index];
                    let mut picks = vec![target_index];
                    for delta in [1usize, 4, 7] {
                        let candidate = (target_index + delta) % INTERVALS.len();
                        if !picks.contains(&candidate) {
                            picks.push(candidate);
                        }
                    }
                    while picks.len() < 4 {
                        for i in 0..INTERVALS.len() {
                            if !picks.contains(&i) && picks.len() < 4 {
                                picks.push(i);
                            }
                        }
                    }
                    let correct_option = stable_index(&self.id, 4);
                    let mut labels: Vec<String> =
                        picks.iter().map(|i| INTERVALS[*i].0.to_string()).collect();
                    let target_label_owned = target_label.to_string();
                    // Rotate so the correct answer sits at the stable option slot.
                    labels.rotate_left(correct_option);
                    // Recompute where the target landed after rotation.
                    let correct_option = labels
                        .iter()
                        .position(|l| l == &target_label_owned)
                        .unwrap_or(0);
                    let root_midi = 60 + root_pc;
                    let blocks = vec![vec![root_midi], vec![root_midi + semis]];
                    Inner::EarTraining {
                        kind: EarQuestionKind::Interval,
                        target_index,
                        target_label: target_label.to_string(),
                        root_pc,
                        root_name,
                        options: labels,
                        correct_option,
                        blocks,
                        step_ms: 550,
                        answered: false,
                    }
                } else {
                    let target_index = target
                        .as_deref()
                        .and_then(music::quality_index)
                        .unwrap_or(4);
                    let target_label = QUALITIES[target_index].name.to_string();
                    let mut picks = vec![target_index];
                    for delta in [1usize, 2, 5, 3, 6, 7, 8] {
                        let candidate = (target_index + delta) % QUALITIES.len();
                        if !picks.contains(&candidate) && picks.len() < 4 {
                            picks.push(candidate);
                        }
                    }
                    let correct_option = stable_index(&self.id, 4);
                    let mut labels: Vec<String> = picks
                        .iter()
                        .map(|i| QUALITIES[*i].name.to_string())
                        .collect();
                    labels.rotate_left(correct_option);
                    let correct_option =
                        labels.iter().position(|l| l == &target_label).unwrap_or(0);
                    let block = crate::chord_builder::voiced_midi(
                        root_pc,
                        QUALITIES[target_index].intervals,
                        0,
                    );
                    Inner::EarTraining {
                        kind: EarQuestionKind::ChordQuality,
                        target_index,
                        target_label,
                        root_pc,
                        root_name,
                        options: labels,
                        correct_option,
                        blocks: vec![block],
                        step_ms: 1100,
                        answered: false,
                    }
                }
            }
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn spec(&self) -> &ExerciseSpec {
        &self.spec
    }

    pub fn status(&self) -> ExerciseStatus {
        self.status
    }

    pub fn is_complete(&self) -> bool {
        self.status != ExerciseStatus::Pending
    }

    pub fn held(&self) -> &[u8] {
        &self.held
    }

    pub fn feedback(&self) -> &str {
        &self.feedback
    }

    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    pub fn mistakes(&self) -> &[Mistake] {
        &self.mistakes
    }

    pub fn show_hints(&self) -> bool {
        self.show_hints
    }

    pub fn set_show_hints(&mut self, show: bool) {
        self.show_hints = show;
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.finished_elapsed_ms
            .unwrap_or_else(|| self.started.elapsed().as_millis() as u64)
    }

    pub fn clear_held(&mut self) {
        self.held.clear();
    }

    /// Reset the exercise to a fresh pending state (keeps id/spec).
    pub fn reset(&mut self) {
        let fresh = Self::new(self.id.clone(), self.spec.clone());
        if let Ok(mut fresh) = fresh {
            fresh.show_hints = self.show_hints;
            *self = fresh;
        }
    }

    /// Mark skipped and produce a result.
    pub fn skip(&mut self) -> ExerciseResult {
        if self.status == ExerciseStatus::Pending {
            self.status = ExerciseStatus::Skipped;
            self.finished_elapsed_ms = Some(self.started.elapsed().as_millis() as u64);
            self.feedback = "Exercise skipped.".into();
        }
        self.result()
    }

    /// Result snapshot. `status` is `pending` until completed or skipped.
    pub fn result(&self) -> ExerciseResult {
        ExerciseResult {
            exercise_id: self.id.clone(),
            kind: self.spec.kind_label().to_string(),
            status: self.status,
            expected: self.expected_labels(),
            attempts: self.attempts,
            elapsed_ms: self.elapsed_ms(),
            mistakes: self.mistakes.clone(),
        }
    }

    fn expected_labels(&self) -> Vec<String> {
        match &self.inner {
            Inner::Interval {
                root_name,
                target_name,
                up,
                ..
            } => {
                if *up {
                    vec![root_name.clone(), target_name.clone()]
                } else {
                    vec![target_name.clone(), root_name.clone()]
                }
            }
            Inner::Chord { expected_names, .. } => expected_names.clone(),
            Inner::Scale {
                note_names,
                expected_pcs,
                degree_drill,
                target_degree,
                ..
            } => {
                if *degree_drill {
                    vec![note_names[*target_degree % 7].clone()]
                } else {
                    let _ = expected_pcs;
                    let mut names = note_names.clone();
                    if let Some(first) = note_names.first() {
                        names.push(first.clone());
                    }
                    names
                }
            }
            Inner::Progression { chords, .. } => chords.iter().map(|c| c.name.clone()).collect(),
            Inner::EarTraining {
                target_label,
                kind,
                root_name,
                ..
            } => match kind {
                EarQuestionKind::Interval => vec![target_label.clone(), root_name.clone()],
                EarQuestionKind::ChordQuality => vec![format!("{} ({})", target_label, root_name)],
            },
        }
    }

    /// Description of the question shown above the exercise.
    pub fn title(&self) -> String {
        match &self.inner {
            Inner::Interval {
                root_name,
                interval_name,
                up,
                ..
            } => format!(
                "Play a {} {} {}",
                interval_name,
                if *up { "above" } else { "below" },
                root_name
            ),
            Inner::Chord {
                chord_name,
                inversion,
                bass_name,
                ..
            } => {
                if *inversion == 0 {
                    format!("Play {chord_name}")
                } else {
                    format!("Play {chord_name} with {bass_name} in the bass")
                }
            }
            Inner::Scale {
                root_name,
                scale_name,
                degree_drill,
                target_degree,
                ..
            } => {
                if *degree_drill {
                    format!(
                        "Find degree {} of {root_name} {scale_name}",
                        target_degree + 1
                    )
                } else {
                    format!("Play {root_name} {scale_name} from root to octave")
                }
            }
            Inner::Progression {
                progression_name,
                key,
                ..
            } => {
                format!("Play {progression_name} in {}", key.label())
            }
            Inner::EarTraining {
                kind, root_name, ..
            } => match kind {
                EarQuestionKind::Interval => {
                    format!("Listen and identify the interval above {root_name}")
                }
                EarQuestionKind::ChordQuality => {
                    format!("Listen and identify the chord quality on {root_name}")
                }
            },
        }
    }

    fn initial_prompt(&self) -> String {
        self.title()
    }

    /// Immediate live instruction/hint based on current held notes.
    pub fn live_hint(&self) -> String {
        if self.status == ExerciseStatus::Completed {
            return "Complete — nice work.".into();
        }
        if self.status == ExerciseStatus::Skipped {
            return "Skipped.".into();
        }
        match &self.inner {
            Inner::Chord {
                expected_pcs,
                expected_names,
                bass_pc,
                bass_name,
                ..
            } => {
                if self.held.is_empty() {
                    if self.show_hints {
                        format!(
                            "Play {} — {} in the bass.",
                            expected_names.join(" · "),
                            bass_name
                        )
                    } else {
                        self.title()
                    }
                } else {
                    let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
                    let expected_set: BTreeSet<u8> = expected_pcs.iter().copied().collect();
                    let name_for = |pc: u8| -> String {
                        expected_pcs
                            .iter()
                            .position(|p| *p == pc)
                            .map(|i| expected_names[i].clone())
                            .unwrap_or_else(|| Key::major(0).spell_pc(pc).to_string())
                    };
                    let missing: Vec<String> = expected_pcs
                        .iter()
                        .filter(|pc| !held_pcs.contains(pc))
                        .map(|pc| name_for(*pc))
                        .collect();
                    let extra: Vec<String> = held_pcs
                        .iter()
                        .filter(|pc| !expected_set.contains(pc))
                        .map(|pc| name_for(*pc))
                        .collect();
                    let held_names: Vec<String> = held_pcs.iter().map(|pc| name_for(*pc)).collect();
                    match (missing.is_empty(), extra.is_empty()) {
                        (true, true) => {
                            let lowest = self.held.iter().min().map(|n| n % 12);
                            if lowest == Some(*bass_pc) {
                                format!("{} ✓", self.title())
                            } else {
                                format!("Right notes — put {bass_name} in the bass.")
                            }
                        }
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
            }
            Inner::Scale {
                root_name,
                scale_name,
                expected_pcs,
                note_names,
                degree_drill,
                target_degree,
                step,
                ..
            } => {
                if *degree_drill {
                    if self.show_hints {
                        format!(
                            "Find degree {} of {root_name} {scale_name} — try {}.",
                            target_degree + 1,
                            note_names[*target_degree % 7]
                        )
                    } else {
                        format!(
                            "Find degree {} of {root_name} {scale_name}.",
                            target_degree + 1
                        )
                    }
                } else {
                    let next = expected_pcs.get(*step).copied().unwrap_or(expected_pcs[0]);
                    let next_name = note_names.get(*step % 7).cloned().unwrap_or_default();
                    if self.show_hints {
                        format!("Next: {next_name} ({}/{STEP_COUNT})", *step + 1)
                    } else {
                        let _ = next;
                        format!("Play note {} of {STEP_COUNT}", *step + 1)
                    }
                }
            }
            Inner::Interval {
                root_name,
                interval_name,
                up,
                ..
            } => {
                if self.held.is_empty() {
                    if self.show_hints {
                        format!(
                            "Play {root_name} and the {interval_name} {} it.",
                            if *up { "above" } else { "below" }
                        )
                    } else {
                        self.title()
                    }
                } else {
                    self.feedback.clone()
                }
            }
            Inner::Progression {
                chords,
                detected,
                key,
                ..
            } => {
                if let Some(chord) = chords.get(*detected) {
                    if self.show_hints {
                        format!(
                            "Next: {} {} — {}",
                            chord.roman,
                            chord.name,
                            chord.note_names.join(" · ")
                        )
                    } else {
                        format!("Next: {} {} in {}", chord.roman, chord.name, key.label())
                    }
                } else {
                    self.feedback.clone()
                }
            }
            Inner::EarTraining { .. } => self.feedback.clone(),
        }
    }

    /// Immediate local feedback for MIDI input. Returns true when the
    /// exercise transitioned from pending to complete.
    pub fn handle_midi(&mut self, event: MidiEvent) -> bool {
        if self.status != ExerciseStatus::Pending {
            return false;
        }
        // Ear training exercises answer with choices, not MIDI.
        if matches!(self.inner, Inner::EarTraining { .. }) {
            return false;
        }
        let was_complete = self.is_complete();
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
        match &mut self.inner {
            Inner::Interval { .. } => self.eval_interval(),
            Inner::Chord { .. } => self.eval_chord(),
            Inner::Scale { .. } => self.eval_scale(event),
            Inner::Progression { .. } => self.eval_progression(event),
            Inner::EarTraining { .. } => {}
        }
        !was_complete && self.is_complete()
    }

    fn name_for_pc_inner(&self, pc: u8) -> String {
        match &self.inner {
            Inner::Chord {
                expected_pcs,
                expected_names,
                key,
                ..
            } => expected_pcs
                .iter()
                .position(|p| *p == pc)
                .map(|i| expected_names[i].clone())
                .unwrap_or_else(|| key.spell_pc(pc).to_string()),
            Inner::Progression {
                chords,
                detected,
                key,
                ..
            } => {
                if let Some(chord) = chords.get(*detected) {
                    chord
                        .pcs
                        .iter()
                        .position(|p| *p == pc)
                        .map(|i| chord.note_names[i].clone())
                        .unwrap_or_else(|| key.spell_pc(pc).to_string())
                } else {
                    key.spell_pc(pc).to_string()
                }
            }
            Inner::Interval {
                key,
                root_pc,
                root_name,
                target_pc,
                target_name,
                ..
            } => {
                if pc == *root_pc {
                    root_name.clone()
                } else if pc == *target_pc {
                    target_name.clone()
                } else {
                    key.spell_pc(pc).to_string()
                }
            }
            Inner::Scale {
                note_names,
                expected_pcs,
                ..
            } => expected_pcs
                .iter()
                .position(|p| *p == pc)
                .map(|i| {
                    note_names
                        .get(i % note_names.len())
                        .cloned()
                        .unwrap_or_default()
                })
                .unwrap_or_else(|| Key::major(0).spell_pc(pc).to_string()),
            Inner::EarTraining { .. } => Key::major(0).spell_pc(pc).to_string(),
        }
    }

    fn eval_interval(&mut self) {
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        let (expected, lower_pc, root_name, target_name, interval_name, up, key) = match &self.inner
        {
            Inner::Interval {
                expected,
                lower_pc,
                root_name,
                target_name,
                interval_name,
                up,
                key,
                ..
            } => (
                expected.clone(),
                *lower_pc,
                root_name.clone(),
                target_name.clone(),
                *interval_name,
                *up,
                *key,
            ),
            _ => return,
        };
        if held_pcs == expected {
            let lowest = self.held.iter().min().map(|n| n % 12);
            if lowest == Some(lower_pc) && !self.held.is_empty() {
                let counted = match &self.inner {
                    Inner::Interval {
                        counted_gesture, ..
                    } => *counted_gesture,
                    _ => false,
                };
                if !counted {
                    self.attempts += 1;
                    if let Inner::Interval {
                        counted_gesture, ..
                    } = &mut self.inner
                    {
                        *counted_gesture = true;
                    }
                }
                self.complete(format!(
                    "{interval_name} {} {root_name} ✓",
                    if up { "above" } else { "below" }
                ));
            } else {
                let counted = match &self.inner {
                    Inner::Interval {
                        counted_gesture, ..
                    } => *counted_gesture,
                    _ => false,
                };
                self.feedback = format!(
                    "Right notes, wrong bass — {} must be the lowest note.",
                    if up {
                        root_name.clone()
                    } else {
                        target_name.clone()
                    }
                );
                if !counted {
                    self.attempts += 1;
                    let actual_pc = lowest.unwrap_or(lower_pc);
                    let actual_name = key.spell_pc(actual_pc).to_string();
                    let expected_lower_name = if up {
                        root_name.clone()
                    } else {
                        target_name.clone()
                    };
                    self.mistakes.push(Mistake {
                        played: vlow_to_high_names(&self.held, &held_pcs, |pc| {
                            if pc == lower_pc {
                                actual_name.clone()
                            } else {
                                key.spell_pc(pc).to_string()
                            }
                        }),
                        unexpected: vec![actual_name],
                        missing: vec![expected_lower_name],
                        detail: Some("Correct pitch classes but the lower note is wrong.".into()),
                    });
                    if let Inner::Interval {
                        counted_gesture, ..
                    } = &mut self.inner
                    {
                        *counted_gesture = true;
                    }
                }
            }
            return;
        }
        // Record a wrong complete pair when two or more distinct pitch classes
        // are held that do not match the expected pair.
        let counted = match &self.inner {
            Inner::Interval {
                counted_gesture, ..
            } => *counted_gesture,
            _ => false,
        };
        if held_pcs.len() >= expected.len() && !counted {
            self.attempts += 1;
            let name_for = |pc: u8| self.name_for_pc_inner(pc);
            let played: Vec<String> = held_pcs.iter().map(|pc| name_for(*pc)).collect();
            let unexpected: Vec<String> = held_pcs
                .iter()
                .filter(|pc| !expected.contains(pc))
                .map(|pc| name_for(*pc))
                .collect();
            let missing: Vec<String> = expected
                .iter()
                .filter(|pc| !held_pcs.contains(pc))
                .map(|pc| name_for(*pc))
                .collect();
            self.mistakes.push(Mistake {
                played,
                unexpected,
                missing,
                detail: None,
            });
            self.feedback = "Not those notes — try again.".into();
            if let Inner::Interval {
                counted_gesture, ..
            } = &mut self.inner
            {
                *counted_gesture = true;
            }
        }
    }

    fn eval_chord(&mut self) {
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        let (expected_pcs, expected_names, bass_pc, expected_count, prefer_flats, key, root_pc) =
            match &self.inner {
                Inner::Chord {
                    expected_pcs,
                    expected_names,
                    bass_pc,
                    prefer_flats,
                    key,
                    root_pc,
                    ..
                } => (
                    expected_pcs.clone(),
                    expected_names.clone(),
                    *bass_pc,
                    expected_pcs.len(),
                    *prefer_flats,
                    *key,
                    *root_pc,
                ),
                _ => return,
            };
        let expected_set: BTreeSet<u8> = expected_pcs.iter().copied().collect();
        let sig: Vec<u8> = held_pcs.iter().copied().collect();
        let chord_has_flats = expected_names.iter().any(|n| n.contains('b'));
        let name_for = |pc: u8| -> String {
            expected_pcs
                .iter()
                .position(|p| *p == pc)
                .map(|i| expected_names[i].clone())
                .unwrap_or_else(|| spell_chord_extra(pc, root_pc, key, chord_has_flats))
        };

        if held_pcs == expected_set && !self.held.is_empty() {
            let lowest = self.held.iter().min().map(|n| n % 12);
            if lowest == Some(bass_pc) {
                self.attempts += 1;
                let target = expected_names.join(" · ");
                self.complete(format!("{} ✓ — {target}", self.title()));
                if let Inner::Chord {
                    gesture_counted,
                    last_counted_sig,
                    ..
                } = &mut self.inner
                {
                    *gesture_counted = true;
                    *last_counted_sig = Some(sig);
                }
            } else {
                let actual_pc = lowest.unwrap_or(bass_pc);
                let actual_name = if prefer_flats {
                    music::spell_pc(actual_pc, true)
                } else {
                    key.spell_pc(actual_pc).to_string()
                };
                let expected_bass_name = expected_names
                    .iter()
                    .zip(expected_pcs.iter())
                    .find(|(_, pc)| **pc == bass_pc)
                    .map(|(name, _)| name.clone())
                    .unwrap_or_else(|| name_for(bass_pc));
                self.feedback = format!(
                    "Right chord tones, wrong bass — put {expected_bass_name} in the bass."
                );
                let counted_for_sig = match &self.inner {
                    Inner::Chord {
                        last_counted_sig, ..
                    } => last_counted_sig.as_ref() == Some(&sig),
                    _ => false,
                };
                if !counted_for_sig {
                    self.attempts += 1;
                    self.mistakes.push(Mistake {
                        played: expected_names.clone(),
                        unexpected: vec![actual_name],
                        missing: vec![expected_bass_name],
                        detail: Some(
                            "Correct chord tones but the requested bass note is not lowest.".into(),
                        ),
                    });
                    if let Inner::Chord {
                        last_counted_sig, ..
                    } = &mut self.inner
                    {
                        *last_counted_sig = Some(sig);
                    }
                }
            }
            return;
        }

        // A wrong full-size chord set: capture it as one mistake per distinct set.
        let already_counted = match &self.inner {
            Inner::Chord {
                last_counted_sig, ..
            } => last_counted_sig.as_ref() == Some(&sig),
            _ => false,
        };
        if held_pcs.len() >= expected_count && !already_counted {
            self.attempts += 1;
            let mut unexpected = Vec::new();
            let mut missing = Vec::new();
            for pc in held_pcs.iter().filter(|pc| !expected_set.contains(pc)) {
                unexpected.push(name_for(*pc));
            }
            for pc in expected_pcs.iter().filter(|pc| !held_pcs.contains(pc)) {
                missing.push(name_for(*pc));
            }
            let played: Vec<String> = held_pcs.iter().map(|pc| name_for(*pc)).collect();
            self.mistakes.push(Mistake {
                played,
                unexpected,
                missing,
                detail: None,
            });
            self.feedback = format!("Not quite — check the notes of {}.", self.title());
            if let Inner::Chord {
                last_counted_sig,
                gesture_counted,
                ..
            } = &mut self.inner
            {
                *last_counted_sig = Some(sig);
                *gesture_counted = true;
            }
        } else if !self.held.is_empty() {
            // Partial set: give local feedback, but do not count an attempt.
            let missing: Vec<String> = expected_pcs
                .iter()
                .filter(|pc| !held_pcs.contains(pc))
                .map(|pc| name_for(*pc))
                .collect();
            let extra: Vec<String> = held_pcs
                .iter()
                .filter(|pc| !expected_set.contains(pc))
                .map(|pc| name_for(*pc))
                .collect();
            self.feedback = match (missing.is_empty(), extra.is_empty()) {
                (false, true) => format!("Add {}", missing.join(" · ")),
                (true, false) => format!("Release {}", extra.join(" · ")),
                (false, false) => {
                    format!(
                        "Add {} · release {}",
                        missing.join(" · "),
                        extra.join(" · ")
                    )
                }
                (true, true) => self.title(),
            };
        } else {
            self.feedback = self.initial_prompt();
            if let Inner::Chord {
                gesture_counted,
                last_counted_sig,
                ..
            } = &mut self.inner
            {
                *gesture_counted = false;
                *last_counted_sig = None;
            }
        }
    }

    fn eval_scale(&mut self, event: MidiEvent) {
        // Only NoteOn advances scale/degree drills; releases just update held.
        let MidiEvent::NoteOn { note, .. } = event else {
            return;
        };
        if self.held[..self.held.len().saturating_sub(1)].contains(&note) {
            return;
        }
        let played_pc = note % 12;
        let mut completed: Option<String> = None;
        match &mut self.inner {
            Inner::Scale {
                root_name,
                scale_name,
                note_names,
                expected_pcs,
                degree_drill,
                target_degree,
                step,
                counted_on_held,
                root_pc,
                scale_index,
                ..
            } => {
                if *degree_drill {
                    let expected_pc = theory::scale_pcs(*root_pc, &theory::SCALES[*scale_index])
                        [*target_degree % 7];
                    if played_pc == expected_pc {
                        self.attempts += 1;
                        let name = note_names[*target_degree % 7].clone();
                        completed = Some(format!(
                            "Degree {} of {root_name} {scale_name} is {name} ✓",
                            *target_degree + 1
                        ));
                    } else if counted_on_held.insert(played_pc) {
                        self.attempts += 1;
                        let played_name =
                            music::spell_pc(played_pc, note_names.iter().any(|n| n.contains('b')));
                        let expected_name = note_names[*target_degree % 7].clone();
                        self.mistakes.push(Mistake {
                            played: vec![played_name.clone()],
                            unexpected: vec![played_name.clone()],
                            missing: vec![expected_name.clone()],
                            detail: None,
                        });
                        self.feedback = format!(
                            "That's not degree {} — expected {expected_name}, played {played_name}.",
                            *target_degree + 1
                        );
                    }
                } else {
                    let expected_pc = expected_pcs[*step % expected_pcs.len()];
                    if played_pc == expected_pc {
                        *step += 1;
                        let name = note_names[(*step - 1) % 7].clone();
                        if *step >= STEP_COUNT {
                            self.attempts += 1;
                            completed = Some(format!("Nice! You played {root_name} {scale_name}."));
                        } else {
                            self.feedback = format!("{name} ✓");
                        }
                    } else if counted_on_held.insert(played_pc) {
                        self.attempts += 1;
                        let expected_name = note_names[*step % 7].clone();
                        let played_name =
                            music::spell_pc(played_pc, note_names.iter().any(|n| n.contains('b')));
                        self.mistakes.push(Mistake {
                            played: vec![played_name.clone()],
                            unexpected: vec![played_name.clone()],
                            missing: vec![expected_name.clone()],
                            detail: None,
                        });
                        self.feedback =
                            format!("Not quite — expected {expected_name}, played {played_name}.");
                    }
                }
            }
            _ => {}
        }
        if let Some(message) = completed {
            self.complete(message);
        }
    }

    fn eval_progression(&mut self, event: MidiEvent) {
        let held_pcs: BTreeSet<u8> = self.held.iter().map(|n| n % 12).collect();
        let (chords, detected, detected_on, key, prefer_flats) = match &self.inner {
            Inner::Progression {
                chords,
                detected,
                detected_on,
                key,
                prefer_flats,
                ..
            } => (
                chords.clone(),
                *detected,
                detected_on.clone(),
                *key,
                *prefer_flats,
            ),
            _ => return,
        };
        let Some(expected) = chords.get(detected) else {
            return;
        };
        let expected_pcs: BTreeSet<u8> = expected.pcs.iter().copied().collect();
        if held_pcs == expected_pcs && detected_on.as_ref() != Some(&held_pcs) {
            self.attempts += 1;
            let expected_notes = expected.note_names.clone();
            let expected_name = expected.name.clone();
            let expected_roman = expected.roman.clone();
            let next_index = detected + 1;
            if let Inner::Progression {
                detected,
                detected_on,
                last_counted_sig,
                gesture_counted,
                ..
            } = &mut self.inner
            {
                *detected = next_index;
                *detected_on = Some(held_pcs.clone());
                *last_counted_sig = Some(held_pcs.iter().copied().collect());
                *gesture_counted = true;
            }
            if next_index >= chords.len() {
                self.complete(format!(
                    "Nice! You played {} in {}.",
                    match &self.inner {
                        Inner::Progression {
                            progression_name, ..
                        } => progression_name.clone(),
                        _ => String::new(),
                    },
                    key.label()
                ));
            } else {
                self.feedback = format!(
                    "{expected_roman} {expected_name} ✓ — {}",
                    expected_notes.join(" · ")
                );
            }
            return;
        }
        if held_pcs == expected_pcs {
            return;
        }
        let already = match &self.inner {
            Inner::Progression {
                last_counted_sig,
                detected_on,
                ..
            } => {
                detected_on.as_ref() == Some(&held_pcs)
                    || last_counted_sig.as_ref()
                        == Some(&held_pcs.iter().copied().collect::<Vec<_>>())
            }
            _ => false,
        };
        if held_pcs.len() >= expected.pcs.len() && !already {
            self.attempts += 1;
            let name_for = |pc: u8| -> String {
                expected
                    .pcs
                    .iter()
                    .position(|p| *p == pc)
                    .map(|i| expected.note_names[i].clone())
                    .unwrap_or_else(|| {
                        if prefer_flats {
                            music::spell_pc(pc, true)
                        } else {
                            key.spell_pc(pc).to_string()
                        }
                    })
            };
            let played: Vec<String> = held_pcs.iter().map(|pc| name_for(*pc)).collect();
            let unexpected: Vec<String> = held_pcs
                .iter()
                .filter(|pc| !expected_pcs.contains(pc))
                .map(|pc| name_for(*pc))
                .collect();
            let missing: Vec<String> = expected
                .pcs
                .iter()
                .filter(|pc| !held_pcs.contains(pc))
                .map(|pc| name_for(*pc))
                .collect();
            self.mistakes.push(Mistake {
                played,
                unexpected,
                missing,
                detail: None,
            });
            self.feedback = format!(
                "Not {}. Next: {} {} — {}",
                Key::major(0).name(),
                expected.roman,
                expected.name,
                expected.note_names.join(" · ")
            );
            if let Inner::Progression {
                last_counted_sig,
                gesture_counted,
                ..
            } = &mut self.inner
            {
                *last_counted_sig = Some(held_pcs.iter().copied().collect());
                *gesture_counted = true;
            }
        } else if held_pcs.is_empty() {
            if let Inner::Progression {
                gesture_counted, ..
            } = &mut self.inner
            {
                *gesture_counted = false;
            }
            let _ = event;
        }
    }

    fn complete(&mut self, feedback: String) {
        if self.status == ExerciseStatus::Pending {
            self.status = ExerciseStatus::Completed;
            self.finished_elapsed_ms = Some(self.started.elapsed().as_millis() as u64);
            self.feedback = feedback;
        }
    }

    /// Pitch classes to dot on the keyboard as a hint (empty for ear
    /// training). Respects the progression's current chord.
    pub fn hint_pcs(&self) -> Vec<u8> {
        let mut pcs: Vec<u8> = match &self.inner {
            Inner::Interval { expected, .. } => expected.iter().copied().collect(),
            Inner::Chord { expected_pcs, .. } => expected_pcs.clone(),
            Inner::Scale {
                expected_pcs,
                step,
                degree_drill,
                target_degree,
                ..
            } => {
                if *degree_drill {
                    vec![expected_pcs[*target_degree % 7]]
                } else {
                    vec![expected_pcs[*step % expected_pcs.len()]]
                }
            }
            Inner::Progression {
                chords, detected, ..
            } => chords
                .get(*detected)
                .map(|c| c.pcs.clone())
                .unwrap_or_default(),
            Inner::EarTraining { .. } => Vec::new(),
        };
        pcs.sort_unstable();
        pcs.dedup();
        pcs
    }

    /// Audio demonstration for the exercise target (Hear button).
    pub fn demo_audio(&self) -> Option<(Vec<Vec<u8>>, f32)> {
        match &self.inner {
            Inner::Interval {
                root_pc,
                semitones,
                up,
                ..
            } => {
                let root_midi = 60i32 + *root_pc as i32;
                let target_midi = if *up {
                    root_midi + *semitones as i32
                } else {
                    root_midi - *semitones as i32
                };
                Some((
                    vec![
                        vec![root_midi.clamp(0, 127) as u8],
                        vec![target_midi.clamp(0, 127) as u8],
                    ],
                    0.55,
                ))
            }
            Inner::Chord {
                root_pc,
                quality_index,
                inversion,
                ..
            } => {
                let q = &QUALITIES[*quality_index];
                let notes = crate::chord_builder::voiced_midi(*root_pc, q.intervals, *inversion);
                Some((vec![notes], 1.1))
            }
            Inner::Scale {
                root_pc,
                scale_index,
                ..
            } => {
                let scale = &theory::SCALES[*scale_index];
                let root_midi = 60i32 + *root_pc as i32;
                let mut blocks: Vec<Vec<u8>> = scale
                    .intervals
                    .iter()
                    .map(|i| vec![(root_midi + *i as i32).clamp(0, 127) as u8])
                    .collect();
                blocks.push(vec![(root_midi + 12).clamp(0, 127) as u8]);
                Some((blocks, 0.32))
            }
            Inner::Progression { chords, .. } => {
                let blocks: Vec<Vec<u8>> = chords
                    .iter()
                    .map(|chord| audio::pcs_to_midi(&chord.pcs))
                    .collect();
                Some((blocks, 0.8))
            }
            Inner::EarTraining {
                blocks, step_ms, ..
            } => Some((blocks.clone(), *step_ms as f32 / 1000.0)),
        }
    }

    // ---- Ear-training specific API ----

    pub fn ear_options(&self) -> Option<Vec<String>> {
        match &self.inner {
            Inner::EarTraining { options, .. } => Some(options.clone()),
            _ => None,
        }
    }

    pub fn ear_correct_option(&self) -> Option<usize> {
        match &self.inner {
            Inner::EarTraining { correct_option, .. } => Some(*correct_option),
            _ => None,
        }
    }

    /// Audio blocks to demonstrate the exercise (ear training's question clip).
    pub fn ear_audio(&self) -> Option<Vec<Vec<u8>>> {
        match &self.inner {
            Inner::EarTraining { blocks, .. } => Some(blocks.clone()),
            _ => None,
        }
    }

    /// Submit a multiple-choice answer for an ear-training exercise. Returns
    /// true when this answer completes the exercise.
    pub fn answer_option(&mut self, option: usize) -> bool {
        if self.status != ExerciseStatus::Pending {
            return false;
        }
        let was_complete = false;
        let (correct, options, target_label, root_name, kind) = match &self.inner {
            Inner::EarTraining {
                correct_option,
                options,
                target_label,
                root_name,
                kind,
                ..
            } => (
                *correct_option,
                options.clone(),
                target_label.clone(),
                root_name.clone(),
                *kind,
            ),
            _ => return false,
        };
        let Some(label) = options.get(option).cloned() else {
            return false;
        };
        self.attempts += 1;
        if option == correct {
            let explanation = match kind {
                EarQuestionKind::Interval => {
                    format!("that was the {target_label} above {root_name}")
                }
                EarQuestionKind::ChordQuality => {
                    format!("that was a {target_label} chord on {root_name}")
                }
            };
            self.complete(format!("Correct — {explanation}."));
            if let Inner::EarTraining { answered, .. } = &mut self.inner {
                *answered = true;
            }
            true
        } else {
            self.mistakes.push(Mistake {
                played: vec![label.clone()],
                unexpected: vec![label.clone()],
                missing: vec![target_label.clone()],
                detail: Some("Wrong multiple-choice option.".into()),
            });
            self.feedback = format!("Not quite — {label} isn't it. Listen again and retry.");
            if let Inner::EarTraining { answered, .. } = &mut self.inner {
                *answered = false;
            }
            let _ = was_complete;
            false
        }
    }
}

fn vlow_to_high_names<F>(held: &[u8], held_pcs: &BTreeSet<u8>, name_for: F) -> Vec<String>
where
    F: Fn(u8) -> String,
{
    let mut notes = held.to_vec();
    notes.sort_unstable();
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();
    for midi in notes {
        let pc = midi % 12;
        if held_pcs.contains(&pc) && seen.insert(pc) {
            names.push(name_for(pc));
        }
    }
    names
}

/// Default fixture spec names used by tests/simulator for deterministic lessons.
pub fn chord_spec(root: &str, quality: &str, inversion: Option<usize>) -> ExerciseSpec {
    ExerciseSpec::Chord {
        root: root.to_string(),
        quality: quality.to_string(),
        inversion,
        show_hints: Some(false),
        prompt: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord_exercise(root: &str, quality: &str) -> Exercise {
        Exercise::new(
            "ex-123",
            ExerciseSpec::Chord {
                root: root.into(),
                quality: quality.into(),
                inversion: None,
                show_hints: Some(false),
                prompt: None,
            },
        )
        .unwrap()
    }

    fn note_on(ex: &mut Exercise, note: u8) -> bool {
        ex.handle_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        })
    }

    fn note_off(ex: &mut Exercise, note: u8) -> bool {
        ex.handle_midi(MidiEvent::NoteOff { note })
    }

    #[test]
    fn chord_error_identifies_unexpected_and_missing_tones() {
        let mut ex = chord_exercise("C", "maj7");
        // Play C7 (Bb instead of B) as an attempt.
        for note in [60, 64, 67, 70] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.attempts(), 1);
        assert_eq!(ex.mistakes().len(), 1);
        let mistake = &ex.mistakes()[0];
        assert_eq!(mistake.played, ["C", "E", "G", "Bb"]);
        assert_eq!(mistake.unexpected, ["Bb"]);
        assert_eq!(mistake.missing, ["B"]);
        for note in [60, 64, 67, 70] {
            note_off(&mut ex, note);
        }
        // Now play Cmaj7 correctly.
        for note in [60, 64, 67, 71] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.status(), ExerciseStatus::Completed);
        let result = ex.result();
        assert_eq!(result.status, ExerciseStatus::Completed);
        assert_eq!(result.expected, ["C", "E", "G", "B"]);
        assert_eq!(result.attempts, 2);
        assert_eq!(result.mistakes.len(), 1);
        assert!(result.elapsed_ms <= 5_000);
    }

    #[test]
    fn chord_inversion_requires_requested_bass() {
        let mut ex = Exercise::new(
            "inv",
            ExerciseSpec::Chord {
                root: "C".into(),
                quality: "major".into(),
                inversion: Some(1),
                show_hints: Some(true),
                prompt: None,
            },
        )
        .unwrap();
        // Root position C E G fails the bass check.
        for note in [60, 64, 67] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.status(), ExerciseStatus::Pending);
        assert!(ex.feedback().contains("wrong bass"));
        assert_eq!(ex.attempts(), 1);
        for note in [60, 64, 67] {
            note_off(&mut ex, note);
        }
        // E3 G3 C4 with E in the bass.
        for note in [52, 55, 60] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.status(), ExerciseStatus::Completed);
    }

    #[test]
    fn scale_full_run_and_degree_drill() {
        let mut ex = Exercise::new(
            "scale",
            ExerciseSpec::Scale {
                root: "C".into(),
                scale: "Major".into(),
                drill: None,
                degree: None,
                show_hints: Some(true),
                prompt: None,
            },
        )
        .unwrap();
        // Wrong note first records a mistake.
        note_on(&mut ex, 61);
        assert_eq!(ex.attempts(), 1);
        assert_eq!(ex.status(), ExerciseStatus::Pending);
        note_off(&mut ex, 61);
        for midi in [60u8, 62, 64, 65, 67, 69, 71, 72] {
            note_on(&mut ex, midi);
            note_off(&mut ex, midi);
        }
        assert_eq!(ex.status(), ExerciseStatus::Completed);
        let result = ex.result();
        assert_eq!(result.expected, ["C", "D", "E", "F", "G", "A", "B", "C"]);
        assert_eq!(result.attempts, 2);
        assert_eq!(result.mistakes.len(), 1);

        let mut degree = Exercise::new(
            "degree",
            ExerciseSpec::Scale {
                root: "C".into(),
                scale: "Major".into(),
                drill: Some("degree".into()),
                degree: Some(4),
                show_hints: Some(false),
                prompt: None,
            },
        )
        .unwrap();
        assert!(degree.title().contains("degree 5"));
        note_on(&mut degree, 67);
        assert_eq!(degree.status(), ExerciseStatus::Completed);
        assert_eq!(degree.result().expected, ["G"]);
    }

    #[test]
    fn interval_requires_direction_and_bass() {
        let mut ex = Exercise::new(
            "interval",
            ExerciseSpec::Interval {
                root: "C".into(),
                interval: "Major 3rd".into(),
                direction: Some("below".into()),
                show_hints: Some(true),
                prompt: None,
            },
        )
        .unwrap();
        // Correct pitch classes but G#4 is above C4, not below it.
        for note in [60, 68] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.status(), ExerciseStatus::Pending);
        assert_eq!(ex.attempts(), 1);
        assert!(ex.feedback().contains("wrong bass"));
        for note in [60, 68] {
            note_off(&mut ex, note);
        }
        // G#3 below C4.
        for note in [56, 60] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.status(), ExerciseStatus::Completed);
        assert_eq!(ex.result().expected, ["G#", "C"]);
    }

    #[test]
    fn progression_advances_chord_by_chord() {
        let mut ex = Exercise::new(
            "prog",
            ExerciseSpec::Progression {
                key: "Bb".into(),
                mode: Some("major".into()),
                progression: Some("ii – V – I".into()),
                progression_index: None,
                show_hints: Some(true),
                prompt: None,
            },
        )
        .unwrap();
        assert_eq!(ex.result().expected, ["Cm7", "F7", "Bbmaj7"]);
        // Wrong chord (C7) records a mistake.
        for note in [60, 64, 67, 70] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.attempts(), 1);
        assert_eq!(ex.mistakes()[0].unexpected, ["E"]);
        for note in [60, 64, 67, 70] {
            note_off(&mut ex, note);
        }
        // Cm7
        for note in [60, 63, 67, 70] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.status(), ExerciseStatus::Pending);
        for note in [60, 63, 67, 70] {
            note_off(&mut ex, note);
        }
        // F7
        for note in [65, 69, 72, 75] {
            note_on(&mut ex, note);
        }
        for note in [65, 69, 72, 75] {
            note_off(&mut ex, note);
        }
        // Bbmaj7
        for note in [58, 62, 65, 69] {
            note_on(&mut ex, note);
        }
        assert_eq!(ex.status(), ExerciseStatus::Completed);
        let result = ex.result();
        assert_eq!(result.attempts, 4);
        assert_eq!(result.mistakes.len(), 1);
    }

    #[test]
    fn ear_training_answers_deterministically_and_retries() {
        let mut ex = Exercise::new(
            "ear",
            ExerciseSpec::EarTraining {
                kind: "interval".into(),
                root: Some("C".into()),
                target: Some("Perfect 5th".into()),
                show_hints: Some(false),
                prompt: None,
            },
        )
        .unwrap();
        let options = ex.ear_options().unwrap();
        assert_eq!(options.len(), 4);
        let correct = ex.ear_correct_option().unwrap();
        assert_eq!(options[correct], "Perfect 5th");
        let wrong = (correct + 1) % 4;
        assert!(!ex.answer_option(wrong));
        assert_eq!(ex.status(), ExerciseStatus::Pending);
        assert_eq!(ex.attempts(), 1);
        assert_eq!(ex.mistakes().len(), 1);
        assert!(ex.answer_option(correct));
        assert_eq!(ex.status(), ExerciseStatus::Completed);
        assert_eq!(ex.attempts(), 2);
        assert!(ex.ear_audio().is_some());
    }

    #[test]
    fn skip_and_reset_work() {
        let mut ex = chord_exercise("D", "m7");
        let result = ex.skip();
        assert_eq!(result.status, ExerciseStatus::Skipped);
        assert_eq!(result.expected, ["D", "F", "A", "C"]);
        ex.reset();
        assert_eq!(ex.status(), ExerciseStatus::Pending);
        assert_eq!(ex.attempts(), 0);
        assert!(ex.mistakes().is_empty());
    }

    #[test]
    fn validates_specs() {
        assert!(ExerciseSpec::Chord {
            root: "H".into(),
            quality: "m7".into(),
            inversion: None,
            show_hints: None,
            prompt: None,
        }
        .validate()
        .is_err());
        assert!(ExerciseSpec::Chord {
            root: "C".into(),
            quality: "m7".into(),
            inversion: None,
            show_hints: None,
            prompt: None,
        }
        .validate()
        .is_ok());
        let err = Exercise::new(
            "x",
            ExerciseSpec::Progression {
                key: "C".into(),
                mode: Some("major".into()),
                progression: None,
                progression_index: None,
                show_hints: None,
                prompt: None,
            },
        )
        .unwrap_err();
        assert!(err.contains("required"));
    }
}
