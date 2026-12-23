#![allow(dead_code)]
//! Static lesson fixtures used by the simulator, tests and the offline
//! sample-lesson button. Fixtures are real serialized A2UI payloads so the
//! renderer is exercised through the same protocol as agent-generated lessons.

use serde::Deserialize;
use serde_json::Value;

use crate::teacher::protocol::{Component, ComponentSpec, ServerMessage, Surface, SurfaceStore};

#[derive(Debug, Clone, Deserialize)]
pub struct LessonFixture {
    #[serde(rename = "surfaceId")]
    pub surface_id: String,
    #[serde(default)]
    pub data_model: Value,
    pub messages: Vec<ServerMessage>,
}

pub const MAJ7_DOM7_JSON: &str = include_str!("../../lessons/maj7-dom7.json");

pub fn maj7_dom7_fixture() -> LessonFixture {
    serde_json::from_str(MAJ7_DOM7_JSON).expect("bundled maj7/dom7 fixture must be valid JSON")
}

/// Messages that build the sample surface, rewritten to use `surface_id` when
/// a caller wants a fresh surface id.
pub fn maj7_dom7_messages(surface_id: Option<&str>) -> Vec<ServerMessage> {
    let fixture = maj7_dom7_fixture();
    let mut messages = fixture.messages;
    if let Some(id) = surface_id {
        for message in &mut messages {
            if let Some(create) = &mut message.create_surface {
                create.surface_id = id.to_string();
            }
            if let Some(update) = &mut message.update_components {
                update.surface_id = id.to_string();
            }
            if let Some(data) = &mut message.update_data_model {
                data.surface_id = id.to_string();
            }
            if let Some(delete) = &mut message.delete_surface {
                delete.surface_id = id.to_string();
            }
        }
    }
    messages
}

/// Components from the fixture's updateComponents message (used by mock
/// scripts that construct their own surface id).
pub fn maj7_dom7_components() -> Vec<Component> {
    let fixture = maj7_dom7_fixture();
    fixture
        .messages
        .into_iter()
        .find_map(|m| m.update_components)
        .map(|u| u.components)
        .unwrap_or_default()
}

pub fn maj7_dom7_data_model() -> Value {
    maj7_dom7_fixture().data_model
}

/// Apply the fixture to an existing store, returning the active surface id.
pub fn apply_maj7_dom7(store: &mut SurfaceStore) -> Result<String, String> {
    let messages = maj7_dom7_messages(None);
    for message in &messages {
        store.apply(message).map_err(|e| e.to_string())?;
    }
    Ok(maj7_dom7_fixture().surface_id)
}

/// Build a standalone surface snapshot (useful for tests and previews).
pub fn maj7_dom7_surface() -> Result<Surface, String> {
    let mut store = SurfaceStore::default();
    apply_maj7_dom7(&mut store)?;
    store
        .active()
        .cloned()
        .ok_or_else(|| "fixture produced no surface".to_string())
}

/// Component spec for the fixture's exercise (used to start the exercise in
/// scripted agent turns).
pub fn maj7_dom7_exercise_spec() -> crate::teacher::exercise::ExerciseSpec {
    let components = maj7_dom7_components();
    components
        .iter()
        .find_map(|c| match &c.kind {
            ComponentSpec::ChordExercise {
                root,
                quality,
                inversion,
                show_hints,
                prompt,
                ..
            } => Some(crate::teacher::exercise::ExerciseSpec::Chord {
                root: root.clone(),
                quality: quality.clone(),
                inversion: *inversion,
                show_hints: *show_hints,
                prompt: prompt.clone(),
            }),
            _ => None,
        })
        .expect("fixture contains a ChordExercise")
}

/// Scripted mock-model turns driving the acceptance flow through the real Rig
/// agent loop and tool registry:
///
/// 1. Build the comparison lesson, demo both chords, start Cmaj7, await.
/// 2. React to the student's result, update the exercise to C7, await.
/// 3. Praise completion and summarize the difference.
#[cfg(any(test, feature = "sim"))]
fn final_response_with_usage(input: u64, output: u64) -> rig_core::test_utils::MockStreamEvent {
    rig_core::test_utils::MockStreamEvent::final_response(
        rig_core::completion::Usage::new()
            .input_tokens(input)
            .output_tokens(output)
            .total_tokens(input + output),
    )
}

