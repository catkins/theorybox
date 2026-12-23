#![allow(dead_code)]
//! Archived lesson snapshots for resuming old lessons. Stored separately from
//! the active profile so resetting or switching lessons never loses history.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::teacher::progress::{now_ms, TranscriptEntry, TranscriptRole};
use crate::teacher::protocol::{ComponentSpec, DynamicString, Surface};

pub const MAX_ARCHIVED_LESSONS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedLesson {
    pub id: String,
    pub title: String,
    pub updated_at_ms: u64,
    #[serde(default)]
    pub transcript: Vec<TranscriptEntry>,
    #[serde(default)]
    pub surfaces: Vec<Surface>,
    #[serde(default)]
    pub active_surface: Option<String>,
}

impl SavedLesson {
    pub fn summary(&self) -> LessonSummary {
        LessonSummary {
            id: self.id.clone(),
            title: self.title.clone(),
            updated_at_ms: self.updated_at_ms,
            exchanges: self
                .transcript
                .iter()
                .filter(|entry| entry.role == TranscriptRole::User)
                .count(),
            surfaces: self.surfaces.len(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LessonSummary {
    pub id: String,
    pub title: String,
    pub updated_at_ms: u64,
    pub exchanges: usize,
    pub surfaces: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LessonArchive {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub lessons: Vec<SavedLesson>,
}

fn default_version() -> u32 {
    1
}

impl Default for LessonArchive {
    fn default() -> Self {
        Self {
            version: 1,
            lessons: Vec::new(),
        }
    }
}

impl LessonArchive {
    /// Newest first.
    pub fn summaries(&self) -> Vec<LessonSummary> {
        self.lessons.iter().map(SavedLesson::summary).collect()
    }

    pub fn add(&mut self, lesson: SavedLesson) {
        self.lessons.retain(|existing| existing.id != lesson.id);
        self.lessons.insert(0, lesson);
        self.lessons.truncate(MAX_ARCHIVED_LESSONS);
    }

    pub fn take(&mut self, id: &str) -> Option<SavedLesson> {
        let index = self.lessons.iter().position(|lesson| lesson.id == id)?;
        Some(self.lessons.remove(index))
    }
}

#[derive(Debug, Clone, Default)]
pub struct ArchiveStore {
    path: Option<PathBuf>,
}

impl ArchiveStore {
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
            path: default_history_path(),
        }
    }

    pub fn load(&self) -> LessonArchive {
        let Some(path) = &self.path else {
            return LessonArchive::default();
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return LessonArchive::default();
        };
        let mut archive: LessonArchive = serde_json::from_str(&text).unwrap_or_default();
        archive.lessons.truncate(MAX_ARCHIVED_LESSONS);
        archive
    }

    pub fn save(&self, archive: &LessonArchive) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        write_archive(path, archive)
    }
}

pub fn write_archive(path: &Path, archive: &LessonArchive) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec_pretty(archive).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn default_history_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("THEORYBOX_TEACHER_HISTORY") {
        if !path.trim().is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    Some(crate::teacher::settings::default_data_dir()?.join("teacher_history.json"))
}

pub fn new_lesson_id() -> String {
    format!(
        "lesson-{}-{:08x}",
        now_ms(),
        rand::random_range(0u32..=u32::MAX)
    )
}

fn truncated(text: &str, max_chars: usize) -> String {
    let single_line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .trim_start_matches('#')
        .trim()
        .to_string();
    if single_line.chars().count() <= max_chars {
        return single_line;
    }
    let mut out: String = single_line
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect();
    out.push('…');
    out
}

/// Pick a friendly title from the lesson's active surface heading, falling
/// back to the first user message.
pub fn derive_title(
    surfaces: &[Surface],
    active_surface: Option<&str>,
    transcript: &[TranscriptEntry],
) -> String {
    let surface = active_surface
        .and_then(|id| surfaces.iter().find(|surface| surface.id == id))
        .or_else(|| surfaces.first());
    if let Some(surface) = surface {
        for component in &surface.components {
            if let ComponentSpec::Heading { text, .. } = &component.kind {
                let value = match text {
                    DynamicString::Literal(text) => text.clone(),
                    DynamicString::Binding(binding) => surface
                        .data_model
                        .pointer(&binding.path)
                        .and_then(|value| value.as_str())
                        .unwrap_or("")
                        .to_string(),
                };
                let title = truncated(&value, 64);
                if !title.is_empty() {
                    return title;
                }
            }
        }
    }
    if let Some(entry) = transcript
        .iter()
        .find(|entry| entry.role == TranscriptRole::User)
    {
        let title = truncated(&entry.text, 64);
        if !title.is_empty() {
            return title;
        }
    }
    if surfaces.is_empty() {
        "Conversation".into()
    } else {
        "Untitled lesson".into()
    }
}

/// Human-friendly relative age for the lesson history list.
pub fn relative_time(timestamp_ms: u64) -> String {
    let now = now_ms();
    if timestamp_ms >= now || now - timestamp_ms < 60_000 {
        return "just now".into();
    }
    let minutes = (now - timestamp_ms) / 60_000;
    if minutes < 60 {
        return format!("{minutes}m ago");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h ago");
    }
    let days = hours / 24;
    format!("{days}d ago")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teacher::fixtures;
    use crate::teacher::progress::TranscriptEntry;

    fn sample_lesson(id: &str, title: &str) -> SavedLesson {
        SavedLesson {
            id: id.into(),
            title: title.into(),
            updated_at_ms: now_ms(),
            transcript: vec![TranscriptEntry::user("hello")],
            surfaces: vec![fixtures::maj7_dom7_surface().unwrap()],
            active_surface: Some("sample-maj7-dom7".into()),
        }
    }

    #[test]
    fn archive_orders_dedupes_caps_and_takes() {
        let mut archive = LessonArchive::default();
        for i in 0..25 {
            archive.add(sample_lesson(&format!("l{i}"), &format!("Lesson {i}")));
        }
        assert_eq!(archive.lessons.len(), MAX_ARCHIVED_LESSONS);
        assert_eq!(archive.lessons[0].id, "l24");
        // Re-adding the same id moves the newest copy to the front.
        archive.add(sample_lesson("l24", "Updated lesson"));
        assert_eq!(archive.lessons[0].title, "Updated lesson");
        assert_eq!(archive.lessons.len(), MAX_ARCHIVED_LESSONS);
        let taken = archive.take("l24").unwrap();
        assert_eq!(taken.title, "Updated lesson");
        assert!(archive.take("l24").is_none());
        assert_eq!(archive.summaries()[0].id, "l23");
    }

    #[test]
    fn derive_title_prefers_heading_then_first_prompt() {
        let surfaces = vec![fixtures::maj7_dom7_surface().unwrap()];
        assert_eq!(
            derive_title(&surfaces, Some("sample-maj7-dom7"), &[]),
            "Major seventh vs dominant seventh"
        );
        let transcript = vec![TranscriptEntry::user("Teach me jazz progressions")];
        assert_eq!(
            derive_title(&[], None, &transcript),
            "Teach me jazz progressions"
        );
        assert_eq!(derive_title(&[], None, &[]), "Conversation");
    }

    #[test]
    fn archive_round_trips_through_disk() {
        let path = std::env::temp_dir().join(format!(
            "theorybox-history-{}-{}.json",
            std::process::id(),
            now_ms()
        ));
        let store = ArchiveStore::at(&path);
        let mut archive = LessonArchive::default();
        archive.add(sample_lesson("one", "One"));
        store.save(&archive).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.lessons.len(), 1);
        assert_eq!(loaded.lessons[0].title, "One");
        assert_eq!(loaded.lessons[0].surfaces[0].id, "sample-maj7-dom7");
        let _ = std::fs::remove_file(path);
    }
}
