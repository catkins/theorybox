#![allow(dead_code)]
//! Teacher agent runtime.
//!
//! Owns the Rig agent lifecycle, tool registry, A2UI surface store, local
//! exercise bookkeeping, interaction waits and profile persistence. It runs on
//! a dedicated Tokio thread and talks to the GPUI workspace only through typed
//! channels, so inference and tool execution never block the UI thread.

use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt;
use rig_agent::agent::MultiTurnStreamItem;
use rig_agent::tool::{DynamicTool, ToolExecutionError};
use rig_agent::AgentBuilder;
use rig_core::completion::{GenerationOptions, Usage};
use rig_core::message::Message;
use rig_core::operation::Completion;
use rig_core::streaming::{Item, StreamEvent};
use rig_core::DynModel;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::Notify;

use crate::audio;
use crate::chord_builder::QUALITIES;
use crate::teacher::decision::{self, QuickFeedback};
use crate::teacher::exercise::{ExerciseResult, ExerciseSpec};
use crate::teacher::history::{self, ArchiveStore, LessonArchive, LessonSummary, SavedLesson};
use crate::teacher::music;
use crate::teacher::progress::{ProfileStore, StudentProgress, TeacherProfile, TranscriptEntry};
use crate::teacher::protocol::{ClientAction, Component, ServerMessage, Surface, SurfaceStore};
use crate::theory::{self, Key};

// ---------------------------------------------------------------------------
// Public channel types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum RuntimeCommand {
    UserMessage(String),
    Cancel,
    Student(StudentEvent),
    ResetSession,
    ResetProgress,
    ResumeLesson { lesson_id: String },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StudentEvent {
    ExerciseResult {
        result: ExerciseResult,
    },
    /// A meaningful wrong attempt while the exercise is still pending. Used
    /// for fast decision-model feedback; never wakes the main teacher turn.
    ExerciseAttempt {
        result: ExerciseResult,
    },
    Action {
        action: ClientAction,
    },
    TextSubmitted {
        surface_id: String,
        component_id: String,
        value: String,
    },
}

impl StudentEvent {
    pub fn exercise_id(&self) -> Option<&str> {
        match self {
            Self::ExerciseResult { result } => Some(&result.exercise_id),
            Self::ExerciseAttempt { result } => Some(&result.exercise_id),
            Self::Action { .. } => None,
            Self::TextSubmitted { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Idle,
    Thinking,
    WaitingForStudent,
    Error,
}

/// Aggregated completion-call usage for the current teacher turn. Counters are
/// `None` until the provider reports them; `requests` counts completed model
/// calls even when the provider supplied no token numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub requests: u32,
}

impl TokenUsage {
    fn add_opt(slot: &mut Option<u64>, value: Option<u64>) {
        if let Some(value) = value {
            *slot = Some(slot.unwrap_or(0).saturating_add(value));
        }
    }

    fn add_usage(&mut self, usage: &Usage) {
        self.requests = self.requests.saturating_add(1);
        Self::add_opt(&mut self.input_tokens, usage.input_tokens);
        Self::add_opt(&mut self.output_tokens, usage.output_tokens);
        Self::add_opt(&mut self.total_tokens, usage.total_tokens);
        Self::add_opt(&mut self.cached_input_tokens, usage.cached_input_tokens);
        Self::add_opt(&mut self.reasoning_tokens, usage.reasoning_tokens);
    }

    fn from_usage(usage: &Usage, requests: usize) -> Self {
        Self {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens,
            cached_input_tokens: usage.cached_input_tokens,
            reasoning_tokens: usage.reasoning_tokens,
            requests: requests as u32,
        }
    }

    pub fn reported(&self) -> bool {
        self.input_tokens.is_some()
            || self.output_tokens.is_some()
            || self.total_tokens.is_some()
            || self.cached_input_tokens.is_some()
            || self.reasoning_tokens.is_some()
    }

    pub fn display_total(&self) -> Option<u64> {
        self.total_tokens
            .or_else(|| match (self.input_tokens, self.output_tokens) {
                (Some(input), Some(output)) => Some(input.saturating_add(output)),
                (Some(input), None) => Some(input),
                (None, Some(output)) => Some(output),
                (None, None) => None,
            })
    }
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub transcript: Vec<TranscriptEntry>,
    pub surfaces: Vec<Surface>,
    pub active_surface: Option<String>,
    pub backend: String,
    pub model: String,
    pub lessons: Vec<LessonSummary>,
}

#[derive(Debug, Clone)]
pub enum AgentEvent {
    Snapshot(Snapshot),
    Status(AgentStatus),
    TurnStarted,
    TextDelta(String),
    ResetStreaming,
    ToolStarted {
        call_id: String,
        name: String,
        label: String,
        detail: String,
    },
    ToolFinished {
        call_id: String,
        name: String,
        ok: bool,
        duration_ms: u64,
        error: Option<String>,
    },
    Usage {
        usage: TokenUsage,
    },
    Surface(ServerMessage),
    ExerciseStart {
        exercise_id: String,
        spec: ExerciseSpec,
        component_id: Option<String>,
        surface_id: Option<String>,
    },
    PlayMusic {
        blocks: Vec<Vec<u8>>,
        step_secs: f32,
    },
    QuickFeedback {
        exercise_id: String,
        feedback: QuickFeedback,
    },
    TurnCompleted,
    TurnFailed(String),
    Cancelled,
}

/// Application-facing runtime handle. Cloning shares the same runtime.
#[derive(Clone)]
pub struct TeacherRuntimeHandle {
    commands: UnboundedSender<RuntimeCommand>,
    events: Arc<Mutex<std::sync::mpsc::Receiver<AgentEvent>>>,
}

impl TeacherRuntimeHandle {
    pub fn send(&self, command: RuntimeCommand) {
        let _ = self.commands.send(command);
    }

    pub fn send_message(&self, text: impl Into<String>) {
        self.send(RuntimeCommand::UserMessage(text.into()));
    }

    pub fn cancel(&self) {
        self.send(RuntimeCommand::Cancel);
    }

    pub fn send_student(&self, event: StudentEvent) {
        self.send(RuntimeCommand::Student(event));
    }

    pub fn shutdown(&self) {
        self.send(RuntimeCommand::Shutdown);
    }

    /// Non-blocking poll for the UI. Returns at most one event per call.
    pub fn try_recv(&self) -> Option<AgentEvent> {
        self.events.lock().ok()?.try_recv().ok()
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub profile_store: ProfileStore,
    pub archive_store: ArchiveStore,
    pub load_profile: bool,
    pub persist: bool,
    pub max_turns: usize,
    pub await_timeout_secs: u64,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        let max_turns = std::env::var("THEORYBOX_TEACHER_MAX_TURNS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(30)
            .clamp(2, 100);
        let await_timeout_secs = std::env::var("THEORYBOX_TEACHER_AWAIT_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(300)
            .clamp(5, 900);
        Self {
            profile_store: ProfileStore::from_env(),
            archive_store: ArchiveStore::from_env(),
            load_profile: true,
            persist: true,
            max_turns,
            await_timeout_secs,
        }
    }
}

impl RuntimeConfig {
    /// No disk persistence: used by tests and the simulator.
    pub fn ephemeral() -> Self {
        Self {
            profile_store: ProfileStore::in_memory(),
            archive_store: ArchiveStore::in_memory(),
            load_profile: false,
            persist: false,
            max_turns: 12,
            await_timeout_secs: 30,
        }
    }
}

// ---------------------------------------------------------------------------
// Runtime state
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct ActiveExercise {
    exercise_id: String,
    component_id: Option<String>,
    surface_id: Option<String>,
    spec: ExerciseSpec,
}

struct SharedState {
    surfaces: SurfaceStore,
    active_exercise: Option<ActiveExercise>,
    results: BTreeMap<String, ExerciseResult>,
    progress: StudentProgress,
    transcript: Vec<TranscriptEntry>,
    history: Vec<Message>,
    profile: TeacherProfile,
    profile_store: ProfileStore,
    archive: LessonArchive,
    archive_store: ArchiveStore,
    persist: bool,
    limits: Limits,
    /// Cached OpenCode Go credential for best-effort System One fast feedback.
    /// Captured once at runtime spawn so grading events never hit Keychain.
    decision_api_key: Option<String>,
}

#[derive(Clone)]
struct Limits {
    max_turns: usize,
    await_timeout_secs: u64,
}

impl SharedState {
    fn save(&mut self) {
        if !self.persist {
            return;
        }
        self.profile.transcript = self.transcript.clone();
        self.profile.surfaces = self.surfaces.surfaces().to_vec();
        self.profile.active_surface = self.surfaces.active_id().map(str::to_string);
        self.profile.progress = self.progress.clone();
        self.profile.active_exercise = self.active_exercise.as_ref().map(|active| {
            crate::teacher::progress::PersistedExercise {
                exercise_id: active.exercise_id.clone(),
                component_id: active.component_id.clone(),
                surface_id: active.surface_id.clone(),
                spec: active.spec.clone(),
            }
        });
        if let Err(err) = self.profile_store.save(&self.profile) {
            eprintln!("TheoryBox Teacher: couldn't save profile: {err}");
        }
    }

    fn snapshot(&self, backend: &str, model: &str) -> Snapshot {
        Snapshot {
            transcript: self.transcript.clone(),
            surfaces: self.surfaces.surfaces().to_vec(),
            active_surface: self.surfaces.active_id().map(str::to_string),
            backend: backend.to_string(),
            model: model.to_string(),
            lessons: self.archive.summaries(),
        }
    }

    fn archive_current(&mut self) {
        if self.surfaces.is_empty() && self.transcript.is_empty() {
            return;
        }
        let lesson = SavedLesson {
            id: history::new_lesson_id(),
            title: history::derive_title(
                self.surfaces.surfaces(),
                self.surfaces.active_id(),
                &self.transcript,
            ),
            updated_at_ms: crate::teacher::progress::now_ms(),
            transcript: self.transcript.clone(),
            surfaces: self.surfaces.surfaces().to_vec(),
            active_surface: self.surfaces.active_id().map(str::to_string),
        };
        self.archive.add(lesson);
        if let Err(err) = self.archive_store.save(&self.archive) {
            eprintln!("TheoryBox Teacher: couldn't save lesson history: {err}");
        }
    }

    fn reset_session(&mut self) {
        self.surfaces = SurfaceStore::default();
        self.active_exercise = None;
        self.results.clear();
        self.transcript.clear();
        self.history.clear();
        self.save();
    }

    fn resume_lesson(&mut self, lesson: SavedLesson) {
        self.surfaces = SurfaceStore::from_surfaces(lesson.surfaces, lesson.active_surface);
        self.transcript = lesson.transcript;
        self.history = rebuild_history(&self.transcript);
        self.active_exercise = None;
        self.results.clear();
        self.save();
    }
}

fn rebuild_history(transcript: &[TranscriptEntry]) -> Vec<Message> {
    use crate::teacher::progress::TranscriptRole;
    let mut history = Vec::new();
    for entry in transcript {
        if entry.text.trim().is_empty() {
            continue;
        }
        match entry.role {
            TranscriptRole::User => history.push(Message::user(entry.text.clone())),
            TranscriptRole::Assistant => history.push(Message::assistant(entry.text.clone())),
            TranscriptRole::System => history.push(Message::user(format!(
                "[student interaction] {}",
                entry.text
            ))),
        }
    }
    history
}

#[derive(Clone)]
struct EventSink {
    tx: Sender<AgentEvent>,
}

impl EventSink {
    fn emit(&self, event: AgentEvent) {
        let _ = self.tx.send(event);
    }
}

#[derive(Default)]
struct InteractionHub {
    queue: Mutex<VecDeque<StudentEvent>>,
    notify: Notify,
}

impl InteractionHub {
    fn push(&self, event: StudentEvent) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.push_back(event);
        }
        self.notify.notify_one();
    }

    fn clear(&self) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.clear();
        }
    }

