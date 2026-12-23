#![allow(dead_code)]
//! Native GPUI renderer for the Teacher workspace.
//!
//! Maps the validated A2UI surface protocol onto TheoryBox's existing native
//! widgets (piano, staff, circle of fifths, Tonnetz, audio) and the local
//! exercise engine. All widget interactions are handled locally; only
//! meaningful student events are sent to the runtime.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextView as MarkdownView;
use gpui_kit::{
    canvas, div, prelude::*, px, relative, rgb, AnyElement, App, Bounds, ClickEvent, Context,
    ElementId, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Pixels, ScrollHandle,
    SharedString, Window,
};

use crate::audio;
use crate::circle;
use crate::midi::MidiEvent;
use crate::piano::{self, PianoState};
use crate::staff::{self, NoteState, StaffChord, StaffScaleNote};
use crate::teacher::credentials::{self, CredentialSource};
use crate::teacher::decision::{FeedbackTone, QuickFeedback};
use crate::teacher::exercise::{Exercise, ExerciseResult, ExerciseSpec, ExerciseStatus};
use crate::teacher::fixtures;
use crate::teacher::history::{self, LessonSummary};
use crate::teacher::music;
use crate::teacher::progress::TranscriptRole;
use crate::teacher::protocol::{
    ActionDef, ClientAction, Component, ComponentSpec, DynamicString, ServerMessage, Surface,
    SurfaceStore,
};
use crate::teacher::runtime::{
    AgentEvent, AgentStatus, RuntimeCommand, StudentEvent, TeacherRuntimeHandle, TokenUsage,
};
use crate::teacher::settings::{self, ModelSource};
use crate::theme;
use crate::theory::{self, Chord, Key};
use crate::tonnetz::{Transform, Triad, TriadQuality};

const SUGGESTED_PROMPTS: &[&str] = &[
    "Teach me the difference between a major seventh and a dominant seventh chord.",
    "Teach me how seventh chords work.",
    "Help me understand why the dominant resolves to the tonic.",
    "Quiz me on intervals and focus on the ones I get wrong.",
    "Teach me to play a ii–V–I in all twelve keys.",
    "Explain the relationship between the Tonnetz and voice leading.",
];

#[derive(Clone)]
struct ChatDisplay {
    role: TranscriptRole,
    text: String,
    streaming: bool,
}

#[derive(Clone)]
struct SurfaceInputFocus {
    surface_id: String,
    component_id: String,
    bind: Option<String>,
    action: Option<ActionDef>,
}

struct ExerciseEntry {
    exercise: Exercise,
    component_id: Option<String>,
    surface_id: Option<String>,
    result_sent: bool,
    last_attempt_mistakes: usize,
    quick_feedback: Option<QuickFeedback>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolStatus {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone)]
struct ToolActivity {
    call_id: String,
    name: String,
    label: String,
    detail: String,
    status: ToolStatus,
    duration_ms: Option<u64>,
    error: Option<String>,
}

pub struct TeacherWorkspace {
    runtime: TeacherRuntimeHandle,
    surfaces: SurfaceStore,
    exercises: HashMap<String, ExerciseEntry>,
    active_exercise: Option<String>,
    transcript: Vec<ChatDisplay>,
    backend_label: String,
    status: AgentStatus,
    busy: bool,
    active_tool: Option<String>,
    token_usage: TokenUsage,
    tool_activity: Vec<ToolActivity>,
    work_started_at: Option<Instant>,
    work_elapsed_base: Duration,
    pending_scroll_target: Option<String>,
    exercise_order: Vec<String>,
    exercise_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    chat_input: String,
    input_focus: FocusHandle,
    lesson_focus: FocusHandle,
    lesson_scroll: ScrollHandle,
    chat_scroll: ScrollHandle,
    surface_input_focus: Option<SurfaceInputFocus>,
    surface_text_inputs: HashMap<String, String>,
    local_piano_held: Vec<u8>,
    circle_selections: HashMap<String, u8>,
    tonnetz_states: HashMap<String, Triad>,
    show_credentials: bool,
    credential_key_input: String,
    credential_focus: bool,
    credential_has_stored: bool,
    credential_source: String,
    credential_error: Option<String>,
    credential_notice: Option<String>,
    current_model: String,
    model_input: String,
    model_focus: bool,
    model_source: String,
    model_error: Option<String>,
    thinking_phase: u64,
    saved_lessons: Vec<LessonSummary>,
    confirm_reset_session: bool,
    confirm_clear_progress: bool,
}

impl TeacherWorkspace {
    pub fn new(cx: &mut Context<Self>, runtime: TeacherRuntimeHandle) -> Self {
        let input_focus = cx.focus_handle();
        let lesson_focus = cx.focus_handle();
        let workspace = Self {
            runtime,
            surfaces: SurfaceStore::default(),
            exercises: HashMap::new(),
            active_exercise: None,
            transcript: Vec::new(),
            backend_label: "Connecting…".into(),
            status: AgentStatus::Idle,
            busy: false,
            active_tool: None,
            token_usage: TokenUsage::default(),
            tool_activity: Vec::new(),
            work_started_at: None,
            work_elapsed_base: Duration::ZERO,
            pending_scroll_target: None,
            exercise_order: Vec::new(),
            exercise_bounds: Rc::new(RefCell::new(HashMap::new())),
            chat_input: String::new(),
            input_focus,
            lesson_focus,
            lesson_scroll: ScrollHandle::new(),
            chat_scroll: ScrollHandle::new(),
            surface_input_focus: None,
            surface_text_inputs: HashMap::new(),
            local_piano_held: Vec::new(),
            circle_selections: HashMap::new(),
            tonnetz_states: HashMap::new(),
            show_credentials: false,
            credential_key_input: String::new(),
            credential_focus: false,
            credential_has_stored: false,
            credential_source: "Not configured".into(),
            credential_error: None,
            credential_notice: None,
            current_model: settings::DEFAULT_MODEL.to_string(),
            model_input: String::new(),
            model_focus: false,
            model_source: ModelSource::Default.label().to_string(),
            model_error: None,
            thinking_phase: 0,
            saved_lessons: Vec::new(),
            confirm_reset_session: false,
            confirm_clear_progress: false,
        };
        // Runtime events are polled on the foreground executor; inference
        // itself lives on the runtime's own thread.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(33))
                .await;
            if this
                .update(cx, |this, cx| {
                    this.pump_runtime(cx);
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        workspace
    }

    // ---- Runtime event handling ----

    pub fn pump_runtime(&mut self, cx: &mut Context<Self>) -> bool {
        let mut any = false;
        while let Some(event) = self.runtime.try_recv() {
            self.apply_event(event, cx);
            any = true;
        }
        let animating = self.status == AgentStatus::Thinking;
        if animating {
            self.thinking_phase = self.thinking_phase.wrapping_add(1);
        }
        let scrolled = self.maybe_scroll_to_pending(cx);
        if any || animating || scrolled {
            if any {
                self.chat_scroll.scroll_to_bottom();
            }
            cx.notify();
        }
        any || scrolled
    }

    fn reset_telemetry(&mut self) {
        self.token_usage = TokenUsage::default();
        self.tool_activity.clear();
        self.work_elapsed_base = Duration::ZERO;
        self.work_started_at = None;
    }

    fn start_work_timer(&mut self) {
        if self.work_started_at.is_none() {
            self.work_started_at = Some(Instant::now());
        }
    }

    fn pause_work_timer(&mut self) {
        if let Some(started) = self.work_started_at.take() {
            self.work_elapsed_base += started.elapsed();
        }
    }

    fn work_elapsed(&self) -> Duration {
        self.work_elapsed_base
            + self
                .work_started_at
                .map(|started| started.elapsed())
                .unwrap_or_default()
    }

    fn apply_event(&mut self, event: AgentEvent, _cx: &mut Context<Self>) {
        match event {
            AgentEvent::Snapshot(snapshot) => {
                self.backend_label = snapshot.backend;
                self.current_model = snapshot.model;
                self.saved_lessons = snapshot.lessons;
                self.surfaces =
                    SurfaceStore::from_surfaces(snapshot.surfaces, snapshot.active_surface);
                self.transcript = snapshot
                    .transcript
                    .into_iter()
                    .map(|entry| ChatDisplay {
                        role: entry.role,
                        text: entry.text,
                        streaming: false,
                    })
                    .collect();
                self.reset_telemetry();
                self.pending_scroll_target = None;
                self.exercise_bounds.borrow_mut().clear();
                self.sync_exercises_from_surfaces();
                self.lesson_scroll
                    .set_offset(gpui_kit::point(px(0.0), px(0.0)));
                self.chat_scroll.scroll_to_bottom();
            }
            AgentEvent::Status(status) => {
                match status {
                    AgentStatus::Thinking => {
                        if self.busy {
                            self.start_work_timer();
                        }
                    }
                    AgentStatus::WaitingForStudent | AgentStatus::Idle | AgentStatus::Error => {
                        self.pause_work_timer();
                    }
                }
                self.status = status;
            }
            AgentEvent::TurnStarted => {
                self.busy = true;
                self.status = AgentStatus::Thinking;
                self.active_tool = None;
                self.thinking_phase = 0;
                self.reset_telemetry();
                self.start_work_timer();
                for message in &mut self.transcript {
                    message.streaming = false;
                }
            }
            AgentEvent::TextDelta(delta) => {
                if let Some(last) = self.transcript.last_mut() {
                    if last.role == TranscriptRole::Assistant && last.streaming {
                        last.text.push_str(&delta);
                        return;
                    }
                }
                self.transcript.push(ChatDisplay {
                    role: TranscriptRole::Assistant,
                    text: delta,
                    streaming: true,
                });
            }
            AgentEvent::ResetStreaming => {
                if let Some(last) = self.transcript.last_mut() {
                    if last.role == TranscriptRole::Assistant && last.streaming {
                        last.text.clear();
                    }
                }
            }
            AgentEvent::ToolStarted {
                call_id,
                name,
                label,
                detail,
            } => {
                if let Some(last) = self.transcript.last_mut() {
                    if last.role == TranscriptRole::Assistant
                        && last.streaming
                        && !last.text.trim().is_empty()
                        && !last.text.ends_with('\n')
                    {
                        last.text.push_str("\n\n");
                    }
                }
                if let Some(existing) = self
                    .tool_activity
                    .iter_mut()
                    .find(|activity| activity.call_id == call_id)
                {
                    existing.name = name.clone();
                    existing.label = label;
                    existing.detail = detail;
                    existing.status = ToolStatus::Running;
                    existing.duration_ms = None;
                    existing.error = None;
                } else {
                    self.tool_activity.push(ToolActivity {
                        call_id,
                        name: name.clone(),
                        label,
                        detail,
                        status: ToolStatus::Running,
                        duration_ms: None,
                        error: None,
                    });
                    if self.tool_activity.len() > 12 {
                        let excess = self.tool_activity.len() - 12;
                        self.tool_activity.drain(0..excess);
                    }
                }
                self.active_tool = Some(name);
                if self.status != AgentStatus::WaitingForStudent {
                    self.status = AgentStatus::Thinking;
                    self.start_work_timer();
                }
            }
            AgentEvent::ToolFinished {
                call_id,
                name,
                ok,
                duration_ms,
                error,
            } => {
                let index = self
                    .tool_activity
                    .iter()
                    .rposition(|activity| activity.call_id == call_id)
                    .or_else(|| {
                        self.tool_activity.iter().rposition(|activity| {
                            activity.name == name && activity.status == ToolStatus::Running
                        })
                    });
                if let Some(activity) = index.and_then(|i| self.tool_activity.get_mut(i)) {
                    activity.status = if ok {
                        ToolStatus::Done
                    } else {
                        ToolStatus::Failed
                    };
                    activity.duration_ms = Some(duration_ms);
                    activity.error = error;
                }
                if self.active_tool.as_deref() == Some(name.as_str()) {
                    self.active_tool = None;
                }
            }
            AgentEvent::Usage { usage } => {
                self.token_usage = usage;
            }
            AgentEvent::Surface(message) => {
                if let Err(err) = self.surfaces.apply(&message) {
                    self.transcript.push(ChatDisplay {
                        role: TranscriptRole::System,
                        text: format!("Rejected lesson update: {err}"),
                        streaming: false,
                    });
                } else {
                    self.exercise_bounds.borrow_mut().clear();
                    self.sync_exercises_from_surfaces();
                    self.reconcile_active_exercise_after_update();
                }
            }
            AgentEvent::ExerciseStart {
                exercise_id,
                spec,
                component_id,
                surface_id,
            } => {
                let existing_matches = self
                    .exercises
                    .get(&exercise_id)
                    .map(|entry| entry.exercise.spec() == &spec)
                    .unwrap_or(false);
                let mut created = false;
                if existing_matches {
                    if let Some(entry) = self.exercises.get_mut(&exercise_id) {
                        if component_id.is_some() {
                            entry.component_id = component_id;
                        }
                        if surface_id.is_some() {
                            entry.surface_id = surface_id;
                        }
                    }
                } else if let Ok(exercise) = Exercise::new(exercise_id.clone(), spec.clone()) {
                    self.exercises.insert(
                        exercise_id.clone(),
                        ExerciseEntry {
                            exercise,
                            component_id,
                            surface_id,
                            result_sent: false,
                            last_attempt_mistakes: 0,
                            quick_feedback: None,
                        },
                    );
                    created = true;
                }
                self.active_exercise = Some(exercise_id.clone());
                self.schedule_scroll_to_exercise(&exercise_id);
                if created {
                    let audio = self
                        .exercises
                        .get(&exercise_id)
                        .and_then(|entry| entry.exercise.demo_audio());
                    if matches!(spec, ExerciseSpec::EarTraining { .. }) {
                        if let Some((blocks, step)) = audio {
                            audio::play(&blocks, step);
                        }
                    }
                }
            }
            AgentEvent::QuickFeedback {
                exercise_id,
                feedback,
            } => {
                if let Some(entry) = self.exercises.get_mut(&exercise_id) {
                    entry.quick_feedback = Some(feedback);
                }
            }
            AgentEvent::PlayMusic { blocks, step_secs } => {
                audio::play(&blocks, step_secs);
            }
            AgentEvent::TurnCompleted => {
                self.busy = false;
                self.status = AgentStatus::Idle;
                self.active_tool = None;
                self.pause_work_timer();
                for activity in &mut self.tool_activity {
                    if activity.status == ToolStatus::Running {
                        activity.status = ToolStatus::Done;
                    }
                }
                for message in &mut self.transcript {
                    message.streaming = false;
                }
            }
            AgentEvent::TurnFailed(message) => {
                self.busy = false;
                self.status = AgentStatus::Error;
                self.active_tool = None;
                self.pause_work_timer();
                for activity in &mut self.tool_activity {
                    if activity.status == ToolStatus::Running {
                        activity.status = ToolStatus::Failed;
                        activity.error = Some(message.clone());
                    }
                }
                for message in &mut self.transcript {
                    message.streaming = false;
                }
                self.transcript.push(ChatDisplay {
                    role: TranscriptRole::System,
                    text: format!("Teacher error: {message}"),
                    streaming: false,
                });
            }
            AgentEvent::Cancelled => {
                self.busy = false;
                self.status = AgentStatus::Idle;
                self.active_tool = None;
                self.pause_work_timer();
                for activity in &mut self.tool_activity {
                    if activity.status == ToolStatus::Running {
                        activity.status = ToolStatus::Failed;
                        activity.error = Some("cancelled".into());
                    }
                }
                for message in &mut self.transcript {
                    message.streaming = false;
                }
                if let Some(last) = self.transcript.last() {
                    if last.role == TranscriptRole::Assistant
                        && last.text.trim().is_empty()
                        && !last.streaming
                    {
                        self.transcript.pop();
                    }
                }
            }
        }
    }

    // ---- Exercise reconciliation + local evaluation ----

    fn schedule_scroll_to_exercise(&mut self, exercise_id: &str) {
        let component_id = self
            .exercises
            .get(exercise_id)
            .and_then(|entry| entry.component_id.clone())
            .unwrap_or_else(|| exercise_id.to_string());
        self.pending_scroll_target = Some(component_id);
        self.exercise_bounds.borrow_mut().clear();
    }

    fn maybe_scroll_to_pending(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.pending_scroll_target.clone() else {
            return false;
        };
        let Some(target_bounds) = self.exercise_bounds.borrow().get(&target).cloned() else {
            return false;
        };
        let scroll_bounds = self.lesson_scroll.bounds();
        if scroll_bounds.size.width.as_f32() <= 0.0 || scroll_bounds.size.height.as_f32() <= 0.0 {
            return false;
        }
        let offset = self.lesson_scroll.offset();
        let visible_top = scroll_bounds.top() + px(16.0);
        let visible_bottom = scroll_bounds.bottom() - px(48.0);
        if target_bounds.top() >= visible_top && target_bounds.top() <= visible_bottom {
            self.pending_scroll_target = None;
            return false;
        }
        let content_top = target_bounds.top().as_f32() - offset.y.as_f32();
        let desired_offset = visible_top.as_f32() - content_top;
        let max_scroll = self.lesson_scroll.max_offset().y.as_f32();
        let clamped = desired_offset.clamp(-max_scroll, 0.0);
        self.pending_scroll_target = None;
        if (clamped - offset.y.as_f32()).abs() > 0.5 {
            self.lesson_scroll
                .set_offset(gpui_kit::point(offset.x, px(clamped)));
            cx.notify();
            return true;
        }
        false
    }

    fn next_pending_exercise_after(&self, current_id: &str) -> Option<String> {
        let start = self
            .exercise_order
            .iter()
            .position(|key| key == current_id)
            .map(|index| index + 1)
            .unwrap_or(0);
        self.exercise_order
            .iter()
            .skip(start)
            .find(|key| {
                self.exercises
                    .get(*key)
                    .map(|entry| entry.exercise.status() == ExerciseStatus::Pending)
                    .unwrap_or(false)
            })
            .cloned()
    }

    fn advance_after_exercise(&mut self, exercise_id: &str) {
        if self.active_exercise.as_deref() != Some(exercise_id) {
            return;
        }
        if let Some(next) = self.next_pending_exercise_after(exercise_id) {
            self.active_exercise = Some(next.clone());
            self.schedule_scroll_to_exercise(&next);
        }
    }

    fn reconcile_active_exercise_after_update(&mut self) {
        let Some(active) = self.active_exercise.clone() else {
            return;
        };
        let needs_advance = self
            .exercises
            .get(&active)
            .map(|entry| entry.exercise.status() != ExerciseStatus::Pending)
            .unwrap_or(true);
        if !needs_advance {
            return;
        }
        if let Some(next) = self.next_pending_exercise_after(&active) {
            self.active_exercise = Some(next.clone());
            self.schedule_scroll_to_exercise(&next);
        }
    }

    fn track_exercise_bounds(&self, component_id: String, child: AnyElement) -> AnyElement {
        let bounds_map = self.exercise_bounds.clone();
        let key = component_id;
        div()
            .relative()
            .child(child)
            .child(div().absolute().top_0().left_0().size_full().child(canvas(
                move |bounds, _window, _cx| {
                    bounds_map.borrow_mut().insert(key.clone(), bounds);
                    bounds
                },
                |_bounds, _state, _window, _cx| {},
            )))
            .into_any_element()
    }

    fn sync_exercises_from_surfaces(&mut self) {
        let Some(surface) = self.surfaces.active().cloned() else {
            return;
        };
        let mut referenced_component_ids: HashSet<String> = HashSet::new();
        let mut ordered_keys: Vec<String> = Vec::new();
        let traversal = surface_component_order(&surface);
        for component_id in traversal {
            let Some(component) = surface.component(&component_id) else {
                continue;
            };
            let Some(spec) = spec_from_component(component) else {
                continue;
            };
            let Some(ex_ref) = component.exercise_ref() else {
                continue;
            };
            referenced_component_ids.insert(component.id.clone());
            let surface_matches = |entry: &ExerciseEntry| {
                entry.surface_id.is_none()
                    || entry.surface_id.as_deref() == Some(surface.id.as_str())
            };
            let existing_key = self
                .exercises
                .get(&ex_ref)
                .filter(|entry| entry.exercise.spec() == &spec && surface_matches(entry))
                .map(|_| ex_ref.clone())
                .or_else(|| {
                    self.exercises
                        .iter()
                        .find(|(_, entry)| {
                            entry.component_id.as_deref() == Some(component.id.as_str())
                                && entry.exercise.spec() == &spec
                                && surface_matches(entry)
                        })
                        .map(|(key, _)| key.clone())
                });
            let key = existing_key.unwrap_or(ex_ref);
            let needs_new = match self.exercises.get(&key) {
                Some(entry) => entry.exercise.spec() != &spec,
                None => true,
            };
            if needs_new {
                if let Ok(exercise) = Exercise::new(key.clone(), spec) {
                    self.exercises.insert(
                        key.clone(),
                        ExerciseEntry {
                            exercise,
                            component_id: Some(component.id.clone()),
                            surface_id: Some(surface.id.clone()),
                            result_sent: false,
                            last_attempt_mistakes: 0,
                            quick_feedback: None,
                        },
                    );
                }
            } else if let Some(entry) = self.exercises.get_mut(&key) {
                entry.component_id = Some(component.id.clone());
                entry.surface_id = Some(surface.id.clone());
            }
            ordered_keys.push(key);
        }
        self.exercise_order = ordered_keys.clone();
        // Drop non-active, still-pending exercises whose components disappeared;
        // keep completed/skipped history so result cards and tests can inspect it.
        let active = self.active_exercise.clone();
        self.exercises.retain(|key, entry| {
            let is_active = active.as_deref() == Some(key.as_str());
            let is_referenced = ordered_keys.iter().any(|k| k == key);
            let was_standalone = entry.component_id.is_none();
            let has_history = entry.exercise.status() != ExerciseStatus::Pending;
            is_active || is_referenced || was_standalone || has_history
        });
        if let Some(active) = &self.active_exercise {
            let exists = self.exercises.contains_key(active);
            let belongs_to_this_surface = self
                .exercises
                .get(active)
                .map(|entry| {
                    entry.component_id.is_none()
                        || entry.surface_id.as_deref() == Some(surface.id.as_str())
                })
                .unwrap_or(false);
            if !exists || !belongs_to_this_surface {
                self.active_exercise = None;
            }
        }
        if self.active_exercise.is_none() {
            if let Some(first_pending) = ordered_keys
                .iter()
                .find(|key| {
                    self.exercises
                        .get(*key)
                        .map(|entry| entry.exercise.status() == ExerciseStatus::Pending)
                        .unwrap_or(false)
                })
                .cloned()
            {
                self.active_exercise = Some(first_pending);
            } else {
                self.active_exercise = ordered_keys.first().cloned();
            }
        }
    }

    pub fn clear_held(&mut self, cx: &mut Context<Self>) {
        self.local_piano_held.clear();
        if let Some(active) = self.active_exercise.clone() {
            if let Some(entry) = self.exercises.get_mut(&active) {
                entry.exercise.clear_held();
            }
        }
        cx.notify();
    }

    pub fn handle_midi_event(&mut self, event: MidiEvent, cx: &mut Context<Self>) {
        match event {
            MidiEvent::NoteOn { note, .. } => {
                if !self.local_piano_held.contains(&note) {
                    self.local_piano_held.push(note);
                }
            }
            MidiEvent::NoteOff { note } => {
                self.local_piano_held.retain(|n| *n != note);
            }
        }
        let mut result_to_send: Option<ExerciseResult> = None;
        let mut attempt_to_send: Option<ExerciseResult> = None;
        if let Some(active) = self.active_exercise.clone() {
            if let Some(entry) = self.exercises.get_mut(&active) {
                let completed = entry.exercise.handle_midi(event);
                if completed && !entry.result_sent {
                    entry.result_sent = true;
                    result_to_send = Some(entry.exercise.result());
                } else if entry.exercise.status() == ExerciseStatus::Pending
                    && entry.exercise.mistakes().len() > entry.last_attempt_mistakes
                {
                    entry.last_attempt_mistakes = entry.exercise.mistakes().len();
                    attempt_to_send = Some(entry.exercise.result());
                }
            }
        }
        if let Some(result) = result_to_send {
            self.runtime
                .send_student(StudentEvent::ExerciseResult { result });
            if let Some(active) = self.active_exercise.clone() {
                self.advance_after_exercise(&active);
            }
        } else if let Some(result) = attempt_to_send {
            self.runtime
                .send_student(StudentEvent::ExerciseAttempt { result });
        }
        cx.notify();
    }

    fn handle_piano_midi(&mut self, event: MidiEvent, cx: &mut Context<Self>) {
        self.handle_midi_event(event, cx);
    }

    fn activate_exercise(&mut self, exercise_id: &str, cx: &mut Context<Self>) {
        if self.exercises.contains_key(exercise_id) {
            self.active_exercise = Some(exercise_id.to_string());
            self.schedule_scroll_to_exercise(exercise_id);
            cx.notify();
        }
    }

    fn toggle_exercise_hint(&mut self, exercise_id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.exercises.get_mut(exercise_id) {
            let next = !entry.exercise.show_hints();
            entry.exercise.set_show_hints(next);
            cx.notify();
        }
    }

    fn retry_exercise(&mut self, exercise_id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.exercises.get_mut(exercise_id) {
            entry.exercise.reset();
            entry.result_sent = false;
            entry.last_attempt_mistakes = 0;
            entry.quick_feedback = None;
            self.active_exercise = Some(exercise_id.to_string());
            self.schedule_scroll_to_exercise(exercise_id);
            cx.notify();
        }
    }

    fn skip_exercise(&mut self, exercise_id: &str, cx: &mut Context<Self>) {
        let mut result = None;
        if let Some(entry) = self.exercises.get_mut(exercise_id) {
            let was_pending = entry.exercise.status() == ExerciseStatus::Pending;
            let skipped = entry.exercise.skip();
            if was_pending && !entry.result_sent {
                entry.result_sent = true;
                result = Some(skipped);
            }
        }
        if let Some(result) = result {
            self.runtime
                .send_student(StudentEvent::ExerciseResult { result });
            self.advance_after_exercise(exercise_id);
        }
        cx.notify();
    }

    fn answer_ear(&mut self, exercise_id: &str, option: usize, cx: &mut Context<Self>) {
        let mut result = None;
        let mut attempt = None;
        if let Some(entry) = self.exercises.get_mut(exercise_id) {
            let completed = entry.exercise.answer_option(option);
            if completed && !entry.result_sent {
                entry.result_sent = true;
                result = Some(entry.exercise.result());
            } else if entry.exercise.status() == ExerciseStatus::Pending
                && entry.exercise.mistakes().len() > entry.last_attempt_mistakes
            {
                entry.last_attempt_mistakes = entry.exercise.mistakes().len();
                attempt = Some(entry.exercise.result());
            }
        }
        if let Some(result) = result {
            self.runtime
                .send_student(StudentEvent::ExerciseResult { result });
            self.advance_after_exercise(exercise_id);
        } else if let Some(result) = attempt {
            self.runtime
                .send_student(StudentEvent::ExerciseAttempt { result });
        }
        cx.notify();
    }

    fn play_exercise_demo(&mut self, exercise_id: &str, cx: &mut Context<Self>) {
        if let Some(entry) = self.exercises.get(exercise_id) {
            if let Some((blocks, step)) = entry.exercise.demo_audio() {
                audio::play(&blocks, step);
            }
        }
        cx.notify();
    }

    // ---- Chat + input ----

    fn send_message_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        for message in &mut self.transcript {
            message.streaming = false;
        }
        self.transcript.push(ChatDisplay {
            role: TranscriptRole::User,
            text: text.clone(),
            streaming: false,
        });
        // Show an immediate thinking state even before the runtime's first
        // event arrives on the next poll.
        self.busy = true;
        self.status = AgentStatus::Thinking;
        self.active_tool = None;
        self.thinking_phase = 0;
        self.reset_telemetry();
        self.start_work_timer();
        self.runtime.send_message(text);
        self.chat_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn send_chat(&mut self, cx: &mut Context<Self>) {
        let text = std::mem::take(&mut self.chat_input);
        if text.trim().is_empty() {
            return;
        }
        self.send_message_text(&text, cx);
    }

    pub fn handle_input_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.input_focus.is_focused(window) {
            return false;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        // Clipboard paste is the expected way to enter an API key.
        if event.keystroke.modifiers.platform && !event.keystroke.modifiers.control && key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                if self.model_focus {
                    let filtered: String = text
                        .chars()
                        .filter(|c| !c.is_whitespace() && !c.is_control())
                        .collect();
                    self.model_input.push_str(&filtered);
                } else if self.credential_focus {
                    let filtered: String = text
                        .chars()
                        .filter(|c| !c.is_whitespace() && !c.is_control())
                        .collect();
                    self.credential_key_input.push_str(&filtered);
                } else if let Some(focus) = self.surface_input_focus.clone() {
                    let buffer = self
                        .surface_text_inputs
                        .entry(focus.component_id)
                        .or_default();
                    buffer.push_str(&text.replace(['\n', '\r'], " "));
                } else {
                    self.chat_input.push_str(&text.replace(['\n', '\r'], " "));
                }
                cx.notify();
            }
            return true;
        }
        if event.keystroke.modifiers.platform {
            return false;
        }
        if self.model_focus {
            if key == "escape" {
                self.model_focus = false;
                window.focus(&self.lesson_focus, cx);
                cx.notify();
                return true;
            }
            if key == "enter" {
                self.save_model_selection(cx);
                return true;
            }
            edit_field(&mut self.model_input, event);
            cx.notify();
            return true;
        }
        if self.credential_focus {
            if key == "escape" {
                self.credential_focus = false;
                window.focus(&self.lesson_focus, cx);
                cx.notify();
                return true;
            }
            if key == "enter" {
                self.save_credential_key(cx);
                return true;
            }
            edit_field(&mut self.credential_key_input, event);
            cx.notify();
            return true;
        }
        if key == "escape" {
            self.surface_input_focus = None;
            window.focus(&self.lesson_focus, cx);
            cx.notify();
            return true;
        }
        if let Some(focus) = self.surface_input_focus.clone() {
            if key == "enter" {
                self.submit_surface_input(cx);
                return true;
            }
            let buffer = self
                .surface_text_inputs
                .entry(focus.component_id.clone())
                .or_default();
            edit_field(buffer, event);
            cx.notify();
            return true;
        }
        if key == "enter" {
            self.send_chat(cx);
            return true;
        }
        edit_field(&mut self.chat_input, event);
        cx.notify();
        true
    }

