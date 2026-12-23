#![allow(dead_code)]
//! Non-secret Teacher settings persisted as a small JSON file (currently the
//! selected OpenCode Go model). Secrets stay in the macOS Keychain.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MODEL: &str = "deepseek-v4.1-flash";
pub const ENV_MODEL: &str = "THEORYBOX_TEACHER_MODEL";

/// Curated active OpenCode Go models shown as quick picks; any valid model id
/// can still be typed in the model field.
pub const MODEL_PRESETS: &[(&str, &str)] = &[
    ("deepseek-v4.1-flash", "DeepSeek V4.1 Flash · default"),
    ("glm-5.3", "GLM-5.3"),
    ("glm-5.4", "GLM-5.4"),
    ("glm-5.3-flash", "GLM-5.3 Flash"),
    ("claude-haiku-5-5", "Claude Haiku 5.5"),
    ("qwen3.8-max", "Qwen3.8 Max"),
    ("kimi-k3", "Kimi K3"),
    ("minimax-m4", "MiniMax M4"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelSource {
    Saved,
    Environment,
    Default,
}

impl ModelSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Saved => "in-app setting",
            Self::Environment => "THEORYBOX_TEACHER_MODEL",
            Self::Default => "built-in default",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SavedSettings {
    #[serde(default)]
    model: Option<String>,
}

pub fn normalize_model(input: &str) -> Result<String, String> {
    let model = input.trim();
    if model.is_empty() {
        return Err("Enter a model id, for example deepseek-v4.1-flash.".into());
    }
    if model.len() > 120 {
        return Err("Model id is too long (max 120 characters).".into());
    }
    if !model
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':'))
    {
        return Err(
            "Model id may only contain letters, digits, '.', '-', '_', '/', or ':'.".into(),
        );
    }
    Ok(model.to_string())
}

/// Resolve the effective model: explicit in-app setting, then environment
/// override, then the built-in default.
pub fn resolve_model(saved: Option<&str>, env: Option<&str>) -> (String, ModelSource) {
    if let Some(saved) = saved.and_then(|value| normalize_model(value).ok()) {
        return (saved, ModelSource::Saved);
    }
    if let Some(env) = env.and_then(|value| normalize_model(value).ok()) {
        return (env, ModelSource::Environment);
    }
    (DEFAULT_MODEL.to_string(), ModelSource::Default)
}

pub fn default_data_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("THEORYBOX_DATA_DIR") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir));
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
    Some(base)
}

pub fn settings_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("THEORYBOX_TEACHER_SETTINGS") {
        if !path.trim().is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    Some(default_data_dir()?.join("teacher_settings.json"))
}

pub fn load_saved_model_from(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let parsed: SavedSettings = serde_json::from_str(&text).ok()?;
    parsed.model.and_then(|value| normalize_model(&value).ok())
}

pub fn save_model_to(path: &std::path::Path, model: &str) -> Result<String, String> {
    let model = normalize_model(model)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec_pretty(&SavedSettings {
        model: Some(model.clone()),
    })
    .map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(model)
}

pub fn saved_model() -> Option<String> {
    let path = settings_path()?;
    load_saved_model_from(&path)
}

/// Persist the selected model and return its normalized id.
pub fn save_model(model: &str) -> Result<String, String> {
    let path =
        settings_path().ok_or_else(|| "Couldn't determine the settings directory.".to_string())?;
    save_model_to(&path, model)
}

pub fn current_model_info() -> (String, ModelSource) {
    let saved = saved_model();
    let env = std::env::var(ENV_MODEL).ok();
    resolve_model(saved.as_deref(), env.as_deref())
}

pub fn resolve_model_for_live() -> String {
    current_model_info().0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "theorybox-settings-{name}-{}-{}.json",
            std::process::id(),
            crate::teacher::progress::now_ms()
        ))
    }

    #[test]
    fn model_precedence_is_saved_then_env_then_default() {
        assert_eq!(
            resolve_model(None, None),
            (DEFAULT_MODEL.to_string(), ModelSource::Default)
        );
        assert_eq!(
            resolve_model(None, Some("qwen3.8-max")),
            ("qwen3.8-max".to_string(), ModelSource::Environment)
        );
        assert_eq!(
            resolve_model(Some("glm-5.4"), Some("qwen3.8-max")),
            ("glm-5.4".to_string(), ModelSource::Saved)
        );
        // Invalid values fall through rather than breaking startup.
        assert_eq!(
            resolve_model(Some("bad model"), Some("")),
            (DEFAULT_MODEL.to_string(), ModelSource::Default)
        );
    }

    #[test]
    fn model_validation_accepts_catalog_ids_and_rejects_junk() {
        assert_eq!(normalize_model("  glm-5.3 ").unwrap(), "glm-5.3");
        assert_eq!(normalize_model("openai/gpt-5.4").unwrap(), "openai/gpt-5.4");
        assert!(normalize_model("").is_err());
        assert!(normalize_model("two words").is_err());
        assert!(normalize_model("bad;id").is_err());
        assert!(normalize_model(&"x".repeat(121)).is_err());
    }

    #[test]
    fn saved_model_round_trips() {
        let path = temp_path("roundtrip");
        assert_eq!(load_saved_model_from(&path), None);
        assert_eq!(save_model_to(&path, "  glm-5.4  ").unwrap(), "glm-5.4");
        assert_eq!(load_saved_model_from(&path).as_deref(), Some("glm-5.4"));
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(load_saved_model_from(&path), None);
        let _ = std::fs::remove_file(path);
    }
}