    async fn wait_matching<F>(&self, predicate: F, timeout: Duration) -> Option<StudentEvent>
    where
        F: Fn(&StudentEvent) -> bool,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            {
                if let Ok(mut queue) = self.queue.lock() {
                    if let Some(pos) = queue.iter().position(&predicate) {
                        return queue.remove(pos);
                    }
                }
            }
            if tokio::time::timeout_at(deadline, &mut notified)
                .await
                .is_err()
            {
                return None;
            }
        }
    }
}

#[derive(Clone)]
struct ToolEnv {
    state: Arc<Mutex<SharedState>>,
    hub: Arc<InteractionHub>,
    sink: EventSink,
}

// ---------------------------------------------------------------------------
// Spawn entry points
// ---------------------------------------------------------------------------

/// Build the live OpenCode Go teacher runtime. The model defaults to
/// `deepseek-v4.1-flash` and can be configured in-app or with `THEORYBOX_TEACHER_MODEL`.
pub fn spawn_live(config: RuntimeConfig) -> TeacherRuntimeHandle {
    spawn_backend(config, true, move |shared, hub, sink, config| {
        let model_name = crate::teacher::settings::current_model_info().0;
        let Some(api_key) = crate::teacher::credentials::api_key_for_runtime() else {
            return Ok((
                None,
                "OpenCode Go is not configured. Open Settings and save your API key (stored in the macOS Keychain), or set OPENCODE_API_KEY.".to_string(),
                model_name,
            ));
        };
        {
            let mut guard = shared.lock().unwrap();
            guard.decision_api_key = Some(api_key.clone());
        }
        let client = rig_core::providers::opencode::go_new(api_key);
        let model = client.completion(model_name.clone());
        let backend = format!("OpenCode Go · {model_name}");
        let agent = build_agent(model, &config, shared, hub, sink);
        Ok((Some(agent), backend, model_name))
    })
}

/// Deterministic scripted backend for tests and the simulator. It uses the
/// real Rig agent loop and the real tool registry with a scripted mock model.
#[cfg(any(test, feature = "sim"))]
pub fn spawn_mock(
    script: Vec<Vec<rig_core::test_utils::MockStreamEvent>>,
    config: RuntimeConfig,
) -> TeacherRuntimeHandle {
    spawn_backend(config, false, move |shared, hub, sink, config| {
        let model = rig_core::Model::from_stream_turns(script);
        let agent = build_agent(model, &config, shared, hub, sink);
        Ok((
            Some(agent),
            "Scripted mock model".to_string(),
            crate::teacher::settings::DEFAULT_MODEL.to_string(),
        ))
    })
}

fn spawn_backend<F>(
    config: RuntimeConfig,
    quick_feedback_enabled: bool,
    build: F,
) -> TeacherRuntimeHandle
where
    F: FnOnce(
            Arc<Mutex<SharedState>>,
            Arc<InteractionHub>,
            EventSink,
            RuntimeConfig,
        ) -> Result<(Option<rig_agent::Agent>, String, String), String>
        + Send
        + 'static,
{
    let (cmd_tx, cmd_rx) = unbounded_channel();
    let (event_tx, event_rx) = std::sync::mpsc::channel();
    let events = Arc::new(Mutex::new(event_rx));

    let thread = std::thread::Builder::new()
        .name("theorybox-teacher".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = event_tx.send(AgentEvent::TurnFailed(format!(
                        "failed to start teacher runtime: {err}"
                    )));
                    return;
                }
            };
            runtime.block_on(async move {
                let mut profile = if config.load_profile {
                    config.profile_store.load()
                } else {
                    TeacherProfile::default()
                };
                let conversation_id = profile.ensure_conversation_id().to_string();
                let mut profile_store = config.profile_store.clone();
                if !config.persist {
                    profile_store = ProfileStore::in_memory();
                }
                let surfaces = SurfaceStore::from_surfaces(
                    profile.surfaces.clone(),
                    profile.active_surface.clone(),
                );
                let transcript = profile.transcript.clone();
                let progress = profile.progress.clone();
                let history = rebuild_history(&transcript);
                let archive = config.archive_store.load();
                let shared = Arc::new(Mutex::new(SharedState {
                    surfaces,
                    active_exercise: None,
                    results: BTreeMap::new(),
                    progress,
                    transcript,
                    history,
                    profile,
                    profile_store,
                    archive,
                    archive_store: config.archive_store.clone(),
                    persist: config.persist,
                    limits: Limits {
                        max_turns: config.max_turns,
                        await_timeout_secs: config.await_timeout_secs,
                    },
                    decision_api_key: None,
                }));
                let hub = Arc::new(InteractionHub::default());
                let sink = EventSink { tx: event_tx };
                let backend = build(shared.clone(), hub.clone(), sink.clone(), config.clone());
                let (agent, backend_label, model_label) = match backend {
                    Ok((agent, label, model)) => (agent, label, model),
                    Err(reason) => (
                        None,
                        reason,
                        crate::teacher::settings::DEFAULT_MODEL.to_string(),
                    ),
                };
                // Seed the loaded surfaces into the snapshot and seed the
                // runtime's history / cache key with the persisted conversation.
                let _ = conversation_id;
                let snapshot = {
                    let guard = shared.lock().unwrap();
                    guard.snapshot(&backend_label, &model_label)
                };
                sink.emit(AgentEvent::Snapshot(snapshot));
                sink.emit(AgentEvent::Status(if agent.is_some() {
                    AgentStatus::Idle
                } else {
                    AgentStatus::Error
                }));
                run_loop(
                    agent,
                    backend_label,
                    model_label,
                    shared,
                    hub,
                    sink,
                    cmd_rx,
                    quick_feedback_enabled,
                )
                .await;
            });
        })
        .expect("spawn teacher runtime thread");

    // Keep the JoinHandle alive for the process lifetime; dropping it detaches.
    drop(thread);
    TeacherRuntimeHandle {
        commands: cmd_tx,
        events,
    }
}

fn build_agent<M>(
    model: M,
    config: &RuntimeConfig,
    shared: Arc<Mutex<SharedState>>,
    hub: Arc<InteractionHub>,
    sink: EventSink,
) -> rig_agent::Agent
where
    M: Into<DynModel<Completion>>,
{
    let (preamble, cache_key) = {
        let guard = shared.lock().unwrap();
        (system_prompt(&guard), guard.profile.conversation_id.clone())
    };
    let env = ToolEnv {
        state: shared,
        hub,
        sink,
    };
    let tools = build_tools(&env);
    let mut builder = AgentBuilder::new(model)
        .preamble(preamble)
        .max_turns(config.max_turns)
        .options(GenerationOptions::new().cache_key(cache_key));
    for tool in tools {
        builder = builder.tool(tool);
    }
    builder.build()
}

// ---------------------------------------------------------------------------
// Main loop
// ---------------------------------------------------------------------------

fn maybe_spawn_quick_feedback(
    shared: &Arc<Mutex<SharedState>>,
    sink: &EventSink,
    event: &StudentEvent,
) {
    let result = match event {
        StudentEvent::ExerciseResult { result } => result.clone(),
        StudentEvent::ExerciseAttempt { result } => result.clone(),
        _ => return,
    };
    let Some(model) = decision::configured_decision_model() else {
        return;
    };
    let (api_key, spec, student_context) = {
        let guard = shared.lock().unwrap();
        let Some(api_key) = guard.decision_api_key.clone() else {
            return;
        };
        let spec = guard
            .active_exercise
            .as_ref()
            .filter(|active| active.exercise_id == result.exercise_id)
            .map(|active| active.spec.clone());
        (api_key, spec, Some(guard.progress.prompt_summary()))
    };
    let sink = sink.clone();
    tokio::spawn(async move {
        match decision::evaluate_quick_feedback(
            api_key,
            model,
            result.clone(),
            spec,
            student_context,
        )
        .await
        {
            Ok(feedback) => sink.emit(AgentEvent::QuickFeedback {
                exercise_id: result.exercise_id,
                feedback,
            }),
            Err(_) => {
                // Fast feedback is best-effort; local feedback and the main
                // teacher turn remain unaffected.
            }
        }
    });
}

fn emit_snapshot(
    shared: &Arc<Mutex<SharedState>>,
    sink: &EventSink,
    backend_label: &str,
    model_label: &str,
) {
    let snapshot = {
        let guard = shared.lock().unwrap();
        guard.snapshot(backend_label, model_label)
    };
    sink.emit(AgentEvent::Snapshot(snapshot));
    sink.emit(AgentEvent::Status(AgentStatus::Idle));
}

fn handle_reset_session(
    shared: &Arc<Mutex<SharedState>>,
    sink: &EventSink,
    backend_label: &str,
    model_label: &str,
) {
    {
        let mut guard = shared.lock().unwrap();
        guard.archive_current();
        guard.reset_session();
    }
    emit_snapshot(shared, sink, backend_label, model_label);
}

fn handle_reset_progress(
    shared: &Arc<Mutex<SharedState>>,
    sink: &EventSink,
    backend_label: &str,
    model_label: &str,
) {
    {
        let mut guard = shared.lock().unwrap();
        guard.progress = crate::teacher::progress::StudentProgress::default();
        guard.results.clear();
        guard.save();
    }
    emit_snapshot(shared, sink, backend_label, model_label);
}

fn handle_resume_lesson(
    lesson_id: &str,
    shared: &Arc<Mutex<SharedState>>,
    sink: &EventSink,
    backend_label: &str,
    model_label: &str,
) {
    {
        let mut guard = shared.lock().unwrap();
        guard.archive_current();
        if let Some(lesson) = guard.archive.take(lesson_id) {
            guard.archive_store.save(&guard.archive).ok();
            guard.resume_lesson(lesson);
        }
    }
    emit_snapshot(shared, sink, backend_label, model_label);
}