#[cfg(any(test, feature = "sim"))]
pub fn acceptance_script() -> Vec<Vec<rig_core::test_utils::MockStreamEvent>> {
    use rig_core::test_utils::MockStreamEvent;
    use serde_json::json;

    let surface_id = "lesson-maj7-dom7";
    let components = maj7_dom7_components();
    let data_model = maj7_dom7_data_model();
    let spec = maj7_dom7_exercise_spec();

    let turn1 = vec![
        MockStreamEvent::text("Let's hear the difference first. "),
        MockStreamEvent::tool_call(
            "call_create_surface",
            "create_surface",
            json!({"surfaceId": surface_id, "catalogId": "theorybox"}),
        ),
        MockStreamEvent::tool_call(
            "call_update_data",
            "update_data_model",
            json!({"surfaceId": surface_id, "path": "/", "value": data_model}),
        ),
        MockStreamEvent::tool_call(
            "call_update_components",
            "update_components",
            json!({"surfaceId": surface_id, "components": components}),
        ),
        MockStreamEvent::tool_call(
            "call_play_music",
            "play_music",
            json!({
                "chords": [
                    ["C4", "E4", "G4", "B4"],
                    ["C4", "E4", "G4", "Bb4"]
                ],
                "stepMs": 850
            }),
        ),
        MockStreamEvent::tool_call(
            "call_start_exercise_1",
            "start_exercise",
            json!({
                "exerciseId": "play-maj7",
                "surfaceId": surface_id,
                "componentId": "exercise",
                "spec": spec
            }),
        ),
        MockStreamEvent::tool_call(
            "call_await_1",
            "await_interaction",
            json!({"exerciseId": "play-maj7", "timeoutSecs": 60}),
        ),
        final_response_with_usage(1820, 240),
    ];

    let turn2 = vec![
        MockStreamEvent::tool_call(
            "call_feedback",
            "update_data_model",
            json!({
                "surfaceId": surface_id,
                "path": "/lesson/feedback",
                "value": "You played B♭ — that's the minor seventh of C7. For Cmaj7 the seventh is B natural."
            }),
        ),
        MockStreamEvent::tool_call(
            "call_exercise_update",
            "update_components",
            json!({
                "surfaceId": surface_id,
                "components": [
                    {
                        "id": "feedback",
                        "component": "Callout",
                        "tone": "tip",
                        "title": "Nice ear",
                        "text": {"path": "/lesson/feedback"}
                    },
                    {
                        "id": "exercise",
                        "component": "ChordExercise",
                        "root": "C",
                        "quality": "7",
                        "showHints": true,
                        "exerciseId": "play-dom7",
                        "prompt": "Now play C7 — C, E, G, B♭."
                    }
                ]
            }),
        ),
        MockStreamEvent::tool_call(
            "call_start_exercise_2",
            "start_exercise",
            json!({
                "exerciseId": "play-dom7",
                "surfaceId": surface_id,
                "componentId": "exercise",
                "spec": {
                    "type": "chord",
                    "root": "C",
                    "quality": "7",
                    "show_hints": true,
                    "prompt": "Now play C7 — C, E, G, B♭."
                }
            }),
        ),
        MockStreamEvent::tool_call(
            "call_await_2",
            "await_interaction",
            json!({"exerciseId": "play-dom7", "timeoutSecs": 60}),
        ),
        final_response_with_usage(760, 170),
    ];

    let turn3 = vec![
        MockStreamEvent::text(
            "That's it! Here's the one-semitone difference:\n\n- **Cmaj7** has **B natural** — a *major seventh* above C.\n- **C7** has **B♭** — a *minor seventh* above C.\n\nThat's why `C7 → F` pulls so strongly: the B♭ wants to resolve down to A.\n\n> Cmaj7 feels settled; C7 wants to move.",
        ),
        final_response_with_usage(940, 210),
    ];

    vec![turn1, turn2, turn3]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teacher::protocol::validate_surface;

    #[test]
    fn fixture_is_valid_and_round_trips() {
        let surface = maj7_dom7_surface().unwrap();
        validate_surface(&surface).unwrap();
        assert_eq!(surface.id, "sample-maj7-dom7");
        assert_eq!(
            surface
                .component("exercise")
                .unwrap()
                .exercise_ref()
                .as_deref(),
            Some("play-maj7")
        );
        let spec = maj7_dom7_exercise_spec();
        spec.validate().unwrap();
    }

    #[test]
    fn fixture_exercises_every_catalogue_component() {
        let surface = maj7_dom7_surface().unwrap();
        let value = serde_json::to_value(&surface).unwrap();
        let kinds: std::collections::HashSet<String> = value["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|component| component["component"].as_str().map(str::to_string))
            .collect();
        let expected = [
            "Column",
            "Row",
            "Card",
            "Divider",
            "Heading",
            "Text",
            "Callout",
            "Button",
            "Choice",
            "TextInput",
            "Progress",
            "Feedback",
            "Piano",
            "Staff",
            "ChordDiagram",
            "ScaleDiagram",
            "Progression",
            "Timeline",
            "CircleOfFifths",
            "Tonnetz",
            "Playback",
            "IntervalExercise",
            "ChordExercise",
            "ScaleExercise",
            "ProgressionExercise",
            "EarTrainingExercise",
        ];
        for kind in expected {
            assert!(kinds.contains(kind), "fixture lesson is missing {kind}");
        }
    }
}