    fn submit_surface_input(&mut self, cx: &mut Context<Self>) {
        let Some(focus) = self.surface_input_focus.clone() else {
            return;
        };
        let value = self
            .surface_text_inputs
            .get(&focus.component_id)
            .cloned()
            .unwrap_or_default();
        if let Some(bind) = &focus.bind {
            let message = ServerMessage::update_data(
                focus.surface_id.clone(),
                Some(bind.clone()),
                Some(serde_json::Value::String(value.clone())),
            );
            let _ = self.surfaces.apply(&message);
        }
        if let Some(action) = &focus.action {
            let action = action.clone();
            self.dispatch_action(
                &focus.surface_id,
                &focus.component_id,
                &action,
                serde_json::json!({"value": value}),
                cx,
            );
        } else {
            self.runtime.send_student(StudentEvent::TextSubmitted {
                surface_id: focus.surface_id.clone(),
                component_id: focus.component_id.clone(),
                value,
            });
        }
        cx.notify();
    }

    // ---- Actions / bindings ----

    fn dispatch_action(
        &mut self,
        surface_id: &str,
        component_id: &str,
        action: &ActionDef,
        extra: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        match action.name.as_str() {
            "hint" | "show_hint" => {
                if let Some(active) = self.active_exercise.clone() {
                    self.toggle_exercise_hint(&active, cx);
                }
                return;
            }
            "retry" => {
                if let Some(active) = self.active_exercise.clone() {
                    self.retry_exercise(&active, cx);
                }
                return;
            }
            "skip" => {
                if let Some(active) = self.active_exercise.clone() {
                    self.skip_exercise(&active, cx);
                }
                return;
            }
            "play" => {
                if let Some((blocks, step)) = play_from_context(action.context.as_ref()) {
                    audio::play(&blocks, step);
                } else if let Some(active) = self.active_exercise.clone() {
                    self.play_exercise_demo(&active, cx);
                }
                return;
            }
            _ => {}
        }
        let context = merge_context(action.context.as_ref(), extra);
        let data_model = self
            .surfaces
            .surface(surface_id)
            .map(|s| s.data_model.clone())
            .unwrap_or(serde_json::Value::Null);
        let client_action = ClientAction {
            name: action.name.clone(),
            surface_id: surface_id.to_string(),
            source_component_id: component_id.to_string(),
            context,
            data_model,
        };
        self.runtime.send_student(StudentEvent::Action {
            action: client_action,
        });
        cx.notify();
    }

    fn select_choice(
        &mut self,
        surface_id: &str,
        component_id: &str,
        value: String,
        bind: Option<String>,
        action: Option<ActionDef>,
        cx: &mut Context<Self>,
    ) {
        if let Some(bind) = &bind {
            let message = ServerMessage::update_data(
                surface_id.to_string(),
                Some(bind.clone()),
                Some(serde_json::Value::String(value.clone())),
            );
            let _ = self.surfaces.apply(&message);
        }
        if let Some(action) = action {
            self.dispatch_action(
                surface_id,
                component_id,
                &action,
                serde_json::json!({"value": value}),
                cx,
            );
        } else {
            cx.notify();
        }
    }

    fn select_circle(
        &mut self,
        surface_id: &str,
        component_id: &str,
        pc: u8,
        mode: &str,
        action: Option<ActionDef>,
        cx: &mut Context<Self>,
    ) {
        self.circle_selections.insert(component_id.to_string(), pc);
        if let Some(action) = action {
            let mode_name = match mode {
                "minor" => "minor",
                _ => "major",
            };
            let key = match mode_name {
                "minor" => Key::minor(pc),
                _ => Key::major(pc),
            };
            self.dispatch_action(
                surface_id,
                component_id,
                &action,
                serde_json::json!({
                    "root": key.name(),
                    "pitchClass": pc,
                    "mode": mode_name,
                    "key": key.label()
                }),
                cx,
            );
        } else {
            cx.notify();
        }
    }

    fn transform_tonnetz(
        &mut self,
        surface_id: &str,
        component_id: &str,
        triad: Triad,
        transform: Transform,
        action: Option<ActionDef>,
        cx: &mut Context<Self>,
    ) {
        let next = triad.transformed(transform);
        self.tonnetz_states.insert(component_id.to_string(), next);
        audio::play_chord(&next.midi_notes());
        if let Some(action) = action {
            self.dispatch_action(
                surface_id,
                component_id,
                &action,
                serde_json::json!({
                    "transform": transform.letter(),
                    "root": Key::major(next.root).name(),
                    "pitchClass": next.root,
                    "quality": match next.quality { TriadQuality::Major => "major", TriadQuality::Minor => "minor" },
                    "triad": next.name()
                }),
                cx,
            );
        } else {
            cx.notify();
        }
    }

    /// Apply the bundled static fixture locally (used by the offline sample
    /// button and the simulator's renderer tests).
    pub fn load_fixture(&mut self, cx: &mut Context<Self>) {
        match fixtures::apply_maj7_dom7(&mut self.surfaces) {
            Ok(_) => {
                self.sync_exercises_from_surfaces();
                self.transcript.push(ChatDisplay {
                    role: TranscriptRole::System,
                    text: "Loaded the sample lesson fixture.".into(),
                    streaming: false,
                });
            }
            Err(err) => {
                self.transcript.push(ChatDisplay {
                    role: TranscriptRole::System,
                    text: format!("Couldn't load fixture: {err}"),
                    streaming: false,
                });
            }
        }
        cx.notify();
    }