async fn run_loop(
    agent: Option<rig_agent::Agent>,
    backend_label: String,
    model_label: String,
    shared: Arc<Mutex<SharedState>>,
    hub: Arc<InteractionHub>,
    sink: EventSink,
    mut cmd_rx: UnboundedReceiver<RuntimeCommand>,
    quick_feedback_enabled: bool,
) {
    let mut turn: Option<tokio::task::JoinHandle<()>> = None;
    loop {
        if let Some(handle) = turn.as_mut() {
            tokio::select! {
                biased;
                joined = handle => {
                    turn = None;
                    if let Err(err) = joined {
                        if !err.is_cancelled() {
                            sink.emit(AgentEvent::TurnFailed(format!("teacher turn task failed: {err}")));
                            sink.emit(AgentEvent::Status(AgentStatus::Idle));
                        }
                    }
                }
                command = cmd_rx.recv() => {
                    match command {
                        None | Some(RuntimeCommand::Shutdown) => {
                            if let Some(handle) = turn.take() { handle.abort(); }
                            break;
                        }
                        Some(RuntimeCommand::Cancel) => {
                            if let Some(handle) = turn.take() { handle.abort(); }
                            hub.clear();
                            sink.emit(AgentEvent::Cancelled);
                            sink.emit(AgentEvent::Status(AgentStatus::Idle));
                        }
                        Some(RuntimeCommand::Student(event)) => {
                            record_student_event(&shared, &event);
                            if quick_feedback_enabled {
                                maybe_spawn_quick_feedback(&shared, &sink, &event);
                            }
                            if !matches!(event, StudentEvent::ExerciseAttempt { .. }) {
                                hub.push(event);
                            }
                        }
                        Some(RuntimeCommand::ResetSession) => {
                            if let Some(handle) = turn.take() {
                                handle.abort();
                            }
                            hub.clear();
                            handle_reset_session(&shared, &sink, &backend_label, &model_label);
                        }
                        Some(RuntimeCommand::ResetProgress) => {
                            if let Some(handle) = turn.take() {
                                handle.abort();
                            }
                            hub.clear();
                            handle_reset_progress(&shared, &sink, &backend_label, &model_label);
                        }
                        Some(RuntimeCommand::ResumeLesson { lesson_id }) => {
                            if let Some(handle) = turn.take() {
                                handle.abort();
                            }
                            hub.clear();
                            handle_resume_lesson(
                                &lesson_id,
                                &shared,
                                &sink,
                                &backend_label,
                                &model_label,
                            );
                        }
                        Some(RuntimeCommand::UserMessage(text)) => {
                            // Interrupt the in-flight teacher and start the new question.
                            if let Some(handle) = turn.take() { handle.abort(); }
                            hub.clear();
                            sink.emit(AgentEvent::Cancelled);
                            if let Some(handle) = start_turn(
                                &agent,
                                &backend_label,
                                text,
                                &shared,
                                &sink,
                                None,
                            ) {
                                turn = Some(handle);
                            }
                        }
                    }
                }
            }
        } else {
            let Some(command) = cmd_rx.recv().await else {
                break;
            };
            match command {
                RuntimeCommand::Shutdown => break,
                RuntimeCommand::Cancel => {
                    hub.clear();
                    sink.emit(AgentEvent::Cancelled);
                    sink.emit(AgentEvent::Status(AgentStatus::Idle));
                }
                RuntimeCommand::ResetSession => {
                    hub.clear();
                    handle_reset_session(&shared, &sink, &backend_label, &model_label);
                }
                RuntimeCommand::ResetProgress => {
                    hub.clear();
                    handle_reset_progress(&shared, &sink, &backend_label, &model_label);
                }
                RuntimeCommand::ResumeLesson { lesson_id } => {
                    hub.clear();
                    handle_resume_lesson(&lesson_id, &shared, &sink, &backend_label, &model_label);
                }
                RuntimeCommand::Student(event) => {
                    record_student_event(&shared, &event);
                    if quick_feedback_enabled {
                        maybe_spawn_quick_feedback(&shared, &sink, &event);
                    }
                    if matches!(event, StudentEvent::ExerciseAttempt { .. }) {
                        continue;
                    }
                    hub.push(event.clone());
                    // No turn is waiting: treat the meaningful interaction as a
                    // new conversational event so the teacher can respond/adapt.
                    let summary = event_summary(&event);
                    let handle = start_turn(
                        &agent,
                        &backend_label,
                        format!("[student interaction] {summary}"),
                        &shared,
                        &sink,
                        Some(TranscriptEntry::system(summary)),
                    );
                    turn = handle;
                }
                RuntimeCommand::UserMessage(text) => {
                    turn = start_turn(&agent, &backend_label, text, &shared, &sink, None);
                }
            }
        }
    }
}

fn event_summary(event: &StudentEvent) -> String {
    match event {
        StudentEvent::ExerciseResult { result } => format!(
            "Exercise {} finished with status {:?} after {} attempt(s), expected {:?}, mistakes {:?}",
            result.exercise_id, result.status, result.attempts, result.expected, result.mistakes
        ),
        StudentEvent::ExerciseAttempt { result } => format!(
            "Exercise {} wrong attempt #{}: expected {:?}, mistakes {:?}",
            result.exercise_id, result.attempts, result.expected, result.mistakes
        ),
        StudentEvent::Action { action } => format!(
            "Student action '{}' on component {}: {}",
            action.name, action.source_component_id, action.context
        ),
        StudentEvent::TextSubmitted { component_id, value, .. } => {
            format!("Student submitted '{}' in {}", value, component_id)
        }
    }
}

fn record_student_event(shared: &Arc<Mutex<SharedState>>, event: &StudentEvent) {
    if let StudentEvent::ExerciseResult { result } = event {
        let mut guard = shared.lock().unwrap();
        guard.progress.record(result);
        guard
            .results
            .insert(result.exercise_id.clone(), result.clone());
        guard.save();
    }
}

fn start_turn(
    agent: &Option<rig_agent::Agent>,
    backend_label: &str,
    user_text: String,
    shared: &Arc<Mutex<SharedState>>,
    sink: &EventSink,
    transcript_override: Option<TranscriptEntry>,
) -> Option<tokio::task::JoinHandle<()>> {
    let Some(agent) = agent.clone() else {
        // Offline/unavailable backend: explain locally, no inference.
        sink.emit(AgentEvent::TurnStarted);
        sink.emit(AgentEvent::Status(AgentStatus::Error));
        let message = format!(
            "The AI teacher isn't connected yet. {backend_label} Lessons still work with local fixtures; open Settings in the chat header to add your key or choose a model."
        );
        sink.emit(AgentEvent::TextDelta(message.clone()));
        {
            let mut guard = shared.lock().unwrap();
            if let Some(entry) = transcript_override {
                guard.transcript.push(entry);
            } else {
                guard.transcript.push(TranscriptEntry::user(user_text));
            }
            guard.transcript.push(TranscriptEntry::assistant(message));
            guard.save();
        }
        sink.emit(AgentEvent::TurnCompleted);
        return None;
    };

    let (history, limits) = {
        let mut guard = shared.lock().unwrap();
        if let Some(entry) = transcript_override {
            guard.transcript.push(entry);
        } else {
            guard
                .transcript
                .push(TranscriptEntry::user(user_text.clone()));
        }
        guard.save();
        (guard.history.clone(), guard.limits.clone())
    };
    sink.emit(AgentEvent::TurnStarted);
    sink.emit(AgentEvent::Status(AgentStatus::Thinking));
    let agent = agent.clone();
    let shared = shared.clone();
    let sink = sink.clone();
    Some(tokio::spawn(async move {
        stream_turn(agent, user_text, history, limits, shared, sink).await;
    }))
}

