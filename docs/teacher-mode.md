# TheoryBox AI Teacher

The **AI Teacher** mode turns TheoryBox into an interactive tutoring workspace. A teacher agent constructs lessons at runtime from a constrained native component catalogue, demonstrates musical ideas, listens to the student through the local exercise engine, and adapts subsequent explanations and exercises based on the structured result.

The design has three deliberately separate layers:

1. **Lesson protocol** (`src/teacher/protocol.rs`, `src/teacher/exercise.rs`) — serialisable A2UI-style surface messages, component definitions, data bindings, actions and exercise specs/results. No GPUI or model types.
2. **Agent runtime** (`src/teacher/runtime.rs`) — Rig agent lifecycle, OpenCode Go inference, typed tool registry, surface manager, exercise bookkeeping, interaction suspension, cancellation and profile persistence. Runs on a dedicated Tokio thread; communicates with the UI only via typed channels.
3. **Native renderer** (`src/teacher/ui.rs`) — maps protocol components onto TheoryBox's existing GPUI widgets (`piano`, `staff`, `circle`, `tonnetz`, `audio`, `exercise`), routes MIDI and mouse input locally, and renders the lesson + conversation as one unified scrolling stream.

Music theory, note spelling, chord/scale construction, MIDI interpretation, scoring, mistakes and playback remain deterministic and local. The model is responsible for pedagogy, explanations and lesson composition, never for validating answers. A separate best-effort decision-model layer (`src/teacher/decision.rs`) can add snappy pedagogical diagnosis after local grading without replacing deterministic validation.

## Enabling live inference, model selection and credentials

The primary way to provide credentials is **in-app**: open **AI Teacher → ⚙**, paste your OpenCode Go API key and press **Save key** (or `Enter`). The key is stored as a generic password in the user's **macOS login Keychain** via `Security.framework` (`src/teacher/credentials.rs`):

- service: `com.theorybox.teacher`
- account: `opencode-api-key`

The key is never written to `teacher_profile.json`, config files, logs or the transcript. The input is masked, supports `⌘V` paste, validates away whitespace/control characters and can be removed again from the same panel (**Remove saved key**). Saving/removing immediately reconnects the live runtime without restarting the app; errors (locked Keychain, denied access) stay visible in the panel without wiping the typed value.

`OPENCODE_API_KEY` remains a supported fallback for development/CI runtimes; a Keychain entry takes precedence over the environment variable. The conversation uses a persisted stable `conversation_id` as the OpenCode Go cache key (`GenerationOptions::cache_key`, sent as `x-opencode-session`). Without either credential, the mode still works offline: the bundled sample lesson can be opened, and chat replies explain how to connect the teacher.

### Model picker

The chat header shows **Model: deepseek-v4.1-flash** (the active model) under the status pill. Open the **⚙** settings icon to choose a model:

- Quick presets (DeepSeek V4.1 Flash default, GLM-5.3, GLM-5.4, GLM-5.3 Flash, Claude Haiku 5.5, Qwen3.8 Max, Kimi K3, MiniMax M4) apply immediately and reconnect.
- Or type any OpenCode Go model id and press **Save model** / `Enter`.
- Model choice is a non-secret setting stored in `teacher_settings.json` next to the profile (`THEORYBOX_TEACHER_SETTINGS` overrides the path); it never goes into the Keychain or logs.
- Precedence: saved in-app model → `THEORYBOX_TEACHER_MODEL` environment variable → built-in default `deepseek-v4.1-flash`.
- Saving a key or model reconnects the Rig runtime live without restarting the app (including when a provider was previously unconfigured).

```sh
export OPENCODE_API_KEY=...                   # optional fallback when no in-app Keychain key exists
export THEORYBOX_TEACHER_MODEL=deepseek-v4.1-flash  # optional fallback when no in-app model is saved
cargo run
```

Optional configuration:

| Environment variable | Default | Purpose |
| --- | --- | --- |
| `OPENCODE_API_KEY` | — | Optional OpenCode Go fallback credential (in-app Keychain key wins) |
| `THEORYBOX_TEACHER_MODEL` | `deepseek-v4.1-flash` | Fallback model id when no in-app model is saved |
| `THEORYBOX_TEACHER_SETTINGS` | platform data dir | Explicit `teacher_settings.json` path |
| `THEORYBOX_TEACHER_MAX_TURNS` | `30` | Model-call/turn budget per user prompt (clamped 2–100) |
| `THEORYBOX_TEACHER_AWAIT_TIMEOUT_SECS` | `300` | Default `await_interaction` wait (clamped 5–900) |
| `THEORYBOX_TEACHER_DECISION_MODEL` | `jev-1.16` | OpenCode Go System One model for fast grading feedback (`off`/`none`/empty disables; uses the same Credential as live lessons) |
| `THEORYBOX_TEACHER_PROFILE` | platform default | Explicit profile JSON path |
| `THEORYBOX_DATA_DIR` | platform default | Data directory containing `teacher_profile.json` |

The default profile path on macOS is `~/Library/Application Support/TheoryBox/teacher_profile.json`. Profiles store the transcript, surfaces, active surface/exercise and progress. Writes are atomic (temp file + rename); malformed profiles fall back to a fresh profile. Tests and the simulator use an in-memory profile.

## A2UI subset

The wire shape follows the A2UI v0.9 foundation (`version: "v0.9"`, one surface operation per message). The implemented, documented subset is:

```json
{
  "version": "v0.9",
  "updateComponents": {
    "surfaceId": "lesson-1",
    "components": [
      { "id": "root", "component": "Column", "children": ["title", "keyboard"] },
      { "id": "title", "component": "Heading", "text": "Building a minor seventh chord" },
      { "id": "keyboard", "component": "Piano", "highlightedNotes": ["C", "Eb", "G", "Bb"] }
    ]
  }
}
```

Supported operations:

- `createSurface { surfaceId, catalogId, theme?, sendDataModel? }` — catalog must be `"theorybox"`.
- `updateComponents { surfaceId, components }` — insert or replace components by stable `id`.
- `updateDataModel { surfaceId, path?, value? }` — JSON Pointer update; omitted `value` (or `null`) removes the key; path `/` replaces the root data model object.
- `deleteSurface { surfaceId }` — removes a surface; the previous remaining surface becomes active.

Updates are **atomic**: the candidate surface is cloned, merged, validated and only then committed. A rejected update leaves the working lesson untouched and returns the error to the agent/tool loop.

Validation limits (`src/teacher/protocol.rs`):

- non-empty surface; root component id `root` must exist and be `Column`, `Row` or `Card`;
- unique component/surface/exercise ids (1–64 chars, ASCII alphanumeric plus `_ - .`);
- max 200 components, 64 children per container, depth 16, 4 000 chars per literal string, 40 000 total text, 128 KiB data model, JSON depth 16;
- every child must exist, no cycles, no unreachable components;
- only registered component names and action names; action context at most 4 000 bytes;
- data binding paths must be JSON Pointers starting with `/`;
- music props are checked against the authoritative theory tables (note names, chord qualities, inversions, scales, intervals, progressions, playback notes, ear-training kinds).

Not implemented from the broader A2UI spec: function calls (`{{ fn }}`), list templates, client capabilities negotiation, custom catalogs beyond `theorybox`, theme styling, and server/client error message envelopes. These are intentionally omitted from the initial subset.

### Data bindings

Text/number/bool fields accept either a literal or a binding object:

```json
{ "component": "Text", "text": { "path": "/lesson/step" } }
```

`updateDataModel` at `/lesson/step` updates every rendered binding on that surface. `Choice` supports `selected` and `bind`; `TextInput` supports `value`, `bind` and on-submit `action`.

### Component catalogue

General/layout: `Column`, `Row`, `Card`, `Divider`, `Heading`, `Text`, `Callout`, `Button`, `Choice`, `TextInput`, `Progress`, `Feedback`.