    // ---- Credentials ----

    fn refresh_credentials_status(&mut self) {
        self.credential_error = None;
        self.model_error = None;
        let (model, model_source) = settings::current_model_info();
        self.current_model = model.clone();
        self.model_source = model_source.label().to_string();
        if !self.model_focus {
            self.model_input = model;
        }
        match credentials::credential_source() {
            Ok(source) => {
                self.credential_has_stored = source == CredentialSource::Keychain;
                self.credential_source = source.label().to_string();
            }
            Err(err) => {
                self.credential_has_stored = false;
                self.credential_source = if credentials::env_api_key().is_some() {
                    CredentialSource::Environment.label().to_string()
                } else {
                    CredentialSource::None.label().to_string()
                };
                self.credential_error = Some(format!("Couldn't read the macOS Keychain: {err}"));
            }
        }
    }

    fn toggle_credentials_panel(&mut self, cx: &mut Context<Self>) {
        self.show_credentials = !self.show_credentials;
        if self.show_credentials {
            self.refresh_credentials_status();
        } else {
            self.credential_focus = false;
            self.model_focus = false;
            self.credential_error = None;
            self.credential_notice = None;
            self.model_error = None;
            self.confirm_reset_session = false;
            self.confirm_clear_progress = false;
        }
        cx.notify();
    }

    fn save_credential_key(&mut self, cx: &mut Context<Self>) {
        match credentials::save_api_key(&self.credential_key_input) {
            Ok(()) => {
                self.credential_key_input.clear();
                self.credential_focus = false;
                self.model_focus = false;
                self.credential_has_stored = true;
                self.credential_source = CredentialSource::Keychain.label().to_string();
                self.credential_error = None;
                self.credential_notice = None;
                self.show_credentials = false;
                self.chat_scroll.scroll_to_bottom();
                self.transcript.push(ChatDisplay {
                    role: TranscriptRole::System,
                    text: "Saved the OpenCode Go API key in the macOS Keychain.".into(),
                    streaming: false,
                });
                self.reconnect_runtime(cx);
            }
            Err(err) => {
                self.credential_notice = None;
                self.credential_error = Some(err);
                cx.notify();
            }
        }
    }

    fn save_model_selection(&mut self, cx: &mut Context<Self>) {
        match settings::save_model(&self.model_input) {
            Ok(model) => {
                self.current_model = model.clone();
                self.model_input = model.clone();
                self.model_focus = false;
                self.model_source = ModelSource::Saved.label().to_string();
                self.model_error = None;
                self.show_credentials = false;
                self.chat_scroll.scroll_to_bottom();
                self.transcript.push(ChatDisplay {
                    role: TranscriptRole::System,
                    text: format!("Using OpenCode Go model **{model}**."),
                    streaming: false,
                });
                self.reconnect_runtime(cx);
            }
            Err(err) => {
                self.model_error = Some(err);
                cx.notify();
            }
        }
    }

    fn apply_model_preset(&mut self, model: &str, cx: &mut Context<Self>) {
        self.model_input = model.to_string();
        self.save_model_selection(cx);
    }

    fn reset_session(&mut self, cx: &mut Context<Self>) {
        if !self.confirm_reset_session {
            self.confirm_reset_session = true;
            self.confirm_clear_progress = false;
            cx.notify();
            return;
        }
        self.confirm_reset_session = false;
        self.confirm_clear_progress = false;
        self.show_credentials = false;
        self.credential_focus = false;
        self.model_focus = false;
        self.busy = false;
        self.status = AgentStatus::Idle;
        self.active_tool = None;
        self.thinking_phase = 0;
        self.reset_telemetry();
        self.pending_scroll_target = None;
        self.runtime.send(RuntimeCommand::ResetSession);
        cx.notify();
    }

    fn clear_progress(&mut self, cx: &mut Context<Self>) {
        if !self.confirm_clear_progress {
            self.confirm_clear_progress = true;
            self.confirm_reset_session = false;
            cx.notify();
            return;
        }
        self.confirm_clear_progress = false;
        self.confirm_reset_session = false;
        self.show_credentials = false;
        self.credential_focus = false;
        self.model_focus = false;
        self.busy = false;
        self.status = AgentStatus::Idle;
        self.active_tool = None;
        self.thinking_phase = 0;
        self.reset_telemetry();
        self.pending_scroll_target = None;
        self.runtime.send(RuntimeCommand::ResetProgress);
        cx.notify();
    }

    fn resume_lesson(&mut self, lesson_id: &str, cx: &mut Context<Self>) {
        self.show_credentials = false;
        self.credential_focus = false;
        self.model_focus = false;
        self.confirm_reset_session = false;
        self.confirm_clear_progress = false;
        self.busy = false;
        self.status = AgentStatus::Idle;
        self.active_tool = None;
        self.thinking_phase = 0;
        self.reset_telemetry();
        self.pending_scroll_target = None;
        self.runtime.send(RuntimeCommand::ResumeLesson {
            lesson_id: lesson_id.to_string(),
        });
        cx.notify();
    }

    fn remove_credential_key(&mut self, cx: &mut Context<Self>) {
        match credentials::delete_api_key() {
            Ok(()) => {
                self.credential_has_stored = false;
                self.credential_source = if credentials::env_api_key().is_some() {
                    CredentialSource::Environment.label().to_string()
                } else {
                    CredentialSource::None.label().to_string()
                };
                self.credential_error = None;
                self.credential_notice = None;
                self.show_credentials = false;
                self.transcript.push(ChatDisplay {
                    role: TranscriptRole::System,
                    text: "Removed the saved OpenCode Go API key from the macOS Keychain.".into(),
                    streaming: false,
                });
                self.reconnect_runtime(cx);
            }
            Err(err) => {
                self.credential_notice = None;
                self.credential_error = Some(format!("Couldn't remove the Keychain key: {err}"));
                cx.notify();
            }
        }
    }

    fn reconnect_runtime(&mut self, cx: &mut Context<Self>) {
        let old = std::mem::replace(
            &mut self.runtime,
            crate::teacher::runtime::spawn_live(crate::teacher::runtime::RuntimeConfig::default()),
        );
        old.shutdown();
        self.busy = false;
        self.status = AgentStatus::Idle;
        self.active_tool = None;
        self.thinking_phase = 0;
        self.reset_telemetry();
        self.pending_scroll_target = None;
        self.exercise_bounds.borrow_mut().clear();
        self.backend_label = "Connecting…".into();
        self.chat_scroll.scroll_to_bottom();
        cx.notify();
    }

    // ---- Simulation / test hooks ----

    pub fn sim_send_message(&mut self, text: &str, cx: &mut Context<Self>) {
        self.send_message_text(text, cx);
    }

    pub fn sim_apply_agent_event(&mut self, event: AgentEvent, cx: &mut Context<Self>) {
        self.apply_event(event, cx);
        cx.notify();
    }

    pub fn sim_preview_activity(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.status = AgentStatus::Thinking;
        self.active_tool = Some("update_components".into());
        self.thinking_phase = 17;
        self.work_elapsed_base = Duration::from_millis(6800);
        self.work_started_at = Some(Instant::now());
        self.token_usage = TokenUsage {
            input_tokens: Some(4760),
            output_tokens: Some(612),
            total_tokens: Some(5372),
            cached_input_tokens: Some(2048),
            reasoning_tokens: None,
            requests: 2,
        };
        self.tool_activity = vec![
            ToolActivity {
                call_id: "preview-create".into(),
                name: "create_surface".into(),
                label: "Creating the lesson surface".into(),
                detail: "surface lesson-maj7-dom7".into(),
                status: ToolStatus::Done,
                duration_ms: Some(12),
                error: None,
            },
            ToolActivity {
                call_id: "preview-theory".into(),
                name: "query_theory".into(),
                label: "Checking music theory".into(),
                detail: "chord · C maj7".into(),
                status: ToolStatus::Done,
                duration_ms: Some(24),
                error: None,
            },
            ToolActivity {
                call_id: "preview-components".into(),
                name: "update_components".into(),
                label: "Building lesson components".into(),
                detail: "16 components on lesson-maj7-dom7".into(),
                status: ToolStatus::Running,
                duration_ms: None,
                error: None,
            },
        ];
        self.chat_scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn sim_clear_activity_preview(&mut self, cx: &mut Context<Self>) {
        self.reset_telemetry();
        self.busy = false;
        self.status = AgentStatus::Idle;
        self.active_tool = None;
        self.thinking_phase = 0;
        cx.notify();
    }

    pub fn token_usage(&self) -> TokenUsage {
        self.token_usage
    }

    pub fn tool_activity_count(&self) -> usize {
        self.tool_activity.len()
    }

    pub fn turn_elapsed_ms(&self) -> u64 {
        self.work_elapsed().as_millis() as u64
    }

    pub fn sim_lesson_scroll_y(&self) -> f32 {
        -self.lesson_scroll.offset().y.as_f32()
    }

    pub fn sim_activate_exercise(&mut self, id: &str, cx: &mut Context<Self>) {
        self.activate_exercise(id, cx);
    }

    pub fn sim_skip_exercise(&mut self, id: &str, cx: &mut Context<Self>) {
        self.skip_exercise(id, cx);
    }

    pub fn sim_apply_surface_message(&mut self, message: ServerMessage, cx: &mut Context<Self>) {
        if let Err(err) = self.surfaces.apply(&message) {
            self.transcript.push(ChatDisplay {
                role: TranscriptRole::System,
                text: format!("Rejected surface message: {err}"),
                streaming: false,
            });
        } else {
            self.sync_exercises_from_surfaces();
        }
        cx.notify();
    }

    pub fn sim_scroll_lesson_bottom(&mut self, cx: &mut Context<Self>) {
        self.lesson_scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn sim_scroll_lesson_top(&mut self, cx: &mut Context<Self>) {
        self.lesson_scroll
            .set_offset(gpui_kit::point(px(0.0), px(0.0)));
        cx.notify();
    }

    pub fn sim_scroll_lesson_y(&mut self, y: f32, cx: &mut Context<Self>) {
        self.lesson_scroll
            .set_offset(gpui_kit::point(px(0.0), px(-y)));
        cx.notify();
    }

    /// Open the credential panel for screenshots without touching the real
    /// macOS Keychain from the simulator.
    pub fn sim_show_credentials_panel(&mut self, cx: &mut Context<Self>) {
        self.show_credentials = true;
        self.credential_source = CredentialSource::None.label().to_string();
        self.credential_has_stored = false;
        self.credential_error = None;
        self.credential_notice = None;
        self.model_source = ModelSource::Default.label().to_string();
        self.model_input = self.current_model.clone();
        self.model_error = None;
        cx.notify();
    }

    pub fn current_model(&self) -> &str {
        &self.current_model
    }

    pub fn saved_lesson_ids(&self) -> Vec<String> {
        self.saved_lessons
            .iter()
            .map(|lesson| lesson.id.clone())
            .collect()
    }

    pub fn saved_lesson_titles(&self) -> Vec<String> {
        self.saved_lessons
            .iter()
            .map(|lesson| lesson.title.clone())
            .collect()
    }

    pub fn sim_reset_session(&mut self, cx: &mut Context<Self>) {
        self.confirm_reset_session = true;
        self.reset_session(cx);
    }

    pub fn sim_resume_lesson(&mut self, lesson_id: &str, cx: &mut Context<Self>) {
        self.resume_lesson(lesson_id, cx);
    }

    pub fn thinking_phase(&self) -> u64 {
        self.thinking_phase
    }

    pub fn credentials_panel_open(&self) -> bool {
        self.show_credentials
    }

    pub fn surfaces(&self) -> &SurfaceStore {
        &self.surfaces
    }

    pub fn transcript_len(&self) -> usize {
        self.transcript.len()
    }

    pub fn last_assistant_text(&self) -> Option<&str> {
        self.transcript
            .iter()
            .rev()
            .find(|m| m.role == TranscriptRole::Assistant)
            .map(|m| m.text.as_str())
    }

    pub fn last_system_text(&self) -> Option<&str> {
        self.transcript
            .iter()
            .rev()
            .find(|m| m.role == TranscriptRole::System)
            .map(|m| m.text.as_str())
    }

    pub fn status(&self) -> AgentStatus {
        self.status
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn backend_label(&self) -> &str {
        &self.backend_label
    }

    pub fn active_exercise_id(&self) -> Option<&str> {
        self.active_exercise.as_deref()
    }

    pub fn exercise_feedback(&self, id: &str) -> Option<&str> {
        self.exercises.get(id).map(|e| e.exercise.feedback())
    }

    pub fn exercise_status(&self, id: &str) -> Option<ExerciseStatus> {
        self.exercises.get(id).map(|e| e.exercise.status())
    }

    pub fn exercise_result(&self, id: &str) -> Option<ExerciseResult> {
        self.exercises.get(id).map(|e| e.exercise.result())
    }

    pub fn exercise_hints(&self, id: &str) -> Option<bool> {
        self.exercises.get(id).map(|e| e.exercise.show_hints())
    }

    pub fn exercise_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.exercises.keys().cloned().collect();
        ids.sort();
        ids
    }

    pub fn has_input_focus(&self, window: &Window) -> bool {
        self.input_focus.is_focused(window)
    }

    pub fn focus_piano(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.surface_input_focus = None;
        self.credential_focus = false;
        self.model_focus = false;
        window.focus(&self.lesson_focus, cx);
        cx.notify();
    }

    // ---- Rendering ----

    fn render_lesson(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let lesson_focus = self.lesson_focus.clone();
        let lesson_focused = self.lesson_focus.is_focused(window);
        let thinking_pulse = (self.thinking_phase / 16) % 2 == 0;
        let status_label = match self.status {
            AgentStatus::Idle => (
                "Ready",
                theme::SUCCESS,
                theme::SURFACE_RAISED,
                theme::BORDER,
                theme::TEXT_SECONDARY,
            ),
            AgentStatus::Thinking => (
                "Thinking…",
                if thinking_pulse {
                    theme::ACCENT_BRIGHT
                } else {
                    theme::ACCENT
                },
                theme::ACCENT_DIM,
                theme::ACCENT,
                theme::ACCENT_BRIGHT,
            ),
            AgentStatus::WaitingForStudent => (
                "Waiting for you",
                theme::WARNING,
                theme::SURFACE_RAISED,
                theme::WARNING,
                theme::WARNING,
            ),
            AgentStatus::Error => (
                "Offline",
                theme::DANGER,
                theme::DANGER_DIM,
                0x5a2a2c,
                theme::DANGER,
            ),
        };
        let status_text = if self.status == AgentStatus::Thinking && self.busy {
            format!("Thinking… {}", format_elapsed(self.work_elapsed()))
        } else {
            status_label.0.to_string()
        };
        let header_model = format!("Model: {}", self.current_model);
        let gear_entity = entity.clone();
        let connected = self.backend_label.starts_with("OpenCode");
        let attention = !connected || self.show_credentials;
        let gear_button = div()
            .id("teacher-toggle-credentials")
            .debug_selector(|| "teacher-toggle-credentials".into())
            .w(px(34.0))
            .h(px(34.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_lg()
            .bg(rgb(if attention {
                theme::ACCENT_SOFT
            } else {
                theme::SURFACE_RAISED
            }))
            .border_1()
            .border_color(rgb(if attention {
                theme::ACCENT
            } else {
                theme::BORDER
            }))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
            .active(|s| s.opacity(0.85))
            .text_size(px(16.0))
            .text_color(rgb(if attention {
                theme::ACCENT_BRIGHT
            } else {
                theme::TEXT_SECONDARY
            }))
            .on_click(move |_, _, cx| {
                gear_entity.update(cx, |this, cx| this.toggle_credentials_panel(cx));
            })
            .child("⚙");
        let stop_entity = entity.clone();
        let stop_button: AnyElement = if self.busy {
            ws_button(
                "teacher-cancel".to_string(),
                "Stop",
                false,
                true,
                move |_, _, cx| {
                    stop_entity.update(cx, |this, cx| {
                        this.runtime.cancel();
                        this.busy = false;
                        this.status = AgentStatus::Idle;
                        cx.notify();
                    });
                },
            )
            .into_any_element()
        } else {
            div().into_any_element()
        };

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_4()
            .px(px(24.0))
            .pt(px(14.0))
            .pb(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_size(px(24.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("AI Teacher"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(
                                "Personalised, interactive music theory lessons built around you",
                            ),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_1()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(rgb(status_label.2))
                                    .border_1()
                                    .border_color(rgb(status_label.3))
                                    .child(
                                        div()
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(status_label.1)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(if self.status == AgentStatus::Thinking {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(rgb(status_label.4))
                                            .child(status_text),
                                    ),
                            )
                            .child(
                                div()
                                    .max_w(px(200.0))
                                    .overflow_hidden()
                                    .text_size(px(10.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(header_model),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(gear_button)
                            .child(stop_button)
                            .child(
                                div()
                                    .id("teacher-use-keys")
                                    .debug_selector(|| "teacher-use-keys".into())
                                    .px_3()
                                    .py_2()
                                    .rounded_lg()
                                    .bg(rgb(if lesson_focused {
                                        theme::ACCENT_SOFT
                                    } else {
                                        theme::SURFACE_RAISED
                                    }))
                                    .border_1()
                                    .border_color(rgb(if lesson_focused {
                                        theme::ACCENT
                                    } else {
                                        theme::BORDER
                                    }))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                    .on_click(move |_, window, cx| {
                                        entity.update(cx, |this, cx| this.focus_piano(window, cx));
                                    })
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if lesson_focused {
                                        theme::ACCENT_BRIGHT
                                    } else {
                                        theme::TEXT_SECONDARY
                                    }))
                                    .child("⌨ Play on keys"),
                            ),
                    ),
            );

        let body = if let Some(surface) = self.surfaces.active().cloned() {
            let root_id = if surface.root_id.is_empty() {
                "root"
            } else {
                surface.root_id.as_str()
            };
            if surface.components.is_empty() || surface.component(root_id).is_none() {
                // createSurface arrives before updateComponents in a live tool
                // stream; show a calm building state instead of an error.
                self.render_pending_surface()
            } else {
                let surface_id = surface.id.clone();
                let mut children: Vec<AnyElement> =
                    vec![self.render_surface(&surface, &surface_id, cx)];
                if let Some(active) = self.active_exercise.clone() {
                    let rendered = self.exercise_is_rendered_in(&surface, &active);
                    if !rendered {
                        let rendered = self.render_exercise_by_id(&active, None, None, cx);
                        children.push(
                            div()
                                .mt(px(12.0))
                                .child(self.track_exercise_bounds(active.clone(), rendered))
                                .into_any_element(),
                        );
                    }
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .children(children)
                    .into_any_element()
            }
        } else {
            let _ = &lesson_focus;
            self.render_empty_state(cx)
        };

        div()
            .track_focus(&self.lesson_focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .min_h_0()
            .bg(rgb(theme::BG))
            .child(header)
            .child(
                div()
                    .id("teacher-lesson-scroll")
                    .debug_selector(|| "teacher-lesson-scroll".into())
                    .track_scroll(&self.lesson_scroll)
                    .vertical_scrollbar(&self.lesson_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(24.0))
                    .pt(px(6.0))
                    .pb(px(24.0))
                    .child(body),
            )
            .into_any_element()
    }

    fn render_pending_surface(&self) -> AnyElement {
        let phase = self.thinking_phase;
        let dots = (0..3usize).map(|i| {
            let wave = ((phase / 5) as usize + i) % 6;
            let color = match wave {
                0 => theme::ACCENT_BRIGHT,
                1 => 0x9db2f5,
                _ => 0x3c4a68,
            };
            div().w(px(8.0)).h(px(8.0)).rounded_full().bg(rgb(color))
        });
        div()
            .id("teacher-pending-surface")
            .debug_selector(|| "teacher-pending-surface".into())
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(crate::exercise::section_label("SETTING UP YOUR LESSON"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .children(dots),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("Building the lesson surface…"),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(
                    "The teacher is composing the native components and examples for your lesson.",
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .w_full()
                            .h(px(18.0))
                            .rounded_md()
                            .bg(rgb(theme::SURFACE_RAISED)),
                    )
                    .child(
                        div()
                            .w(relative(0.72))
                            .h(px(12.0))
                            .rounded_md()
                            .bg(rgb(theme::SURFACE_RAISED)),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(112.0))
                            .rounded_lg()
                            .bg(rgb(theme::SURFACE_RAISED))
                            .border_1()
                            .border_color(rgb(theme::BORDER)),
                    ),
            )
            .into_any_element()
    }

    fn render_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let prompts = SUGGESTED_PROMPTS.iter().enumerate().map(|(i, prompt)| {
            let entity = entity.clone();
            let prompt = *prompt;
            div()
                .id(("teacher-prompt", i))
                .debug_selector(move || format!("teacher-prompt-{i}"))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(theme::SURFACE_RAISED))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                .active(|s| s.opacity(0.9))
                .on_click(move |_, _, cx| {
                    entity.update(cx, |this, cx| this.send_message_text(prompt, cx));
                })
                .child(
                    div()
                        .text_color(rgb(theme::ACCENT_BRIGHT))
                        .text_size(px(13.0))
                        .child("✦"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_sm()
                        .text_color(rgb(theme::TEXT))
                        .child(prompt),
                )
        });
        let fixture_entity = cx.entity();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .pt(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p(px(20.0))
                    .rounded_xl()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT))
                            .child("A music teacher that builds the lesson with you"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("Ask a question, or pick a starting point. The teacher explains concepts conversationally, constructs native interactive exercises and listens to your playing to adapt the next step."),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!(
                                "Backend: {}. Theory, MIDI validation, scoring and audio stay local and deterministic.",
                                self.backend_label
                            )),
                    ),
            )
            .child(crate::exercise::section_label("TRY ASKING"))
            .child(div().flex().flex_col().gap_2().children(prompts))
            .when(!self.saved_lessons.is_empty(), |this| {
                let rows: Vec<AnyElement> = self
                    .saved_lessons
                    .iter()
                    .take(4)
                    .map(|lesson| {
                        let entity = entity.clone();
                        let lesson_id = lesson.id.clone();
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .p_3()
                            .rounded_lg()
                            .bg(rgb(theme::SURFACE_RAISED))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme::TEXT))
                                            .child(theory::pretty_accidentals(&lesson.title)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(rgb(theme::TEXT_MUTED))
                                            .child(format!(
                                                "{} · {} prompt{}",
                                                history::relative_time(lesson.updated_at_ms),
                                                lesson.exchanges,
                                                if lesson.exchanges == 1 { "" } else { "s" }
                                            )),
                                    ),
                            )
                            .child(ws_button(
                                format!("teacher-empty-resume-{}", lesson.id),
                                "Resume",
                                false,
                                false,
                                move |_, _, cx| {
                                    let lesson_id = lesson_id.clone();
                                    entity.update(cx, |this, cx| {
                                        this.resume_lesson(&lesson_id, cx)
                                    });
                                },
                            ))
                            .into_any_element()
                    })
                    .collect();
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(crate::exercise::section_label("RESUME A RECENT LESSON"))
                        .children(rows),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .pt_2()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Connect OpenCode Go for live lessons, or explore the bundled sample:"),
                    )
                    .child({
                        let entity = entity.clone();
                        div()
                            .id("teacher-open-credentials")
                            .debug_selector(|| "teacher-open-credentials".into())
                            .w(px(34.0))
                            .h(px(34.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_lg()
                            .bg(rgb(theme::ACCENT_SOFT))
                            .border_1()
                            .border_color(rgb(theme::ACCENT))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(0x33426f)))
                            .active(|s| s.opacity(0.88))
                            .text_size(px(16.0))
                            .text_color(rgb(theme::ACCENT_BRIGHT))
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| this.toggle_credentials_panel(cx));
                            })
                            .child("⚙")
                    })
                    .child(ws_button(
                        "teacher-load-fixture".to_string(),
                        "Open sample lesson",
                        false,
                        false,
                        move |_, _, cx| {
                            fixture_entity.update(cx, |this, cx| this.load_fixture(cx));
                        },
                    )),
            )
            .into_any_element()
    }