fn arg_str<'a>(args: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn compact_text(text: &str, max_chars: usize) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= max_chars {
        compact
    } else {
        let mut out: String = compact.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn summarize_exercise_spec(spec: &Value) -> String {
    let Some(obj) = spec.as_object() else {
        return "exercise".into();
    };
    let kind = obj
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("exercise");
    let s = |key: &str| obj.get(key).and_then(Value::as_str);
    match kind {
        "chord" => {
            let root = s("root").unwrap_or("?");
            let quality = s("quality").unwrap_or("");
            let inv = obj
                .get("inversion")
                .and_then(Value::as_u64)
                .filter(|i| *i > 0)
                .map(|i| format!(" · inv {}", i + 1))
                .unwrap_or_default();
            format!("chord {root}{quality}{inv}")
        }
        "scale" => format!(
            "scale {} {}",
            s("root").unwrap_or("?"),
            s("scale").unwrap_or("")
        ),
        "interval" => format!(
            "interval {} {} {}",
            s("interval").unwrap_or("?"),
            s("direction").unwrap_or("above"),
            s("root").unwrap_or("?")
        ),
        "progression" => format!(
            "progression {} {}",
            s("key").unwrap_or("?"),
            s("progression").unwrap_or("built-in")
        ),
        "ear_training" => format!(
            "ear training {} {}",
            s("kind").unwrap_or("?"),
            s("target").unwrap_or("")
        ),
        _ => kind.to_string(),
    }
}

fn describe_tool_call(
    name: &str,
    args: &serde_json::Map<String, Value>,
    invalid_arguments: Option<&str>,
) -> (String, String) {
    let some_str = |key: &str| arg_str(args, key).unwrap_or("").to_string();
    let surface = some_str("surfaceId");
    match name {
        "create_surface" => (
            "Creating the lesson surface".into(),
            if surface.is_empty() {
                "new surface".into()
            } else {
                format!("surface {surface}")
            },
        ),
        "update_components" => {
            let count = args
                .get("components")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            (
                "Building lesson components".into(),
                if surface.is_empty() {
                    format!("{count} component{}", if count == 1 { "" } else { "s" })
                } else {
                    format!(
                        "{count} component{} on {surface}",
                        if count == 1 { "" } else { "s" }
                    )
                },
            )
        }
        "update_data_model" => {
            let path = arg_str(args, "path").unwrap_or("/");
            (
                "Updating the lesson feedback".into(),
                format!(
                    "{path}{}",
                    if surface.is_empty() {
                        String::new()
                    } else {
                        format!(" on {surface}")
                    }
                ),
            )
        }
        "delete_surface" => (
            "Clearing a lesson surface".into(),
            if surface.is_empty() {
                "surface".into()
            } else {
                surface
            },
        ),
        "start_exercise" => {
            let exercise_id = some_str("exerciseId");
            let spec = args
                .get("spec")
                .map(summarize_exercise_spec)
                .unwrap_or_else(|| "exercise".into());
            (
                "Setting up an exercise".into(),
                if exercise_id.is_empty() {
                    spec
                } else {
                    format!("{spec} · {exercise_id}")
                },
            )
        }
        "await_interaction" => {
            let exercise_id = some_str("exerciseId");
            let timeout = args.get("timeoutSecs").and_then(Value::as_u64);
            let detail = match (exercise_id.is_empty(), timeout) {
                (false, Some(t)) => format!("{exercise_id} · up to {t}s"),
                (false, None) => exercise_id,
                (true, Some(t)) => format!("surface interaction · up to {t}s"),
                (true, None) => "listening for your answer".into(),
            };
            ("Waiting for your answer".into(), detail)
        }
        "play_music" => {
            let notes = args
                .get("notes")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            let chords = args
                .get("chords")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            let step_ms = args
                .get("stepMs")
                .and_then(Value::as_u64)
                .or_else(|| {
                    args.get("stepSecs")
                        .and_then(Value::as_f64)
                        .map(|s| (s * 1000.0).round() as u64)
                })
                .unwrap_or(700);
            let detail = if args.get("progression").is_some() {
                format!("progression demo · {step_ms} ms")
            } else if chords > 0 {
                format!(
                    "{chords} chord{} · {step_ms} ms",
                    if chords == 1 { "" } else { "s" }
                )
            } else if notes > 0 {
                format!(
                    "{notes} note{} · {step_ms} ms",
                    if notes == 1 { "" } else { "s" }
                )
            } else {
                "audio demo".into()
            };
            ("Preparing an audio demo".into(), detail)
        }
        "query_theory" => {
            let kind = some_str("kind");
            let parts: Vec<String> = [
                "root",
                "key",
                "quality",
                "scale",
                "mode",
                "interval",
                "direction",
                "progression",
            ]
            .iter()
            .filter_map(|key| arg_str(args, key).map(str::to_string))
            .collect();
            let detail = if parts.is_empty() {
                kind
            } else {
                format!("{kind} · {}", parts.join(" "))
            };
            ("Checking music theory".into(), detail)
        }
        "get_exercise_results" => ("Reviewing exercise results".into(), some_str("exerciseId")),
        "get_student_progress" => (
            "Reviewing your progress".into(),
            "strengths & recurring mistakes".into(),
        ),
        other => {
            let detail = if let Some(invalid) = invalid_arguments {
                compact_text(invalid, 60)
            } else {
                compact_text(&Value::Object(args.clone()).to_string(), 60)
            };
            (format!("Using {other}"), detail)
        }
    }
}

fn tool_result_error_text(tool_result: &rig_core::message::ToolResult) -> Option<String> {
    if !tool_result.is_error {
        return None;
    }
    let text = tool_result
        .content
        .iter()
        .map(|content| content.to_text("[image]"))
        .collect::<Vec<_>>()
        .join(" ");
    let compact = compact_text(&text, 140);
    Some(if compact.is_empty() {
        "tool call failed".into()
    } else {
        compact
    })
}

async fn stream_turn(
    agent: rig_agent::Agent,
    user_text: String,
    history: Vec<Message>,
    limits: Limits,
    shared: Arc<Mutex<SharedState>>,
    sink: EventSink,
) {
    let mut stream = agent
        .prompt(user_text)
        .history(history)
        .max_turns(limits.max_turns)
        .max_invalid_tool_call_retries(2)
        .max_consecutive_malformed_tool_calls(Some(2))
        .stream();
    let mut streamed = String::new();
    let mut final_response = None;
    let mut token_usage = TokenUsage::default();
    let mut tool_started: std::collections::HashMap<String, Instant> =
        std::collections::HashMap::new();
    while let Some(item) = stream.next().await {
        match item {
            Ok(MultiTurnStreamItem::StreamAssistantItem(Item::Event(StreamEvent::Text {
                text,
                ..
            }))) => {
                streamed.push_str(&text);
                sink.emit(AgentEvent::TextDelta(text));
            }
            Ok(MultiTurnStreamItem::StreamAssistantItem(_)) => {}
            Ok(MultiTurnStreamItem::CompletionCall(call)) => {
                token_usage.add_usage(&call.usage);
                sink.emit(AgentEvent::Usage { usage: token_usage });
            }
            Ok(MultiTurnStreamItem::ToolExecutionStarted { tool_call, .. }) => {
                let call_id = tool_call.id.to_string();
                let name = tool_call.function.name.to_string();
                let (label, detail) = describe_tool_call(
                    &name,
                    &tool_call.function.arguments,
                    tool_call.function.invalid_arguments.as_deref(),
                );
                tool_started.insert(call_id.clone(), Instant::now());
                sink.emit(AgentEvent::ToolStarted {
                    call_id,
                    name,
                    label,
                    detail,
                });
            }
            Ok(MultiTurnStreamItem::ToolResult { tool_result, .. }) => {
                let call_id = tool_result.call.to_string();
                let duration_ms = tool_started
                    .remove(&call_id)
                    .map(|started| started.elapsed().as_millis() as u64)
                    .unwrap_or(0);
                sink.emit(AgentEvent::ToolFinished {
                    call_id,
                    name: tool_result.name.to_string(),
                    ok: !tool_result.is_error,
                    duration_ms,
                    error: tool_result_error_text(&tool_result),
                });
            }
            Ok(MultiTurnStreamItem::ModelTurnRetried { .. }) => {
                streamed.clear();
                sink.emit(AgentEvent::ResetStreaming);
            }
            Ok(MultiTurnStreamItem::FinalResponse(response)) => {
                final_response = Some(response);
            }
            Ok(_) => {}
            Err(err) => {
                let raw = err.to_string();
                let message = if raw.contains("max turns") {
                    format!(
                        "The teacher reached its per-reply tool-call budget ({} turns). The lesson so far is still saved — ask it to continue, or raise THEORYBOX_TEACHER_MAX_TURNS.",
                        limits.max_turns
                    )
                } else {
                    format!("Teacher request failed: {raw}")
                };
                sink.emit(AgentEvent::TurnFailed(message));
                sink.emit(AgentEvent::Status(AgentStatus::Idle));
                return;
            }
        }
    }
    if let Some(response) = final_response {
        let final_usage = TokenUsage::from_usage(
            &response.usage(),
            response.requests().max(token_usage.requests as usize),
        );
        token_usage = if final_usage.reported() || final_usage.requests > 0 {
            final_usage
        } else {
            token_usage
        };
        sink.emit(AgentEvent::Usage { usage: token_usage });
        let final_text = response.output();
        if streamed.is_empty() && !final_text.trim().is_empty() {
            streamed = final_text.clone();
            sink.emit(AgentEvent::TextDelta(final_text.clone()));
        }
        let mut guard = shared.lock().unwrap();
        guard.history = response.messages.clone();
        let stored = if streamed.trim().is_empty() {
            final_text
        } else {
            streamed
        };
        if !stored.trim().is_empty() {
            guard.transcript.push(TranscriptEntry::assistant(stored));
        }
        guard.save();
        drop(guard);
        sink.emit(AgentEvent::TurnCompleted);
        sink.emit(AgentEvent::Status(AgentStatus::Idle));
    } else {
        sink.emit(AgentEvent::TurnFailed(
            "Teacher run ended without a final response.".into(),
        ));
        sink.emit(AgentEvent::Status(AgentStatus::Idle));
    }
}

// ---------------------------------------------------------------------------
// System prompt
// ---------------------------------------------------------------------------

fn system_prompt(shared: &SharedState) -> String {
    let progress = shared.progress.prompt_summary();
    let lesson_state = if shared.surfaces.surfaces().is_empty() {
        "No lesson surface exists yet.".to_string()
    } else {
        let ids = shared
            .surfaces
            .surfaces()
            .iter()
            .map(|s| format!("'{}' ({} components)", s.id, s.components.len()))
            .collect::<Vec<_>>()
            .join(", ");
        format!("Existing lesson surfaces: {ids}.")
    };
    format!(
        r#"You are TheoryBox's AI music teacher: a patient, encouraging, expert music theory tutor running inside a native macOS music-theory trainer.

You compose interactive lessons from a constrained native component catalogue using the provided tools. The lesson surface is the primary teaching canvas and now fills the full-width main panel; the conversation appears in a dock below it. Put detailed explanations, reference material, comparisons, examples and practice into the lesson surface using Heading, Text, Callout, Card and Row/Column layouts plus the music components (ChordDiagram, ScaleDiagram, Staff, Progression, Piano, CircleOfFifths, Tonnetz, Playback) and Timeline for narrative arcs, history and form. Keep conversational replies concise and complementary: a short framing or feedback note (usually 1–3 short paragraphs), the key takeaway, and a clear next step — don't duplicate a long theory essay in chat when it belongs in the lesson surface.

Conversational replies and Text/Callout/Feedback component copy render as Markdown (bold, italics, headings, bullet/numbered lists, inline code, code blocks, blockquotes, tables, links). Use it for scannable structure without over-formatting.

Tool-efficiency rules:
- Build a complete lesson in one create_surface followed by one update_components call containing all components (plus one update_data_model if needed). Batch independent tool calls in the same assistant turn.
- Avoid piecemeal one-component-per-turn construction, repetitive query_theory calls, or rebuilding the entire lesson when a targeted update_components/update_data_model suffices.
- Prefer visual structure over prose walls: comparisons in a Row of Cards/ChordDiagrams, a Piano for highlighted tones, a Staff for melodies/notation, a Progression for Roman-numeral progressions, Timeline for stories/history, Playback for demonstrations, and an exercise component for practice. ChordDiagram, ScaleDiagram, Progression, Staff and Playback all have built-in Play buttons; don't create separate play buttons for them.
- Rich lessons: use ChordDiagram for chord construction comparisons, Progression to show functional harmony and voice-leading stories, Staff for melodies and chord/scale notation, and Timeline for historical context or step-by-step narrative. Mix at most a few large visual components with concise Markdown explanations so the surface remains scannable.
- Melodies and key signatures: when using Staff with notes (melody) or chords, always pass `key` (and `mode` when minor), plus `timeSignature` when it helps; scales derive their key signature automatically. Use conventional ASCII spellings such as "Bb" and "F#" in note/key/component names — the renderer converts them to proper ♭/♯ glyphs everywhere in the UI. Never write curly quotes or unicode accidentals inside music data fields.
- Detailed reference material should live in the surface's Text/Callout/Cards; chat messages should stay focused and conversational.

The app owns all deterministic music theory, chord/scale spelling, MIDI parsing, scoring and audio playback. Never invent note spellings or validate answers yourself — call query_theory when you need authoritative theory, and let exercises evaluate the student locally.

Teaching workflow:
1. Explain clearly and conversationally. Keep each message focused and readable; use headings, short paragraphs, callouts and examples.
2. Build the lesson surface with create_surface + update_components using the catalogue below. Update individual components by id with update_components to add hints, change examples or adapt the lesson rather than rebuilding everything.
3. For active practice, call start_exercise with a typed exercise spec, then call await_interaction with that exerciseId. While await_interaction waits, the app handles MIDI and local feedback without using inference. When it returns an ExerciseResult, examine expected/attempts/mistakes/unexpected/missing and adapt: explain the specific confusion, show a contrasting example, then offer a new exercise.
4. Use play_music to demonstrate notes, chords or progressions audibly.
5. Use get_student_progress to personalise pacing and revisit recurring mistakes.
6. Buttons can emit registered actions (ask, continue, hint, next, play, retry, select, show_hint, skip, submit). hint/retry/skip/play have built-in local behaviour; others wake you with a student action event.

Rules:
- Only build lessons through tools. Do not emit raw JSON as the lesson; use create_surface/update_components/update_data_model.
- Every surface needs a component with id "root" (Column, Row or Card) and all components must be reachable from root.
- Use stable ids so student state survives incremental updates. Keep exercises in dedicated exercise components whose id matches (or whose exerciseId matches) the exercise id passed to start_exercise.
- An exercise spec is an object with a "type" field: chord {{root, quality, inversion?, show_hints?, prompt?}}, scale {{root, scale, drill?, degree?, show_hints?, prompt?}}, interval {{root, interval, direction?, show_hints?, prompt?}}, progression {{key, mode?, progression?, progression_index?, show_hints?, prompt?}}, or ear_training {{kind, root?, target?, show_hints?, prompt?}}.
- Never hardcode a lesson-specific flow in the app; compose each lesson dynamically from reusable components.
- Give the student a chance to respond; do not call await_interaction unless you have actually started an exercise or shown an interactive surface that will produce an action.
- Keep generated trees small and purposeful. Malformed/oversized updates are rejected atomically and reported back to you — correct the payload and retry.

{catalog}

Current state: {lesson_state}
{progress}"#,
        catalog = crate::teacher::protocol::catalog_prompt(),
        lesson_state = lesson_state,
        progress = progress,
    )
}

// ---------------------------------------------------------------------------
// Tool registry
// ---------------------------------------------------------------------------

fn tool_err(message: impl Into<String>) -> ToolExecutionError {
    ToolExecutionError::invalid_args(message)
}

fn build_tools(env: &ToolEnv) -> Vec<DynamicTool> {
    let mut tools: Vec<DynamicTool> = Vec::new();

    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "create_surface",
                "Create a new lesson surface. Call this before update_components for a new surfaceId.",
                move |args: CreateSurfaceArgs| {
                    let env = env.clone();
                    async move { tool_create_surface(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "update_components",
                "Add or replace components on an existing surface. Updates are validated atomically; malformed payloads leave the previous lesson untouched and return an error to correct.",
                move |args: UpdateComponentsArgs| {
                    let env = env.clone();
                    async move { tool_update_components(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "update_data_model",
                "Update bound data for a surface at a JSON Pointer path. Omit value (or pass null) to remove the key; use path '/' with an object to replace the model.",
                move |args: UpdateDataModelArgs| {
                    let env = env.clone();
                    async move { tool_update_data_model(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "delete_surface",
                "Delete a lesson surface by surfaceId.",
                move |args: DeleteSurfaceArgs| {
                    let env = env.clone();
                    async move { tool_delete_surface(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "start_exercise",
                "Configure and activate a locally evaluated exercise. The surface should include a matching exercise component (component id or exerciseId equal to exerciseId). Call await_interaction afterwards to receive the result.",
                move |args: StartExerciseArgs| {
                    let env = env.clone();
                    async move { tool_start_exercise(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "await_interaction",
                "Suspend this turn until the student completes/skips an exercise or triggers a surface action (or timeout). Uses no inference tokens while waiting. Returns the structured student event.",
                move |args: AwaitInteractionArgs| {
                    let env = env.clone();
                    async move { tool_await_interaction(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "get_exercise_results",
                "Read stored exercise results, optionally for one exerciseId. Returns status, expected answers, attempts, elapsed_ms and structured mistakes.",
                move |args: GetExerciseResultsArgs| {
                    let env = env.clone();
                    async move { tool_get_exercise_results(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "play_music",
                "Demonstrate audio locally: sequential notes, chord blocks, or a theory progression. The app synthesizes and plays the sound.",
                move |args: PlayMusicArgs| {
                    let env = env.clone();
                    async move { tool_play_music(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "query_theory",
                "Get authoritative music theory data from TheoryBox's engine. kind: chord (root, quality), scale (root, scale), key (root, mode), interval (root, interval, direction), roman (root/key, mode, degree 1-7), progression (root/key, mode, progression or progression_index), circle_of_fifths.",
                move |args: QueryTheoryArgs| {
                    let env = env.clone();
                    async move { tool_query_theory(env, args).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    {
        let env = env.clone();
        tools.push(
            DynamicTool::typed(
                "get_student_progress",
                "Retrieve historical learning performance: completed/skipped counts, attempts, recurring mistakes, strengths/weaknesses by exercise kind and recent results.",
                move |_args: EmptyArgs| {
                    let env = env.clone();
                    async move { tool_get_student_progress(env).await }
                },
            )
            .expect("valid tool name"),
        );
    }
    tools
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct EmptyArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct CreateSurfaceArgs {
    #[serde(alias = "surface_id")]
    surface_id: String,
    #[serde(default, alias = "catalog_id")]
    catalog_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct UpdateComponentsArgs {
    #[serde(alias = "surface_id")]
    surface_id: String,
    components: Vec<Component>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct UpdateDataModelArgs {
    #[serde(alias = "surface_id")]
    surface_id: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    value: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct DeleteSurfaceArgs {
    #[serde(alias = "surface_id")]
    surface_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct StartExerciseArgs {
    #[serde(alias = "exercise_id")]
    exercise_id: String,
    #[serde(default, alias = "surface_id")]
    surface_id: Option<String>,
    #[serde(default, alias = "component_id")]
    component_id: Option<String>,
    spec: ExerciseSpec,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct AwaitInteractionArgs {
    #[serde(default, alias = "exercise_id")]
    exercise_id: Option<String>,
    #[serde(default, alias = "timeout_secs")]
    timeout_secs: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct GetExerciseResultsArgs {
    #[serde(default, alias = "exercise_id")]
    exercise_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct PlayMusicArgs {
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default)]
    chords: Vec<Vec<String>>,
    #[serde(default, alias = "step_ms")]
    step_ms: Option<u32>,
    #[serde(default, alias = "step_secs")]
    step_secs: Option<f32>,
    #[serde(default)]
    progression: Option<PlayProgressionArgs>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct PlayProgressionArgs {
    root: Option<String>,
    key: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    progression: Option<String>,
    #[serde(default, alias = "progression_index")]
    progression_index: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct QueryTheoryArgs {
    /// chord | scale | key | interval | roman | progression | circle_of_fifths
    kind: String,
    #[serde(default)]
    root: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    quality: Option<String>,
    #[serde(default)]
    scale: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    interval: Option<String>,
    #[serde(default)]
    direction: Option<String>,
    /// 1-based scale degree for Roman numeral queries.
    #[serde(default)]
    degree: Option<usize>,
    #[serde(default)]
    progression: Option<String>,
    #[serde(default, alias = "progression_index")]
    progression_index: Option<usize>,
}

fn tool_create_surface(
    env: ToolEnv,
    args: CreateSurfaceArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        let catalog = args
            .catalog_id
            .unwrap_or_else(|| crate::teacher::protocol::CATALOG_ID.to_string());
        let message = ServerMessage::create(args.surface_id.clone(), catalog);
        let mut guard = env.state.lock().unwrap();
        let applied = guard
            .surfaces
            .apply(&message)
            .map_err(|err| tool_err(err.to_string()))?;
        guard.save();
        drop(guard);
        env.sink.emit(AgentEvent::Surface(message));
        Ok(json!({
            "ok": true,
            "surfaceId": applied.surface_id,
            "components": applied.component_count
        }))
    }
}

fn tool_update_components(
    env: ToolEnv,
    args: UpdateComponentsArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        let message = ServerMessage::update_components(args.surface_id.clone(), args.components);
        let mut guard = env.state.lock().unwrap();
        let applied = guard.surfaces.apply(&message).map_err(|err| {
            tool_err(format!(
                "A2UI validation failed ({}): {}",
                err.code, err.message
            ))
        })?;
        guard.save();
        drop(guard);
        env.sink.emit(AgentEvent::Surface(message));
        Ok(json!({
            "ok": true,
            "surfaceId": applied.surface_id,
            "componentCount": applied.component_count
        }))
    }
}

fn tool_update_data_model(
    env: ToolEnv,
    args: UpdateDataModelArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        let message =
            ServerMessage::update_data(args.surface_id.clone(), args.path.clone(), args.value);
        let mut guard = env.state.lock().unwrap();
        let applied = guard
            .surfaces
            .apply(&message)
            .map_err(|err| tool_err(err.to_string()))?;
        guard.save();
        drop(guard);
        env.sink.emit(AgentEvent::Surface(message));
        Ok(json!({
            "ok": true,
            "surfaceId": applied.surface_id,
            "path": args.path
        }))
    }
}

fn tool_delete_surface(
    env: ToolEnv,
    args: DeleteSurfaceArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        let message = ServerMessage::delete(args.surface_id.clone());
        let mut guard = env.state.lock().unwrap();
        let applied = guard
            .surfaces
            .apply(&message)
            .map_err(|err| tool_err(err.to_string()))?;
        guard.save();
        drop(guard);
        env.sink.emit(AgentEvent::Surface(message));
        Ok(json!({"ok": true, "surfaceId": applied.surface_id}))
    }
}

fn tool_start_exercise(
    env: ToolEnv,
    args: StartExerciseArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        args.spec.validate().map_err(tool_err)?;
        // Validate by constructing the deterministic exercise once.
        crate::teacher::exercise::Exercise::new(args.exercise_id.clone(), args.spec.clone())
            .map_err(tool_err)?;
        {
            let mut guard = env.state.lock().unwrap();
            guard.active_exercise = Some(ActiveExercise {
                exercise_id: args.exercise_id.clone(),
                component_id: args.component_id.clone(),
                surface_id: args.surface_id.clone(),
                spec: args.spec.clone(),
            });
            guard.save();
        }
        env.sink.emit(AgentEvent::ExerciseStart {
            exercise_id: args.exercise_id.clone(),
            spec: args.spec,
            component_id: args.component_id,
            surface_id: args.surface_id,
        });
        Ok(json!({
            "ok": true,
            "exerciseId": args.exercise_id,
            "message": "Exercise activated. Call await_interaction to wait for the student."
        }))
    }
}

fn tool_await_interaction(
    env: ToolEnv,
    args: AwaitInteractionArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        let timeout_secs = args
            .timeout_secs
            .unwrap_or(env.state.lock().unwrap().limits.await_timeout_secs)
            .clamp(1, 900);
        env.sink
            .emit(AgentEvent::Status(AgentStatus::WaitingForStudent));
        let exercise_filter = args.exercise_id.clone();
        let event = env
            .hub
            .wait_matching(
                move |event| match &exercise_filter {
                    Some(id) => match event {
                        // Surface actions/input are meaningful interruptions too,
                        // so the teacher can answer a question mid-exercise.
                        StudentEvent::ExerciseResult { result } => result.exercise_id == *id,
                        StudentEvent::ExerciseAttempt { .. } => false,
                        StudentEvent::Action { .. } | StudentEvent::TextSubmitted { .. } => true,
                    },
                    None => true,
                },
                Duration::from_secs(timeout_secs),
            )
            .await;
        env.sink.emit(AgentEvent::Status(AgentStatus::Thinking));
        match event {
            Some(event) => {
                let value = serde_json::to_value(&event)
                    .map_err(|err| ToolExecutionError::other(format!("serialize event: {err}")))?;
                Ok(json!({"status": "interaction", "event": value}))
            }
            None => Ok(json!({
                "status": "timeout",
                "message": format!("No student interaction arrived within {timeout_secs}s.")
            })),
        }
    }
}

fn tool_get_exercise_results(
    env: ToolEnv,
    args: GetExerciseResultsArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        let guard = env.state.lock().unwrap();
        if let Some(id) = args.exercise_id {
            return Ok(match guard.results.get(&id) {
                Some(result) => json!({"ok": true, "result": result}),
                None => json!({
                    "ok": true,
                    "result": null,
                    "message": format!("No result recorded yet for exercise '{id}'.")
                }),
            });
        }
        let results: Vec<&ExerciseResult> = guard.results.values().collect();
        let active = guard.active_exercise.as_ref().map(|a| {
            json!({
                "exercise_id": a.exercise_id,
                "spec": a.spec,
                "has_result": guard.results.contains_key(&a.exercise_id)
            })
        });
        Ok(json!({"ok": true, "results": results, "active": active}))
    }
}

fn tool_play_music(
    env: ToolEnv,
    args: PlayMusicArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        let blocks = if let Some(prog) = &args.progression {
            let root = prog
                .root
                .as_deref()
                .or(prog.key.as_deref())
                .ok_or_else(|| tool_err("progression playback needs 'key' or 'root'"))?;
            let root_pc =
                music::tonic_pc(root).ok_or_else(|| tool_err(format!("invalid key '{root}'")))?;
            let mode = match prog.mode.as_deref().unwrap_or("major") {
                "major" => theory::Mode::Major,
                "minor" => theory::Mode::Minor,
                other => return Err(tool_err(format!("invalid mode '{other}'"))),
            };
            let index = music::progression_index(
                mode,
                prog.progression.as_deref().unwrap_or(""),
                prog.progression_index,
            )
            .ok_or_else(|| tool_err("unknown progression"))?;
            let key = match mode {
                theory::Mode::Major => Key::major(root_pc),
                theory::Mode::Minor => Key::minor(root_pc),
            };
            let progression = &theory::progressions_for(mode)[index];
            progression
                .degrees
                .iter()
                .map(|degree| audio::pcs_to_midi(&theory::chord_in_key(&key, *degree).pcs))
                .collect::<Vec<_>>()
        } else {
            let blocks = music::parse_note_blocks(&args.notes, &args.chords).map_err(tool_err)?;
            if blocks.is_empty() {
                return Err(tool_err("play_music needs notes, chords or progression"));
            }
            blocks
        };
        if blocks.len() > 64 || blocks.iter().any(|b| b.len() > 8 || b.is_empty()) {
            return Err(tool_err(
                "play_music is too large or has an empty chord block",
            ));
        }
        let step_secs = if let Some(ms) = args.step_ms {
            (ms as f32 / 1000.0).clamp(0.05, 5.0)
        } else if let Some(secs) = args.step_secs {
            secs.clamp(0.05, 5.0)
        } else if args.chords.len() + usize::from(args.progression.is_some()) > 0 {
            0.8
        } else {
            0.42
        };
        env.sink.emit(AgentEvent::PlayMusic {
            blocks: blocks.clone(),
            step_secs,
        });
        Ok(json!({
            "ok": true,
            "blockCount": blocks.len(),
            "stepSecs": step_secs
        }))
    }
}

fn tool_query_theory(
    _env: ToolEnv,
    args: QueryTheoryArgs,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move { query_theory_impl(args) }
}

fn query_theory_impl(args: QueryTheoryArgs) -> Result<Value, ToolExecutionError> {
    {
        let kind = args.kind.trim().to_ascii_lowercase();
        match kind.as_str() {
            "chord" => {
                let root = args
                    .root
                    .as_deref()
                    .ok_or_else(|| tool_err("chord query needs root"))?;
                let quality = args
                    .quality
                    .as_deref()
                    .ok_or_else(|| tool_err("chord query needs quality"))?;
                let q = music::quality_index(quality)
                    .ok_or_else(|| tool_err(format!("unknown quality '{quality}'")))?;
                let root_pc = music::note_pc(root)
                    .ok_or_else(|| tool_err(format!("invalid root '{root}'")))?;
                let (pcs, names, name) =
                    music::chord_info(root, q).ok_or_else(|| tool_err("invalid chord"))?;
                let quality_info = &QUALITIES[q];
                let intervals: Vec<u8> = quality_info.intervals.to_vec();
                Ok(json!({
                    "kind": "chord",
                    "name": name,
                    "root": root,
                    "root_pitch_class": root_pc,
                    "quality": quality_info.name,
                    "suffix": quality_info.suffix,
                    "notes": names,
                    "pitch_classes": pcs,
                    "intervals": intervals,
                    "formula": music::chord_formula(q),
                    "voiced_midi": crate::chord_builder::voiced_midi(root_pc, quality_info.intervals, 0),
                }))
            }
            "scale" => {
                let root = args
                    .root
                    .as_deref()
                    .ok_or_else(|| tool_err("scale query needs root"))?;
                let scale_name = args
                    .scale
                    .as_deref()
                    .ok_or_else(|| tool_err("scale query needs scale"))?;
                let si = music::scale_index(scale_name)
                    .ok_or_else(|| tool_err(format!("unknown scale '{scale_name}'")))?;
                let root_pc = music::note_pc(root)
                    .ok_or_else(|| tool_err(format!("invalid root '{root}'")))?;
                let scale = &theory::SCALES[si];
                let (scale_root, notes) =
                    music::scale_info(root, si).ok_or_else(|| tool_err("invalid scale"))?;
                Ok(json!({
                    "kind": "scale",
                    "root": scale_root,
                    "scale": scale.name,
                    "notes": notes,
                    "pitch_classes": theory::scale_pcs(root_pc, scale),
                    "intervals": scale.intervals,
                    "step_pattern": scale.pattern(),
                }))
            }
            "key" => {
                let root = args
                    .root
                    .as_deref()
                    .or(args.key.as_deref())
                    .ok_or_else(|| tool_err("key query needs root"))?;
                let mode = match args.mode.as_deref().unwrap_or("major") {
                    "major" => theory::Mode::Major,
                    "minor" => theory::Mode::Minor,
                    other => return Err(tool_err(format!("invalid mode '{other}'"))),
                };
                let key = Key {
                    tonic: music::tonic_pc(root)
                        .or_else(|| music::note_pc(root))
                        .ok_or_else(|| tool_err(format!("invalid root '{root}'")))?,
                    mode,
                };
                let chords: Vec<Value> = (0..7)
                    .map(|d| {
                        let chord = theory::chord_in_key(&key, d);
                        json!({"roman": chord.roman, "name": chord.name, "notes": chord.note_names})
                    })
                    .collect();
                Ok(json!({
                    "kind": "key",
                    "key": key.label(),
                    "tonic": key.name(),
                    "mode": match mode { theory::Mode::Major => "major", theory::Mode::Minor => "minor" },
                    "scale_notes": key.scale_note_names(),
                    "scale_pitch_classes": key.scale_pcs(),
                    "diatonic_chords": chords,
                }))
            }
            "interval" => {
                let root = args
                    .root
                    .as_deref()
                    .ok_or_else(|| tool_err("interval query needs root"))?;
                let interval_name = args
                    .interval
                    .as_deref()
                    .ok_or_else(|| tool_err("interval query needs interval"))?;
                let root_pc = music::note_pc(root)
                    .ok_or_else(|| tool_err(format!("invalid root '{root}'")))?;
                let i = music::interval_index(interval_name)
                    .ok_or_else(|| tool_err(format!("unknown interval '{interval_name}'")))?;
                let (name, semitones) =
                    music::interval(i).ok_or_else(|| tool_err("invalid interval"))?;
                let up = args.direction.as_deref() != Some("below");
                let target_pc = if up {
                    (root_pc + semitones) % 12
                } else {
                    (root_pc + 12 - semitones % 12) % 12
                };
                let key = Key::major(root_pc);
                let root_name = key.spell_pc(root_pc).to_string();
                let target_name = key.spell_pc(target_pc).to_string();
                let notes = if up {
                    vec![root_name.clone(), target_name.clone()]
                } else {
                    vec![target_name.clone(), root_name.clone()]
                };
                Ok(json!({
                    "kind": "interval",
                    "name": name,
                    "semitones": semitones,
                    "direction": if up { "above" } else { "below" },
                    "root": root_name,
                    "target": target_name,
                    "notes_low_to_high": notes,
                }))
            }
            "roman" => {
                let root = args
                    .root
                    .as_deref()
                    .or(args.key.as_deref())
                    .ok_or_else(|| tool_err("roman query needs root/key"))?;
                let mode = match args.mode.as_deref().unwrap_or("major") {
                    "major" => theory::Mode::Major,
                    "minor" => theory::Mode::Minor,
                    other => return Err(tool_err(format!("invalid mode '{other}'"))),
                };
                let tonic = music::tonic_pc(root)
                    .or_else(|| music::note_pc(root))
                    .ok_or_else(|| tool_err(format!("invalid root '{root}'")))?;
                let degree = args.degree.unwrap_or(1);
                if !(1..=7).contains(&degree) {
                    return Err(tool_err("degree must be 1-7"));
                }
                let key = Key { tonic, mode };
                let chord = theory::chord_in_key(&key, degree - 1);
                Ok(json!({
                    "kind": "roman",
                    "key": key.label(),
                    "degree": degree,
                    "roman": chord.roman,
                    "name": chord.name,
                    "notes": chord.note_names,
                    "pitch_classes": chord.pcs,
                }))
            }
            "progression" => {
                let root = args
                    .root
                    .as_deref()
                    .or(args.key.as_deref())
                    .ok_or_else(|| tool_err("progression query needs root/key"))?;
                let mode = match args.mode.as_deref().unwrap_or("major") {
                    "major" => theory::Mode::Major,
                    "minor" => theory::Mode::Minor,
                    other => return Err(tool_err(format!("invalid mode '{other}'"))),
                };
                let tonic = music::tonic_pc(root)
                    .or_else(|| music::note_pc(root))
                    .ok_or_else(|| tool_err(format!("invalid root '{root}'")))?;
                let index = music::progression_index(
                    mode,
                    args.progression.as_deref().unwrap_or(""),
                    args.progression_index,
                )
                .ok_or_else(|| tool_err("unknown progression"))?;
                let key = Key { tonic, mode };
                let progression = &theory::progressions_for(mode)[index];
                let chords: Vec<Value> = progression
                    .degrees
                    .iter()
                    .map(|d| {
                        let chord = theory::chord_in_key(&key, *d);
                        json!({"roman": chord.roman, "name": chord.name, "notes": chord.note_names, "pitch_classes": chord.pcs})
                    })
                    .collect();
                Ok(json!({
                    "kind": "progression",
                    "key": key.label(),
                    "name": progression.name,
                    "chords": chords,
                }))
            }
            "circle_of_fifths" => {
                let majors: Vec<String> = theory::CIRCLE_OF_FIFTHS
                    .iter()
                    .map(|pc| Key::major(*pc).name())
                    .collect();
                Ok(json!({
                    "kind": "circle_of_fifths",
                    "clockwise_major_tonics": majors,
                    "clockwise_pitch_classes": theory::CIRCLE_OF_FIFTHS,
                    "relationships": "Each step clockwise adds a sharp / removes a flat; adjacent keys are perfect fifths apart. Relative minor is three semitones below each major tonic."
                }))
            }
            other => Err(tool_err(format!("unknown query_theory kind '{other}'"))),
        }
    }
}

fn tool_get_student_progress(
    env: ToolEnv,
) -> impl std::future::Future<Output = Result<Value, ToolExecutionError>> {
    async move {
        let guard = env.state.lock().unwrap();
        Ok(guard.progress.summary())
    }
}

// Keep unused imports used in non-test builds while the scripted helpers live
// behind cfg(test/sim).
#[cfg(any(test, feature = "sim"))]
pub mod mock {
    use super::*;
    use rig_core::test_utils::MockStreamEvent;

    /// A model turn that calls one or more tools, in order.
    pub fn tool_turn(calls: Vec<(&str, Value)>) -> Vec<MockStreamEvent> {
        let mut events: Vec<MockStreamEvent> = calls
            .into_iter()
            .enumerate()
            .map(|(i, (name, args))| {
                MockStreamEvent::tool_call(format!("call_{name}_{i}"), name, args)
            })
            .collect();
        events.push(MockStreamEvent::final_response(
            Usage::new()
                .input_tokens(1240)
                .output_tokens(180)
                .total_tokens(1420),
        ));
        events
    }

    /// A streaming assistant text turn.
    pub fn text_turn(text: &str) -> Vec<MockStreamEvent> {
        let mut events = Vec::new();
        // Split into a couple of fragments to exercise streaming deltas.
        let mid = text.len() / 2;
        if mid > 0 && text.is_char_boundary(mid) {
            events.push(MockStreamEvent::text(&text[..mid]));
            events.push(MockStreamEvent::text(&text[mid..]));
        } else {
            events.push(MockStreamEvent::text(text));
        }
        events.push(MockStreamEvent::final_response(
            Usage::new()
                .input_tokens(820)
                .output_tokens(140)
                .total_tokens(960),
        ));
        events
    }
}

#[cfg(test)]
mod tests {
    use super::mock::{text_turn, tool_turn};
    use super::*;
    use crate::midi::MidiEvent;
    use crate::teacher::exercise::{Exercise, ExerciseStatus};
    use crate::teacher::protocol::{ComponentSpec, DynamicString};
    use std::path::PathBuf;

    fn recv_until<F>(
        handle: &TeacherRuntimeHandle,
        timeout: Duration,
        mut pred: F,
    ) -> Vec<AgentEvent>
    where
        F: FnMut(&AgentEvent) -> bool,
    {
        let start = std::time::Instant::now();
        let mut events = Vec::new();
        while start.elapsed() < timeout {
            match handle.try_recv() {
                Some(event) => {
                    let done = pred(&event);
                    events.push(event);
                    if done {
                        return events;
                    }
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        panic!("timed out waiting for agent event; saw {events:?}");
    }

    fn lesson_components() -> Vec<Component> {
        vec![
            Component::new(
                "root",
                ComponentSpec::Column {
                    children: vec!["title".into(), "keyboard".into(), "exercise".into()],
                    gap: Some(3),
                },
            ),
            Component::new(
                "title",
                ComponentSpec::Heading {
                    text: DynamicString::literal("Major seventh vs dominant seventh"),
                    level: Some(1),
                },
            ),
            Component::new(
                "keyboard",
                ComponentSpec::Piano {
                    highlighted_notes: vec!["C".into(), "E".into(), "G".into(), "B".into()],
                    label: None,
                },
            ),
            Component::new(
                "exercise",
                ComponentSpec::ChordExercise {
                    root: "C".into(),
                    quality: "maj7".into(),
                    inversion: None,
                    show_hints: Some(true),
                    exercise_id: None,
                    prompt: None,
                },
            ),
        ]
    }

    fn completed_chord_result() -> ExerciseResult {
        let mut ex = Exercise::new(
            "exercise",
            ExerciseSpec::Chord {
                root: "C".into(),
                quality: "maj7".into(),
                inversion: None,
                show_hints: Some(true),
                prompt: None,
            },
        )
        .unwrap();
        for note in [60u8, 64, 67, 70] {
            ex.handle_midi(MidiEvent::NoteOn {
                note,
                velocity: 100,
            });
        }
        for note in [60u8, 64, 67, 70] {
            ex.handle_midi(MidiEvent::NoteOff { note });
        }
        for note in [60u8, 64, 67, 71] {
            ex.handle_midi(MidiEvent::NoteOn {
                note,
                velocity: 100,
            });
        }
        assert_eq!(ex.status(), ExerciseStatus::Completed);
        ex.result()
    }

    #[test]
    fn mock_agent_builds_lesson_awaits_student_and_adapts() {
        let lesson = lesson_components();
        let script = vec![
            tool_turn(vec![
                (
                    "create_surface",
                    json!({"surfaceId": "lesson-1", "catalogId": "theorybox"}),
                ),
                (
                    "update_components",
                    json!({"surfaceId": "lesson-1", "components": lesson}),
                ),
                (
                    "play_music",
                    json!({"chords": [["C4","E4","G4","B4"], ["C4","E4","G4","Bb4"]], "stepMs": 700}),
                ),
                (
                    "start_exercise",
                    json!({
                        "exerciseId": "exercise",
                        "surfaceId": "lesson-1",
                        "componentId": "exercise",
                        "spec": {"type": "chord", "root": "C", "quality": "maj7", "show_hints": true}
                    }),
                ),
                (
                    "await_interaction",
                    json!({"exerciseId": "exercise", "timeoutSecs": 10}),
                ),
            ]),
            text_turn(
                "You played Bb instead of B. The B natural is what makes it a major seventh chord.",
            ),
        ];
        let handle = spawn_mock(script, RuntimeConfig::ephemeral());
        let snapshot = recv_until(&handle, Duration::from_secs(2), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        assert!(snapshot
            .iter()
            .any(|e| matches!(e, AgentEvent::Snapshot(s) if s.backend.contains("mock"))));

        handle.send_message(
            "Teach me the difference between a major seventh and a dominant seventh chord.",
        );
        let events = recv_until(&handle, Duration::from_secs(5), |e| {
            matches!(e, AgentEvent::Status(AgentStatus::WaitingForStudent))
        });
        assert!(events.iter().any(|e| matches!(e, AgentEvent::TurnStarted)));
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::Surface(ServerMessage {
                update_components: Some(_),
                ..
            })
        )));
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ExerciseStart { exercise_id, .. } if exercise_id == "exercise")));
        assert!(events
            .iter()
            .any(|e| matches!(e, AgentEvent::PlayMusic { blocks, .. } if blocks.len() == 2)));
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::ToolStarted { name, label, detail, .. }
                if name == "create_surface" && label.contains("Creating") && detail.contains("lesson-1")
        )));
        assert!(events.iter().any(
            |e| matches!(e, AgentEvent::ToolStarted { name, .. } if name == "await_interaction")
        ));
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::Usage { usage }
                if usage.requests >= 1 && usage.reported() && usage.input_tokens.unwrap_or(0) > 0
        )));

        // Simulate the student completing the local exercise with a wrong
        // first attempt. Only the semantic result is sent to the agent.
        let result = completed_chord_result();
        handle.send_student(StudentEvent::ExerciseResult {
            result: result.clone(),
        });
        let events = recv_until(&handle, Duration::from_secs(5), |e| {
            matches!(e, AgentEvent::TurnCompleted)
        });
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::TextDelta(delta) => Some(delta.as_str()),
                _ => None,
            })
            .collect();
        assert!(text.contains("major seventh chord"), "text was {text:?}");
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolFinished { name, ok: true, .. } if name == "await_interaction")));

        // Give the runtime a moment to finish saving, then query progress through
        // a fresh turn? Instead check that the result was recorded via a direct tool-free
        // event loop: issue a user message whose script is missing -> ensure error handled.
        // (The scripted model has no more turns, so this should fail gracefully.)
        handle.send_message("What should I practise next?");
        let events = recv_until(&handle, Duration::from_secs(5), |e| {
            matches!(e, AgentEvent::TurnFailed(_) | AgentEvent::TurnCompleted)
        });
        assert!(events
            .iter()
            .any(|e| matches!(e, AgentEvent::TurnFailed(_))));
        handle.shutdown();
    }

    #[test]
    fn invalid_payload_is_rejected_atomically_and_model_can_retry() {
        let lesson = lesson_components();
        let script = vec![
            // First attempt: root points at a missing child.
            tool_turn(vec![
                (
                    "create_surface",
                    json!({"surfaceId": "s", "catalogId": "theorybox"}),
                ),
                (
                    "update_components",
                    json!({"surfaceId": "s", "components": [
                        {"id":"root","component":"Column","children":["missing"]}
                    ]}),
                ),
                // Recovery in the same tool batch: valid components applied atomically.
                (
                    "update_components",
                    json!({"surfaceId": "s", "components": lesson}),
                ),
            ]),
            text_turn("Lesson ready."),
        ];
        let handle = spawn_mock(script, RuntimeConfig::ephemeral());
        recv_until(&handle, Duration::from_secs(2), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        handle.send_message("Teach me");
        let events = recv_until(&handle, Duration::from_secs(5), |e| {
            matches!(e, AgentEvent::TurnCompleted)
        });
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolFinished { name, ok: false, .. } if name == "update_components")));
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolFinished { name, ok: true, .. } if name == "update_components")));
        let surface_updates: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Surface(msg) => Some(msg),
                _ => None,
            })
            .collect();
        // Create + only the successful update were forwarded to the UI.
        assert_eq!(surface_updates.len(), 2);
        handle.shutdown();
    }

    #[test]
    fn cancellation_stops_waiting_turn_and_runtime_accepts_next_prompt() {
        let script = vec![
            tool_turn(vec![
                (
                    "create_surface",
                    json!({"surfaceId": "s", "catalogId": "theorybox"}),
                ),
                (
                    "start_exercise",
                    json!({
                        "exerciseId": "ex",
                        "spec": {"type": "chord", "root": "C", "quality": "maj7"}
                    }),
                ),
                (
                    "await_interaction",
                    json!({"exerciseId": "ex", "timeoutSecs": 30}),
                ),
            ]),
            text_turn("Back again — let's try something else."),
        ];
        let handle = spawn_mock(script, RuntimeConfig::ephemeral());
        recv_until(&handle, Duration::from_secs(2), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        handle.send_message("Start a lesson");
        recv_until(&handle, Duration::from_secs(5), |e| {
            matches!(e, AgentEvent::Status(AgentStatus::WaitingForStudent))
        });
        handle.cancel();
        let events = recv_until(&handle, Duration::from_secs(3), |e| {
            matches!(e, AgentEvent::Cancelled)
        });
        assert!(events.iter().any(|e| matches!(e, AgentEvent::Cancelled)));
        // Next prompt uses the next scripted model turn cleanly.
        handle.send_message("Actually, explain cadences.");
        let events = recv_until(&handle, Duration::from_secs(5), |e| {
            matches!(e, AgentEvent::TurnCompleted)
        });
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::TextDelta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert!(text.contains("try something else"));
        handle.shutdown();
    }

    #[test]
    fn profile_restores_surfaces_and_transcript_on_new_runtime() {
        let path: PathBuf = std::env::temp_dir().join(format!(
            "theorybox-teacher-runtime-{}-{}.json",
            std::process::id(),
            crate::teacher::progress::now_ms()
        ));
        let lesson = lesson_components();
        let script = vec![
            tool_turn(vec![
                (
                    "create_surface",
                    json!({"surfaceId": "saved", "catalogId": "theorybox"}),
                ),
                (
                    "update_components",
                    json!({"surfaceId": "saved", "components": lesson}),
                ),
            ]),
            text_turn("Saved lesson."),
        ];
        let config = RuntimeConfig {
            profile_store: ProfileStore::at(&path),
            archive_store: ArchiveStore::in_memory(),
            load_profile: false,
            persist: true,
            max_turns: 8,
            await_timeout_secs: 10,
        };
        let handle = spawn_mock(script, config);
        recv_until(&handle, Duration::from_secs(2), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        handle.send_message("Save this lesson");
        recv_until(&handle, Duration::from_secs(5), |e| {
            matches!(e, AgentEvent::TurnCompleted)
        });
        handle.shutdown();
        std::thread::sleep(Duration::from_millis(100));

        let restore_config = RuntimeConfig {
            profile_store: ProfileStore::at(&path),
            archive_store: ArchiveStore::in_memory(),
            load_profile: true,
            persist: false,
            max_turns: 8,
            await_timeout_secs: 10,
        };
        let handle = spawn_mock(vec![text_turn("Resumed.")], restore_config);
        let events = recv_until(&handle, Duration::from_secs(2), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        let snapshot = events
            .into_iter()
            .find_map(|e| match e {
                AgentEvent::Snapshot(s) => Some(s),
                _ => None,
            })
            .unwrap();
        assert_eq!(snapshot.surfaces.len(), 1);
        assert_eq!(snapshot.surfaces[0].id, "saved");
        assert_eq!(snapshot.surfaces[0].components.len(), 4);
        assert!(snapshot
            .transcript
            .iter()
            .any(|e| e.text == "Saved lesson."));
        handle.shutdown();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn reset_archives_current_lesson_and_resume_restores_it() {
        let lesson = lesson_components();
        let script = vec![
            tool_turn(vec![
                (
                    "create_surface",
                    json!({"surfaceId": "archived", "catalogId": "theorybox"}),
                ),
                (
                    "update_components",
                    json!({"surfaceId": "archived", "components": lesson}),
                ),
            ]),
            text_turn("A saved explanation."),
        ];
        let handle = spawn_mock(script, RuntimeConfig::ephemeral());
        recv_until(&handle, Duration::from_secs(2), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        handle.send_message("Teach me");
        recv_until(&handle, Duration::from_secs(5), |e| {
            matches!(e, AgentEvent::TurnCompleted)
        });

        handle.send(RuntimeCommand::ResetSession);
        let events = recv_until(&handle, Duration::from_secs(3), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        let snapshot = events
            .into_iter()
            .rev()
            .find_map(|e| match e {
                AgentEvent::Snapshot(s) => Some(s),
                _ => None,
            })
            .unwrap();
        assert!(snapshot.surfaces.is_empty());
        assert!(snapshot.transcript.is_empty());
        assert_eq!(snapshot.lessons.len(), 1);
        assert_eq!(
            snapshot.lessons[0].title,
            "Major seventh vs dominant seventh"
        );
        let lesson_id = snapshot.lessons[0].id.clone();

        handle.send(RuntimeCommand::ResumeLesson {
            lesson_id: lesson_id.clone(),
        });
        let events = recv_until(&handle, Duration::from_secs(3), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        let snapshot = events
            .into_iter()
            .rev()
            .find_map(|e| match e {
                AgentEvent::Snapshot(s) => Some(s),
                _ => None,
            })
            .unwrap();
        assert_eq!(snapshot.surfaces.len(), 1);
        assert_eq!(snapshot.surfaces[0].id, "archived");
        assert!(snapshot
            .transcript
            .iter()
            .any(|entry| entry.text == "A saved explanation."));
        assert!(snapshot.lessons.is_empty());
        handle.shutdown();
    }

    #[test]
    fn offline_runtime_explains_missing_key_without_inference() {
        let handle = spawn_backend(
            RuntimeConfig::ephemeral(),
            false,
            |_shared, _hub, _sink, _config| {
                Err("OpenCode Go is unavailable (OPENCODE_API_KEY is not set). Set OPENCODE_API_KEY to enable live lessons.".into())
            },
        );
        recv_until(&handle, Duration::from_secs(2), |e| {
            matches!(e, AgentEvent::Snapshot(_))
        });
        handle.send_message("Hello");
        let events = recv_until(&handle, Duration::from_secs(2), |e| {
            matches!(e, AgentEvent::TurnCompleted)
        });
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::TextDelta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert!(text.contains("OPENCODE_API_KEY"));
        handle.shutdown();
    }

    #[test]
    fn tool_activity_descriptions_and_token_usage_are_structured() {
        let mut args = serde_json::Map::new();
        args.insert("surfaceId".into(), json!("lesson-1"));
        args.insert("components".into(), json!([{"id":"root"}, {"id":"title"}]));
        let (label, detail) = describe_tool_call("update_components", &args, None);
        assert_eq!(label, "Building lesson components");
        assert_eq!(detail, "2 components on lesson-1");

        let mut args = serde_json::Map::new();
        args.insert("exerciseId".into(), json!("play-maj7"));
        args.insert(
            "spec".into(),
            json!({"type":"chord","root":"C","quality":"maj7"}),
        );
        let (label, detail) = describe_tool_call("start_exercise", &args, None);
        assert_eq!(label, "Setting up an exercise");
        assert_eq!(detail, "chord Cmaj7 · play-maj7");

        let mut usage = TokenUsage::default();
        usage.add_usage(
            &Usage::new()
                .input_tokens(120)
                .output_tokens(30)
                .cached_input_tokens(40),
        );
        usage.add_usage(&Usage::new().input_tokens(80).output_tokens(20));
        assert_eq!(usage.requests, 2);
        assert_eq!(usage.input_tokens, Some(200));
        assert_eq!(usage.output_tokens, Some(50));
        assert_eq!(usage.cached_input_tokens, Some(40));
        assert_eq!(usage.display_total(), Some(250));
    }

    #[test]
    fn theory_queries_are_authoritative() {
        let chord = query_theory_impl(QueryTheoryArgs {
            kind: "chord".into(),
            root: Some("C".into()),
            key: None,
            quality: Some("m7".into()),
            scale: None,
            mode: None,
            interval: None,
            direction: None,
            degree: None,
            progression: None,
            progression_index: None,
        })
        .unwrap();
        assert_eq!(chord["name"], "Cm7");
        assert_eq!(chord["notes"], json!(["C", "Eb", "G", "Bb"]));
        assert_eq!(chord["formula"], json!(["1", "♭3", "5", "♭7"]));

        let interval = query_theory_impl(QueryTheoryArgs {
            kind: "interval".into(),
            root: Some("C".into()),
            key: None,
            quality: None,
            scale: None,
            mode: None,
            interval: Some("Major 3rd".into()),
            direction: Some("below".into()),
            degree: None,
            progression: None,
            progression_index: None,
        })
        .unwrap();
        assert_eq!(interval["target"], "G#");
        assert_eq!(interval["notes_low_to_high"], json!(["G#", "C"]));

        let progression = query_theory_impl(QueryTheoryArgs {
            kind: "progression".into(),
            root: Some("Bb".into()),
            key: None,
            quality: None,
            scale: None,
            mode: Some("major".into()),
            interval: None,
            direction: None,
            degree: None,
            progression: Some("ii-V-I".into()),
            progression_index: None,
        })
        .unwrap();
        assert_eq!(progression["chords"][0]["name"], "Cm7");
        assert_eq!(progression["chords"][2]["name"], "Bbmaj7");

        let roman = query_theory_impl(QueryTheoryArgs {
            kind: "roman".into(),
            root: None,
            key: Some("A".into()),
            quality: None,
            scale: None,
            mode: Some("minor".into()),
            interval: None,
            direction: None,
            degree: Some(5),
            progression: None,
            progression_index: None,
        })
        .unwrap();
        assert_eq!(roman["roman"], "V");
        assert_eq!(roman["name"], "E7");
        assert_eq!(roman["notes"], json!(["E", "G#", "B", "D"]));

        assert!(query_theory_impl(QueryTheoryArgs {
            kind: "nonsense".into(),
            root: None,
            key: None,
            quality: None,
            scale: None,
            mode: None,
            interval: None,
            direction: None,
            degree: None,
            progression: None,
            progression_index: None,
        })
        .is_err());
    }
}