Music theory: `Piano`, `Staff` (melody notes, chord bars, or a complete scale), `ChordDiagram`, `ScaleDiagram`, `Progression`, `Timeline`, `CircleOfFifths`, `Tonnetz`, `Playback`, and exercises `IntervalExercise`, `ChordExercise`, `ScaleExercise`, `ProgressionExercise`, `EarTrainingExercise`.

- `Staff` accepts `key` + `mode` (`major` default / `minor`) for melodies and chord staves and an optional `timeSignature` (`"4/4"`, `"3/4"`). It renders the key signature on the stave and suppresses diatonic accidentals implied by the signature; scales derive their key signature automatically from the scale/root. Missing keys on melodies/chords use a deterministic key-signature fallback. Every staff has a Play button.
- `ChordDiagram` and `ScaleDiagram` are playable cards: Play chord/scale buttons plus equally-sized clickable tone tiles for hearing individual notes. `Progression` renders built-in Roman-numeral progressions in a key as clickable chord tiles with a full-progression Play button and key-signature summary. `Timeline` renders labelled narrative events for history, form and step-by-step stories.
- Note/key spellings use conventional ASCII in music fields (`"Bb"`, `"F#"`); the renderer displays proper `♭`/`♯` glyphs throughout Markdown text, exercise cards, diagrams, staff labels, key labels and chord tone tiles via `theory::pretty_accidentals`.
- The bundled fixture (`lessons/maj7-dom7.json`, 38 components) exercises **every catalogue component** — all general/layout primitives (including `Card`, `Divider`, bound `Choice`/`TextInput`/`Progress`, `Feedback` and `Callout`), playable chord comparison `ChordDiagram`s, `Progression` ii–V–I in B♭ major, key-signed `Staff` melody/chord/scale examples with `4/4`, `ScaleDiagram`, `CircleOfFifths`, `Tonnetz`, `Piano`, `Playback`, a narrative `Timeline`, and all five exercise types. A fixture completeness test fails if any catalogue component is missing.

Component schemas are generated from the Rust types with `schemars`; the `update_components` tool's JSON Schema is the full catalogue schema. `protocol::catalog_prompt()` gives the model a compact human-readable summary.

### Actions

A component may only reference a registered action name:

`ask`, `continue`, `hint`, `next`, `play`, `retry`, `select`, `show_hint`, `skip`, `submit`.

`hint`/`show_hint`, `retry`, `skip` and `play` have built-in local behaviour (`skip` still produces a semantic `ExerciseResult` for the teacher). Other actions are emitted as a client action event with resolved context and the current data model; if the teacher is waiting in `await_interaction`, the event wakes it, otherwise it starts a follow-up turn. A `play` action context may contain `notes`, `chords` and `stepMs`/`stepSecs`.

## Local exercise engine

Exercise specs are tagged with `type`:

```json
{ "type": "chord", "root": "C", "quality": "maj7", "inversion": 0, "show_hints": false }
```

Supported specs:

- `chord` — `root`, `quality`, optional `inversion`; exact pitch-class match with requested bass.
- `scale` — `root`, `scale`, optional `drill: "scale" | "degree"` and `degree`.
- `interval` — `root`, `interval`, optional `direction: "above" | "below"`; checks pitch classes and lower-note direction.
- `progression` — `key`, optional `mode`, `progression`/`progression_index`; plays built-in progressions chord by chord.
- `ear_training` — `kind: "interval" | "chord_quality"`, optional `root` and `target`; multiple choice with a "Hear clip" control.

All specs may include `show_hints` and `prompt`. Exercise components also accept `exerciseId` (defaults to the component id) and the runtime's `start_exercise` uses the same `exerciseId` so component state is matched by stable id.

Every MIDI note event is evaluated locally. The engine records mistakes and returns a result shaped like:

```json
{
  "exercise_id": "play-maj7",
  "kind": "chord",
  "status": "completed",
  "expected": ["C", "E", "G", "B"],
  "attempts": 2,
  "elapsed_ms": 12400,
  "mistakes": [
    {
      "played": ["C", "E", "G", "Bb"],
      "unexpected": ["Bb"],
      "missing": ["B"]
    }
  ]
}
```