    fn render_credentials_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let focus = self.input_focus.clone();
        let field_focused = self.credential_focus;
        let masked = if self.credential_key_input.is_empty() {
            String::new()
        } else {
            let bullets = self.credential_key_input.chars().count().min(48);
            format!(
                "{}{}",
                "•".repeat(bullets),
                if field_focused { "▍" } else { "" }
            )
        };
        let field_text = if masked.is_empty() {
            div()
                .text_sm()
                .text_color(rgb(theme::TEXT_FAINT))
                .child("Paste your OpenCode Go API key…")
        } else {
            div().text_sm().text_color(rgb(theme::TEXT)).child(masked)
        };
        let input_entity = entity.clone();
        let save_entity = entity.clone();
        let remove_entity = entity.clone();
        let close_entity = entity.clone();
        let has_stored = self.credential_has_stored;
        let source_color = if has_stored {
            theme::SUCCESS_BRIGHT
        } else if self.credential_source.contains("environment") {
            theme::ACCENT_BRIGHT
        } else {
            theme::TEXT_MUTED
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(crate::exercise::section_label("TEACHER SETTINGS"))
                .child(
                    div()
                        .id("teacher-credentials-close")
                        .debug_selector(|| "teacher-credentials-close".into())
                        .w(px(26.0))
                        .h(px(26.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .bg(rgb(theme::SURFACE_RAISED))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                        .active(|s| s.opacity(0.85))
                        .text_size(px(14.0))
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .on_click(move |_, _, cx| {
                            close_entity.update(cx, |this, cx| this.toggle_credentials_panel(cx));
                        })
                        .child("×"),
                )
                .into_any_element(),
        );
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(crate::exercise::section_label("OPENCODE GO API KEY"))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child("Enable live lessons. The key is stored as a generic password in your macOS login Keychain (service com.theorybox.teacher) and is never written to the lesson profile or logs."),
                )
                .into_any_element(),
        );
        rows.push(
            div()
                .text_size(px(11.0))
                .text_color(rgb(source_color))
                .child(format!("Credential source: {}", self.credential_source))
                .into_any_element(),
        );
        rows.push(
            div()
                .id("teacher-api-key-input")
                .debug_selector(|| "teacher-api-key-input".into())
                .track_focus(&self.input_focus)
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(if field_focused {
                    theme::ACCENT
                } else {
                    theme::BORDER
                }))
                .cursor_text()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    let focus = focus.clone();
                    window.focus(&focus, cx);
                    input_entity.update(cx, |this, cx| {
                        this.surface_input_focus = None;
                        this.credential_focus = true;
                        this.model_focus = false;
                        this.credential_error = None;
                        cx.notify();
                    });
                })
                .child(field_text)
                .into_any_element(),
        );
        let save_click = {
            let entity = save_entity.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                entity.update(cx, |this, cx| this.save_credential_key(cx));
            }
        };
        let mut actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(ws_button(
                "teacher-save-key".to_string(),
                "Save key",
                true,
                false,
                save_click,
            ));
        if has_stored {
            actions = actions.child(ws_button(
                "teacher-remove-key".to_string(),
                "Remove saved key",
                false,
                true,
                move |_, _, cx| {
                    remove_entity.update(cx, |this, cx| this.remove_credential_key(cx));
                },
            ));
        }
        rows.push(actions.into_any_element());
        if let Some(notice) = &self.credential_notice {
            rows.push(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::SUCCESS_BRIGHT))
                    .child(notice.clone())
                    .into_any_element(),
            );
        }
        if let Some(error) = &self.credential_error {
            rows.push(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::DANGER))
                    .child(error.clone())
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::TEXT_MUTED))
                .child("⌘V paste · Enter saves · Esc returns to the lesson. Saving reconnects the teacher without restarting the app.")
                .into_any_element(),
        );
        // ---- Model picker ----
        rows.push(
            div()
                .w_full()
                .h(px(1.0))
                .bg(rgb(theme::BORDER))
                .my_1()
                .into_any_element(),
        );
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(crate::exercise::section_label("OPENCODE GO MODEL"))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::ACCENT_BRIGHT))
                        .child(format!(
                            "Currently using {} ({})",
                            self.current_model, self.model_source
                        )),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Pick a preset or type any OpenCode Go model id. Saved in teacher_settings.json; THEORYBOX_TEACHER_MODEL is the fallback when no in-app model is set."),
                )
                .into_any_element(),
        );
        let model_entity = entity.clone();
        let model_focus_handle = self.input_focus.clone();
        let model_text = if self.model_input.is_empty() {
            div()
                .text_sm()
                .text_color(rgb(theme::TEXT_FAINT))
                .child(settings::DEFAULT_MODEL)
        } else {
            div().text_sm().text_color(rgb(theme::TEXT)).child(format!(
                "{}{}",
                self.model_input,
                if self.model_focus { "▍" } else { "" }
            ))
        };
        rows.push(
            div()
                .id("teacher-model-input")
                .debug_selector(|| "teacher-model-input".into())
                .track_focus(&self.input_focus)
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(theme::SURFACE))
                .border_1()
                .border_color(rgb(if self.model_focus {
                    theme::ACCENT
                } else {
                    theme::BORDER
                }))
                .cursor_text()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    let focus = model_focus_handle.clone();
                    window.focus(&focus, cx);
                    model_entity.update(cx, |this, cx| {
                        this.surface_input_focus = None;
                        this.credential_focus = false;
                        this.model_focus = true;
                        this.model_error = None;
                        cx.notify();
                    });
                })
                .child(model_text)
                .into_any_element(),
        );
        let presets: Vec<AnyElement> = settings::MODEL_PRESETS
            .iter()
            .map(|(id, label)| {
                let selected = self.current_model == *id;
                let entity = entity.clone();
                let model_id = id.to_string();
                div()
                    .id(format!("teacher-model-preset-{id}"))
                    .debug_selector({
                        let id = id.to_string();
                        move || format!("teacher-model-preset-{id}")
                    })
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if selected {
                        theme::ACCENT_SOFT
                    } else {
                        theme::SURFACE_RAISED
                    }))
                    .border_1()
                    .border_color(rgb(if selected {
                        theme::ACCENT
                    } else {
                        theme::BORDER
                    }))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                    .active(|s| s.opacity(0.85))
                    .text_size(px(10.0))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if selected {
                        theme::ACCENT_BRIGHT
                    } else {
                        theme::TEXT_SECONDARY
                    }))
                    .on_click(move |_, _, cx| {
                        let model = model_id.clone();
                        entity.update(cx, |this, cx| this.apply_model_preset(&model, cx));
                    })
                    .child(label.to_string())
                    .into_any_element()
            })
            .collect();
        rows.push(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .children(presets)
                .into_any_element(),
        );
        let save_model_entity = entity.clone();
        rows.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ws_button(
                    "teacher-save-model".to_string(),
                    "Save model",
                    false,
                    false,
                    move |_, _, cx| {
                        save_model_entity.update(cx, |this, cx| this.save_model_selection(cx));
                    },
                ))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Enter saves · presets apply immediately"),
                )
                .into_any_element(),
        );
        if let Some(error) = &self.model_error {
            rows.push(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::DANGER))
                    .child(error.clone())
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::TEXT_MUTED))
                .child(format!(
                    "Fast grading feedback uses {} via OpenCode Go System One (set THEORYBOX_TEACHER_DECISION_MODEL=off to disable).",
                    crate::teacher::decision::configured_decision_model()
                        .unwrap_or_else(|| "disabled".into())
                ))
                .into_any_element(),
        );
        // ---- Lesson history ----
        rows.push(
            div()
                .w_full()
                .h(px(1.0))
                .bg(rgb(theme::BORDER))
                .my_1()
                .into_any_element(),
        );
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(crate::exercise::section_label("LESSON HISTORY"))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(
                            "Resetting a lesson archives it here so you can pick it back up later.",
                        ),
                )
                .into_any_element(),
        );
        if self.saved_lessons.is_empty() {
            rows.push(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("No archived lessons yet.")
                    .into_any_element(),
            );
        } else {
            for lesson in self.saved_lessons.iter().take(5) {
                let entity = entity.clone();
                let lesson_id = lesson.id.clone();
                rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded_lg()
                        .bg(rgb(theme::SURFACE_RAISED))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::TEXT))
                                .child(theory::pretty_accidentals(&lesson.title)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child(format!(
                                            "{} · {} prompt{} · {} surface{}",
                                            history::relative_time(lesson.updated_at_ms),
                                            lesson.exchanges,
                                            if lesson.exchanges == 1 { "" } else { "s" },
                                            lesson.surfaces,
                                            if lesson.surfaces == 1 { "" } else { "s" }
                                        )),
                                )
                                .child(ws_button(
                                    format!("teacher-resume-{}", lesson.id),
                                    "Resume",
                                    false,
                                    false,
                                    move |_, _, cx| {
                                        let lesson_id = lesson_id.clone();
                                        entity.update(cx, |this, cx| {
                                            this.resume_lesson(&lesson_id, cx)
                                        });
                                    },
                                )),
                        )
                        .into_any_element(),
                );
            }
        }
        // ---- Session actions ----
        rows.push(
            div()
                .w_full()
                .h(px(1.0))
                .bg(rgb(theme::BORDER))
                .my_1()
                .into_any_element(),
        );
        rows.push(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(crate::exercise::section_label("SESSION"))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Resetting lesson & chat archives the current lesson first and keeps your progress history. Clearing progress cannot be undone."),
                )
                .into_any_element(),
        );
        let reset_entity = entity.clone();
        let progress_entity = entity.clone();
        rows.push(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(ws_button(
                    "teacher-reset-session".to_string(),
                    if self.confirm_reset_session {
                        "Confirm reset lesson & chat"
                    } else {
                        "Reset lesson & chat"
                    },
                    false,
                    true,
                    move |_, _, cx| {
                        reset_entity.update(cx, |this, cx| this.reset_session(cx));
                    },
                ))
                .child(ws_button(
                    "teacher-clear-progress".to_string(),
                    if self.confirm_clear_progress {
                        "Confirm clear progress"
                    } else {
                        "Clear progress history"
                    },
                    false,
                    true,
                    move |_, _, cx| {
                        progress_entity.update(cx, |this, cx| this.clear_progress(cx));
                    },
                ))
                .into_any_element(),
        );
        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .px_4()
            .py_3()
            .bg(rgb(theme::SURFACE))
            .child(
                div()
                    .id("teacher-settings-scroll")
                    .debug_selector(|| "teacher-settings-scroll".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(rows),
            )
            .into_any_element()
    }

    fn exercise_is_rendered_in(&self, surface: &Surface, active_id: &str) -> bool {
        surface.components.iter().any(|component| {
            if spec_from_component(component).is_none() {
                return false;
            }
            if component.exercise_ref().as_deref() == Some(active_id) {
                return true;
            }
            self.exercises
                .get(active_id)
                .and_then(|entry| entry.component_id.as_deref())
                == Some(component.id.as_str())
        })
    }

    fn render_chat_dock(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let input_has_focus = self.input_focus.is_focused(window)
            && self.surface_input_focus.is_none()
            && !self.credential_focus
            && !self.model_focus;

        let retained: Vec<&ChatDisplay> = self
            .transcript
            .iter()
            .rev()
            .take(80)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let base_index = self.transcript.len().saturating_sub(retained.len());
        let mut messages: Vec<AnyElement> = retained
            .into_iter()
            .enumerate()
            .map(|(offset, message)| render_chat_message(base_index + offset, message))
            .collect();
        if self.status == AgentStatus::Thinking {
            let writing = self
                .transcript
                .last()
                .map(|message| message.role == TranscriptRole::Assistant && message.streaming)
                .unwrap_or(false);
            messages.push(render_thinking_bubble(
                self.thinking_phase,
                self.active_tool.as_deref(),
                writing,
                self.work_elapsed(),
                self.token_usage,
                &self.tool_activity,
            ));
        }

        let status_line: Option<AnyElement> = if self.status == AgentStatus::WaitingForStudent {
            let metrics = waiting_metrics(
                self.token_usage,
                self.tool_activity.len(),
                self.work_elapsed(),
            );
            Some(
                div()
                    .id("teacher-waiting-status")
                    .debug_selector(|| "teacher-waiting-status".into())
                    .mx_4()
                    .mb_2()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(theme::SURFACE_RAISED))
                    .border_1()
                    .border_color(rgb(theme::WARNING))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::WARNING))
                            .child(
                                "Waiting for your answer — play on the keyboard, on-screen piano or MIDI.",
                            ),
                    )
                    .when(!metrics.is_empty(), |this| {
                        this.child(
                            div()
                                .flex_none()
                                .text_size(px(10.0))
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(metrics),
                        )
                    })
                    .into_any_element(),
            )
        } else {
            None
        };

        let input_entity = entity.clone();
        let focus_for_click = self.input_focus.clone();
        let send_entity = entity.clone();

        div()
            .flex_none()
            .h(px(300.0))
            .flex()
            .flex_col()
            .bg(rgb(theme::SIDEBAR_BG))
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .pt_2()
                    .pb_1()
                    .child(crate::exercise::section_label("CONVERSATION"))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Teacher explanations stream here · lessons render above"),
                    ),
            )
            .child(
                div()
                    .id("teacher-chat-scroll")
                    .debug_selector(|| "teacher-chat-scroll".into())
                    .track_scroll(&self.chat_scroll)
                    .vertical_scrollbar(&self.chat_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(messages.is_empty(), |this| {
                        this.child(
                            div()
                                .p_3()
                                .rounded_lg()
                                .bg(rgb(theme::SURFACE))
                                .border_1()
                                .border_color(rgb(theme::BORDER))
                                .text_sm()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child("Ask anything about music theory. The teacher can show diagrams, play examples and build exercises you play on your keyboard."),
                        )
                    })
                    .children(messages),
            )
            .when_some(status_line, |this, line| this.child(line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap_2()
                    .px_4()
                    .pt_2()
                    .pb_2()
                    .border_t_1()
                    .border_color(rgb(theme::BORDER))
                    .child(
                        div()
                            .id("teacher-chat-input")
                            .debug_selector(|| "teacher-chat-input".into())
                            .track_focus(&self.input_focus)
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(38.0))
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(theme::SURFACE))
                            .border_1()
                            .border_color(rgb(if input_has_focus {
                                theme::ACCENT
                            } else {
                                theme::BORDER
                            }))
                            .cursor_text()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                let focus = focus_for_click.clone();
                                window.focus(&focus, cx);
                                input_entity.update(cx, |this, cx| {
                                    this.surface_input_focus = None;
                                    this.credential_focus = false;
                                    this.model_focus = false;
                                    cx.notify();
                                });
                            })
                            .child(if self.chat_input.is_empty() {
                                let placeholder = match self.status {
                                    AgentStatus::Thinking => {
                                        "Teacher is thinking — type to interrupt…"
                                    }
                                    AgentStatus::WaitingForStudent => "Waiting for your answer…",
                                    _ => "Ask your teacher…",
                                };
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT_FAINT))
                                    .child(placeholder)
                            } else {
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT))
                                    .child(format!(
                                        "{}{}",
                                        self.chat_input,
                                        if input_has_focus { "▍" } else { "" }
                                    ))
                            }),
                    )
                    .child(ws_button(
                        "teacher-send".to_string(),
                        "Send",
                        true,
                        false,
                        move |_, _, cx| {
                            send_entity.update(cx, |this, cx| this.send_chat(cx));
                        },
                    )),
            )
            .child(
                div()
                    .px_4()
                    .pb_2()
                    .text_size(px(10.0))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Enter to send · Esc returns computer keys to the piano · Tab focuses chat"),
            )
            .into_any_element()
    }

    fn render_surface(
        &self,
        surface: &Surface,
        surface_id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let root_id = if surface.root_id.is_empty() {
            "root"
        } else {
            surface.root_id.as_str()
        };
        self.render_component(surface, surface_id, root_id, 0, cx)
    }

    fn render_component(
        &self,
        surface: &Surface,
        surface_id: &str,
        id: &str,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if depth > crate::teacher::protocol::MAX_DEPTH {
            return div().into_any_element();
        }
        let Some(component) = surface.component(id) else {
            return div()
                .p_3()
                .rounded_lg()
                .bg(rgb(theme::DANGER_DIM))
                .text_sm()
                .text_color(rgb(theme::DANGER))
                .child(format!("Missing component '{id}'"))
                .into_any_element();
        };
        let entity = cx.entity();
        use ComponentSpec::*;
        match &component.kind {
            Column { children, gap } => {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(gap.unwrap_or(3) as f32 * 4.0))
                    .children(children.iter().map(|child| {
                        self.render_component(surface, surface_id, child, depth + 1, cx)
                    }))
                    .into_any_element()
            }
            Row { children, gap } => div()
                .flex()
                .flex_row()
                .items_stretch()
                .gap(px(gap.unwrap_or(3) as f32 * 4.0))
                .children(children.iter().map(|child| {
                    div().flex_1().min_w(px(0.0)).child(self.render_component(
                        surface,
                        surface_id,
                        child,
                        depth + 1,
                        cx,
                    ))
                }))
                .into_any_element(),
            Card { title, children } => {
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .when_some(
                        title.as_ref().map(|t| resolve_pretty(surface, t)),
                        |this, title| this.child(crate::exercise::section_label(title)),
                    )
                    .children(children.iter().map(|child| {
                        self.render_component(surface, surface_id, child, depth + 1, cx)
                    }))
                    .into_any_element()
            }
            Divider => div()
                .w_full()
                .h(px(1.0))
                .bg(rgb(theme::BORDER))
                .my_1()
                .into_any_element(),
            Heading { text, level } => {
                let value = resolve_pretty(surface, text);
                let size = match level.unwrap_or(2) {
                    1 => 28.0,
                    2 => 22.0,
                    3 => 18.0,
                    _ => 15.0,
                };
                div()
                    .text_size(px(size))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT))
                    .child(value)
                    .into_any_element()
            }
            Text { text, muted } => {
                let value = resolve_pretty(surface, text);
                let color = if muted.unwrap_or(false) {
                    theme::TEXT_MUTED
                } else {
                    theme::TEXT_SECONDARY
                };
                markdown_view(
                    format!("teacher-text-{surface_id}-{id}"),
                    &value,
                    color,
                    14.0,
                )
            }
            Callout { tone, title, text } => {
                let (bg, border, text_color, icon) =
                    tone_palette(tone.as_deref().unwrap_or("info"));
                let value = resolve_pretty(surface, text);
                let title = title.as_ref().map(|t| resolve_pretty(surface, t));
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(bg))
                    .border_1()
                    .border_color(rgb(border))
                    .child(
                        div()
                            .w(px(26.0))
                            .h(px(26.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(border))
                            .text_size(px(13.0))
                            .text_color(rgb(theme::TEXT))
                            .child(icon),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .min_w(px(0.0))
                            .when_some(title, |this, title| {
                                this.child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT))
                                        .child(title),
                                )
                            })
                            .child(markdown_view(
                                format!("teacher-callout-{surface_id}-{id}"),
                                &value,
                                text_color,
                                13.0,
                            )),
                    )
                    .into_any_element()
            }
            Feedback {
                title,
                message,
                tone,
            } => {
                let (bg, border, text_color, icon) =
                    tone_palette(tone.as_deref().unwrap_or("info"));
                let title = title.as_ref().map(|t| resolve_pretty(surface, t));
                let message = resolve_pretty(surface, message);
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(bg))
                    .border_1()
                    .border_color(rgb(border))
                    .child(
                        div()
                            .w(px(32.0))
                            .h(px(32.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(border))
                            .text_color(rgb(theme::TEXT))
                            .child(icon),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .min_w(px(0.0))
                            .when_some(title, |this, title| {
                                this.child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT))
                                        .child(title),
                                )
                            })
                            .child(markdown_view(
                                format!("teacher-feedback-{surface_id}-{id}"),
                                &message,
                                text_color,
                                13.0,
                            )),
                    )
                    .into_any_element()
            }
            Button {
                label,
                action,
                primary,
                disabled,
            } => {
                let label = resolve_pretty(surface, label);
                let is_primary = primary.unwrap_or(false);
                let disabled = disabled
                    .as_ref()
                    .and_then(|d| surface.resolve_bool(d))
                    .unwrap_or(false);
                let action = action.clone();
                let entity = entity.clone();
                let surface_id = surface_id.to_string();
                let component_id = component.id.clone();
                ws_button(
                    format!("teacher-button-{}", component.id),
                    label,
                    is_primary,
                    false,
                    move |_, _, cx| {
                        if disabled {
                            return;
                        }
                        if let Some(action) = action.clone() {
                            let component_id = component_id.clone();
                            let surface_id = surface_id.clone();
                            entity.update(cx, |this, cx| {
                                this.dispatch_action(
                                    &surface_id,
                                    &component_id,
                                    &action,
                                    serde_json::json!({}),
                                    cx,
                                );
                            });
                        }
                    },
                )
                .into_any_element()
            }
            Choice {
                label,
                options,
                selected,
                bind,
                action,
            } => {
                let selected_value = selected
                    .as_ref()
                    .map(|s| surface.resolve_string(s))
                    .unwrap_or_default();
                let label = label.as_ref().map(|l| resolve_pretty(surface, l));
                let entity = entity.clone();
                let surface_id = surface_id.to_string();
                let component_id = component.id.clone();
                let bind = bind.clone();
                let action = action.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .when_some(label, |this, label| {
                        this.child(crate::exercise::section_label(label))
                    })
                    .child(div().flex().flex_row().flex_wrap().gap_2().children(
                        options.iter().enumerate().map(|(index, option)| {
                            let pretty_option = theory::pretty_accidentals(option);
                            let chosen = *option == selected_value;
                            let entity = entity.clone();
                            let surface_id = surface_id.clone();
                            let component_id = component_id.clone();
                            let bind = bind.clone();
                            let action = action.clone();
                            let option_value = option.clone();
                            div()
                                .id(format!("teacher-choice-{}-{index}", component.id))
                                .debug_selector({
                                    let id = component.id.clone();
                                    move || format!("teacher-choice-{}-{index}", id)
                                })
                                .px_3()
                                .py_1()
                                .rounded_lg()
                                .bg(rgb(if chosen {
                                    theme::ACCENT_SOFT
                                } else {
                                    theme::SURFACE_RAISED
                                }))
                                .border_1()
                                .border_color(rgb(if chosen {
                                    theme::ACCENT
                                } else {
                                    theme::BORDER
                                }))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                .text_size(px(13.0))
                                .font_weight(if chosen {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(rgb(if chosen {
                                    theme::ACCENT_BRIGHT
                                } else {
                                    theme::TEXT_SECONDARY
                                }))
                                .on_click(move |_, _, cx| {
                                    let value = option_value.clone();
                                    let surface_id = surface_id.clone();
                                    let component_id = component_id.clone();
                                    let bind = bind.clone();
                                    let action = action.clone();
                                    entity.update(cx, |this, cx| {
                                        this.select_choice(
                                            &surface_id,
                                            &component_id,
                                            value.clone(),
                                            bind.clone(),
                                            action.clone(),
                                            cx,
                                        );
                                    });
                                })
                                .child(pretty_option)
                        }),
                    ))
                    .into_any_element()
            }
            TextInput {
                label,
                placeholder,
                value,
                bind,
                action,
            } => {
                let current = self
                    .surface_text_inputs
                    .get(&component.id)
                    .cloned()
                    .or_else(|| value.as_ref().map(|v| resolve_pretty(surface, v)))
                    .unwrap_or_default();
                let label = label.as_ref().map(|l| resolve_pretty(surface, l));
                let placeholder = placeholder
                    .as_ref()
                    .map(|p| resolve_pretty(surface, p))
                    .unwrap_or_else(|| "Type…".into());
                let focused = self
                    .surface_input_focus
                    .as_ref()
                    .map(|f| f.component_id == component.id)
                    .unwrap_or(false);
                let entity = entity.clone();
                let focus = self.input_focus.clone();
                let surface_id = surface_id.to_string();
                let component_id = component.id.clone();
                let bind = bind.clone();
                let action = action.clone();
                let initial = current.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when_some(label, |this, label| {
                        this.child(crate::exercise::section_label(label))
                    })
                    .child(
                        div()
                            .id(format!("teacher-input-{}", component.id))
                            .debug_selector({
                                let id = component.id.clone();
                                move || format!("teacher-input-{}", id)
                            })
                            .track_focus(&self.input_focus)
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(theme::SURFACE))
                            .border_1()
                            .border_color(rgb(if focused {
                                theme::ACCENT
                            } else {
                                theme::BORDER
                            }))
                            .cursor_text()
                            .on_mouse_down(MouseButton::Left, {
                                let focus = focus.clone();
                                move |_, window, cx| {
                                    window.focus(&focus, cx);
                                    let surface_id = surface_id.clone();
                                    let component_id = component_id.clone();
                                    let bind = bind.clone();
                                    let action = action.clone();
                                    let initial = initial.clone();
                                    entity.update(cx, |this, cx| {
                                        this.surface_text_inputs
                                            .entry(component_id.clone())
                                            .or_insert_with(|| initial.clone());
                                        this.surface_input_focus = Some(SurfaceInputFocus {
                                            surface_id,
                                            component_id,
                                            bind,
                                            action,
                                        });
                                        this.credential_focus = false;
                                        this.model_focus = false;
                                        cx.notify();
                                    });
                                }
                            })
                            .child(if current.is_empty() && !focused {
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT_FAINT))
                                    .child(placeholder)
                            } else {
                                div()
                                    .text_sm()
                                    .text_color(rgb(if current.is_empty() {
                                        theme::TEXT_FAINT
                                    } else {
                                        theme::TEXT
                                    }))
                                    .child(format!("{}{}", current, if focused { "▍" } else { "" }))
                            }),
                    )
                    .into_any_element()
            }
            Progress { label, value } => {
                let fraction = surface.resolve_number(value).unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                let label = label
                    .as_ref()
                    .map(|l| resolve_pretty(surface, l))
                    .unwrap_or_else(|| "Progress".into());
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(crate::exercise::section_label(label))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(format!("{}%", (fraction * 100.0).round() as u32)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(8.0))
                            .rounded_full()
                            .bg(rgb(theme::SURFACE_RAISED))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .overflow_hidden()
                            .child(div().w(relative(fraction)).h_full().bg(rgb(theme::ACCENT))),
                    )
                    .into_any_element()
            }
            Piano {
                highlighted_notes,
                label,
            } => {
                let highlighted: Vec<u8> =
                    music::highlighted_pcs(highlighted_notes).unwrap_or_default();
                let expected: BTreeSet<u8> = highlighted.into_iter().collect();
                let held_owned: Vec<u8> = self
                    .active_exercise
                    .as_ref()
                    .and_then(|id| self.exercises.get(id))
                    .map(|entry| entry.exercise.held().to_vec())
                    .unwrap_or_else(|| self.local_piano_held.clone());
                let label = label.as_ref().map(|l| resolve_pretty(surface, l));
                let spell = |pc: u8| -> String { Key::major(0).spell_pc(pc).to_string() };
                let state = PianoState {
                    held: &held_owned,
                    expected_pcs: &expected,
                    valid_pcs: &expected,
                    spell_pc: &spell,
                    mark_wrong: false,
                };
                div()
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
                            .child(crate::exercise::section_label("KEYBOARD"))
                            .when_some(label, |this, label| {
                                this.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child(label),
                                )
                            }),
                    )
                    .child(piano::render_piano(cx, state, Self::handle_piano_midi))
                    .into_any_element()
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
                let title_value = title.as_ref().map(|t| resolve_pretty(surface, t));
                let explicit_mode = mode.as_deref().unwrap_or("major");
                let (body, blocks, _fifths, context_label, default_title): (
                    AnyElement,
                    Vec<Vec<u8>>,
                    i8,
                    String,
                    &'static str,
                ) = if let Some(scale) = scale {
                    if let (Some(root_pc), Some(si)) = (
                        music::tonic_pc(&scale.root).or_else(|| music::note_pc(&scale.root)),
                        music::scale_index(&scale.scale),
                    ) {
                        let scale_obj = &theory::SCALES[si];
                        let names = theory::scale_note_names(root_pc, scale_obj);
                        let pitches = staff::voice_scale(&names);
                        let staff_notes: Vec<StaffScaleNote> = pitches
                            .iter()
                            .map(|pitch| StaffScaleNote {
                                name: pitch.name.clone(),
                                pitch: pitch.clone(),
                                state: NoteState::Current,
                            })
                            .collect();
                        let fifths = theory::scale_signature_fifths(root_pc, scale_obj);
                        let root_name = theory::scale_root_name(root_pc, scale_obj);
                        let context_label = format!(
                            "{} {} · {}",
                            theory::pretty_accidentals(&root_name),
                            scale_obj.name,
                            signature_summary(fifths)
                        );
                        let blocks: Vec<Vec<u8>> = pitches
                            .iter()
                            .filter_map(|pitch| {
                                music::note_midi(&format!("{}{}", pitch.name, pitch.octave))
                            })
                            .map(|midi| vec![midi])
                            .collect();
                        (
                            staff::render_note_staff_body(
                                &staff_notes,
                                fifths,
                                time_signature.as_deref(),
                                true,
                            ),
                            blocks,
                            fifths,
                            context_label,
                            "SCALE ON THE STAVE",
                        )
                    } else {
                        (
                            div().into_any_element(),
                            Vec::new(),
                            0,
                            String::new(),
                            "SCALE ON THE STAVE",
                        )
                    }
                } else if !chords.is_empty() {
                    let mut bars: Vec<StaffChord> = Vec::new();
                    let mut chord_pairs: Vec<(String, usize)> = Vec::new();
                    for spec in chords {
                        let Some(q) = music::quality_index(&spec.quality) else {
                            continue;
                        };
                        let Some((pcs, names, name)) = music::chord_info(&spec.root, q) else {
                            continue;
                        };
                        chord_pairs.push((spec.root.clone(), q));
                        let chord = Chord {
                            roman: spec.label.clone().unwrap_or_else(|| "Chord".into()),
                            name,
                            pcs,
                            note_names: names,
                        };
                        let pitches = staff::voice_chord(&chord);
                        bars.push(StaffChord {
                            roman: chord.roman,
                            name: chord.name,
                            note_names: chord.note_names,
                            pitches,
                            state: NoteState::Todo,
                        });
                    }
                    if bars.is_empty() {
                        (
                            div().into_any_element(),
                            Vec::new(),
                            0,
                            String::new(),
                            "CHORD PROGRESSION ON THE STAVE",
                        )
                    } else {
                        let fifths = if let Some(key) = key {
                            music::key_signature_fifths(key, explicit_mode)
                                .unwrap_or_else(|| music::infer_fifths_for_chords(&chord_pairs))
                        } else {
                            music::infer_fifths_for_chords(&chord_pairs)
                        };
                        let context_label =
                            staff_context_label(key.as_deref(), Some(explicit_mode), fifths);
                        let blocks: Vec<Vec<u8>> = bars
                            .iter()
                            .map(|bar| {
                                bar.pitches
                                    .iter()
                                    .filter_map(|pitch| {
                                        music::note_midi(&format!("{}{}", pitch.name, pitch.octave))
                                    })
                                    .collect()
                            })
                            .collect();
                        (
                            staff::render_progression_staff_body(
                                &bars,
                                fifths,
                                time_signature.as_deref(),
                            ),
                            blocks,
                            fifths,
                            context_label,
                            "CHORD PROGRESSION ON THE STAVE",
                        )
                    }
                } else {
                    let mut rendered: Vec<StaffScaleNote> = Vec::new();
                    for note in notes {
                        if let Some((name, octave)) = split_pitched_note(note) {
                            if let Some(pos) = staff::pitch_position(&name, octave) {
                                rendered.push(StaffScaleNote {
                                    name: name.clone(),
                                    pitch: staff::StaffPitch { name, octave, pos },
                                    state: NoteState::Current,
                                });
                            }
                        }
                    }
                    if rendered.is_empty() {
                        (
                            div().into_any_element(),
                            Vec::new(),
                            0,
                            String::new(),
                            "MELODY ON THE STAVE",
                        )
                    } else {
                        let blocks: Vec<Vec<u8>> = notes
                            .iter()
                            .filter_map(|note| music::note_midi(note))
                            .map(|midi| vec![midi])
                            .collect();
                        let fifths = if let Some(key) = key {
                            music::key_signature_fifths(key, explicit_mode)
                                .unwrap_or_else(|| music::infer_major_fifths_for_notes(notes))
                        } else {
                            music::infer_major_fifths_for_notes(notes)
                        };
                        let context_label =
                            staff_context_label(key.as_deref(), Some(explicit_mode), fifths);
                        (
                            staff::render_note_staff_body(
                                &rendered,
                                fifths,
                                time_signature.as_deref(),
                                rendered.len() <= 16,
                            ),
                            blocks,
                            fifths,
                            context_label,
                            "MELODY ON THE STAVE",
                        )
                    }
                };
                let step_secs = if scale.is_some() {
                    0.55
                } else if !chords.is_empty() {
                    0.85
                } else {
                    0.5
                };
                let play_button: AnyElement = if blocks.is_empty() {
                    div().into_any_element()
                } else {
                    audio_play_button(
                        format!("teacher-staff-play-{}", component.id),
                        "♪ Play",
                        blocks,
                        step_secs,
                    )
                };
                div()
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
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(crate::exercise::section_label(
                                        title_value.unwrap_or_else(|| default_title.into()),
                                    ))
                                    .when(!context_label.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(theme::TEXT_SECONDARY))
                                                .child(context_label),
                                        )
                                    }),
                            )
                            .child(play_button),
                    )
                    .child(body)
                    .into_any_element()
            }
            ChordDiagram {
                root,
                quality,
                inversion,
                title,
            } => {
                let Some(q) = music::quality_index(quality) else {
                    return div().into_any_element();
                };
                let Some((pcs, names, chord_name)) = music::chord_info(root, q) else {
                    return div().into_any_element();
                };
                let inv = inversion.unwrap_or(0);
                let voiced = diagram_chord_midi(root, q, inv);
                let formula = music::chord_formula(q);
                let title = title
                    .as_ref()
                    .map(|t| resolve_pretty(surface, t))
                    .unwrap_or_else(|| "CHORD CONSTRUCTION".into());
                let play_button = audio_play_button(
                    format!("teacher-chord-play-{}", component.id),
                    "♪ Play chord",
                    vec![voiced],
                    1.25,
                );
                let tiles: Vec<AnyElement> = names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let pretty_name = theory::pretty_accidentals(name);
                        let degree = formula.get(i).copied().unwrap_or("");
                        let single_midi = 48 + pcs.get(i).copied().unwrap_or(0);
                        let debug_id = format!("teacher-chord-tone-{}-{i}", component.id);
                        div()
                            .id(ElementId::from(format!(
                                "teacher-chord-tone-{}-{i}",
                                component.id
                            )))
                            .debug_selector(move || debug_id.clone())
                            .flex_1()
                            .min_w(px(44.0))
                            .h(px(76.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .rounded_lg()
                            .bg(rgb(theme::SURFACE_RAISED))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                            .active(|s| s.opacity(0.88))
                            .on_click(move |_, _, _| {
                                audio::play_note(single_midi);
                            })
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::ACCENT_BRIGHT))
                                    .child(pretty_name),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(degree.to_string()),
                            )
                            .into_any_element()
                    })
                    .collect();
                let inv_label = crate::chord_builder::inversion_label(inv);
                div()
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
                            .gap_3()
                            .child(crate::exercise::section_label(title))
                            .child(play_button),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(theory::pretty_accidentals(&chord_name)),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(rgb(theme::SURFACE_RAISED))
                                    .border_1()
                                    .border_color(rgb(theme::BORDER))
                                    .text_size(px(9.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(inv_label),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(formula.join(" · ")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_stretch()
                            .gap_2()
                            .children(tiles),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Click a chord tone to hear it on its own."),
                    )
                    .into_any_element()
            }
            ScaleDiagram { root, scale, title } => {
                let Some(si) = music::scale_index(scale) else {
                    return div().into_any_element();
                };
                let Some((root_name, names)) = music::scale_info(root, si) else {
                    return div().into_any_element();
                };
                let root_pc = music::tonic_pc(root)
                    .or_else(|| music::note_pc(root))
                    .unwrap_or(0);
                let scale_obj = &theory::SCALES[si];
                let pitches = staff::voice_scale(&names);
                let blocks: Vec<Vec<u8>> = pitches
                    .iter()
                    .filter_map(|pitch| {
                        music::note_midi(&format!("{}{}", pitch.name, pitch.octave))
                    })
                    .map(|midi| vec![midi])
                    .collect();
                let fifths = theory::scale_signature_fifths(root_pc, scale_obj);
                let title = title
                    .as_ref()
                    .map(|t| resolve_pretty(surface, t))
                    .unwrap_or_else(|| "SCALE CONSTRUCTION".into());
                let play_button = audio_play_button(
                    format!("teacher-scale-play-{}", component.id),
                    "♪ Play scale",
                    blocks,
                    0.55,
                );
                let tiles: Vec<AnyElement> = names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let pretty_name = theory::pretty_accidentals(name);
                        let single_midi = pitches
                            .get(i)
                            .and_then(|pitch| {
                                music::note_midi(&format!("{}{}", pitch.name, pitch.octave))
                            })
                            .unwrap_or(60);
                        let degree_label = if i == 0 {
                            "root".to_string()
                        } else {
                            format!("degree {}", i + 1)
                        };
                        let debug_id = format!("teacher-scale-tone-{}-{i}", component.id);
                        div()
                            .id(ElementId::from(format!(
                                "teacher-scale-tone-{}-{i}",
                                component.id
                            )))
                            .debug_selector(move || debug_id.clone())
                            .flex_1()
                            .min_w(px(0.0))
                            .h(px(74.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .rounded_lg()
                            .bg(rgb(theme::SURFACE_RAISED))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                            .active(|s| s.opacity(0.88))
                            .on_click(move |_, _, _| {
                                audio::play_note(single_midi);
                            })
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::ACCENT_BRIGHT))
                                    .child(pretty_name),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(degree_label),
                            )
                            .into_any_element()
                    })
                    .collect();
                div()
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
                            .gap_3()
                            .child(crate::exercise::section_label(title))
                            .child(play_button),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(theory::pretty_accidentals(&format!(
                                        "{root_name} {}",
                                        scale_obj.name
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(format!(
                                        "{} · {}",
                                        scale_obj.pattern(),
                                        signature_summary(fifths)
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_stretch()
                            .gap_2()
                            .children(tiles),
                    )
                    .into_any_element()
            }
            Progression {
                key,
                mode,
                progression,
                progression_index,
                title,
            } => {
                let mode_value = mode.as_deref().unwrap_or("major");
                let theory_mode = if mode_value == "minor" {
                    theory::Mode::Minor
                } else {
                    theory::Mode::Major
                };
                let Some(key_obj) = music::key_from_parts(key, mode_value) else {
                    return div().into_any_element();
                };
                let index = match (progression.as_deref(), *progression_index) {
                    (None, None) => 0,
                    (name, idx) => {
                        music::progression_index(theory_mode, name.unwrap_or(""), idx).unwrap_or(0)
                    }
                };
                let progression_obj = &theory::progressions_for(theory_mode)[index];
                let chords: Vec<Chord> = progression_obj
                    .degrees
                    .iter()
                    .map(|degree| theory::chord_in_key(&key_obj, *degree))
                    .collect();
                let fifths = music::key_signature_fifths(key, mode_value)
                    .unwrap_or_else(|| theory::key_signature_fifths(key_obj));
                let all_blocks: Vec<Vec<u8>> = chords
                    .iter()
                    .map(|chord| {
                        staff::voice_chord(chord)
                            .iter()
                            .filter_map(|pitch| {
                                music::note_midi(&format!("{}{}", pitch.name, pitch.octave))
                            })
                            .collect()
                    })
                    .collect();
                let title = title
                    .as_ref()
                    .map(|t| resolve_pretty(surface, t))
                    .unwrap_or_else(|| "CHORD PROGRESSION".into());
                let play_button = audio_play_button(
                    format!("teacher-progression-play-{}", component.id),
                    "♪ Play progression",
                    all_blocks,
                    0.9,
                );
                let tiles: Vec<AnyElement> = chords
                    .iter()
                    .enumerate()
                    .map(|(i, chord)| {
                        let blocks_for_click: Vec<u8> = staff::voice_chord(chord)
                            .iter()
                            .filter_map(|pitch| {
                                music::note_midi(&format!("{}{}", pitch.name, pitch.octave))
                            })
                            .collect();
                        let debug_id = format!("teacher-progression-chord-{}-{i}", component.id);
                        div()
                            .id(ElementId::from(format!(
                                "teacher-progression-chord-{}-{i}",
                                component.id
                            )))
                            .debug_selector(move || debug_id.clone())
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_3()
                            .rounded_lg()
                            .bg(rgb(theme::SURFACE_RAISED))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                            .active(|s| s.opacity(0.88))
                            .on_click(move |_, _, _| {
                                audio::play(&[blocks_for_click.clone()], 0.9);
                            })
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(format!("{}", i + 1)),
                            )
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(theory::pretty_accidentals(&chord.roman)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::ACCENT_BRIGHT))
                                    .child(theory::pretty_accidentals(&chord.name)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(theory::pretty_accidentals(
                                        &chord.note_names.join(" · "),
                                    )),
                            )
                            .into_any_element()
                    })
                    .collect();
                let key_label = theory::pretty_accidentals(&format!("{} {}", key, mode_value));
                div()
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
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(crate::exercise::section_label(title))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                            .child(format!(
                                                "{} · {} · {}",
                                                theory::pretty_accidentals(progression_obj.name),
                                                key_label,
                                                signature_summary(fifths)
                                            )),
                                    ),
                            )
                            .child(play_button),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_stretch()
                            .gap_2()
                            .children(tiles),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Click any chord to hear it, or play the whole progression."),
                    )
                    .into_any_element()
            }
            Timeline { title, events } => {
                let title = title
                    .as_ref()
                    .map(|t| resolve_pretty(surface, t))
                    .unwrap_or_else(|| "TIMELINE".into());
                let rows: Vec<AnyElement> = events
                    .iter()
                    .enumerate()
                    .map(|(i, event)| {
                        let label = resolve_pretty(surface, &event.label);
                        let event_title = resolve_pretty(surface, &event.title);
                        let detail = event
                            .detail
                            .as_ref()
                            .map(|detail| resolve_pretty(surface, detail));
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap_3()
                            .child(
                                div()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT_SOFT))
                                    .border_1()
                                    .border_color(rgb(theme::ACCENT))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::ACCENT_BRIGHT))
                                    .child(format!("{}", i + 1)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .px_2()
                                                    .py(px(1.0))
                                                    .rounded_full()
                                                    .bg(rgb(theme::SURFACE_RAISED))
                                                    .border_1()
                                                    .border_color(rgb(theme::BORDER))
                                                    .text_size(px(9.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                                    .child(label),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(theme::TEXT))
                                                    .child(event_title),
                                            ),
                                    )
                                    .when_some(detail, |this, detail| {
                                        this.child(markdown_view(
                                            format!("teacher-timeline-{surface_id}-{id}-{i}"),
                                            &detail,
                                            theme::TEXT_SECONDARY,
                                            12.5,
                                        ))
                                    }),
                            )
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .child(crate::exercise::section_label(title))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .when(events.len() > 1, |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .left(px(10.0))
                                        .top(px(12.0))
                                        .bottom(px(12.0))
                                        .w(px(1.0))
                                        .bg(rgb(theme::BORDER_STRONG)),
                                )
                            })
                            .children(rows),
                    )
                    .into_any_element()
            }
            CircleOfFifths {
                selected,
                mode,
                style,
                action,
            } => {
                let selected_pc = self
                    .circle_selections
                    .get(&component.id)
                    .copied()
                    .or_else(|| selected.as_deref().and_then(music::note_pc))
                    .unwrap_or(0);
                let mode_value = mode.as_deref().unwrap_or("major").to_string();
                let key = if mode_value == "minor" {
                    Key::minor(selected_pc)
                } else {
                    Key::major(selected_pc)
                };
                let circle_style = if style.as_deref() == Some("large") {
                    circle::LARGE
                } else {
                    circle::COMPACT
                };
                let surface_id = surface_id.to_string();
                let component_id = component.id.clone();
                let action = action.clone();
                let mode_for_cb = mode_value.clone();
                let center_key = theory::pretty_accidentals(&key.name());
                let widget = circle::render_circle_with(
                    cx,
                    selected_pc,
                    circle_style,
                    move |this: &mut TeacherWorkspace, pc, cx| {
                        this.select_circle(
                            &surface_id,
                            &component_id,
                            pc,
                            &mode_for_cb,
                            action.clone(),
                            cx,
                        );
                    },
                    &center_key,
                    &mode_value.to_uppercase(),
                );
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .child(widget)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(crate::exercise::section_label("CIRCLE OF FIFTHS"))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(theory::pretty_accidentals(&format!(
                                        "{} · click a key",
                                        key.label()
                                    ))),
                            ),
                    )
                    .into_any_element()
            }
            Tonnetz {
                root,
                quality,
                action,
            } => {
                let initial = Triad::new(
                    music::note_pc(root).unwrap_or(0),
                    if quality.as_deref() == Some("minor") {
                        TriadQuality::Minor
                    } else {
                        TriadQuality::Major
                    },
                );
                let current = self
                    .tonnetz_states
                    .get(&component.id)
                    .copied()
                    .unwrap_or(initial);
                let entity = entity.clone();
                let surface_id = surface_id.to_string();
                let component_id = component.id.clone();
                let action = action.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .child(crate::exercise::section_label("TONNETZ · CURRENT TRIAD"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child(theory::pretty_accidentals(&current.name())),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::ACCENT_BRIGHT))
                                    .child(theory::pretty_accidentals(
                                        &current.note_names().join(" · "),
                                    )),
                            ),
                    )
                    .child(div().flex().flex_row().gap_2().children(
                        Transform::ALL.into_iter().map(|transform| {
                            let next = current.transformed(transform);
                            let color = match transform {
                                Transform::P => theme::TONNETZ_P,
                                Transform::L => theme::TONNETZ_L,
                                Transform::R => theme::TONNETZ_R,
                            };
                            let entity = entity.clone();
                            let surface_id = surface_id.clone();
                            let component_id = component_id.clone();
                            let action = action.clone();
                            let triad = current;
                            div()
                                .id(format!(
                                    "teacher-tonnetz-{}-{}",
                                    component.id,
                                    transform.letter()
                                ))
                                .debug_selector({
                                    let id = component.id.clone();
                                    let letter = transform.letter().to_string();
                                    move || format!("teacher-tonnetz-{id}-{letter}")
                                })
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .p_2()
                                .rounded_lg()
                                .bg(rgb(theme::SURFACE_RAISED))
                                .border_1()
                                .border_color(rgb(theme::BORDER))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                .on_click(move |_, _, cx| {
                                    let surface_id = surface_id.clone();
                                    let component_id = component_id.clone();
                                    let action = action.clone();
                                    entity.update(cx, |this, cx| {
                                        this.transform_tonnetz(
                                            &surface_id,
                                            &component_id,
                                            triad,
                                            transform,
                                            action.clone(),
                                            cx,
                                        );
                                    });
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .px_2()
                                                .rounded_sm()
                                                .border_1()
                                                .border_color(rgb(color))
                                                .text_size(px(10.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(color))
                                                .child(transform.letter()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(rgb(theme::TEXT_MUTED))
                                                .child(transform.label()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT))
                                        .child(theory::pretty_accidentals(&next.name())),
                                )
                        }),
                    ))
                    .into_any_element()
            }
            IntervalExercise { .. }
            | ChordExercise { .. }
            | ScaleExercise { .. }
            | ProgressionExercise { .. }
            | EarTrainingExercise { .. } => {
                let Some(ex_ref) = component.exercise_ref() else {
                    return div().into_any_element();
                };
                let key = self
                    .exercises
                    .contains_key(&ex_ref)
                    .then(|| ex_ref.clone())
                    .or_else(|| self.find_exercise_key_for_component(&component.id))
                    .unwrap_or(ex_ref);
                let rendered =
                    self.render_exercise_by_id(&key, Some(&component.id), Some(surface_id), cx);
                self.track_exercise_bounds(component.id.clone(), rendered)
            }
            Playback {
                label,
                notes,
                chords,
                step_ms,
                ..
            } => {
                let label = label
                    .as_ref()
                    .map(|l| resolve_pretty(surface, l))
                    .unwrap_or_else(|| "PLAYBACK".into());
                let blocks = music::parse_note_blocks(notes, chords).unwrap_or_default();
                let step = step_ms.unwrap_or(700) as f32 / 1000.0;
                let count = blocks.len();
                let blocks_for_closure = blocks.clone();
                let entity = entity.clone();
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(crate::exercise::section_label("PLAYBACK"))
                            .child(div().text_sm().text_color(rgb(theme::TEXT)).child(label))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(format!(
                                        "{count} sound{}",
                                        if count == 1 { "" } else { "s" }
                                    )),
                            ),
                    )
                    .child(ws_button(
                        format!("teacher-play-{}", component.id),
                        "♪ Play",
                        false,
                        false,
                        move |_, _, _| {
                            let _ = entity;
                            audio::play(&blocks_for_closure, step);
                        },
                    ))
                    .into_any_element()
            }
        }
    }

    fn find_exercise_key_for_component(&self, component_id: &str) -> Option<String> {
        self.exercises
            .iter()
            .find(|(_, entry)| entry.component_id.as_deref() == Some(component_id))
            .map(|(key, _)| key.clone())
    }

    fn render_exercise_by_id(
        &self,
        exercise_id: &str,
        component_id: Option<&str>,
        surface_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(entry) = self.exercises.get(exercise_id) else {
            return div().into_any_element();
        };
        let title = theory::pretty_accidentals(&entry.exercise.title());
        let feedback = theory::pretty_accidentals(entry.exercise.feedback());
        let hint = theory::pretty_accidentals(&entry.exercise.live_hint());
        let status = entry.exercise.status();
        let attempts = entry.exercise.attempts();
        let mistakes = entry.exercise.mistakes().to_vec();
        let show_hints = entry.exercise.show_hints();
        let held = entry.exercise.held().to_vec();
        let hint_pcs = entry.exercise.hint_pcs();
        let ear_options = entry.exercise.ear_options();
        let is_ear = ear_options.is_some();
        let ear_correct = entry.exercise.ear_correct_option();
        let demo = entry.exercise.demo_audio();
        let prompt = entry
            .exercise
            .spec()
            .prompt()
            .map(theory::pretty_accidentals);
        let quick_feedback = entry.quick_feedback.clone();
        let is_active = self.active_exercise.as_deref() == Some(exercise_id);
        let _ = (component_id, surface_id);
        let entity = cx.entity();
        let id_owned = exercise_id.to_string();

        let status_badge = match status {
            ExerciseStatus::Pending => (
                "IN PROGRESS",
                theme::ACCENT_BRIGHT,
                theme::ACCENT_SOFT,
                theme::ACCENT,
            ),
            ExerciseStatus::Completed => (
                "COMPLETED",
                theme::SUCCESS_BRIGHT,
                theme::SUCCESS_DIM,
                theme::SUCCESS_BORDER,
            ),
            ExerciseStatus::Skipped => (
                "SKIPPED",
                theme::TEXT_MUTED,
                theme::SURFACE_RAISED,
                theme::BORDER,
            ),
        };
        let card_border = match status {
            ExerciseStatus::Pending => theme::BORDER,
            ExerciseStatus::Completed => theme::SUCCESS_BORDER,
            ExerciseStatus::Skipped => theme::BORDER,
        };

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(crate::exercise::section_label("INTERACTIVE EXERCISE"))
                    .when(is_active, |this| {
                        this.child(
                            div()
                                .px_2()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(rgb(theme::ACCENT_SOFT))
                                .text_size(px(9.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT_BRIGHT))
                                .child("ACTIVE"),
                        )
                    }),
            )
            .child(
                div()
                    .px_2()
                    .py(px(1.0))
                    .rounded_full()
                    .bg(rgb(status_badge.2))
                    .border_1()
                    .border_color(rgb(status_badge.3))
                    .text_size(px(9.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(status_badge.1))
                    .child(status_badge.0),
            );

        let feedback_box = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .rounded_lg()
            .bg(rgb(match status {
                ExerciseStatus::Completed => theme::SUCCESS_DIM,
                _ => theme::SURFACE_RAISED,
            }))
            .border_1()
            .border_color(rgb(match status {
                ExerciseStatus::Completed => theme::SUCCESS_BORDER,
                _ => theme::BORDER,
            }))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(match status {
                        ExerciseStatus::Completed => theme::SUCCESS_BRIGHT,
                        _ => theme::TEXT,
                    }))
                    .child(hint.clone()),
            )
            .when(feedback != hint && !feedback.is_empty(), |this| {
                this.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(feedback.clone()),
                )
            });

        let stats = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .text_size(px(11.0))
            .text_color(rgb(theme::TEXT_MUTED))
            .when(prompt.is_some(), |this| {
                this.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(prompt.clone().unwrap_or_default()),
                )
            })
            .when(attempts > 0, |this| {
                this.child(format!(
                    "{attempts} attempt{}",
                    if attempts == 1 { "" } else { "s" }
                ))
            })
            .when(!mistakes.is_empty(), |this| {
                this.child(format!(
                    "{} mistake{}",
                    mistakes.len(),
                    if mistakes.len() == 1 { "" } else { "s" }
                ))
            });

        let mut children: Vec<AnyElement> = vec![
            header.into_any_element(),
            div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT))
                .child(title)
                .into_any_element(),
            feedback_box.into_any_element(),
            stats.into_any_element(),
        ];
        if let Some(quick) = quick_feedback {
            children.push(render_quick_feedback(&quick));
        }

        if !mistakes.is_empty() && status == ExerciseStatus::Completed {
            let recent = mistakes.last().cloned();
            if let Some(mistake) = recent {
                let mut parts = Vec::new();
                if !mistake.unexpected.is_empty() {
                    parts.push(format!("unexpected {}", mistake.unexpected.join(" · ")));
                }
                if !mistake.missing.is_empty() {
                    parts.push(format!("missing {}", mistake.missing.join(" · ")));
                }
                if parts.is_empty() {
                    if let Some(detail) = mistake.detail {
                        parts.push(detail);
                    }
                }
                if !parts.is_empty() {
                    children.push(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme::WARNING))
                            .child(theory::pretty_accidentals(&format!(
                                "Last mistake: {}",
                                parts.join(" · ")
                            )))
                            .into_any_element(),
                    );
                }
            }
        }

        if let Some(options) = ear_options {
            let mut option_buttons = Vec::new();
            for (index, option) in options.iter().enumerate() {
                let entity = entity.clone();
                let id_for_click = id_owned.clone();
                let is_correct = ear_correct == Some(index);
                let show_correct = status == ExerciseStatus::Completed && is_correct;
                option_buttons.push(
                    div()
                        .id(format!("teacher-ear-{exercise_id}-{index}"))
                        .debug_selector({
                            let id = id_owned.clone();
                            move || format!("teacher-ear-{id}-{index}")
                        })
                        .flex_1()
                        .min_w(px(140.0))
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(rgb(if show_correct {
                            theme::SUCCESS_DIM
                        } else {
                            theme::SURFACE_RAISED
                        }))
                        .border_1()
                        .border_color(rgb(if show_correct {
                            theme::SUCCESS_BORDER
                        } else {
                            theme::BORDER
                        }))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if show_correct {
                            theme::SUCCESS_BRIGHT
                        } else {
                            theme::TEXT
                        }))
                        .on_click(move |_, _, cx| {
                            let id = id_for_click.clone();
                            entity.update(cx, |this, cx| this.answer_ear(&id, index, cx));
                        })
                        .child(theory::pretty_accidentals(option))
                        .into_any_element(),
                );
            }
            children.push(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .children(option_buttons)
                    .into_any_element(),
            );
        } else if is_active {
            let expected: BTreeSet<u8> = if show_hints {
                hint_pcs.iter().copied().collect()
            } else {
                BTreeSet::new()
            };
            let valid: BTreeSet<u8> = hint_pcs.iter().copied().collect();
            let spell = |pc: u8| -> String { Key::major(0).spell_pc(pc).to_string() };
            let state = PianoState {
                held: &held,
                expected_pcs: &expected,
                valid_pcs: &valid,
                spell_pc: &spell,
                mark_wrong: show_hints,
            };
            children
                .push(piano::render_piano(cx, state, Self::handle_piano_midi).into_any_element());
        } else {
            let entity = entity.clone();
            let id_for_click = id_owned.clone();
            children.push(
                ws_button(
                    format!("teacher-practise-{exercise_id}"),
                    "Practise this exercise",
                    true,
                    false,
                    move |_, _, cx| {
                        let id = id_for_click.clone();
                        entity.update(cx, |this, cx| this.activate_exercise(&id, cx));
                    },
                )
                .into_any_element(),
            );
        }

        let mut controls: Vec<AnyElement> = Vec::new();
        if let Some((blocks, step)) = demo.clone() {
            let entity = entity.clone();
            let id_for_click = id_owned.clone();
            controls.push(
                ws_button(
                    format!("teacher-hear-{exercise_id}"),
                    if is_ear {
                        "♪ Hear clip"
                    } else {
                        "♪ Hear target"
                    },
                    false,
                    false,
                    move |_, _, cx| {
                        let _ = &entity;
                        let id = id_for_click.clone();
                        let _ = id;
                        let _ = cx;
                        audio::play(&blocks, step);
                    },
                )
                .into_any_element(),
            );
        }
        {
            let entity = entity.clone();
            let id_for_click = id_owned.clone();
            controls.push(
                ws_button(
                    format!("teacher-hint-{exercise_id}"),
                    if show_hints { "Hide hint" } else { "Show hint" },
                    false,
                    false,
                    move |_, _, cx| {
                        let id = id_for_click.clone();
                        entity.update(cx, |this, cx| this.toggle_exercise_hint(&id, cx));
                    },
                )
                .into_any_element(),
            );
        }
        {
            let entity = entity.clone();
            let id_for_click = id_owned.clone();
            controls.push(
                ws_button(
                    format!("teacher-retry-{exercise_id}"),
                    "Retry",
                    false,
                    false,
                    move |_, _, cx| {
                        let id = id_for_click.clone();
                        entity.update(cx, |this, cx| this.retry_exercise(&id, cx));
                    },
                )
                .into_any_element(),
            );
        }
        if status == ExerciseStatus::Pending {
            let entity = entity.clone();
            let id_for_click = id_owned.clone();
            controls.push(
                ws_button(
                    format!("teacher-skip-{exercise_id}"),
                    "Skip",
                    false,
                    true,
                    move |_, _, cx| {
                        let id = id_for_click.clone();
                        entity.update(cx, |this, cx| this.skip_exercise(&id, cx));
                    },
                )
                .into_any_element(),
            );
        }
        children.push(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .children(controls)
                .into_any_element(),
        );

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(card_border))
            .children(children)
            .into_any_element()
    }
}

