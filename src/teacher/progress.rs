#![allow(dead_code)]
//! Persistent teacher profile: conversation transcript, lesson surfaces,
//! active exercise state and the student progress model.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::teacher::exercise::{ExerciseResult, ExerciseSpec, ExerciseStatus, Mistake};
use crate::teacher::protocol::Surface;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TranscriptEntry {
    pub role: TranscriptRole,
    pub text: String,
    #[serde(default)]
    pub at_ms: u64,
}

impl TranscriptEntry {
    pub fn new(role: TranscriptRole, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
            at_ms: now_ms(),
        }
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self::new(TranscriptRole::User, text)
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(TranscriptRole::Assistant, text)
    }

    pub fn system(text: impl Into<String>) -> Self {
        Self::new(TranscriptRole::System, text)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedExercise {
    pub exercise_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<String>,
    pub spec: ExerciseSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct KindStats {
    pub completed: u32,
    pub skipped: u32,
    pub attempts: u32,
    pub mistakes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StudentProgress {
    pub exercises_completed: u32,
    pub exercises_skipped: u32,
    pub total_attempts: u32,
    /// Counts of mistake signatures, e.g. `unexpected:F#`, `missing:F`.
    pub mistake_counts: BTreeMap<String, u32>,
    /// Per exercise kind aggregates.
    pub kinds: BTreeMap<String, KindStats>,
    /// Most recent results, oldest first, capped at 50.
    #[serde(default)]
    pub recent_results: Vec<ExerciseResult>,
}

const RECENT_RESULTS_CAP: usize = 50;

impl StudentProgress {
    pub fn record(&mut self, result: &ExerciseResult) {
        match result.status {
            ExerciseStatus::Completed => self.exercises_completed += 1,
            ExerciseStatus::Skipped => self.exercises_skipped += 1,
            ExerciseStatus::Pending => {}
        }
        self.total_attempts += result.attempts;
        let stats = self.kinds.entry(result.kind.clone()).or_default();
        match result.status {
            ExerciseStatus::Completed => stats.completed += 1,
            ExerciseStatus::Skipped => stats.skipped += 1,
            ExerciseStatus::Pending => {}
        }
        stats.attempts += result.attempts;
        stats.mistakes += result.mistakes.len() as u32;
        for mistake in &result.mistakes {
            for name in &mistake.unexpected {
                *self
                    .mistake_counts
                    .entry(format!("unexpected:{name}"))
                    .or_insert(0) += 1;
            }
            for name in &mistake.missing {
                *self
                    .mistake_counts
                    .entry(format!("missing:{name}"))
                    .or_insert(0) += 1;
            }
        }
        self.recent_results.push(result.clone());
        if self.recent_results.len() > RECENT_RESULTS_CAP {
            let excess = self.recent_results.len() - RECENT_RESULTS_CAP;
            self.recent_results.drain(0..excess);
        }
    }

    /// Structured summary for the `get_student_progress` tool.
    pub fn summary(&self) -> Value {
        let mut recurring: Vec<Value> = self
            .mistake_counts
            .iter()
            .map(|(key, count)| {
                let (kind, note) = key.split_once(':').unwrap_or(("mistake", key));
                json!({"kind": kind, "note": note, "count": count})
            })
            .collect();
        recurring.sort_by(|a, b| {
            b["count"]
                .as_u64()
                .cmp(&a["count"].as_u64())
                .then_with(|| a["note"].as_str().cmp(&b["note"].as_str()))
        });
        recurring.truncate(12);

        let strengths: Vec<String> = self
            .kinds
            .iter()
            .filter(|(_, stats)| stats.completed > 0 && stats.mistakes == 0)
            .map(|(kind, _)| kind.clone())
            .collect();
        let weaknesses: Vec<Value> = self
            .kinds
            .iter()
            .filter(|(_, stats)| stats.mistakes > 0 || stats.skipped > 0)
            .map(|(kind, stats)| {
                json!({
                    "kind": kind,
                    "mistakes": stats.mistakes,
                    "skipped": stats.skipped,
                    "attempts": stats.attempts
                })
            })
            .collect();

        json!({
            "exercises_completed": self.exercises_completed,
            "exercises_skipped": self.exercises_skipped,
            "total_attempts": self.total_attempts,
            "kinds": self.kinds,
            "recurring_mistakes": recurring,
            "strengths": strengths,
            "weaknesses": weaknesses,
            "recent_results": self.recent_results,
        })
    }

    /// Compact summary injected into the system prompt on resume.
    pub fn prompt_summary(&self) -> String {
        if self.exercises_completed == 0 && self.total_attempts == 0 {
            return "No prior exercise history yet.".into();
        }
        let recurring = self
            .mistake_counts
            .iter()
            .filter(|(_, count)| **count > 0)
            .map(|(key, count)| format!("{key}×{count}"))
            .take(8)
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Prior student progress: {} exercises completed, {} skipped, {} total attempts. Recurring mistakes: {}.",
            self.exercises_completed,
            self.exercises_skipped,
            self.total_attempts,
            if recurring.is_empty() { "none".into() } else { recurring }
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeacherProfile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub conversation_id: String,
    #[serde(default)]
    pub transcript: Vec<TranscriptEntry>,
    #[serde(default)]
    pub surfaces: Vec<Surface>,
    #[serde(default)]
    pub active_surface: Option<String>,
    #[serde(default)]
    pub active_exercise: Option<PersistedExercise>,
    #[serde(default)]
    pub progress: StudentProgress,
}

fn default_version() -> u32 {
    1
}

impl Default for TeacherProfile {
    fn default() -> Self {
        Self {
            version: 1,
            conversation_id: new_conversation_id(),
            transcript: Vec::new(),
            surfaces: Vec::new(),
            active_surface: None,
            active_exercise: None,
            progress: StudentProgress::default(),
        }
    }
}

impl TeacherProfile {
    pub fn ensure_conversation_id(&mut self) -> &str {
        if self.conversation_id.is_empty() {
            self.conversation_id = new_conversation_id();
        }
        &self.conversation_id
    }
}

pub fn new_conversation_id() -> String {
    use rand::RngExt;
    let mut rng = rand::rng();
    let a: u64 = rng.random();
    let b: u64 = rng.random();
    format!("theorybox-{a:016x}{b:016x}")
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Load / save the profile JSON. Persistence is optional: an in-memory store
/// (`path: None`) is used by tests and the simulator.
#[derive(Debug, Clone)]
pub struct ProfileStore {
    path: Option<PathBuf>,
}

impl ProfileStore {
    pub fn in_memory() -> Self {
        Self { path: None }
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
        }
    }

    pub fn from_env() -> Self {
        Self {
            path: default_profile_path(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn load(&self) -> TeacherProfile {
        let Some(path) = &self.path else {
            return TeacherProfile::default();
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return TeacherProfile::default();
        };
        match serde_json::from_str::<TeacherProfile>(&text) {
            Ok(mut profile) => {
                profile.ensure_conversation_id();
                profile
            }
            Err(err) => {
                eprintln!(
                    "TheoryBox Teacher: ignoring unreadable profile {}: {err}",
                    path.display()
                );
                TeacherProfile::default()
            }
        }
    }

    pub fn save(&self, profile: &TeacherProfile) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn default_profile_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("THEORYBOX_TEACHER_PROFILE") {
        if !path.trim().is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    if let Ok(dir) = std::env::var("THEORYBOX_DATA_DIR") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir).join("teacher_profile.json"));
        }
    }
    let home = std::env::var_os("HOME")?;
    #[cfg(target_os = "macos")]
    let base = PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("TheoryBox");
    #[cfg(not(target_os = "macos"))]
    let base = PathBuf::from(home).join(".theorybox");
    Some(base.join("teacher_profile.json"))
}

/// Aggregate recurring mistake helpers used by tests and future practice plans.
pub fn mistake_key(mistake: &Mistake) -> String {
    let mut parts = Vec::new();
    for name in &mistake.unexpected {
        parts.push(format!("unexpected:{name}"));
    }
    for name in &mistake.missing {
        parts.push(format!("missing:{name}"));
    }
    if parts.is_empty() {
        parts.push("other".into());
    }
    parts.join("|")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teacher::exercise::Exercise;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "theorybox-test-{}-{}-{}.json",
            name,
            std::process::id(),
            now_ms()
        ))
    }

    #[test]
    fn profile_round_trips_atomically() {
        let path = temp_path("profile");
        let store = ProfileStore::at(&path);
        let mut profile = TeacherProfile::default();
        profile
            .transcript
            .push(TranscriptEntry::user("Teach me ii-V-I"));
        profile
            .transcript
            .push(TranscriptEntry::assistant("Let's start in C."));
        profile.progress.exercises_completed = 2;
        store.save(&profile).unwrap();

        let loaded = store.load();
        assert_eq!(loaded.conversation_id, profile.conversation_id);
        assert_eq!(loaded.transcript.len(), 2);
        assert_eq!(loaded.transcript[1].text, "Let's start in C.");
        assert_eq!(loaded.progress.exercises_completed, 2);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unreadable_profile_falls_back_to_fresh() {
        let path = temp_path("corrupt");
        std::fs::write(&path, b"not json").unwrap();
        let loaded = ProfileStore::at(&path).load();
        assert!(loaded.transcript.is_empty());
        assert!(!loaded.conversation_id.is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn progress_tracks_recurring_mistakes_and_strengths() {
        let mut progress = StudentProgress::default();
        let mut ex = Exercise::new(
            "ex",
            ExerciseSpec::Chord {
                root: "C".into(),
                quality: "maj7".into(),
                inversion: None,
                show_hints: None,
                prompt: None,
            },
        )
        .unwrap();
        for midi in [60u8, 64, 67, 70] {
            ex.handle_midi(crate::midi::MidiEvent::NoteOn {
                note: midi,
                velocity: 100,
            });
        }
        for midi in [60u8, 64, 67, 70] {
            ex.handle_midi(crate::midi::MidiEvent::NoteOff { note: midi });
        }
        for midi in [60u8, 64, 67, 71] {
            ex.handle_midi(crate::midi::MidiEvent::NoteOn {
                note: midi,
                velocity: 100,
            });
        }
        let result = ex.result();
        progress.record(&result);
        let summary = progress.summary();
        assert_eq!(summary["exercises_completed"], 1);
        let notes = summary["recurring_mistakes"].as_array().unwrap();
        assert!(notes
            .iter()
            .any(|m| m["note"] == "Bb" && m["kind"] == "unexpected"));
        assert!(notes
            .iter()
            .any(|m| m["note"] == "B" && m["kind"] == "missing"));
        assert!(summary["weaknesses"].as_array().unwrap().len() == 1);
    }
}