Statuses are `pending`, `completed` and `skipped`. Exercises support local Hint (toggle expected-note dots/details), Hear (demonstrate target via the synth), Retry and Skip. On completion or skip the UI sends only the structured `StudentEvent::ExerciseResult` to the runtime — never per-note inference calls.

### Fast decision-model feedback

`src/teacher/decision.rs` adds an optional OpenAI/TypeSafe Jev decision layer on OpenCode Go System One (`POST https://opencode.ai/inference/go/systemone/v1/systemone`, Bearer API key, models such as `jev-1.14`, `jev-1.16`, `gemini-decision-1`, `gpt-6-luna-decision`). It is only a fast pedagogical classifier, never the grader:

- Local deterministic grading still runs immediately and produces `ExerciseResult` + local feedback.
- Meaningful wrong attempts while pending emit `StudentEvent::ExerciseAttempt` (never wakes the main teacher turn) and completion/skip emits `ExerciseResult`. The live runtime asynchronously asks the decision model to classify the likely misconception and best next step using typed choices (`FeedbackCategory`, `FeedbackNext`) and the current exercise spec, expected notes, mistakes and student progress summary.
- Answers return as typed `QuickFeedback` (`AgentEvent::QuickFeedback`) and render as a `FAST FEEDBACK` card in the exercise (title, template-rendered tip using local expected/played notes, next-step pill, model/latency/confidence). Text is rendered through deterministic templates so the model cannot invent note spellings.
- The request times out after 4 seconds and fails silently; without a key, with `THEORYBOX_TEACHER_DECISION_MODEL=off`, or under the mock simulator/tests the feature is disabled and the existing local UI is unchanged. `spawn_mock` disables live decision calls so deterministic tests and screenshots never hit the network or Keychain.

## Agent runtime and tools

The runtime is built on Rig's agent runtime (`rig-agent`) and OpenCode Go provider (`rig-core`). Inference is spawned on a private Tokio runtime on a dedicated `theorybox-teacher` thread. Streaming text deltas, tool lifecycle, surfaces, exercise starts, playback and errors cross typed channels to the GPUI thread, which polls them on a 33 ms foreground task.

Tools are registered as Rig dynamic typed tools with `schemars`-generated argument schemas:

| Tool | Behaviour |
| --- | --- |
| `create_surface` | Validate/create a surface, emit protocol message to renderer |
| `update_components` | Atomic validated component update; malformed payloads return actionable tool errors |
| `update_data_model` | JSON Pointer data-model update/removal |
| `delete_surface` | Delete a surface |
| `start_exercise` | Validate and activate an exercise; emit `ExerciseStart` |
| `await_interaction` | Async tool that suspends without consuming inference until a matching exercise result/action/text submission or timeout |
| `get_exercise_results` | Read stored structured result(s) |
| `play_music` | Convert notes/chords/progression to MIDI blocks and emit local playback |
| `query_theory` | Authoritative answers for chord, scale, key, interval, Roman numeral, progression, circle of fifths |
| `get_student_progress` | Historical counts, per-kind strengths/weaknesses, recurring unexpected/missing notes, recent results |

### Lifecycle, cancellation and limits