impl gpui_kit::Render for TeacherWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .child(self.render_lesson(window, cx))
            .child(if self.show_credentials {
                div()
                    .flex_none()
                    .h(px(420.0))
                    .w_full()
                    .border_t_1()
                    .border_color(rgb(theme::BORDER))
                    .bg(rgb(theme::SURFACE))
                    .child(self.render_credentials_panel(cx))
                    .into_any_element()
            } else {
                self.render_chat_dock(window, cx)
            })
    }
}

// ---------------------------------------------------------------------------
// Component helpers
// ---------------------------------------------------------------------------

fn resolve_pretty(surface: &Surface, value: &DynamicString) -> String {
    theory::pretty_accidentals(&surface.resolve_string(value))
}

fn signature_summary(fifths: i8) -> String {
    match fifths {
        0 => "no sharps/flats".to_string(),
        n if n > 0 => format!("{} sharp{}", n, if n == 1 { "" } else { "s" }),
        n => format!("{} flat{}", -n, if n == -1 { "" } else { "s" }),
    }
}

fn staff_context_label(key: Option<&str>, mode: Option<&str>, fifths: i8) -> String {
    match key {
        Some(key) => format!(
            "{} {} · {}",
            theory::pretty_accidentals(key),
            mode.unwrap_or("major"),
            signature_summary(fifths)
        ),
        None => format!("{} · inferred key", signature_summary(fifths)),
    }
}

