#![allow(dead_code)]
//! Fast pedagogical feedback from OpenCode Go decision models (TypeSafe Jev).
//!
//! Musical correctness is still graded locally and deterministically. When a
//! meaningful attempt/completion happens, the app asks a small System One
//! decision model to classify the likely misconception and the best immediate
//! next step. The response arrives in a few hundred milliseconds, so the
//! exercise card can show a rapid tip while the larger teacher model continues
//! its slower conversational turn.

use std::time::{Duration, Instant};

use rig_typesafeai::{Choice, Evaluate, JevConfig, Query};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::teacher::exercise::{ExerciseResult, ExerciseSpec, ExerciseStatus};

pub const DEFAULT_DECISION_MODEL: &str = "jev-1.16";
pub const SYSTEM_ONE_ENDPOINT: &str = "https://opencode.ai/inference/go/systemone/v1/systemone";
pub const ENV_DECISION_MODEL: &str = "THEORYBOX_TEACHER_DECISION_MODEL";

/// Resolve the configured decision model. Set the env var to `off`/`none`/empty
/// to disable fast decision feedback.
pub fn configured_decision_model() -> Option<String> {
    let raw = std::env::var(ENV_DECISION_MODEL).ok();
    resolve_decision_model(raw.as_deref())
}

pub fn resolve_decision_model(raw: Option<&str>) -> Option<String> {
    match raw {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty()
                || matches!(
                    trimmed.to_ascii_lowercase().as_str(),
                    "off" | "none" | "false" | "disabled"
                )
            {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        None => Some(DEFAULT_DECISION_MODEL.to_string()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackCategory {
    SeventhQuality,
    WrongChordTone,
    BassOrInversion,
    ScaleDegree,
    IntervalDirection,
    IntervalSize,
    WrongChoice,
    ProgressionOrder,
    Incomplete,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackNext {
    Retry,
    ShowHint,
    Simplify,
    PracticeAgain,
    MoveOn,
    Celebrate,
}

impl FeedbackNext {
    pub fn label(self) -> &'static str {
        match self {
            Self::Retry => "Try again",
            Self::ShowHint => "Show hint",
            Self::Simplify => "Simplify",
            Self::PracticeAgain => "Practise a similar one",
            Self::MoveOn => "Move on",
            Self::Celebrate => "Nice work",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackTone {
    Success,
    Tip,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuickFeedback {
    pub exercise_id: String,
    pub title: String,
    pub message: String,
    pub tone: FeedbackTone,
    pub category: FeedbackCategory,
    pub next_action: FeedbackNext,
    pub confidence: Option<f32>,
    pub model: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptStage {
    WrongAttempt,
    Completed,
    Skipped,
}

impl AttemptStage {
    fn as_str(self) -> &'static str {
        match self {
            Self::WrongAttempt => "wrong_attempt",
            Self::Completed => "completed",
            Self::Skipped => "skipped",
        }
    }
}

pub fn stage_for(result: &ExerciseResult) -> AttemptStage {
    match result.status {
        ExerciseStatus::Pending => AttemptStage::WrongAttempt,
        ExerciseStatus::Completed => AttemptStage::Completed,
        ExerciseStatus::Skipped => AttemptStage::Skipped,
    }
}

fn build_query() -> Result<
    impl rig_typesafeai::Query<
        Output = (
            rig_typesafeai::ChoiceAnswer<FeedbackCategory>,
            rig_typesafeai::ChoiceAnswer<FeedbackNext>,
        ),
    >,
    String,
> {
    let category = Choice::new(
        "What best describes the student's mistake or achievement in this music theory exercise? Local grading is authoritative; classify the likely pedagogical issue.",
        [
            (FeedbackCategory::SeventhQuality, "Confused the chord's seventh quality (for example major seventh vs minor/dominant seventh)"),
            (FeedbackCategory::WrongChordTone, "Played a wrong chord tone, or missed a required chord tone"),
            (FeedbackCategory::BassOrInversion, "The chord tones were right, but the bass note / inversion was wrong"),
            (FeedbackCategory::ScaleDegree, "Wrong scale note or scale degree"),
            (FeedbackCategory::IntervalDirection, "Used the right interval notes but the wrong direction or lower note"),
            (FeedbackCategory::IntervalSize, "Wrong interval size"),
            (FeedbackCategory::WrongChoice, "Wrong multiple-choice identification in an ear-training question"),
            (FeedbackCategory::ProgressionOrder, "Played the wrong chord for the progression position"),
            (FeedbackCategory::Incomplete, "Only part of the required answer/notes was played"),
            (FeedbackCategory::None, "No specific misconception; the answer was correct or the exercise was skipped"),
        ],
    )
    .map_err(|e| e.to_string())?
    .named("category")
    .map_err(|e| e.to_string())?;
    let next = Choice::new(
        "What single next step would help this student most right now?",
        [
            (
                FeedbackNext::Retry,
                "Try the same exercise again immediately",
            ),
            (
                FeedbackNext::ShowHint,
                "Reveal hints or target notes before retrying",
            ),
            (
                FeedbackNext::Simplify,
                "Simplify or contrast with a smaller example",
            ),
            (
                FeedbackNext::PracticeAgain,
                "Practise a similar example to reinforce the idea",
            ),
            (FeedbackNext::MoveOn, "Move on to the next concept"),
            (
                FeedbackNext::Celebrate,
                "Celebrate / consolidate the success",
            ),
        ],
    )
    .map_err(|e| e.to_string())?
    .named("next")
    .map_err(|e| e.to_string())?;
    Ok(category.join(next))
}

fn build_state(
    stage: AttemptStage,
    spec: Option<&ExerciseSpec>,
    result: &ExerciseResult,
    student_context: Option<&str>,
) -> Value {
    json!({
        "task": "Provide a fast music-theory teaching diagnosis. Correctness is already graded locally; explain the likely misconception and best next step.",
        "attempt_stage": stage.as_str(),
        "exercise_kind": result.kind,
        "exercise_spec": spec,
        "result": {
            "exercise_id": result.exercise_id,
            "status": result.status,
            "expected": result.expected,
            "attempts": result.attempts,
            "elapsed_ms": result.elapsed_ms,
            "mistakes": result.mistakes,
        },
        "student_context": student_context,
    })
}

/// Call the OpenCode Go System One endpoint with a decision model.
pub async fn evaluate_quick_feedback(
    api_key: String,
    model: String,
    result: ExerciseResult,
    spec: Option<ExerciseSpec>,
    student_context: Option<String>,
) -> Result<QuickFeedback, String> {
    let started = Instant::now();
    let stage = stage_for(&result);
    let state = build_state(stage, spec.as_ref(), &result, student_context.as_deref());
    let query = build_query()?;
    let client = JevConfig::new(api_key)
        .model(model.clone())
        .with_endpoint(SYSTEM_ONE_ENDPOINT)
        .client()
        .evaluation();
    let evaluation = tokio::time::timeout(Duration::from_secs(4), client.evaluate(&state, query))
        .await
        .map_err(|_| "decision model timed out".to_string())?
        .map_err(|err| err.to_string())?;
    let (category_answer, next_answer) = evaluation.answers;
    Ok(build_feedback(
        result.exercise_id.clone(),
        model,
        &result,
        spec.as_ref(),
        category_answer.choice,
        next_answer.choice,
        category_answer.confidence,
        started.elapsed().as_millis() as u64,
    ))
}

/// Deterministic template rendering from the decision model's typed answer.
/// Kept pure for tests.
#[allow(clippy::too_many_arguments)]
pub fn build_feedback(
    exercise_id: String,
    model: String,
    result: &ExerciseResult,
    _spec: Option<&ExerciseSpec>,
    category: FeedbackCategory,
    next_action: FeedbackNext,
    confidence: Option<f64>,
    latency_ms: u64,
) -> QuickFeedback {
    let stage = stage_for(result);
    let last_mistake = result.mistakes.last();
    let expected = if result.expected.is_empty() {
        "the target".to_string()
    } else {
        result.expected.join(" · ")
    };
    let played = last_mistake
        .map(|mistake| mistake.played.join(" · "))
        .filter(|value| !value.is_empty());
    let unexpected = last_mistake
        .map(|mistake| mistake.unexpected.join(" · "))
        .filter(|value| !value.is_empty());
    let missing = last_mistake
        .map(|mistake| mistake.missing.join(" · "))
        .filter(|value| !value.is_empty());

    let (title, message, tone) = match stage {
        AttemptStage::Completed => {
            if result.mistakes.is_empty() && result.attempts <= 1 {
                (
                    "Clean first try".to_string(),
                    format!(
                        "You played {expected} accurately on the first attempt. Lock in the sound before moving on."
                    ),
                    FeedbackTone::Success,
                )
            } else {
                (
                    "Recovered and completed".to_string(),
                    format!(
                        "You worked through {} attempt{} and finished with {expected}. That correction is the part worth remembering.",
                        result.attempts,
                        if result.attempts == 1 { "" } else { "s" }
                    ),
                    FeedbackTone::Success,
                )
            }
        }
        AttemptStage::Skipped => (
            "Skipped for now".to_string(),
            format!(
                "No problem — come back to {expected} when you're ready, or try a simpler example first."
            ),
            FeedbackTone::Info,
        ),
        AttemptStage::WrongAttempt => match category {
            FeedbackCategory::SeventhQuality => (
                "Check the seventh".to_string(),
                match (unexpected, missing) {
                    (Some(unexpected), Some(missing)) => format!(
                        "You played {unexpected}, but this chord needs {missing}. A major seventh sits a semitone below the octave; a minor/dominant seventh sits a whole tone below."
                    ),
                    _ => format!(
                        "Compare the seventh of the chord carefully — the target tones are {expected}."
                    ),
                },
                FeedbackTone::Tip,
            ),
            FeedbackCategory::BassOrInversion => (
                "Watch the bass note".to_string(),
                match missing {
                    Some(missing) => format!(
                        "The chord tones were right, but {missing} needs to be the lowest note. Put {missing} in the bass and keep the rest above it."
                    ),
                    None => "The chord tones were right — check which note is in the bass.".to_string(),
                },
                FeedbackTone::Tip,
            ),
            FeedbackCategory::WrongChordTone => (
                "Check the chord tones".to_string(),
                match (unexpected, missing) {
                    (Some(unexpected), Some(missing)) => format!(
                        "{unexpected} doesn't belong in this chord; include {missing} instead. Expected tones: {expected}."
                    ),
                    (Some(unexpected), None) => format!(
                        "Release {unexpected} — this chord is built from {expected}."
                    ),
                    (None, Some(missing)) => format!(
                        "Add {missing} while keeping the other tones held. Expected: {expected}."
                    ),
                    _ => format!("Play all the required chord tones together: {expected}."),
                },
                FeedbackTone::Tip,
            ),
            FeedbackCategory::ScaleDegree => (
                "Check the scale degree".to_string(),
                match (unexpected, missing) {
                    (Some(wrong), Some(missing)) => format!(
                        "You played {wrong} — the next note should be {missing}. Expected scale tones: {expected}."
                    ),
                    (None, Some(missing)) => format!(
                        "The next note should be {missing}. Expected scale tones: {expected}."
                    ),
                    _ => format!("Follow the scale one degree at a time: {expected}."),
                },
                FeedbackTone::Tip,
            ),
            FeedbackCategory::IntervalDirection => (
                "Check the direction / bass".to_string(),
                format!(
                    "The two notes are right — make sure the lower note is the correct one for the direction. Target interval: {expected}."
                ),
                FeedbackTone::Tip,
            ),
            FeedbackCategory::IntervalSize => (
                "Check the interval size".to_string(),
                match (unexpected, missing) {
                    (Some(unexpected), Some(missing)) => format!(
                        "You played {unexpected}; the interval needs {missing}. Target notes: {expected}."
                    ),
                    _ => format!("Count the semitones carefully — the target interval is {expected}."),
                },
                FeedbackTone::Tip,
            ),
            FeedbackCategory::WrongChoice => (
                "Listen for the contrast".to_string(),
                match played {
                    Some(played) => format!(
                        "You chose {played}; the answer is {expected}. Replay the clip and focus on that specific difference."
                    ),
                    None => format!("The correct answer is {expected}. Replay the clip and listen for that contrast."),
                },
                FeedbackTone::Tip,
            ),
            FeedbackCategory::ProgressionOrder => (
                "Check the next chord".to_string(),
                match (unexpected, missing) {
                    (Some(unexpected), Some(missing)) => format!(
                        "{unexpected} isn't next in this progression. The next chord needs {missing} (part of {expected})."
                    ),
                    _ => format!("The progression expects the next chord from {expected}."),
                },
                FeedbackTone::Tip,
            ),
            FeedbackCategory::Incomplete | FeedbackCategory::None => (
                "Keep building the answer".to_string(),
                match played {
                    Some(played) => format!(
                        "You have {played} so far. The complete target is {expected}."
                    ),
                    None => format!("The complete target is {expected}."),
                },
                FeedbackTone::Tip,
            ),
        },
    };

    let mut message = message;
    match next_action {
        FeedbackNext::ShowHint => {
            message.push_str(" Tip: use Show hint if you want the target notes highlighted.")
        }
        FeedbackNext::Simplify => message.push_str(" Try a smaller/simpler version first."),
        FeedbackNext::PracticeAgain => {
            message.push_str(" Practise a similar example next to reinforce it.")
        }
        FeedbackNext::MoveOn => message.push_str(" You're ready to move on."),
        FeedbackNext::Celebrate => {}
        FeedbackNext::Retry => message.push_str(" Give it another go when ready."),
    }

    QuickFeedback {
        exercise_id,
        title,
        message,
        tone,
        category,
        next_action,
        confidence: confidence.map(|value| value.clamp(0.0, 1.0) as f32),
        model,
        latency_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teacher::exercise::{Exercise, ExerciseSpec, Mistake};

    fn chord_result(root: &str, quality: &str) -> (ExerciseResult, ExerciseSpec) {
        let spec = ExerciseSpec::Chord {
            root: root.into(),
            quality: quality.into(),
            inversion: None,
            show_hints: Some(false),
            prompt: None,
        };
        let mut ex = Exercise::new("ex-1", spec.clone()).unwrap();
        for note in [60u8, 64, 67, 70] {
            ex.handle_midi(crate::midi::MidiEvent::NoteOn {
                note,
                velocity: 100,
            });
        }
        (ex.result(), spec)
    }

    #[test]
    fn decision_model_resolution_and_disable_switch() {
        assert_eq!(
            resolve_decision_model(None),
            Some(DEFAULT_DECISION_MODEL.to_string())
        );
        assert_eq!(
            resolve_decision_model(Some("jev-1.14")),
            Some("jev-1.14".to_string())
        );
        assert_eq!(resolve_decision_model(Some("off")), None);
        assert_eq!(resolve_decision_model(Some("none")), None);
        assert_eq!(resolve_decision_model(Some("")), None);
    }

    #[test]
    fn query_and_state_are_valid_decision_inputs() {
        let (result, spec) = chord_result("C", "maj7");
        let state = build_state(
            stage_for(&result),
            Some(&spec),
            &result,
            Some("Prior mistakes: unexpected:Bb"),
        );
        assert_eq!(state["attempt_stage"], "wrong_attempt");
        assert_eq!(state["result"]["expected"][3], "B");
        assert!(build_query().is_ok());
    }

    #[test]
    fn templates_explain_mistake_and_suggest_next_step() {
        let (result, spec) = chord_result("C", "maj7");
        let feedback = build_feedback(
            result.exercise_id.clone(),
            "jev-1.16".into(),
            &result,
            Some(&spec),
            FeedbackCategory::SeventhQuality,
            FeedbackNext::ShowHint,
            Some(0.92),
            140,
        );
        assert_eq!(feedback.title, "Check the seventh");
        assert_eq!(feedback.tone, FeedbackTone::Tip);
        assert!(feedback.message.contains("Bb"));
        assert!(feedback.message.contains('B'));
        assert!(feedback.message.contains("Show hint"));
        assert_eq!(feedback.next_action, FeedbackNext::ShowHint);
        assert_eq!(feedback.latency_ms, 140);
        assert_eq!(feedback.confidence, Some(0.92));
    }

    #[test]
    fn completed_and_bass_templates_are_success_and_actionable() {
        let mut result = ExerciseResult {
            exercise_id: "done".into(),
            kind: "chord".into(),
            status: ExerciseStatus::Completed,
            expected: vec!["C".into(), "E".into(), "G".into(), "B".into()],
            attempts: 1,
            elapsed_ms: 800,
            mistakes: vec![],
        };
        let completed = build_feedback(
            "done".into(),
            "jev-1.16".into(),
            &result,
            None,
            FeedbackCategory::None,
            FeedbackNext::MoveOn,
            None,
            90,
        );
        assert_eq!(completed.tone, FeedbackTone::Success);
        assert_eq!(completed.title, "Clean first try");

        result.status = ExerciseStatus::Pending;
        result.mistakes = vec![Mistake {
            played: vec!["C".into(), "E".into(), "G".into()],
            unexpected: vec![],
            missing: vec!["E".into()],
            detail: None,
        }];
        let bass = build_feedback(
            "done".into(),
            "jev-1.16".into(),
            &result,
            None,
            FeedbackCategory::BassOrInversion,
            FeedbackNext::Retry,
            Some(0.8),
            100,
        );
        assert_eq!(bass.title, "Watch the bass note");
        assert!(bass.message.contains("E"));
    }
}