- Each user prompt starts a streaming Rig run. New user messages interrupt an in-flight turn; Cancel aborts it and returns the workspace to idle. `await_interaction` is aborted cleanly on cancellation.
- `await_interaction` uses an in-memory interaction hub with a Tokio `Notify` queue. Tool future suspension costs no tokens and can also be woken by a surface action or text input so students can ask a question mid-exercise.
- Turn budget is set by `max_turns` (default 30; `THEORYBOX_TEACHER_MAX_TURNS` configurable). If a reply exhausts its budget, the error message explains that the lesson so far is saved and the user can ask the teacher to continue or raise the budget; the runtime remains usable. Invalid tool-call recovery and consecutive malformed-call limits are bounded (2 retries / 2 calls) and validation failures are reported as tool errors for the model to correct.
- Provider/model errors surface as a failed turn + visible error entry; the runtime remains usable for later prompts and the offline explanation is used when no backend is available.
- Streaming text, tool-started/finished activity, reset-on-retried-model-turn and final response are all surfaced as `AgentEvent`s.
- **Live activity telemetry**: `AgentEvent::Usage { usage: TokenUsage }` carries provider-reported input/output/total/cached/reasoning token counts and completed completion-call count (from Rig `CompletionCall` events and the final aggregate response); `ToolStarted`/`ToolFinished` carry a call id, friendly label, human-readable argument summary (e.g. `2 components on lesson-1`, `chord Cmaj7 · play-maj7`), duration and error text. The foreground workspace accumulates these into a live activity state for the current turn. Active work time excludes `WaitingForStudent` pauses (timer pauses/resumes around status transitions).
- **Activity UI**: while thinking, the header status pill shows `Thinking… <elapsed>` and a transient thinking card above the composer shows animated dots, current tool name/detail, metric chips (`TIME`, `MODEL`, `TOKENS`, `TOOLS`), and the last three tool calls with running/done/failed state, duration and error summary (plus an earlier-call count). The waiting strip above the composer reports worked time, tool count, model-call count and token summary. On completion/failure/cancel, running tools are finalised and telemetry resets on the next turn.
- **Exercise auto-advance & auto-scroll**: surface traversal order from the root determines exercise display order (not raw component-array order). Completing/skipping an active exercise or answering it advances to the next pending exercise and schedules a scroll; `start_exercise`/`ExerciseStart` and surface updates also schedule scroll to the active exercise. Exercise cards register their painted bounds via an overlay canvas; the next foreground tick computes the needed `ScrollHandle` offset and aligns the active card near the top of the lesson pane (only when it is not already comfortably visible).
- Lesson composition guidance in the system prompt encourages the model to put detailed explanations, comparisons and reference material into the main lesson surface (Markdown in `Text`/`Callout`/`Feedback`, `Row`/`Card`/diagrams/Piano/Staff/Playback), keep chat replies short and conversational, and batch tool calls into as few turns as possible (one`create_surface`, one full `update_components`, optional `update_data_model`).
- Thinking feedback: sending a prompt immediately enters an animated Thinking state. The chat header switches to a highlighted, pulsing **Thinking…** pill; the transcript shows a bordered **IN PROGRESS** bubble with animated dots and tool-aware copy (e.g. *Designing your lesson*, *Setting up an exercise*, *Checking music theory*, *Waiting for your answer*, *Teacher is writing*), and the input placeholder changes to *Teacher is thinking — type to interrupt…*. The runtime poll loop repaints at 33 ms only while thinking or streaming events arrive.

## Persistence and progress

`TeacherProfile` (JSON) persists:

- `conversation_id` (stable OpenCode Go session/cache key),
- transcript entries (user, assistant and system interaction notes),
- surface snapshots + active surface,
- active exercise snapshot,
- `StudentProgress`: completed/skipped counts, attempts, per-kind stats, recurring `unexpected:<note>` / `missing:<note>` counts, recent results (capped at 50).

On startup the runtime loads the profile, reconstructs the surface store and simplified message history, emits a `Snapshot` to the renderer (restoring the lesson and chat) and injects a progress summary into the system prompt for personalisation. Exercise components restored from the lesson become active local exercises again. Because the teacher can read `get_student_progress` at any time, spaced repetition and practice plans are driven by the agent using the stored recurring mistakes rather than a separate scheduler.

### Reset and lesson history

The **⚙** settings panel's **SESSION** section offers two-step confirmation actions:

- **Reset lesson & chat** — `RuntimeCommand::ResetSession` archives the current lesson/chat into `LessonArchive` (persisted at `teacher_history.json`, `THEORYBOX_TEACHER_HISTORY` override; capped at 20 lessons), then clears the active surfaces, exercises, results, transcript and model history. Student progress is preserved. Conversation cache key stays stable.
- **Clear progress history** — `RuntimeCommand::ResetProgress` clears only `StudentProgress` and stored exercise results; the current lesson/chat stays put.
- **Lesson history** — archived lessons show title (derived from the surface heading or first user prompt), relative time, prompt count and surface count. **Resume** restores the archive's surfaces, active surface and transcript into the active session (removing it from the archive; it is re-archived on the next reset). Recent lessons also appear on the empty Teacher screen after a reset.