fn diagram_chord_midi(root: &str, quality: usize, inversion: usize) -> Vec<u8> {
    let root_pc = music::tonic_pc(root)
        .or_else(|| music::note_pc(root))
        .unwrap_or(0);
    crate::chord_builder::voiced_midi(
        root_pc,
        crate::chord_builder::QUALITIES
            .get(quality)
            .map(|q| q.intervals)
            .unwrap_or(&[0, 4, 7]),
        inversion,
    )
}

fn audio_play_button(
    id: String,
    label: impl Into<SharedString>,
    blocks: Vec<Vec<u8>>,
    step_secs: f32,
) -> AnyElement {
    let debug_id = id.clone();
    div()
        .id(ElementId::from(id))
        .debug_selector(move || debug_id.clone())
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_1()
        .px_3()
        .py(px(6.0))
        .rounded_lg()
        .bg(rgb(theme::ACCENT_SOFT))
        .border_1()
        .border_color(rgb(theme::ACCENT))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0x33426f)))
        .active(|s| s.opacity(0.88))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::ACCENT_BRIGHT))
        .on_click(move |_, _, _| {
            audio::play(&blocks, step_secs);
        })
        .child(label.into())
        .into_any_element()
}

fn surface_component_order(surface: &Surface) -> Vec<String> {
    fn walk(surface: &Surface, id: &str, seen: &mut HashSet<String>, out: &mut Vec<String>) {
        if !seen.insert(id.to_string()) {
            return;
        }
        let Some(component) = surface.component(id) else {
            return;
        };
        out.push(component.id.clone());
        for child in component.children() {
            walk(surface, child, seen, out);
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let root_id = if surface.root_id.is_empty() {
        "root"
    } else {
        surface.root_id.as_str()
    };
    walk(surface, root_id, &mut seen, &mut out);
    for component in &surface.components {
        if !seen.contains(&component.id) {
            out.push(component.id.clone());
        }
    }
    out
}

fn spec_from_component(component: &Component) -> Option<ExerciseSpec> {
    use ComponentSpec::*;
    match &component.kind {
        IntervalExercise {
            root,
            interval,
            direction,
            show_hints,
            prompt,
            ..
        } => Some(ExerciseSpec::Interval {
            root: root.clone(),
            interval: interval.clone(),
            direction: direction.clone(),
            show_hints: *show_hints,
            prompt: prompt.clone(),
        }),
        ChordExercise {
            root,
            quality,
            inversion,
            show_hints,
            prompt,
            ..
        } => Some(ExerciseSpec::Chord {
            root: root.clone(),
            quality: quality.clone(),
            inversion: *inversion,
            show_hints: *show_hints,
            prompt: prompt.clone(),
        }),
        ScaleExercise {
            root,
            scale,
            drill,
            degree,
            show_hints,
            prompt,
            ..
        } => Some(ExerciseSpec::Scale {
            root: root.clone(),
            scale: scale.clone(),
            drill: drill.clone(),
            degree: *degree,
            show_hints: *show_hints,
            prompt: prompt.clone(),
        }),
        ProgressionExercise {
            key,
            mode,
            progression,
            progression_index,
            show_hints,
            prompt,
            ..
        } => Some(ExerciseSpec::Progression {
            key: key.clone(),
            mode: mode.clone(),
            progression: progression.clone(),
            progression_index: *progression_index,
            show_hints: *show_hints,
            prompt: prompt.clone(),
        }),
        EarTrainingExercise {
            kind,
            root,
            target,
            show_hints,
            prompt,
            ..
        } => Some(ExerciseSpec::EarTraining {
            kind: kind.clone(),
            root: root.clone(),
            target: target.clone(),
            show_hints: *show_hints,
            prompt: prompt.clone(),
        }),
        _ => None,
    }
}

fn tone_palette(tone: &str) -> (u32, u32, u32, &'static str) {
    match tone {
        "success" => (
            theme::SUCCESS_DIM,
            theme::SUCCESS_BORDER,
            theme::SUCCESS_BRIGHT,
            "✓",
        ),
        "warning" | "error" => (theme::DANGER_DIM, 0x6a2f33, theme::WARNING, "!"),
        "tip" => (
            theme::ACCENT_DIM,
            theme::ACCENT_SOFT,
            theme::ACCENT_BRIGHT,
            "✦",
        ),
        _ => (
            theme::SURFACE_RAISED,
            theme::BORDER,
            theme::TEXT_SECONDARY,
            "i",
        ),
    }
}

fn markdown_view(id: impl Into<ElementId>, text: &str, color: u32, size: f32) -> AnyElement {
    if text.trim().is_empty() {
        return div().into_any_element();
    }
    MarkdownView::markdown(id, SharedString::from(theory::pretty_accidentals(text)))
        .text_size(px(size))
        .text_color(rgb(color))
        .w_full()
        .min_w(px(0.0))
        .selectable(true)
        .on_link_click(|destination, _, _, cx| {
            if destination.starts_with("https://") || destination.starts_with("http://") {
                cx.open_url(destination);
            }
        })
        .into_any_element()
}

fn paragraph(text: &str, color: u32, size: f32) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .text_size(px(size))
        .text_color(rgb(color))
        .children(text.split('\n').map(|line| {
            div().child(if line.trim().is_empty() {
                " ".to_string()
            } else {
                line.to_string()
            })
        }))
}

fn tool_activity_label(tool: Option<&str>, writing: bool) -> (&'static str, String) {
    match tool {
        Some("create_surface" | "update_components" | "update_data_model" | "delete_surface") => (
            "Designing your lesson",
            "Updating the native lesson components".into(),
        ),
        Some("start_exercise") => (
            "Setting up an exercise",
            "Configuring the keyboard activity".into(),
        ),
        Some("await_interaction") => (
            "Waiting for your answer",
            "Listening for your keyboard or surface interaction".into(),
        ),
        Some("play_music") => (
            "Preparing a demonstration",
            "Synthesizing the audio example".into(),
        ),
        Some("query_theory") => (
            "Checking music theory",
            "Consulting the deterministic theory engine".into(),
        ),
        Some("get_exercise_results" | "get_student_progress") => (
            "Reviewing your progress",
            "Looking at recent exercise results".into(),
        ),
        Some(other) => ("Teacher is working", format!("Using {other}")),
        None if writing => ("Teacher is writing", "Streaming the explanation…".into()),
        None => (
            "Teacher is thinking",
            "Planning the next explanation or exercise…".into(),
        ),
    }
}

fn format_elapsed(duration: Duration) -> String {
    let secs = duration.as_secs_f64();
    if secs < 10.0 {
        format!("{secs:.1}s")
    } else if secs < 60.0 {
        format!("{secs:.0}s")
    } else {
        let total = duration.as_secs();
        format!("{}m {:02}s", total / 60, total % 60)
    }
}

fn format_duration_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

fn format_token_count(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn token_usage_summary(usage: &TokenUsage) -> String {
    if !usage.reported() {
        return if usage.requests > 0 {
            "not reported".into()
        } else {
            "waiting…".into()
        };
    }
    let mut parts = Vec::new();
    match (usage.input_tokens, usage.output_tokens) {
        (Some(input), Some(output)) => {
            parts.push(format!("{} in", format_token_count(input)));
            parts.push(format!("{} out", format_token_count(output)));
        }
        (Some(input), None) => parts.push(format!("{} in", format_token_count(input))),
        (None, Some(output)) => parts.push(format!("{} out", format_token_count(output))),
        (None, None) => {
            if let Some(total) = usage.display_total() {
                parts.push(format!("{} total", format_token_count(total)));
            }
        }
    }
    if let Some(cached) = usage.cached_input_tokens.filter(|cached| *cached > 0) {
        parts.push(format!("{} cached", format_token_count(cached)));
    }
    if parts.is_empty() {
        if let Some(total) = usage.display_total() {
            parts.push(format!("{} total", format_token_count(total)));
        }
    }
    parts.join(" · ")
}

fn waiting_metrics(usage: TokenUsage, tool_count: usize, elapsed: Duration) -> String {
    let mut parts = vec![format!("worked {}", format_elapsed(elapsed))];
    if tool_count > 0 {
        parts.push(format!(
            "{tool_count} tool{}",
            if tool_count == 1 { "" } else { "s" }
        ));
    }
    if usage.requests > 0 {
        parts.push(format!(
            "{} model call{}",
            usage.requests,
            if usage.requests == 1 { "" } else { "s" }
        ));
    }
    if usage.reported() {
        parts.push(token_usage_summary(&usage));
    }
    parts.join(" · ")
}

fn metric_chip(label: &'static str, value: String) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(2.0))
        .rounded_md()
        .bg(rgb(theme::SURFACE_RAISED))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .child(
            div()
                .text_size(px(8.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_MUTED))
                .child(label),
        )
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT_SECONDARY))
                .child(value),
        )
        .into_any_element()
}

