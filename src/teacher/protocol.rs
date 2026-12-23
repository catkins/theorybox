#![allow(dead_code)]
//! A2UI v0.9 subset adapted to TheoryBox's native component catalogue.
//!
//! The protocol layer is deliberately free of GPUI and inference types. It
//! defines:
//!
//! * the wire messages (`createSurface`, `updateComponents`,
//!   `updateDataModel`, `deleteSurface`) in the shape used by A2UI v0.9;
//! * the constrained TheoryBox component catalogue (layout, general UI and
//!   music-theory components);
//! * data bindings (`DynamicString`, etc.) resolved against a surface JSON
//!   data model; and
//! * atomic surface updates with validation limits.
//!
//! Everything an agent sends is validated here before a renderer sees it. A
//! failed update leaves the previous surface untouched.

use std::collections::{BTreeMap, HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chord_builder::QUALITIES;
use crate::teacher::music;
use crate::theory;

pub const PROTOCOL_VERSION: &str = "v0.9";
pub const CATALOG_ID: &str = "theorybox";

pub const MAX_COMPONENTS: usize = 200;
pub const MAX_CHILDREN_PER_CONTAINER: usize = 64;
pub const MAX_DEPTH: usize = 16;
pub const MAX_TEXT_LEN: usize = 4000;
pub const MAX_TOTAL_TEXT: usize = 40_000;
pub const MAX_DATA_MODEL_BYTES: usize = 128 * 1024;
pub const MAX_JSON_DEPTH: usize = 16;
pub const MAX_ACTION_CONTEXT_BYTES: usize = 4000;

/// Client-triggered action names the catalog recognises. Components may only
/// reference these names; the UI handles `hint`, `retry`, `skip`, and `play`
/// locally and forwards the others to the teacher agent.
pub const REGISTERED_ACTIONS: &[&str] = &[
    "ask",
    "continue",
    "hint",
    "next",
    "play",
    "retry",
    "select",
    "show_hint",
    "skip",
    "submit",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError {
    pub code: &'static str,
    pub message: String,
}

impl ProtocolError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ProtocolError {}

// ---------------------------------------------------------------------------
// Wire messages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServerMessage {
    pub version: String,
    #[serde(rename = "createSurface", skip_serializing_if = "Option::is_none")]
    pub create_surface: Option<CreateSurface>,
    #[serde(rename = "updateComponents", skip_serializing_if = "Option::is_none")]
    pub update_components: Option<UpdateComponents>,
    #[serde(rename = "updateDataModel", skip_serializing_if = "Option::is_none")]
    pub update_data_model: Option<UpdateDataModel>,
    #[serde(rename = "deleteSurface", skip_serializing_if = "Option::is_none")]
    pub delete_surface: Option<DeleteSurface>,
}

impl ServerMessage {
    fn new() -> Self {
        Self {
            version: PROTOCOL_VERSION.to_string(),
            create_surface: None,
            update_components: None,
            update_data_model: None,
            delete_surface: None,
        }
    }

    pub fn create(surface_id: impl Into<String>, catalog_id: impl Into<String>) -> Self {
        let mut message = Self::new();
        message.create_surface = Some(CreateSurface {
            surface_id: surface_id.into(),
            catalog_id: catalog_id.into(),
            theme: None,
            send_data_model: None,
        });
        message
    }

    pub fn update_components(surface_id: impl Into<String>, components: Vec<Component>) -> Self {
        let mut message = Self::new();
        message.update_components = Some(UpdateComponents {
            surface_id: surface_id.into(),
            components,
        });
        message
    }

    pub fn update_data(
        surface_id: impl Into<String>,
        path: Option<String>,
        value: Option<Value>,
    ) -> Self {
        let mut message = Self::new();
        message.update_data_model = Some(UpdateDataModel {
            surface_id: surface_id.into(),
            path,
            value,
        });
        message
    }

    pub fn delete(surface_id: impl Into<String>) -> Self {
        let mut message = Self::new();
        message.delete_surface = Some(DeleteSurface {
            surface_id: surface_id.into(),
        });
        message
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateSurface {
    #[serde(rename = "surfaceId")]
    pub surface_id: String,
    #[serde(rename = "catalogId")]
    pub catalog_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Value>,
    #[serde(
        rename = "sendDataModel",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub send_data_model: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateComponents {
    #[serde(rename = "surfaceId")]
    pub surface_id: String,
    pub components: Vec<Component>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateDataModel {
    #[serde(rename = "surfaceId")]
    pub surface_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteSurface {
    #[serde(rename = "surfaceId")]
    pub surface_id: String,
}

// ---------------------------------------------------------------------------
// Data binding values
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DataBinding {
    /// JSON Pointer into the surface data model, e.g. `/lesson/step`.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DynamicString {
    Literal(String),
    Binding(DataBinding),
}

impl DynamicString {
    pub fn literal(value: impl Into<String>) -> Self {
        Self::Literal(value.into())
    }

    pub fn binding(path: impl Into<String>) -> Self {
        Self::Binding(DataBinding { path: path.into() })
    }

    pub fn validate(&self, field: &str) -> Result<(), ProtocolError> {
        match self {
            Self::Literal(text) => {
                if text.len() > MAX_TEXT_LEN {
                    return Err(ProtocolError::new(
                        "VALUE_TOO_LARGE",
                        format!("{field} exceeds {MAX_TEXT_LEN} characters"),
                    ));
                }
                Ok(())
            }
            Self::Binding(binding) => validate_binding_path(&binding.path, field),
        }
    }

    pub fn resolve(&self, data: &Value) -> Option<String> {
        match self {
            Self::Literal(text) => Some(text.clone()),
            Self::Binding(binding) => resolve_pointer(data, &binding.path).map(value_to_string),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DynamicNumber {
    Number(f64),
    Binding(DataBinding),
}

impl DynamicNumber {
    pub fn validate(&self, field: &str) -> Result<(), ProtocolError> {
        match self {
            Self::Number(n) => {
                if !n.is_finite() {
                    return Err(ProtocolError::new(
                        "INVALID_VALUE",
                        format!("{field} must be a finite number"),
                    ));
                }
                Ok(())
            }
            Self::Binding(binding) => validate_binding_path(&binding.path, field),
        }
    }

    pub fn resolve(&self, data: &Value) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            Self::Binding(binding) => resolve_pointer(data, &binding.path).and_then(|v| v.as_f64()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DynamicBool {
    Bool(bool),
    Binding(DataBinding),
}

impl DynamicBool {
    pub fn validate(&self, field: &str) -> Result<(), ProtocolError> {
        match self {
            Self::Bool(_) => Ok(()),
            Self::Binding(binding) => validate_binding_path(&binding.path, field),
        }
    }

    pub fn resolve(&self, data: &Value) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(*v),
            Self::Binding(binding) => {
                resolve_pointer(data, &binding.path).and_then(|v| v.as_bool())
            }
        }
    }
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub fn resolve_pointer<'a>(data: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() || path == "/" {
        return Some(data);
    }
    data.pointer(path)
}

fn validate_binding_path(path: &str, field: &str) -> Result<(), ProtocolError> {
    if !path.starts_with('/') || path.len() > 256 {
        return Err(ProtocolError::new(
            "INVALID_BINDING",
            format!("{field} binding path must start with '/' and be at most 256 chars"),
        ));
    }
    for token in path.split('/').skip(1) {
        // JSON pointer tokens are escaped; reject obviously malformed escapes.
        let mut chars = token.chars();
        while let Some(c) = chars.next() {
            if c == '~' && !matches!(chars.next(), Some('0') | Some('1')) {
                return Err(ProtocolError::new(
                    "INVALID_BINDING",
                    format!("{field} has an invalid JSON pointer escape in '{path}'"),
                ));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ActionDef {
    /// One of the registered theorybox action names.
    pub name: String,
    /// Static context object passed alongside the action event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
}

impl ActionDef {
    pub fn validate(&self, field: &str) -> Result<(), ProtocolError> {
        if !REGISTERED_ACTIONS.contains(&self.name.as_str()) {
            return Err(ProtocolError::new(
                "UNKNOWN_ACTION",
                format!(
                    "{field} uses unregistered action '{}'; allowed: {}",
                    self.name,
                    REGISTERED_ACTIONS.join(", ")
                ),
            ));
        }
        if let Some(context) = &self.context {
            let bytes = serde_json::to_vec(context)
                .map(|v| v.len())
                .unwrap_or(usize::MAX);
            if bytes > MAX_ACTION_CONTEXT_BYTES {
                return Err(ProtocolError::new(
                    "VALUE_TOO_LARGE",
                    format!("{field}.context exceeds {MAX_ACTION_CONTEXT_BYTES} bytes"),
                ));
            }
            if json_depth(context) > MAX_JSON_DEPTH {
                return Err(ProtocolError::new(
                    "TOO_COMPLEX",
                    format!("{field}.context is nested too deeply"),
                ));
            }
        }
        Ok(())
    }
}

/// An action event produced by the rendered native UI and routed to the
/// agent/lesson runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientAction {
    pub name: String,
    #[serde(rename = "surfaceId")]
    pub surface_id: String,
    #[serde(rename = "sourceComponentId")]
    pub source_component_id: String,
    #[serde(default)]
    pub context: Value,
    #[serde(rename = "dataModel", default)]
    pub data_model: Value,
}

// ---------------------------------------------------------------------------
// Component catalogue
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Component {
    /// Stable component id, unique within its surface. The top-level component
    /// must use id `root`.
    pub id: String,
    #[serde(flatten)]
    pub kind: ComponentSpec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChordSpec {
    pub root: String,
    pub quality: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScaleSpec {
    pub root: String,
    pub scale: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimelineEvent {
    /// Short era/step label shown in the marker rail, e.g. `"1900s"` or `"Bar 5"`.
    pub label: DynamicString,
    pub title: DynamicString,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<DynamicString>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "component")]
pub enum ComponentSpec {
    // ---- General layout / primitives ----
    Column {
        children: Vec<String>,
        /// Vertical gap in 4px units, 0–8 (default 3).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<u8>,
    },
    Row {
        children: Vec<String>,
        /// Horizontal gap in 4px units, 0–8 (default 3).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<u8>,
    },
    Card {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<DynamicString>,
        children: Vec<String>,
    },
    Divider,
    Heading {
        text: DynamicString,
        /// Visual heading level, 1–4 (default 2).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<u8>,
    },
    Text {
        text: DynamicString,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
    },
    Callout {
        /// info | tip | success | warning | error
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<DynamicString>,
        text: DynamicString,
    },
    Button {
        label: DynamicString,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<ActionDef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        primary: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        disabled: Option<DynamicBool>,
    },
    Choice {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<DynamicString>,
        options: Vec<String>,
        /// Selected option value. May bind to the data model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected: Option<DynamicString>,
        /// Optional JSON Pointer updated with the selected value.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<ActionDef>,
    },
    TextInput {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<DynamicString>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<DynamicString>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<DynamicString>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<ActionDef>,
    },
    Progress {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<DynamicString>,
        /// Fraction in the range 0.0–1.0 (static literals are validated).
        value: DynamicNumber,
    },
    Feedback {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<DynamicString>,
        message: DynamicString,
        /// info | success | warning | error
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
    },

    // ---- Music theory components ----
    Piano {
        /// Pitch-class note names to mark on the keyboard (e.g. C, Eb, F#).
        #[serde(rename = "highlightedNotes", alias = "highlighted_notes")]
        highlighted_notes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<DynamicString>,
    },
    Staff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<DynamicString>,
        /// Pitched melody notes in order, e.g. `["C4", "E4", "G4"]`.
        #[serde(default)]
        notes: Vec<String>,
        /// One or more chord bars on the staff.
        #[serde(default)]
        chords: Vec<ChordSpec>,
        /// A complete scale on the staff.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<ScaleSpec>,
        /// Key context for notes/chords (e.g. `"Bb"`, `"F#"`). Scales derive
        /// their key signature automatically; when omitted for a melody/chord
        /// staff the renderer infers a fitting key signature.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        /// major | minor (default major), used with `key`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        /// Optional time signature shown on the staff, e.g. `"4/4"`, `"3/4"`.
        #[serde(
            rename = "timeSignature",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        time_signature: Option<String>,
    },
    /// Playable chord progression with Roman-numeral tiles and a full
    /// progression playback button.
    Progression {
        key: String,
        /// major (default) | minor
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        /// Built-in progression name, e.g. `"ii – V – I"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progression: Option<String>,
        #[serde(
            rename = "progressionIndex",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        progression_index: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<DynamicString>,
    },
    /// Vertical annotated timeline for narrative lessons, history and form.
    Timeline {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<DynamicString>,
        events: Vec<TimelineEvent>,
    },
    ChordDiagram {
        root: String,
        quality: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inversion: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<DynamicString>,
    },
    ScaleDiagram {
        root: String,
        scale: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<DynamicString>,
    },
    CircleOfFifths {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected: Option<String>,
        /// major | minor
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        /// compact | large
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<ActionDef>,
    },
    Tonnetz {
        root: String,
        /// major | minor (default major)
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quality: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<ActionDef>,
    },
    IntervalExercise {
        root: String,
        interval: String,
        /// above | below (default above)
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<String>,
        #[serde(rename = "showHints", default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(
            rename = "exerciseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        exercise_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    ChordExercise {
        root: String,
        quality: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inversion: Option<usize>,
        #[serde(rename = "showHints", default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(
            rename = "exerciseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        exercise_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    ScaleExercise {
        root: String,
        scale: String,
        /// scale (default) | degree
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        degree: Option<usize>,
        #[serde(rename = "showHints", default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(
            rename = "exerciseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        exercise_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    ProgressionExercise {
        key: String,
        /// major (default) | minor
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progression: Option<String>,
        #[serde(
            rename = "progressionIndex",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        progression_index: Option<usize>,
        #[serde(rename = "showHints", default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(
            rename = "exerciseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        exercise_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    EarTrainingExercise {
        /// interval | chord_quality
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<String>,
        /// Interval name for `interval`, quality suffix/name for `chord_quality`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(rename = "showHints", default, skip_serializing_if = "Option::is_none")]
        show_hints: Option<bool>,
        #[serde(
            rename = "exerciseId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        exercise_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    Playback {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<DynamicString>,
        /// Sequential single notes (pitched, e.g. C4, Eb4).
        #[serde(default)]
        notes: Vec<String>,
        /// Sequential chord blocks (each a list of pitched notes).
        #[serde(default)]
        chords: Vec<Vec<String>>,
        #[serde(rename = "stepMs", default, skip_serializing_if = "Option::is_none")]
        step_ms: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        autoplay: Option<bool>,
    },
}

impl Component {
    pub fn new(id: impl Into<String>, kind: ComponentSpec) -> Self {
        Self {
            id: id.into(),
            kind,
        }
    }

    pub fn children(&self) -> &[String] {
        match &self.kind {
            ComponentSpec::Column { children, .. }
            | ComponentSpec::Row { children, .. }
            | ComponentSpec::Card { children, .. } => children,
            _ => &[],
        }
    }

    pub fn is_container(&self) -> bool {
        matches!(
            self.kind,
            ComponentSpec::Column { .. } | ComponentSpec::Row { .. } | ComponentSpec::Card { .. }
        )
    }

    /// Exercise id referenced by an exercise component (its explicit
    /// `exerciseId` or the component's own id).
    pub fn exercise_ref(&self) -> Option<String> {
        let explicit = match &self.kind {
            ComponentSpec::IntervalExercise { exercise_id, .. }
            | ComponentSpec::ChordExercise { exercise_id, .. }
            | ComponentSpec::ScaleExercise { exercise_id, .. }
            | ComponentSpec::ProgressionExercise { exercise_id, .. }
            | ComponentSpec::EarTrainingExercise { exercise_id, .. } => exercise_id.clone(),
            _ => return None,
        };
        Some(explicit.unwrap_or_else(|| self.id.clone()))
    }
}

// ---------------------------------------------------------------------------
// Surface state
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    pub id: String,
    pub catalog_id: String,
    #[serde(default = "default_root_id")]
    pub root_id: String,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default = "default_data_model")]
    pub data_model: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Value>,
}

fn default_root_id() -> String {
    "root".to_string()
}

fn default_data_model() -> Value {
    serde_json::json!({})
}

impl Surface {
    pub fn new(id: impl Into<String>, catalog_id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            catalog_id: catalog_id.into(),
            root_id: default_root_id(),
            components: Vec::new(),
            data_model: default_data_model(),
            theme: None,
        }
    }

    pub fn component(&self, id: &str) -> Option<&Component> {
        self.components.iter().find(|c| c.id == id)
    }

    pub fn component_map(&self) -> HashMap<&str, &Component> {
        self.components.iter().map(|c| (c.id.as_str(), c)).collect()
    }

    pub fn resolve_string(&self, value: &DynamicString) -> String {
        value.resolve(&self.data_model).unwrap_or_default()
    }

    pub fn resolve_number(&self, value: &DynamicNumber) -> Option<f64> {
        value.resolve(&self.data_model)
    }

    pub fn resolve_bool(&self, value: &DynamicBool) -> Option<bool> {
        value.resolve(&self.data_model)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppliedKind {
    Created,
    ComponentsUpdated,
    DataUpdated,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedUpdate {
    pub surface_id: String,
    pub kind: AppliedKind,
    pub component_count: usize,
}

/// All surfaces owned by a lesson. Actor/runtime and UI each hold their own
/// copy; messages flow in one direction and are validated by both sides.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SurfaceStore {
    surfaces: Vec<Surface>,
    active_surface: Option<String>,
}

impl SurfaceStore {
    pub fn surfaces(&self) -> &[Surface] {
        &self.surfaces
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active_surface.as_deref()
    }

    pub fn active(&self) -> Option<&Surface> {
        let id = self.active_surface.as_deref()?;
        self.surface(id)
    }

    pub fn surface(&self, id: &str) -> Option<&Surface> {
        self.surfaces.iter().find(|s| s.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.surfaces.is_empty()
    }

    /// Rebuild a store from persisted surface snapshots.
    pub fn from_surfaces(surfaces: Vec<Surface>, active: Option<String>) -> Self {
        let active = active
            .filter(|id| surfaces.iter().any(|s| &s.id == id))
            .or_else(|| surfaces.last().map(|s| s.id.clone()));
        Self {
            surfaces,
            active_surface: active,
        }
    }

    /// Apply one server message atomically. On error nothing changes.
    pub fn apply(&mut self, message: &ServerMessage) -> Result<AppliedUpdate, ProtocolError> {
        if message.version != PROTOCOL_VERSION && message.version != "v0.9.1" {
            return Err(ProtocolError::new(
                "UNSUPPORTED_VERSION",
                format!(
                    "unsupported protocol version '{}'; expected {PROTOCOL_VERSION}",
                    message.version
                ),
            ));
        }
        let operations = [
            message.create_surface.is_some(),
            message.update_components.is_some(),
            message.update_data_model.is_some(),
            message.delete_surface.is_some(),
        ];
        if operations.iter().filter(|v| **v).count() != 1 {
            return Err(ProtocolError::new(
                "INVALID_MESSAGE",
                "message must contain exactly one surface operation",
            ));
        }

        let mut next = self.clone();
        let result = if let Some(create) = &message.create_surface {
            next.apply_create(create)
        } else if let Some(update) = &message.update_components {
            next.apply_components(update)
        } else if let Some(data) = &message.update_data_model {
            next.apply_data(data)
        } else if let Some(delete) = &message.delete_surface {
            next.apply_delete(delete)
        } else {
            unreachable!("exactly one operation was checked")
        };
        if let Ok(applied) = result {
            *self = next;
            Ok(applied)
        } else {
            result
        }
    }

    fn apply_create(&mut self, create: &CreateSurface) -> Result<AppliedUpdate, ProtocolError> {
        validate_surface_id(&create.surface_id)?;
        if create.catalog_id != CATALOG_ID {
            return Err(ProtocolError::new(
                "UNKNOWN_CATALOG",
                format!(
                    "unknown catalog '{}'; this client supports '{CATALOG_ID}'",
                    create.catalog_id
                ),
            ));
        }
        if self.surface(&create.surface_id).is_some() {
            return Err(ProtocolError::new(
                "SURFACE_EXISTS",
                format!("surface '{}' already exists", create.surface_id),
            ));
        }
        if let Some(theme) = &create.theme {
            if json_depth(theme) > MAX_JSON_DEPTH {
                return Err(ProtocolError::new(
                    "TOO_COMPLEX",
                    "theme is nested too deeply",
                ));
            }
        }
        let mut surface = Surface::new(create.surface_id.clone(), create.catalog_id.clone());
        surface.theme = create.theme.clone();
        self.surfaces.push(surface);
        self.active_surface = Some(create.surface_id.clone());
        Ok(AppliedUpdate {
            surface_id: create.surface_id.clone(),
            kind: AppliedKind::Created,
            component_count: 0,
        })
    }

    fn apply_components(
        &mut self,
        update: &UpdateComponents,
    ) -> Result<AppliedUpdate, ProtocolError> {
        validate_surface_id(&update.surface_id)?;
        if update.components.is_empty() {
            return Err(ProtocolError::new(
                "INVALID_COMPONENTS",
                "updateComponents requires at least one component",
            ));
        }
        let surface = self
            .surfaces
            .iter_mut()
            .find(|s| s.id == update.surface_id)
            .ok_or_else(|| {
                ProtocolError::new(
                    "SURFACE_NOT_FOUND",
                    format!(
                        "surface '{}' does not exist; call create_surface first",
                        update.surface_id
                    ),
                )
            })?;
        let mut candidate = surface.clone();
        for component in &update.components {
            validate_component_id(&component.id)?;
            if let Some(slot) = candidate
                .components
                .iter_mut()
                .find(|c| c.id == component.id)
            {
                *slot = component.clone();
            } else {
                candidate.components.push(component.clone());
            }
        }
        validate_surface(&candidate)?;
        *surface = candidate;
        self.active_surface = Some(update.surface_id.clone());
        Ok(AppliedUpdate {
            surface_id: update.surface_id.clone(),
            kind: AppliedKind::ComponentsUpdated,
            component_count: surface.components.len(),
        })
    }

    fn apply_data(&mut self, update: &UpdateDataModel) -> Result<AppliedUpdate, ProtocolError> {
        validate_surface_id(&update.surface_id)?;
        let surface = self
            .surfaces
            .iter_mut()
            .find(|s| s.id == update.surface_id)
            .ok_or_else(|| {
                ProtocolError::new(
                    "SURFACE_NOT_FOUND",
                    format!("surface '{}' does not exist", update.surface_id),
                )
            })?;
        let mut data = surface.data_model.clone();
        let path = update.path.as_deref().unwrap_or("/");
        if path.is_empty() || path == "/" {
            match &update.value {
                Some(value) => {
                    if !value.is_object() {
                        return Err(ProtocolError::new(
                            "INVALID_DATA_MODEL",
                            "root data model value must be a JSON object",
                        ));
                    }
                    data = value.clone();
                }
                None => data = default_data_model(),
            }
        } else {
            validate_binding_path(path, "updateDataModel.path")?;
            match &update.value {
                Some(value) => set_pointer(&mut data, path, value.clone())?,
                None => remove_pointer(&mut data, path)?,
            }
        }
        validate_data_model(&data)?;
        surface.data_model = data;
        Ok(AppliedUpdate {
            surface_id: update.surface_id.clone(),
            kind: AppliedKind::DataUpdated,
            component_count: surface.components.len(),
        })
    }

    fn apply_delete(&mut self, delete: &DeleteSurface) -> Result<AppliedUpdate, ProtocolError> {
        validate_surface_id(&delete.surface_id)?;
        let index = self
            .surfaces
            .iter()
            .position(|s| s.id == delete.surface_id)
            .ok_or_else(|| {
                ProtocolError::new(
                    "SURFACE_NOT_FOUND",
                    format!("surface '{}' does not exist", delete.surface_id),
                )
            })?;
        self.surfaces.remove(index);
        if self.active_surface.as_deref() == Some(delete.surface_id.as_str()) {
            self.active_surface = self.surfaces.last().map(|s| s.id.clone());
        }
        Ok(AppliedUpdate {
            surface_id: delete.surface_id.clone(),
            kind: AppliedKind::Deleted,
            component_count: 0,
        })
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

fn validate_surface_id(id: &str) -> Result<(), ProtocolError> {
    validate_identifier(id, "surface")
}

fn validate_component_id(id: &str) -> Result<(), ProtocolError> {
    validate_identifier(id, "component")
}

fn validate_identifier(id: &str, what: &str) -> Result<(), ProtocolError> {
    if id.is_empty() || id.len() > 64 {
        return Err(ProtocolError::new(
            "INVALID_ID",
            format!("{what} id must be 1–64 characters"),
        ));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(ProtocolError::new(
            "INVALID_ID",
            format!("{what} id '{id}' contains unsupported characters"),
        ));
    }
    Ok(())
}

/// Validate a complete surface tree and all catalogue props.
pub fn validate_surface(surface: &Surface) -> Result<(), ProtocolError> {
    if surface.catalog_id != CATALOG_ID {
        return Err(ProtocolError::new(
            "UNKNOWN_CATALOG",
            "surface uses an unknown catalog",
        ));
    }
    if surface.components.is_empty() {
        return Err(ProtocolError::new(
            "EMPTY_SURFACE",
            "surface has no components yet; call updateComponents with a root component",
        ));
    }
    if surface.components.len() > MAX_COMPONENTS {
        return Err(ProtocolError::new(
            "TOO_COMPLEX",
            format!(
                "surface has {} components; limit is {MAX_COMPONENTS}",
                surface.components.len()
            ),
        ));
    }
    validate_data_model(&surface.data_model)?;

    let mut map: BTreeMap<&str, &Component> = BTreeMap::new();
    let mut total_text = 0usize;
    for component in &surface.components {
        validate_component_id(&component.id)?;
        if map.insert(component.id.as_str(), component).is_some() {
            return Err(ProtocolError::new(
                "DUPLICATE_COMPONENT",
                format!("component id '{}' appears more than once", component.id),
            ));
        }
        total_text += component_text_len(component);
        if total_text > MAX_TOTAL_TEXT {
            return Err(ProtocolError::new(
                "VALUE_TOO_LARGE",
                format!("surface text exceeds {MAX_TOTAL_TEXT} characters"),
            ));
        }
        validate_component_props(component)?;
    }

    let root_id = if surface.root_id.is_empty() {
        "root"
    } else {
        surface.root_id.as_str()
    };
    let Some(root) = map.get(root_id) else {
        return Err(ProtocolError::new(
            "MISSING_ROOT",
            format!("surface has no root component with id '{root_id}'"),
        ));
    };
    if !root.is_container() {
        return Err(ProtocolError::new(
            "INVALID_ROOT",
            "root component must be a Column, Row or Card",
        ));
    }

    // Depth-first walk checking child references, cycles and depth.
    fn visit<'a>(
        id: &'a str,
        map: &BTreeMap<&'a str, &'a Component>,
        visiting: &mut HashSet<&'a str>,
        visited: &mut HashSet<&'a str>,
        depth: usize,
    ) -> Result<(), ProtocolError> {
        if depth > MAX_DEPTH {
            return Err(ProtocolError::new(
                "TOO_COMPLEX",
                format!("component tree exceeds maximum depth {MAX_DEPTH}"),
            ));
        }
        if visiting.contains(id) {
            return Err(ProtocolError::new(
                "COMPONENT_CYCLE",
                format!("component tree contains a cycle at '{id}'"),
            ));
        }
        if !visited.insert(id) {
            return Ok(());
        }
        visiting.insert(id);
        let component = map.get(id).ok_or_else(|| {
            ProtocolError::new("UNKNOWN_CHILD", format!("unknown child component '{id}'"))
        })?;
        if !component.is_container() && !component.children().is_empty() {
            return Err(ProtocolError::new(
                "INVALID_CHILDREN",
                format!("'{}' cannot have children", component.id),
            ));
        }
        for child in component.children() {
            visit(child, map, visiting, visited, depth + 1)?;
        }
        visiting.remove(id);
        Ok(())
    }

    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    visit(root_id, &map, &mut visiting, &mut visited, 0)?;
    if visited.len() != surface.components.len() {
        let unreachable: Vec<&str> = surface
            .components
            .iter()
            .map(|c| c.id.as_str())
            .filter(|id| !visited.contains(id))
            .collect();
        return Err(ProtocolError::new(
            "UNREACHABLE_COMPONENT",
            format!(
                "components not reachable from root: {}",
                unreachable.join(", ")
            ),
        ));
    }
    Ok(())
}

fn component_text_len(component: &Component) -> usize {
    use ComponentSpec::*;
    let dyn_len = |value: &DynamicString| match value {
        DynamicString::Literal(text) => text.len(),
        DynamicString::Binding(_) => 0,
    };
    let opt = |value: &Option<DynamicString>| value.as_ref().map(dyn_len).unwrap_or(0);
    match &component.kind {
        Heading { text, .. } => dyn_len(text),
        Text { text, .. } => dyn_len(text),
        Callout { title, text, .. } => opt(title) + dyn_len(text),
        Button { label, .. } => dyn_len(label),
        Choice { label, options, .. } => {
            opt(label) + options.iter().map(String::len).sum::<usize>()
        }
        TextInput {
            label,
            placeholder,
            value,
            ..
        } => opt(label) + opt(placeholder) + opt(value),
        Progress { label, .. } => opt(label),
        Feedback { title, message, .. } => opt(title) + dyn_len(message),
        Card { title, .. } => opt(title),
        Piano { label, .. } => opt(label),
        Staff { title, .. } => opt(title),
        ChordDiagram { title, .. } => opt(title),
        ScaleDiagram { title, .. } => opt(title),
        Progression { title, .. } => opt(title),
        Timeline { title, events } => {
            opt(title)
                + events
                    .iter()
                    .map(|event| {
                        dyn_len(&event.label)
                            + dyn_len(&event.title)
                            + event.detail.as_ref().map(dyn_len).unwrap_or(0)
                    })
                    .sum::<usize>()
        }
        Playback { label, .. } => opt(label),
        _ => 0,
    }
}

fn validate_component_props(component: &Component) -> Result<(), ProtocolError> {
    use ComponentSpec::*;
    let id = &component.id;
    let fail = |msg: String| {
        Err(ProtocolError::new(
            "INVALID_COMPONENT",
            format!("component '{id}': {msg}"),
        ))
    };

    match &component.kind {
        Column { children, gap } | Row { children, gap } => {
            validate_children(id, children)?;
            if let Some(gap) = gap {
                if *gap > 8 {
                    return fail("gap must be between 0 and 8".into());
                }
            }
        }
        Card { title, children } => {
            validate_children(id, children)?;
            if let Some(title) = title {
                title.validate("title")?;
            }
        }
        Divider => {}
        Heading { text, level } => {
            text.validate("text")?;
            if let Some(level) = level {
                if !(1..=4).contains(level) {
                    return fail("heading level must be 1–4".into());
                }
            }
        }
        Text { text, .. } => text.validate("text")?,
        Callout { tone, title, text } => {
            title.as_ref().map(|t| t.validate("title")).transpose()?;
            text.validate("text")?;
            validate_tone(tone.as_deref(), id)?;
        }
        Button {
            label,
            action,
            disabled,
            ..
        } => {
            label.validate("label")?;
            if let Some(action) = action {
                action.validate("action")?;
            }
            if let Some(disabled) = disabled {
                disabled.validate("disabled")?;
            }
        }
        Choice {
            label,
            options,
            selected,
            bind,
            action,
        } => {
            label.as_ref().map(|l| l.validate("label")).transpose()?;
            if options.is_empty() || options.len() > 12 {
                return fail("choice must have 1–12 options".into());
            }
            let mut seen = HashSet::new();
            for option in options {
                if option.is_empty() || option.len() > 200 {
                    return fail("choice option labels must be 1–200 characters".into());
                }
                if !seen.insert(option.as_str()) {
                    return fail(format!("duplicate choice option '{option}'"));
                }
            }
            selected
                .as_ref()
                .map(|s| s.validate("selected"))
                .transpose()?;
            if let Some(bind) = bind {
                validate_binding_path(bind, "bind")?;
            }
            if let Some(action) = action {
                action.validate("action")?;
            }
        }
        TextInput {
            label,
            placeholder,
            value,
            bind,
            action,
        } => {
            label.as_ref().map(|l| l.validate("label")).transpose()?;
            placeholder
                .as_ref()
                .map(|p| p.validate("placeholder"))
                .transpose()?;
            value.as_ref().map(|v| v.validate("value")).transpose()?;
            if let Some(bind) = bind {
                validate_binding_path(bind, "bind")?;
            }
            if let Some(action) = action {
                action.validate("action")?;
            }
        }
        Progress { label, value } => {
            label.as_ref().map(|l| l.validate("label")).transpose()?;
            value.validate("value")?;
            if let DynamicNumber::Number(n) = value {
                if !(0.0..=1.0).contains(n) {
                    return fail("progress value must be between 0.0 and 1.0".into());
                }
            }
        }
        Feedback {
            title,
            message,
            tone,
        } => {
            title.as_ref().map(|t| t.validate("title")).transpose()?;
            message.validate("message")?;
            validate_tone(tone.as_deref(), id)?;
        }
        Piano {
            highlighted_notes,
            label,
        } => {
            if highlighted_notes.len() > 24 {
                return fail("piano may highlight at most 24 notes".into());
            }
            if let Err(err) = music::highlighted_pcs(highlighted_notes) {
                return fail(err);
            }
            label.as_ref().map(|l| l.validate("label")).transpose()?;
        }
        Staff {
            title,
            notes,
            chords,
            scale,
            key,
            mode,
            time_signature,
        } => {
            title.as_ref().map(|t| t.validate("title")).transpose()?;
            let total = notes.len() + chords.len() + usize::from(scale.is_some());
            if total == 0 {
                return fail("staff needs notes, chords or scale".into());
            }
            if notes.len() > 32 || chords.len() > 8 {
                return fail("staff has too many notes or chords".into());
            }
            let mode_value = mode.as_deref().unwrap_or("major");
            if !matches!(mode_value, "major" | "minor") {
                return fail("staff mode must be 'major' or 'minor'".into());
            }
            if let Some(key) = key {
                if music::note_pc(key).is_none() {
                    return fail(format!("invalid staff key '{key}'"));
                }
                if music::key_signature_fifths(key, mode_value).is_none() {
                    return fail(format!("invalid staff key '{key}'"));
                }
            }
            if let Some(signature) = time_signature {
                let valid = signature
                    .split_once('/')
                    .map(|(num, den)| {
                        let parse =
                            |part: &str| part.parse::<u8>().ok().filter(|n| (1..=32).contains(n));
                        parse(num).is_some() && parse(den).is_some()
                    })
                    .unwrap_or(false);
                if !valid {
                    return fail("staff timeSignature must look like '4/4' or '3/4'".into());
                }
            }
            for note in notes {
                if music::note_midi(note).is_none() {
                    return fail(format!(
                        "invalid staff note '{note}' (expected pitch+octave like C4)"
                    ));
                }
            }
            for chord in chords {
                if music::note_pc(&chord.root).is_none() {
                    return fail(format!("invalid chord root '{}'", chord.root));
                }
                if music::quality_index(&chord.quality).is_none() {
                    return fail(format!("unknown chord quality '{}'", chord.quality));
                }
                if let Some(label) = &chord.label {
                    if label.len() > MAX_TEXT_LEN {
                        return fail("chord label is too long".into());
                    }
                }
            }
            if let Some(scale) = scale {
                if music::note_pc(&scale.root).is_none() {
                    return fail(format!("invalid scale root '{}'", scale.root));
                }
                if music::scale_index(&scale.scale).is_none() {
                    return fail(format!("unknown scale '{}'", scale.scale));
                }
            }
        }
        ChordDiagram {
            root,
            quality,
            inversion,
            title,
        } => {
            title.as_ref().map(|t| t.validate("title")).transpose()?;
            if music::note_pc(root).is_none() {
                return fail(format!("invalid chord root '{root}'"));
            }
            let Some(q) = music::quality_index(quality) else {
                return fail(format!("unknown chord quality '{quality}'"));
            };
            if let Some(inv) = inversion {
                if *inv >= QUALITIES[q].intervals.len() {
                    return fail(format!(
                        "inversion {inv} is out of range for '{}'",
                        QUALITIES[q].name
                    ));
                }
            }
        }
        ScaleDiagram { root, scale, title } => {
            title.as_ref().map(|t| t.validate("title")).transpose()?;
            if music::note_pc(root).is_none() {
                return fail(format!("invalid scale root '{root}'"));
            }
            if music::scale_index(scale).is_none() {
                return fail(format!("unknown scale '{scale}'"));
            }
        }
        Progression {
            key,
            mode,
            progression,
            progression_index,
            title,
        } => {
            title.as_ref().map(|t| t.validate("title")).transpose()?;
            if music::note_pc(key).is_none() {
                return fail(format!("invalid progression key '{key}'"));
            }
            let mode_value = mode.as_deref().unwrap_or("major");
            let theory_mode = match mode_value {
                "major" => theory::Mode::Major,
                "minor" => theory::Mode::Minor,
                _ => return fail("progression mode must be 'major' or 'minor'".into()),
            };
            if progression.is_some() || progression_index.is_some() {
                if music::progression_index(
                    theory_mode,
                    progression.as_deref().unwrap_or(""),
                    *progression_index,
                )
                .is_none()
                {
                    return fail("unknown progression name/index for this mode".into());
                }
            }
            if let Some(progression) = progression {
                if progression.len() > 200 {
                    return fail("progression name is too long".into());
                }
            }
        }
        Timeline { title, events } => {
            title.as_ref().map(|t| t.validate("title")).transpose()?;
            if events.is_empty() || events.len() > 16 {
                return fail("timeline needs 1–16 events".into());
            }
            for event in events {
                event.label.validate("event.label")?;
                event.title.validate("event.title")?;
                event
                    .detail
                    .as_ref()
                    .map(|detail| detail.validate("event.detail"))
                    .transpose()?;
            }
        }
        CircleOfFifths {
            selected,
            mode,
            style,
            action,
        } => {
            if let Some(selected) = selected {
                if music::note_pc(selected).is_none() {
                    return fail(format!("invalid selected root '{selected}'"));
                }
            }
            if let Some(mode) = mode {
                if !matches!(mode.as_str(), "major" | "minor") {
                    return fail("mode must be 'major' or 'minor'".into());
                }
            }
            if let Some(style) = style {
                if !matches!(style.as_str(), "compact" | "large") {
                    return fail("style must be 'compact' or 'large'".into());
                }
            }
            if let Some(action) = action {
                action.validate("action")?;
            }
        }
        Tonnetz {
            root,
            quality,
            action,
        } => {
            if music::note_pc(root).is_none() {
                return fail(format!("invalid tonnetz root '{root}'"));
            }
            if let Some(quality) = quality {
                if !matches!(quality.as_str(), "major" | "minor") {
                    return fail("tonnetz quality must be 'major' or 'minor'".into());
                }
            }
            if let Some(action) = action {
                action.validate("action")?;
            }
        }
        IntervalExercise {
            root,
            interval,
            direction,
            exercise_id,
            prompt,
            ..
        } => {
            validate_exercise_common(exercise_id, prompt)?;
            if music::note_pc(root).is_none() {
                return fail(format!("invalid interval exercise root '{root}'"));
            }
            if music::interval_index(interval).is_none() {
                return fail(format!("unknown interval '{interval}'"));
            }
            if let Some(direction) = direction {
                if !matches!(direction.as_str(), "above" | "below") {
                    return fail("direction must be 'above' or 'below'".into());
                }
            }
        }
        ChordExercise {
            root,
            quality,
            inversion,
            exercise_id,
            prompt,
            ..
        } => {
            validate_exercise_common(exercise_id, prompt)?;
            if music::note_pc(root).is_none() {
                return fail(format!("invalid chord exercise root '{root}'"));
            }
            let Some(q) = music::quality_index(quality) else {
                return fail(format!("unknown chord quality '{quality}'"));
            };
            if let Some(inv) = inversion {
                if *inv >= QUALITIES[q].intervals.len() {
                    return fail(format!("inversion {inv} is out of range"));
                }
            }
        }
        ScaleExercise {
            root,
            scale,
            drill,
            degree,
            exercise_id,
            prompt,
            ..
        } => {
            validate_exercise_common(exercise_id, prompt)?;
            if music::note_pc(root).is_none() {
                return fail(format!("invalid scale exercise root '{root}'"));
            }
            if music::scale_index(scale).is_none() {
                return fail(format!("unknown scale '{scale}'"));
            }
            if let Some(drill) = drill {
                if !matches!(drill.as_str(), "scale" | "degree" | "full_scale") {
                    return fail("drill must be 'scale' or 'degree'".into());
                }
            }
            if let Some(degree) = degree {
                if *degree > 7 {
                    return fail("degree must be 0–7".into());
                }
            }
        }
        ProgressionExercise {
            key,
            mode,
            progression,
            progression_index,
            exercise_id,
            prompt,
            ..
        } => {
            validate_exercise_common(exercise_id, prompt)?;
            if music::note_pc(key).is_none() {
                return fail(format!("invalid progression key '{key}'"));
            }
            let mode_value = match mode.as_deref().unwrap_or("major") {
                "major" => theory::Mode::Major,
                "minor" => theory::Mode::Minor,
                _ => return fail("mode must be 'major' or 'minor'".into()),
            };
            if progression.is_none() && progression_index.is_none() {
                return fail("progression or progressionIndex is required".into());
            }
            if music::progression_index(
                mode_value,
                progression.as_deref().unwrap_or(""),
                *progression_index,
            )
            .is_none()
            {
                return fail("unknown progression for this mode".into());
            }
        }
        EarTrainingExercise {
            kind,
            root,
            target,
            exercise_id,
            prompt,
            ..
        } => {
            validate_exercise_common(exercise_id, prompt)?;
            let kind_norm = kind.trim().to_ascii_lowercase();
            match kind_norm.as_str() {
                "interval" | "intervals" => {
                    if let Some(root) = root {
                        if music::note_pc(root).is_none() {
                            return fail(format!("invalid ear training root '{root}'"));
                        }
                    }
                    if let Some(target) = target {
                        if music::interval_index(target).is_none() {
                            return fail(format!("unknown ear training interval '{target}'"));
                        }
                    }
                }
                "chord_quality" | "chordquality" | "chord-quality" | "chords" => {
                    if let Some(root) = root {
                        if music::note_pc(root).is_none() {
                            return fail(format!("invalid ear training root '{root}'"));
                        }
                    }
                    if let Some(target) = target {
                        if music::quality_index(target).is_none() {
                            return fail(format!("unknown ear training chord quality '{target}'"));
                        }
                    }
                }
                _ => return fail("ear training kind must be 'interval' or 'chord_quality'".into()),
            }
        }
        Playback {
            label,
            notes,
            chords,
            step_ms,
            ..
        } => {
            label.as_ref().map(|l| l.validate("label")).transpose()?;
            let blocks = notes.len() + chords.len();
            if blocks == 0 {
                return fail("playback needs at least one note or chord".into());
            }
            if blocks > 64 || chords.iter().any(|c| c.len() > 8) {
                return fail("playback is too large (max 64 blocks, 8 notes per chord)".into());
            }
            if let Some(ms) = step_ms {
                if !(40..=5000).contains(ms) {
                    return fail("stepMs must be between 40 and 5000".into());
                }
            }
            if let Err(err) = music::parse_note_blocks(notes, chords) {
                return fail(err);
            }
        }
    }
    Ok(())
}

fn validate_exercise_common(
    exercise_id: &Option<String>,
    prompt: &Option<String>,
) -> Result<(), ProtocolError> {
    if let Some(id) = exercise_id {
        validate_identifier(id, "exercise")?;
    }
    if let Some(prompt) = prompt {
        if prompt.len() > MAX_TEXT_LEN {
            return Err(ProtocolError::new(
                "VALUE_TOO_LARGE",
                format!("exercise prompt exceeds {MAX_TEXT_LEN} characters"),
            ));
        }
    }
    Ok(())
}

fn validate_children(id: &str, children: &[String]) -> Result<(), ProtocolError> {
    if children.is_empty() {
        return Err(ProtocolError::new(
            "INVALID_CHILDREN",
            format!("component '{id}': containers need at least one child"),
        ));
    }
    if children.len() > MAX_CHILDREN_PER_CONTAINER {
        return Err(ProtocolError::new(
            "TOO_COMPLEX",
            format!(
                "component '{id}': a container may have at most {MAX_CHILDREN_PER_CONTAINER} children"
            ),
        ));
    }
    for child in children {
        validate_component_id(child)
            .map_err(|e| ProtocolError::new(e.code, format!("component '{id}': {e}")))?;
    }
    Ok(())
}

fn validate_tone(tone: Option<&str>, id: &str) -> Result<(), ProtocolError> {
    if let Some(tone) = tone {
        if !matches!(tone, "info" | "tip" | "success" | "warning" | "error") {
            return Err(ProtocolError::new(
                "INVALID_COMPONENT",
                format!("component '{id}': tone must be info, tip, success, warning or error"),
            ));
        }
    }
    Ok(())
}

fn validate_data_model(data: &Value) -> Result<(), ProtocolError> {
    if !data.is_object() {
        return Err(ProtocolError::new(
            "INVALID_DATA_MODEL",
            "data model root must be a JSON object",
        ));
    }
    if json_depth(data) > MAX_JSON_DEPTH {
        return Err(ProtocolError::new(
            "TOO_COMPLEX",
            "data model is nested too deeply",
        ));
    }
    let bytes = serde_json::to_vec(data)
        .map(|v| v.len())
        .unwrap_or(usize::MAX);
    if bytes > MAX_DATA_MODEL_BYTES {
        return Err(ProtocolError::new(
            "VALUE_TOO_LARGE",
            format!("data model exceeds {MAX_DATA_MODEL_BYTES} bytes"),
        ));
    }
    Ok(())
}

pub fn json_depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(json_depth).max().unwrap_or(0),
        Value::Object(map) => 1 + map.values().map(json_depth).max().unwrap_or(0),
        _ => 0,
    }
}

fn set_pointer(root: &mut Value, path: &str, value: Value) -> Result<(), ProtocolError> {
    let tokens: Vec<String> = path
        .split('/')
        .skip(1)
        .map(|t| t.replace("~1", "/").replace("~0", "~"))
        .collect();
    if tokens.is_empty() {
        *root = value;
        return Ok(());
    }
    let mut current = root;
    for (index, token) in tokens.iter().enumerate() {
        let last = index + 1 == tokens.len();
        match current {
            Value::Object(map) => {
                if last {
                    map.insert(token.clone(), value);
                    return Ok(());
                }
                let entry = map
                    .entry(token.clone())
                    .or_insert_with(|| Value::Object(Default::default()));
                if !entry.is_object() && !entry.is_array() {
                    return Err(ProtocolError::new(
                        "INVALID_DATA_PATH",
                        format!("cannot traverse through scalar at '{token}'"),
                    ));
                }
                current = entry;
            }
            Value::Array(items) => {
                let idx: usize = token.parse().map_err(|_| {
                    ProtocolError::new(
                        "INVALID_DATA_PATH",
                        format!("array index '{token}' is invalid"),
                    )
                })?;
                if last {
                    let Some(slot) = items.get_mut(idx) else {
                        return Err(ProtocolError::new(
                            "INVALID_DATA_PATH",
                            format!("array index {idx} is out of bounds"),
                        ));
                    };
                    *slot = value;
                    return Ok(());
                }
                let Some(entry) = items.get_mut(idx) else {
                    return Err(ProtocolError::new(
                        "INVALID_DATA_PATH",
                        format!("array index {idx} is out of bounds"),
                    ));
                };
                current = entry;
            }
            _ => {
                return Err(ProtocolError::new(
                    "INVALID_DATA_PATH",
                    format!(
                        "cannot set '{}' through a non-container value",
                        tokens.join("/")
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn remove_pointer(root: &mut Value, path: &str) -> Result<(), ProtocolError> {
    let tokens: Vec<String> = path
        .split('/')
        .skip(1)
        .map(|t| t.replace("~1", "/").replace("~0", "~"))
        .collect();
    if tokens.is_empty() {
        return Ok(());
    }
    let mut current = root;
    for (index, token) in tokens.iter().enumerate() {
        let last = index + 1 == tokens.len();
        match current {
            Value::Object(map) => {
                if last {
                    if map.remove(token).is_none() {
                        return Err(ProtocolError::new(
                            "INVALID_DATA_PATH",
                            format!("path '{path}' does not exist"),
                        ));
                    }
                    return Ok(());
                }
                current = map.get_mut(token).ok_or_else(|| {
                    ProtocolError::new("INVALID_DATA_PATH", format!("path '{path}' does not exist"))
                })?;
            }
            Value::Array(items) => {
                let idx: usize = token.parse().map_err(|_| {
                    ProtocolError::new(
                        "INVALID_DATA_PATH",
                        format!("array index '{token}' is invalid"),
                    )
                })?;
                if last {
                    if idx >= items.len() {
                        return Err(ProtocolError::new(
                            "INVALID_DATA_PATH",
                            format!("path '{path}' does not exist"),
                        ));
                    }
                    items.remove(idx);
                    return Ok(());
                }
                current = items.get_mut(idx).ok_or_else(|| {
                    ProtocolError::new("INVALID_DATA_PATH", format!("path '{path}' does not exist"))
                })?;
            }
            _ => {
                return Err(ProtocolError::new(
                    "INVALID_DATA_PATH",
                    format!("path '{path}' does not exist"),
                ));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Schema + prompt helpers
// ---------------------------------------------------------------------------

/// JSON Schema for one component object, generated from the Rust catalogue.
pub fn component_schema() -> Value {
    serde_json::to_value(schemars::schema_for!(Component)).unwrap_or(Value::Null)
}

/// JSON Schema for the A2UI subset's server messages.
pub fn message_schema() -> Value {
    serde_json::to_value(schemars::schema_for!(ServerMessage)).unwrap_or(Value::Null)
}

/// Compact catalogue description placed in the teacher system prompt.
pub fn catalog_prompt() -> &'static str {
    r#"TheoryBox A2UI catalogue (catalogId "theorybox", protocol "v0.9"):
Surface messages: createSurface {surfaceId,catalogId}, updateComponents {surfaceId,components:[{id,component,...props}]}, updateDataModel {surfaceId,path?,value?}, deleteSurface {surfaceId}. The top-level component must have id "root" and be Column, Row or Card. Components not referenced from root are rejected. Updates are atomic and validated.

Layout/general components:
- Column {children:[ids], gap?}, Row {children:[ids], gap?}, Card {title?, children:[ids]}, Divider {}
- Heading {text, level? 1-4}, Text {text, muted?}
- Callout {tone?: info|tip|success|warning|error, title?, text}
- Feedback {title?, message, tone?: info|success|warning|error}
Text, Callout and Feedback accept Markdown (bold/italic, headings, bullet/numbered lists, inline code, code blocks, blockquotes, tables, links). Prefer Column/Row/Card layouts with a clear visual hierarchy; the lesson surface is full-width in the main panel.
- Progress {label?, value: 0.0..1.0}
- Button {label, action?:{name,context?}, primary?, disabled?}
- Choice {label?, options:[strings], selected?, bind?, action?}
- TextInput {label?, placeholder?, value?, bind?, action?}
Text fields accept a literal string or a binding object {"path":"/dot/path"} into the data model.

Music components:
- Piano {highlightedNotes:[pitch-class names e.g. "C","Eb","F#"], label?}
- Staff {title?, notes?:["C4",...], chords?:[{root,quality,label?}], scale?:{root,scale}, key?, mode?: major|minor, timeSignature?}
  notes renders a melody on the staff; chords renders a chord progression; scale renders a complete scale. Pass key (and mode when minor) for melodies and chord staves so the correct key signature is drawn; scales derive it automatically. Includes a Play button. Use ASCII spellings like "Bb" and "F#" in note/key names — the renderer displays proper ♭/♯ glyphs.
- ChordDiagram {root, quality, inversion?, title?}  (playable chord card with Play chord and clickable chord-tone tiles)
- ScaleDiagram {root, scale, title?}  (playable scale card)
- Progression {key, mode?: major|minor, progression? (built-in name), progressionIndex?, title?}  (Roman-numeral chord tiles; click a chord or Play progression)
- Timeline {title?, events:[{label, title, detail?}]}  (annotated narrative rail for history, form or step-by-step stories)
- CircleOfFifths {selected?, mode?: major|minor, style?: compact|large, action?}
- Tonnetz {root, quality?: major|minor, action?}
- Playback {label?, notes?:["C4",...], chords?:[["C4","E4","G4"],...], stepMs?, autoplay?}
Quality names: major, minor, dim, aug (triads); maj7, m7, 7, m7b5, dim7 (sevenths), or their catalog display names.
Scale names: Major, Natural Minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian, Harmonic Minor, Melodic Minor.
Exercise components (the app evaluates them locally and returns structured results):
- IntervalExercise {root, interval, direction?: above|below, showHints?, exerciseId?, prompt?}
- ChordExercise {root, quality, inversion?, showHints?, exerciseId?, prompt?}
- ScaleExercise {root, scale, drill?: scale|degree, degree?, showHints?, exerciseId?, prompt?}
- ProgressionExercise {key, mode?: major|minor, progression?: name, progressionIndex?, showHints?, exerciseId?, prompt?}
- EarTrainingExercise {kind: interval|chord_quality, root?, target?, showHints?, exerciseId?, prompt?}

Registered action names: ask, continue, hint, next, play, retry, select, show_hint, skip, submit. `hint`, `retry`, `skip` and `play` have built-in local behaviour. Playback/play action contexts may use {"notes":["C4"],"chords":[["C4","E4","G4"]],"stepMs":500}.
Use stable component ids when updating individual pieces. Keep surfaces small and readable (max 200 components, depth 16)."#
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn example_components() -> Vec<Component> {
        vec![
            Component::new(
                "root",
                ComponentSpec::Column {
                    children: vec!["title".into(), "explanation".into(), "keyboard".into(), "exercise".into()],
                    gap: None,
                },
            ),
            Component::new(
                "title",
                ComponentSpec::Heading {
                    text: DynamicString::literal("Building a minor seventh chord"),
                    level: None,
                },
            ),
            Component::new(
                "explanation",
                ComponentSpec::Text {
                    text: DynamicString::literal("A minor seventh chord contains a root, minor third, perfect fifth and minor seventh."),
                    muted: None,
                },
            ),
            Component::new(
                "keyboard",
                ComponentSpec::Piano {
                    highlighted_notes: vec!["C".into(), "Eb".into(), "G".into(), "Bb".into()],
                    label: None,
                },
            ),
            Component::new(
                "exercise",
                ComponentSpec::ChordExercise {
                    root: "C".into(),
                    quality: "m7".into(),
                    inversion: None,
                    show_hints: Some(false),
                    exercise_id: None,
                    prompt: None,
                },
            ),
        ]
    }

    fn store_with_example() -> SurfaceStore {
        let mut store = SurfaceStore::default();
        store
            .apply(&ServerMessage::create("lesson-1", CATALOG_ID))
            .unwrap();
        store
            .apply(&ServerMessage::update_components(
                "lesson-1",
                example_components(),
            ))
            .unwrap();
        store
    }

    #[test]
    fn example_lesson_payload_round_trips_and_validates() {
        let payload = json!({
            "version": "v0.9",
            "updateComponents": {
                "surfaceId": "lesson-1",
                "components": [
                    {"id":"root","component":"Column","children":["title","explanation","keyboard","exercise"]},
                    {"id":"title","component":"Heading","text":"Building a minor seventh chord"},
                    {"id":"explanation","component":"Text","text":"A minor seventh chord contains a root, minor third, perfect fifth and minor seventh."},
                    {"id":"keyboard","component":"Piano","highlightedNotes":["C","Eb","G","Bb"]},
                    {"id":"exercise","component":"ChordExercise","root":"C","quality":"minor7","showHints":false}
                ]
            }
        });
        let message: ServerMessage = serde_json::from_value(payload).unwrap();
        let mut store = SurfaceStore::default();
        store
            .apply(&ServerMessage::create("lesson-1", CATALOG_ID))
            .unwrap();
        store.apply(&message).unwrap();
        let surface = store.active().unwrap();
        assert_eq!(surface.components.len(), 5);
        assert_eq!(
            surface
                .component("exercise")
                .unwrap()
                .exercise_ref()
                .as_deref(),
            Some("exercise")
        );
        assert!(component_schema().is_object());
        assert!(message_schema().is_object());
    }

    #[test]
    fn invalid_update_is_atomic_and_keeps_working_lesson() {
        let mut store = store_with_example();
        let before = store.clone();
        let mut bad = example_components();
        bad[2] = Component::new(
            "explanation",
            ComponentSpec::Text {
                text: DynamicString::literal("broken"),
                muted: None,
            },
        );
        // Add a sibling that points at a missing child; the whole update must fail.
        let msg = ServerMessage::update_components(
            "lesson-1",
            vec![Component::new(
                "root",
                ComponentSpec::Column {
                    children: vec![
                        "title".into(),
                        "explanation".into(),
                        "keyboard".into(),
                        "missing-child".into(),
                    ],
                    gap: None,
                },
            )],
        );
        let error = store.apply(&msg).unwrap_err();
        assert_eq!(error.code, "UNKNOWN_CHILD");
        assert_eq!(store, before);
        assert_eq!(
            store.active().unwrap().component("title").unwrap().id,
            "title"
        );
    }

    #[test]
    fn rejects_cycles_orphans_and_unknown_actions() {
        let mut store = SurfaceStore::default();
        store
            .apply(&ServerMessage::create("s", CATALOG_ID))
            .unwrap();
        let cycle = ServerMessage::update_components(
            "s",
            vec![Component::new(
                "root",
                ComponentSpec::Column {
                    children: vec!["root".into()],
                    gap: None,
                },
            )],
        );
        assert_eq!(store.apply(&cycle).unwrap_err().code, "COMPONENT_CYCLE");

        let orphan = ServerMessage::update_components(
            "s",
            vec![
                Component::new(
                    "root",
                    ComponentSpec::Column {
                        children: vec!["title".into()],
                        gap: None,
                    },
                ),
                Component::new(
                    "title",
                    ComponentSpec::Heading {
                        text: DynamicString::literal("ok"),
                        level: None,
                    },
                ),
                Component::new("extra", ComponentSpec::Divider),
            ],
        );
        assert_eq!(
            store.apply(&orphan).unwrap_err().code,
            "UNREACHABLE_COMPONENT"
        );

        let action = ServerMessage::update_components(
            "s",
            vec![
                Component::new(
                    "root",
                    ComponentSpec::Column {
                        children: vec!["button".into()],
                        gap: None,
                    },
                ),
                Component::new(
                    "button",
                    ComponentSpec::Button {
                        label: DynamicString::literal("Do it"),
                        action: Some(ActionDef {
                            name: "launch_missiles".into(),
                            context: None,
                        }),
                        primary: None,
                        disabled: None,
                    },
                ),
            ],
        );
        assert_eq!(store.apply(&action).unwrap_err().code, "UNKNOWN_ACTION");
    }

    #[test]
    fn data_model_updates_and_bindings_resolve() {
        let mut store = SurfaceStore::default();
        store
            .apply(&ServerMessage::create("s", CATALOG_ID))
            .unwrap();
        let msg = ServerMessage::update_components(
            "s",
            vec![
                Component::new(
                    "root",
                    ComponentSpec::Column {
                        children: vec!["title".into(), "progress".into()],
                        gap: None,
                    },
                ),
                Component::new(
                    "title",
                    ComponentSpec::Heading {
                        text: DynamicString::binding("/lesson/step"),
                        level: None,
                    },
                ),
                Component::new(
                    "progress",
                    ComponentSpec::Progress {
                        label: None,
                        value: DynamicNumber::Binding(DataBinding {
                            path: "/lesson/progress".into(),
                        }),
                    },
                ),
            ],
        );
        store.apply(&msg).unwrap();
        store
            .apply(&ServerMessage::update_data(
                "s",
                Some("/lesson".into()),
                Some(json!({"step": "Play Cmaj7", "progress": 0.5})),
            ))
            .unwrap();
        {
            let surface = store.active().unwrap();
            assert_eq!(
                surface.resolve_string(&DynamicString::binding("/lesson/step")),
                "Play Cmaj7"
            );
            assert_eq!(
                surface.resolve_number(&DynamicNumber::Binding(DataBinding {
                    path: "/lesson/progress".into()
                })),
                Some(0.5)
            );
        }
        store
            .apply(&ServerMessage::update_data(
                "s",
                Some("/lesson/step".into()),
                None,
            ))
            .unwrap();
        {
            let surface = store.active().unwrap();
            assert_eq!(
                surface.resolve_string(&DynamicString::binding("/lesson/step")),
                ""
            );
        }
    }

    #[test]
    fn rejects_oversized_and_malformed_components() {
        let mut store = SurfaceStore::default();
        store
            .apply(&ServerMessage::create("s", CATALOG_ID))
            .unwrap();
        let too_long = "x".repeat(MAX_TEXT_LEN + 1);
        let msg = ServerMessage::update_components(
            "s",
            vec![
                Component::new(
                    "root",
                    ComponentSpec::Column {
                        children: vec!["t".into()],
                        gap: None,
                    },
                ),
                Component::new(
                    "t",
                    ComponentSpec::Text {
                        text: DynamicString::literal(too_long),
                        muted: None,
                    },
                ),
            ],
        );
        assert_eq!(store.apply(&msg).unwrap_err().code, "VALUE_TOO_LARGE");

        let bad_chord = ServerMessage::update_components(
            "s",
            vec![
                Component::new(
                    "root",
                    ComponentSpec::Column {
                        children: vec!["ex".into()],
                        gap: None,
                    },
                ),
                Component::new(
                    "ex",
                    ComponentSpec::ChordExercise {
                        root: "H".into(),
                        quality: "m7".into(),
                        inversion: None,
                        show_hints: None,
                        exercise_id: None,
                        prompt: None,
                    },
                ),
            ],
        );
        assert_eq!(
            store.apply(&bad_chord).unwrap_err().code,
            "INVALID_COMPONENT"
        );

        let unknown_component: Result<ServerMessage, _> = serde_json::from_value(json!({
            "version": "v0.9",
            "updateComponents": {"surfaceId": "s", "components": [{"id":"root","component":"IFrame"}]}
        }));
        assert!(unknown_component.is_err());
    }

    #[test]
    fn validates_rich_lesson_components_and_rejects_bad_music_props() {
        let mut store = SurfaceStore::default();
        store
            .apply(&ServerMessage::create("rich", CATALOG_ID))
            .unwrap();
        let payload: ServerMessage = serde_json::from_value(json!({
            "version": "v0.9",
            "updateComponents": {
                "surfaceId": "rich",
                "components": [
                    {"id":"root","component":"Column","children":["melody","progression","timeline","chord"]},
                    {"id":"melody","component":"Staff","title":"Melody in Bb major","notes":["Bb3","D4","F4","A4"],"key":"Bb","mode":"major","timeSignature":"4/4"},
                    {"id":"progression","component":"Progression","key":"Bb","mode":"major","progression":"ii – V – I","title":"ii–V–I in B♭ major"},
                    {"id":"timeline","component":"Timeline","title":"Story","events":[
                        {"label":"1900s","title":"First event","detail":"Some *detail*"},
                        {"label":"Today","title":"Second event"}
                    ]},
                    {"id":"chord","component":"ChordDiagram","root":"F","quality":"7","inversion":1}
                ]
            }
        }))
        .unwrap();
        store.apply(&payload).unwrap();
        let surface = store.active().unwrap();
        assert_eq!(surface.components.len(), 5);

        let bad_staff: ServerMessage = serde_json::from_value(json!({
            "version": "v0.9",
            "updateComponents": {
                "surfaceId": "rich",
                "components": [
                    {"id":"root","component":"Column","children":["melody"]},
                    {"id":"melody","component":"Staff","notes":["C4"],"key":"Bb","mode":"dorian"}
                ]
            }
        }))
        .unwrap();
        assert_eq!(
            store.apply(&bad_staff).unwrap_err().code,
            "INVALID_COMPONENT"
        );

        let bad_timeline: ServerMessage = serde_json::from_value(json!({
            "version": "v0.9",
            "updateComponents": {
                "surfaceId": "rich",
                "components": [
                    {"id":"root","component":"Column","children":["timeline"]},
                    {"id":"timeline","component":"Timeline","events":[]}
                ]
            }
        }))
        .unwrap();
        assert_eq!(
            store.apply(&bad_timeline).unwrap_err().code,
            "INVALID_COMPONENT"
        );

        let bad_progression: ServerMessage = serde_json::from_value(json!({
            "version": "v0.9",
            "updateComponents": {
                "surfaceId": "rich",
                "components": [
                    {"id":"root","component":"Column","children":["progression"]},
                    {"id":"progression","component":"Progression","key":"Bb","mode":"major","progressionIndex":99}
                ]
            }
        }))
        .unwrap();
        assert_eq!(
            store.apply(&bad_progression).unwrap_err().code,
            "INVALID_COMPONENT"
        );

        let bad_time: ServerMessage = serde_json::from_value(json!({
            "version": "v0.9",
            "updateComponents": {
                "surfaceId": "rich",
                "components": [
                    {"id":"root","component":"Column","children":["melody"]},
                    {"id":"melody","component":"Staff","notes":["C4"],"timeSignature":"4"}
                ]
            }
        }))
        .unwrap();
        assert_eq!(
            store.apply(&bad_time).unwrap_err().code,
            "INVALID_COMPONENT"
        );
        // Failed updates leave the previous rich surface intact.
        assert_eq!(store.active().unwrap().id, "rich");
        assert_eq!(store.active().unwrap().components.len(), 5);
    }

    #[test]
    fn delete_surface_falls_back_to_remaining_active() {
        let mut store = store_with_example();
        store
            .apply(&ServerMessage::create("second", CATALOG_ID))
            .unwrap();
        assert_eq!(store.active_id(), Some("second"));
        store.apply(&ServerMessage::delete("second")).unwrap();
        assert_eq!(store.active_id(), Some("lesson-1"));
        assert_eq!(
            store
                .apply(&ServerMessage::delete("nope"))
                .unwrap_err()
                .code,
            "SURFACE_NOT_FOUND"
        );
    }
}