Resetting/cancelling a running turn aborts it and clears the interaction hub; when a snapshot arrives the unified stream resets to the top so the restored lesson is visible (the composer stays fixed below).

## Renderer notes

- The AI Teacher content area is a single full-width column inside the existing main content area: header + one unified scrolling stream (`teacher-stream-scroll`, `ScrollHandle`) containing the live lesson surface followed by conversation messages/notes, with a fixed bottom **message composer** (input + Send + key hint). There is no separate CONVERSATION log pane or scrollbar; user/teacher messages and the lesson share the same scroll flow. Transient thinking/activity cards and the waiting strip sit between the stream and composer only while active. The app sidebar gains **AI Teacher** as the first mode.
- Empty `createSurface` results (which arrive before `updateComponents` in live tool streams) render a calm **Building the lesson surface…** skeleton card rather than a missing-root error. Active exercises from a previous surface are cleared when the surface changes.
- The settings panel opens as a fixed 420 px panel at the bottom of the main panel (replacing the composer/activity strip while open) instead of a sidebar modal.
- The left sidebar can be collapsed globally from the **‹** icon beside the MODE heading. It becomes a 72 px icon rail with a **›** expand icon, vertical mode icons (plus current MIDI status dot), preserving the active mode and freeing horizontal space for the lesson or any other trainer. The collapsed state persists across mode switches until expanded.
- The unified stream scrolls as one column: new messages/streaming replies follow the bottom (`follow_stream_bottom`), while pending exercise auto-scroll takes priority; the stream auto-scrolls to newly active/next exercises.
- Chat replies, `Text`, `Callout` and `Feedback` component copy render Markdown natively through GPUI Kit's dark-themed `TextView` — bold/italic, headings, bullet/numbered lists, inline code, fenced code blocks, blockquotes, task lists, tables and safe `http(s)` links. The system prompt encourages concise, scannable Markdown in explanations without over-formatting.
- Chat input uses a tracked `FocusHandle`; while focused, keystrokes edit text instead of playing piano notes. `Enter` sends, `Escape` (or **⌨ Play on keys**) returns computer keys to the piano. Platform shortcuts such as `⌘Q` are not consumed. `TextInput` surface components share the same focused-input path.
- `CircleOfFifths` reuses `src/circle.rs` through a clonable-closure overload so each component can own its selection. `Tonnetz` shows the current triad with clickable P/L/R transforms (reusing `Triad`/`Transform` semantics and audio). `Staff`, `Piano`, and diagrams reuse `staff.rs`, `piano.rs`, `theory.rs`, and `music.rs`.
- `ChordDiagram` and `ScaleDiagram` render balanced, equal-width playable tone tiles and a compact accent Play button; `Progression` renders clickable Roman-numeral chord tiles and a Play progression button. `Staff` renders key-signature glyphs after the treble clef (correct sharp/flat order and positions), natural/chromatic accidentals relative to the key, optional time signature, and a Play button; melody/chord staves show their key context in the header. `Timeline` renders a numbered vertical rail with labelled events and Markdown detail.
- `theory::pretty_accidentals` converts ASCII note accidentals (`Bb`, `F#`, `Ebb`, `F##`) into typographic `♭`/`♯` glyphs only in note-like tokens, leaving prose and Markdown intact; it is applied to all teacher-rendered text, choices, options, key labels, exercise feedback/prompts and diagram/staff labels.
- The bundled JSON fixture `lessons/maj7-dom7.json` is loaded through the same validated protocol for screenshot/E2E tests and the offline **Open sample lesson** button. It exercises every catalogue component and is covered by screenshots `24` and `24b`–`24i`. Teacher practice components include all five exercise types; the main `play-maj7` chord exercise remains active first and the others advertise themselves as practice cards.