fn render_thinking_bubble(
    phase: u64,
    active_tool: Option<&str>,
    writing: bool,
    elapsed: Duration,
    usage: TokenUsage,
    tools: &[ToolActivity],
) -> AnyElement {
    let running_tool = tools
        .iter()
        .rev()
        .find(|activity| activity.status == ToolStatus::Running);
    let (title, subtitle) = if let Some(tool) = running_tool {
        let subtitle = if tool.detail.is_empty() {
            format!("{} · running", tool.name)
        } else {
            format!("{} · {}", tool.detail, tool.name)
        };
        (tool.label.clone(), subtitle)
    } else {
        let (title, subtitle) = tool_activity_label(active_tool, writing);
        (title.to_string(), subtitle)
    };
    let dots = (0..3usize).map(|i| {
        let wave = ((phase / 5) as usize + i) % 6;
        let color = match wave {
            0 => theme::ACCENT_BRIGHT,
            1 => 0x9db2f5,
            _ => 0x3c4a68,
        };
        div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(color))
    });
    let running_count = tools
        .iter()
        .filter(|activity| activity.status == ToolStatus::Running)
        .count();
    let failed_count = tools
        .iter()
        .filter(|activity| activity.status == ToolStatus::Failed)
        .count();
    let model_calls = if usage.requests == 0 {
        if writing || !tools.is_empty() {
            "next call pending".to_string()
        } else {
            "requesting…".to_string()
        }
    } else {
        format!(
            "{} call{}",
            usage.requests,
            if usage.requests == 1 { "" } else { "s" }
        )
    };
    let tools_summary = if tools.is_empty() {
        "none yet".to_string()
    } else {
        let mut summary = format!(
            "{} call{}",
            tools.len(),
            if tools.len() == 1 { "" } else { "s" }
        );
        if running_count > 0 {
            summary.push_str(&format!(" · {running_count} running"));
        }
        if failed_count > 0 {
            summary.push_str(&format!(" · {failed_count} failed"));
        }
        summary
    };
    let metrics = div()
        .id("teacher-activity-metrics")
        .debug_selector(|| "teacher-activity-metrics".into())
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_1()
        .child(metric_chip("TIME", format_elapsed(elapsed)))
        .child(metric_chip("MODEL", model_calls))
        .child(metric_chip("TOKENS", token_usage_summary(&usage)))
        .child(metric_chip("TOOLS", tools_summary));

    let recent_start = tools.len().saturating_sub(3);
    let recent = &tools[recent_start..];
    let mut tool_rows: Vec<AnyElement> = Vec::new();
    if recent_start > 0 {
        tool_rows.push(
            div()
                .text_size(px(9.0))
                .text_color(rgb(theme::TEXT_MUTED))
                .child(format!(
                    "+ {} earlier tool call{}",
                    recent_start,
                    if recent_start == 1 { "" } else { "s" }
                ))
                .into_any_element(),
        );
    }
    for tool in recent {
        let (status_color, glyph) = match tool.status {
            ToolStatus::Running => {
                let color = if (phase / 8) % 2 == 0 {
                    theme::ACCENT_BRIGHT
                } else {
                    theme::ACCENT
                };
                (color, "●")
            }
            ToolStatus::Done => (theme::SUCCESS, "✓"),
            ToolStatus::Failed => (theme::DANGER, "✕"),
        };
        let trailing = match tool.status {
            ToolStatus::Running => "running…".to_string(),
            ToolStatus::Done => tool.duration_ms.map(format_duration_ms).unwrap_or_default(),
            ToolStatus::Failed => match tool.duration_ms {
                Some(ms) => format!("failed · {}", format_duration_ms(ms)),
                None => "failed".to_string(),
            },
        };
        let detail = if tool.status == ToolStatus::Failed {
            tool.error
                .clone()
                .filter(|error| !error.is_empty())
                .unwrap_or_else(|| tool.detail.clone())
        } else {
            tool.detail.clone()
        };
        tool_rows.push(
            div()
                .id(ElementId::from(format!("teacher-tool-{}", tool.call_id)))
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .text_size(px(10.0))
                        .text_color(rgb(status_color))
                        .child(glyph),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT))
                                .child(tool.label.clone()),
                        )
                        .when(!detail.is_empty(), |this| {
                            this.child(
                                div()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .truncate()
                                    .text_size(px(10.0))
                                    .text_color(rgb(if tool.status == ToolStatus::Failed {
                                        theme::DANGER
                                    } else {
                                        theme::TEXT_MUTED
                                    }))
                                    .child(detail),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(9.0))
                                .text_color(rgb(theme::TEXT_FAINT))
                                .child(tool.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(9.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(trailing),
                )
                .into_any_element(),
        );
    }
    if tools.is_empty() {
        tool_rows.push(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::TEXT_MUTED))
                .child(if writing {
                    "Streaming the response…"
                } else {
                    "No tool calls yet — the model is deciding its next step."
                })
                .into_any_element(),
        );
    }

    div()
        .id("teacher-thinking-bubble")
        .debug_selector(|| "teacher-thinking-bubble".into())
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_lg()
        .bg(rgb(theme::SURFACE))
        .border_1()
        .border_color(rgb(theme::ACCENT))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(9.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::ACCENT_BRIGHT))
                        .child("TEACHER"),
                )
                .child(div().flex_1().h(px(1.0)).bg(rgb(theme::ACCENT_SOFT)))
                .child(
                    div()
                        .px_2()
                        .py(px(1.0))
                        .rounded_full()
                        .bg(rgb(theme::SURFACE_RAISED))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .text_size(px(9.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(format_elapsed(elapsed)),
                )
                .child(
                    div()
                        .px_2()
                        .py(px(1.0))
                        .rounded_full()
                        .bg(rgb(theme::ACCENT_DIM))
                        .text_size(px(9.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::ACCENT_BRIGHT))
                        .child("IN PROGRESS"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .children(dots),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT))
                        .child(title),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme::TEXT_SECONDARY))
                .child(subtitle),
        )
        .child(metrics)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_md()
                .bg(rgb(theme::SURFACE_RAISED))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .children(tool_rows),
        )
        .into_any_element()
}

fn render_quick_feedback(feedback: &QuickFeedback) -> AnyElement {
    let (bg, border, accent, icon) = match feedback.tone {
        FeedbackTone::Success => (
            theme::SUCCESS_DIM,
            theme::SUCCESS_BORDER,
            theme::SUCCESS_BRIGHT,
            "✓",
        ),
        FeedbackTone::Tip => (theme::ACCENT_DIM, theme::ACCENT, theme::ACCENT_BRIGHT, "⚡"),
        FeedbackTone::Warning => (theme::DANGER_DIM, 0x5a2a2c, theme::WARNING, "!"),
        FeedbackTone::Info => (
            theme::SURFACE_RAISED,
            theme::BORDER,
            theme::TEXT_SECONDARY,
            "i",
        ),
    };
    let mut meta = vec![
        feedback.model.clone(),
        format!("{} ms", feedback.latency_ms),
    ];
    if let Some(confidence) = feedback.confidence {
        meta.push(format!(
            "{}% confidence",
            (confidence * 100.0).round() as u32
        ));
    }
    div()
        .id(format!("teacher-quick-feedback-{}", feedback.exercise_id))
        .debug_selector({
            let id = feedback.exercise_id.clone();
            move || format!("teacher-quick-feedback-{id}")
        })
        .flex()
        .flex_row()
        .items_start()
        .gap_3()
        .p_3()
        .rounded_lg()
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .child(
            div()
                .w(px(24.0))
                .h(px(24.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(border))
                .text_size(px(12.0))
                .text_color(rgb(theme::TEXT))
                .child(icon),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(9.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(accent))
                                .child("FAST FEEDBACK"),
                        )
                        .child(
                            div()
                                .text_size(px(9.0))
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(meta.join(" · ")),
                        )
                        .child(
                            div()
                                .px_2()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(rgb(theme::SURFACE))
                                .border_1()
                                .border_color(rgb(border))
                                .text_size(px(9.0))
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(format!("Next: {}", feedback.next_action.label())),
                        ),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT))
                        .child(theory::pretty_accidentals(&feedback.title)),
                )
                .child(markdown_view(
                    format!("teacher-quick-feedback-md-{}", feedback.exercise_id),
                    &feedback.message,
                    theme::TEXT_SECONDARY,
                    12.0,
                )),
        )
        .into_any_element()
}

fn render_chat_message(index: usize, message: &ChatDisplay) -> AnyElement {
    let (role_label, bg, border, text_color) = match message.role {
        TranscriptRole::User => ("YOU", theme::ACCENT_DIM, theme::ACCENT_SOFT, theme::TEXT),
        TranscriptRole::Assistant => ("TEACHER", theme::SURFACE, theme::BORDER, theme::TEXT),
        TranscriptRole::System => (
            "NOTE",
            theme::SURFACE_RAISED,
            theme::BORDER,
            theme::TEXT_SECONDARY,
        ),
    };
    let text = if message.streaming {
        format!("{}▍", message.text)
    } else {
        message.text.clone()
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .rounded_lg()
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .child(
            div()
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(match message.role {
                    TranscriptRole::User => theme::ACCENT_BRIGHT,
                    TranscriptRole::Assistant => theme::TEXT_MUTED,
                    TranscriptRole::System => theme::TEXT_MUTED,
                }))
                .child(role_label),
        )
        .child(markdown_view(
            format!("teacher-chat-md-{index}"),
            &text,
            text_color,
            if message.role == TranscriptRole::System {
                12.0
            } else {
                13.0
            },
        ))
        .into_any_element()
}

fn ws_button<F>(
    id: String,
    label: impl Into<SharedString>,
    primary: bool,
    danger: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let (bg, hover_bg, border, text) = if danger {
        (theme::DANGER_DIM, 0x452427, 0x5a2a2c, theme::DANGER)
    } else if primary {
        (
            theme::ACCENT_SOFT,
            0x33426f,
            theme::ACCENT,
            theme::ACCENT_BRIGHT,
        )
    } else {
        (
            theme::SURFACE_RAISED,
            theme::SURFACE_HOVER,
            theme::BORDER,
            theme::TEXT_SECONDARY,
        )
    };
    div()
        .id(ElementId::from(id))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(hover_bg)))
        .active(|s| s.opacity(0.88))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(text))
        .on_click(on_click)
        .child(label.into())
}

fn edit_field(buffer: &mut String, event: &KeyDownEvent) {
    let key = event.keystroke.key.to_ascii_lowercase();
    match key.as_str() {
        "backspace" => {
            buffer.pop();
        }
        "space" => buffer.push(' '),
        "enter" | "escape" | "tab" | "left" | "right" | "up" | "down" | "home" | "end"
        | "delete" => {}
        _ => {
            let modified = event.keystroke.modifiers.control
                || event.keystroke.modifiers.alt
                || event.keystroke.modifiers.platform;
            if modified {
                return;
            }
            if let Some(ch) = event.keystroke.key_char.as_deref() {
                if !ch.chars().any(|c| c.is_control()) {
                    buffer.push_str(ch);
                }
            } else if key.chars().count() == 1 {
                buffer.push_str(&key);
            }
        }
    }
}

fn merge_context(base: Option<&serde_json::Value>, extra: serde_json::Value) -> serde_json::Value {
    let mut object = match base {
        Some(serde_json::Value::Object(map)) => map.clone(),
        Some(other) => {
            let mut map = serde_json::Map::new();
            map.insert("value".into(), other.clone());
            map
        }
        None => serde_json::Map::new(),
    };
    if let serde_json::Value::Object(extra_map) = extra {
        for (key, value) in extra_map {
            object.insert(key, value);
        }
    }
    serde_json::Value::Object(object)
}

fn play_from_context(context: Option<&serde_json::Value>) -> Option<(Vec<Vec<u8>>, f32)> {
    let object = context?.as_object()?;
    let notes: Vec<String> = object
        .get("notes")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let chords: Vec<Vec<String>> = object
        .get("chords")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let blocks = music::parse_note_blocks(&notes, &chords).ok()?;
    if blocks.is_empty() {
        return None;
    }
    let step = object
        .get("stepMs")
        .and_then(|v| v.as_u64())
        .map(|ms| ms as f32 / 1000.0)
        .or_else(|| {
            object
                .get("stepSecs")
                .and_then(|v| v.as_f64())
                .map(|s| s as f32)
        })
        .unwrap_or(0.65)
        .clamp(0.05, 5.0);
    Some((blocks, step))
}

fn split_pitched_note(note: &str) -> Option<(String, u8)> {
    let note = note.trim();
    let split = note
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_ascii_digit())
        .map(|(i, _)| i)?;
    let (pitch, octave) = note.split_at(split);
    if pitch.is_empty() {
        return None;
    }
    let octave: u8 = octave.parse().ok()?;
    Some((pitch.to_string(), octave))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_diagram_playback_uses_voiced_inversion() {
        let q = music::quality_index("maj7").unwrap();
        assert_eq!(diagram_chord_midi("C", q, 0), vec![48, 52, 55, 59]);
        assert_eq!(diagram_chord_midi("C", q, 1), vec![52, 55, 59, 60]);
    }

    #[test]
    fn staff_context_reports_flat_and_sharp_signatures_with_glyphs() {
        assert_eq!(signature_summary(0), "no sharps/flats");
        assert_eq!(signature_summary(-2), "2 flats");
        assert_eq!(signature_summary(1), "1 sharp");
        assert_eq!(signature_summary(5), "5 sharps");
        assert_eq!(
            staff_context_label(Some("Bb"), Some("major"), -2),
            "B♭ major · 2 flats"
        );
        assert_eq!(
            staff_context_label(Some("F#"), Some("minor"), 3),
            "F♯ minor · 3 sharps"
        );
    }
}