## Testing

- `cargo test` (128 tests) — protocol validation/atomicity/bindings/schema including rich Staff/Progression/Timeline props, exercise evaluation and mistakes, profile persistence and progress summaries, model settings precedence/round-trip, lesson archive cap/ordering/round-trip, credential validation/Keychain-backend contract (with an injectable in-memory backend), reset/resume runtime flow, deterministic Rig mock-agent lessons (including tool-driven lesson construction, `await_interaction` resumption, cancellation, invalid-payload recovery, progress restore, theory queries), key-signature spelling/fallback helpers, staff key-signature accidental suppression, decision-model resolution/templates, playable chord voicings, Scales play-scale note sequences, fixture coverage of every catalogue component, token/tool telemetry descriptions and activity formatting.
- Simulator (`cargo run --features sim -- --sim sim-out`) — 74 checks: existing 23 steps (including `R` playing the Scales & Modes scale) plus:
  - `24-teacher-fixture.png` — static JSON lesson fixture rendered through native components (polished playable chord cards);
  - `24b-teacher-rich-components.png` — scrolled fixture showing the playable `Progression` and B♭ major melody `Staff` with key signature;
  - `24c-teacher-melody-timeline.png` — scrolled fixture showing the melody staff, keyboard, playback and narrative `Timeline`;
  - `24d-teacher-staff-lab.png` — notation lab with key-signed chord progression and scale staffs and Play buttons;
  - `24e-teacher-scale-theory.png` — `ScaleDiagram` construction card plus `CircleOfFifths` and `Tonnetz` explorers;
  - `24f-teacher-reflection.png` — bound `Choice`/`TextInput`/`Progress`, action button, `Feedback` and `Callout` components;
  - `24g-teacher-active-exercise.png` — the active Play Cmaj7 card with on-screen keyboard;
  - `24h-teacher-practice-row1.png` — interval and scale practice cards below the main exercise;
  - `24i-teacher-practice-row2.png` — progression and ear-training practice cards plus actions;
  - `25-teacher-local-feedback.png` — wrong chord locally evaluated without inference and auto-scrolled active exercise view;
  - `24a-teacher-building-lesson.png` — intermediate empty `createSurface` renders the pending/skeleton building state instead of an error;
  - `26-teacher-thinking.png` — immediate animated thinking bubble + elapsed status pill + model label;
  - `26a-teacher-activity.png` — deterministic preview of rich telemetry: elapsed time, model calls, token/cached counts and recent tool calls with statuses/durations;
  - `27-teacher-agent-lesson.png` — scripted mock Rig agent constructs the comparison lesson through tools;
  - `27b-teacher-agent-exercise.png` — new interactive exercise auto-scrolls into view (with waiting bar metrics);
  - `28-teacher-adaptive.png` — after Cmaj7 is completed, the agent updates the lesson to C7 and waits for the student;
  - `29-teacher-lesson-complete.png` — final adapted explanation after C7 is completed;
  - `30-teacher-settings.png` — full-width in-app settings panel at the bottom of the main panel with Keychain API key, model picker, lesson history and reset controls (previewed without touching real Keychain/settings);
  - `31-teacher-reset-history.png` — after reset: archived lesson appears in Recent lessons;
  - `32-teacher-resumed.png` — archived lesson restored with surfaces/transcript;
  - `33-teacher-collapsed-sidebar.png` / `34-collapsed-sidebar-scales.png` — global collapsed sidebar icon rail in Teacher and Scales (canvas chevron expand/collapse controls).
- Neither unit tests nor the simulator require an API key or live inference. The scripted mock model runs the real Rig agent loop and real tool registry.

Current intentionally scoped limits: the custom protocol subset above (no function-call expressions or list templates), simplified `Tonnetz` lesson card rather than embedding the full 820×445 explorer, and `Staff` supporting single-voice melodies, chord bars and scales with key/time signatures rather than rhythmic durations, ties, dynamics or arbitrary multi-voice notation.
