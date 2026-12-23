# TheoryBox

A little music theory trainer for macOS, built in Rust on [gpui-kit](https://gpui-kit.com) (the Longbridge component/base framework on Zed's [gpui](https://gpui.rs) GPU-accelerated UI framework).

Pick a key, pick a chord progression, and play each seventh chord in order on a MIDI keyboard — or right on the on-screen piano. TheoryBox listens to note events, confirms each chord as you complete its tones, and guides you with live feedback. There's also a **Scales & Modes** module: choose a root and a scale, then play its notes in order from root to octave.

There are now **nine modules** in the sidebar: **AI Teacher**, **Chord Progressions**, **Scales & Modes**, **Chord Builder**, **Intervals**, **Roman Numerals**, **Ear Training**, **Voice Leading**, and the **Tonnetz** honeycomb explorer. **AI Teacher** is an interactive tutoring workspace driven by a Rig agent over OpenCode Go: it builds lessons at runtime from a validated native component catalogue and adapts exercises from your MIDI performance.

**On the names:** *Chord Progressions* is a guided reading/playing trainer (it shows the staff and checks what you play — true listening practice lives under **Ear Training**, which uses the built-in synth).

## Screenshots

Rendered by the app's offscreen simulator (`scripts/simulate.sh`):

| | |
| --- | --- |
| ![Chord Progressions](docs/screenshots/chord-progressions.png) | ![Scales & Modes](docs/screenshots/scales-modes.png) |
| ![Chord Builder](docs/screenshots/chord-builder.png) | ![Intervals](docs/screenshots/intervals.png) |
| ![Roman Numerals](docs/screenshots/roman-numerals.png) | ![Ear Training](docs/screenshots/ear-training.png) |
| ![Voice Leading](docs/screenshots/voice-leading.png) | ![Neo-Riemannian Tonnetz](docs/screenshots/tonnetz.png) |
| ![AI Teacher](docs/screenshots/teacher.png) | ![AI Teacher — playable progression and key-signed melody](docs/screenshots/teacher-progression.png) |
| ![AI Teacher — notation lab](docs/screenshots/teacher-staff-lab.png) | ![AI Teacher — scale construction and theory explorers](docs/screenshots/teacher-scale-theory.png) |
| ![AI Teacher — timeline](docs/screenshots/teacher-timeline.png) | ![AI Teacher — reflection and feedback](docs/screenshots/teacher-reflection.png) |
| ![AI Teacher — practice lab](docs/screenshots/teacher-practice.png) | ![AI Teacher — live activity telemetry](docs/screenshots/teacher-activity.png) |
| ![AI Teacher — auto-scroll to the next exercise](docs/screenshots/teacher-auto-scroll.png) | |

## Features

- **Nine modules** — switch from the compact mode list in the sidebar: AI Teacher, Chord Progressions, Scales & Modes, Chord Builder, Intervals, Roman Numerals, Ear Training, Voice Leading, Tonnetz.
- **AI Teacher** — a personal music teacher that operates the app. Built on **Rig** with **OpenCode Go** inference (`OPENCODE_API_KEY`, in-app model picker or `THEORYBOX_TEACHER_MODEL`, default `deepseek-v4.1-flash`) and a stable conversation cache key. The teacher explains concepts conversationally (streaming), composes lessons at runtime from an **A2UI v0.9-inspired** validated component catalogue (`Column`/`Row`/`Card`, text/callout/button/choice/input/progress/feedback, `Piano`, key-signed melody/chord/scale `Staff`, playable `ChordDiagram`/`ScaleDiagram`/`Progression`, `Timeline`, `CircleOfFifths`, `Tonnetz`, `Playback`, and interval/chord/scale/progression/ear-training exercises), and updates individual components incrementally. Lessons, data bindings and malformed updates are validated atomically; only registered components/actions are allowed. Tools let the agent create/update surfaces, start exercises, **suspend in `await_interaction` without spending inference tokens** while TheoryBox evaluates MIDI locally, read structured results (`expected`, `attempts`, `elapsed_ms`, `mistakes` with unexpected/missing tones), demonstrate audio, query authoritative theory, and read persistent student progress. Includes a **single unified scrolling stream** that renders the live lesson surface and the conversation thread together, with a full-width message composer fixed at the bottom and transient thinking/waiting status cards above it, streaming Markdown explanations, a prominent animated thinking/progress state with **live activity telemetry** (active elapsed time, model-call count, input/output/cached token counts, and recent tool calls with friendly labels, argument summaries, durations and failures shown in the thinking bubble and waiting bar), **auto-advance** through pending lesson exercises with automatic scrolling to bring the active exercise into view, a model picker plus quick presets, cancellation/interruption, topic prompts, a bundled offline sample lesson (same protocol fixture) that exercises **every catalogue component** (all 38 components, verified by a fixture completeness test), playable chord/scale/progression cards and key-signed staff melodies/chords/scales, proper ♭/♯ glyphs in note/key text throughout the app (staves, diagrams, keyboard labels, circle of fifths, Tonnetz, feedback and all trainer UI), a narrative `Timeline` component, interactive Reflection `Choice`/`TextInput`/`Progress`/`Feedback` examples, all five exercise components (chord, interval, scale, progression, ear training), local Hint/Retry/Skip/Hear controls, best-effort fast grading tips from OpenCode Go System One decision models (`jev-1.16` by default, `THEORYBOX_TEACHER_DECISION_MODEL=off` to disable; deterministic local grading remains authoritative), reset current session (archives it automatically), resume archived lessons, clear progress history, and persisted conversation/lesson/progress profiles. Lesson composition guidance steers the teacher to put detailed content in the main lesson surface, keep chat replies concise, and batch tool calls (default per-reply budget raised to 30 model turns, configurable with `THEORYBOX_TEACHER_MAX_TURNS`). See [docs/teacher-mode.md](docs/teacher-mode.md) for the protocol subset, tools, limits and testing details.
- **Chord Progressions** — 20 diatonic progressions (8 major, 12 minor) in all 12 major and 12 minor keys, with correctly spelled seventh chords (key signatures follow the relative major, e.g. D minor uses `Bb`, Bb minor uses flats). Key tonic is chosen from a **circle of fifths** in the key card (Major/Minor toggle beside it).
- **Shared circle of fifths** — the same reusable widget (`src/circle.rs`) picks the tonic in Chord Progressions (compact style beside the mode toggle) and Scales & Modes (large style): 12 nodes in fifths order with both spellings on accidental nodes (rendered as proper ♯/♭ glyphs), click any node to select, centre shows the correctly spelled current key/root.
  - Major: `ii–V–I`, `I–vi–IV–V`, `I–V–vi–IV`, `vi–IV–I–V`, `I–IV–V`, `I–ii–IV–V`, `I–vi–ii–V`, `iii–vi–ii–V`.
  - Minor: `i–iv–V–i`, `i–iiø–V–i`, `i–VI–iiø–V`, `III–VI–iiø–V`, `iiø–V–i`, `iiø–V–i–VI`, `i–VI–III–VII`, `i–VII–VI–VII`, `i–iv–VII–III`, `i–VI–iv–V`, `i–III–VII–iv`, `VI–VII–i` — five of the twelve include `iiø–V`, mirroring the major library's ii–V variants. Minor uses the natural minor scale with a harmonic-minor `V7` (and half-diminished `iiø7`).
- **Scales & Modes** — nine scales in every root: Major, Natural Minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian, Harmonic Minor, and Melodic Minor. Roots are picked from the shared **circle of fifths** (or **↻ New root** / `N` for a random root). Play each degree in order from root to octave; the scale staff ticks off notes as you go (green done, blue current, grey upcoming), shows the scale's key signature on the stave and suppresses diatonic accidentals on notes, the next note is dotted on the piano, wrong notes are explained, and the scale's whole/half/augmented-step pattern is shown. **♪ Play scale** (or `R`) plays root to octave through the synth. Note spelling follows each scale's parent major key signature using proper diatonic letters (e.g. C Dorian shows `Eb`/`Bb`, A harmonic minor shows `G#`, and extreme keys show double accidentals where theory requires them), rendered with proper ♭/♯ glyphs across the UI.
- **Chord Builder** — build any of 9 chord qualities (major/minor/diminished/augmented triads; major 7, minor 7, dominant 7, half-diminished 7, diminished 7) from a random root, with optional inversions. Detection checks exact pitch classes *and* the requested bass note; the stave shows the spelling (including double accidentals), and **Hear chord** plays it.
- **Intervals** — play a named interval above or below a random root (all 12 intervals from minor 2nd to perfect octave). Detection checks both notes and that the lower note is the right bass for the direction. The stave shows the root; **Hear interval** plays root then interval.
- **Roman Numerals** — random major or minor key plus a diatonic Roman numeral (`i`, `iiø`, `V7`, `VI`, …). Build the four-tone chord; the reference stave is revealed on success (with **Hear chord** available).
- **True Ear Training** — synthesized audio clips with 8 quiz types: **Intervals**, **Chord Quality**, **Inversions**, **Cadences**, **Progressions**, **Scales & Modes**, **Key Signatures** (visual clue), and **Playback** (listen to a 4-note pattern and reproduce it on MIDI/on-screen piano). Multiple-choice questions give four options, immediate scoring and explanations; **Hear again** replays.
- **Voice Leading** — connect 3- or 4-chord progressions (`ii–V–I`, `vi–ii–V–I`, `I–vi–ii–V`) so every voice moves at most **2 semitones** between chords. Chord tones are validated, voice matching is optimised over all pairings, and jumps/extra voices are explained.
- **Neo-Riemannian Tonnetz** — a full-card, repeating triangular lattice of all **24 major and minor triads** (periodic pitch-class tiling, clipped edge-to-edge so there is no dead space). Major triangles are deep slate-blue, minor triangles deep plum; **every repeated copy** of the current triad lights up (triangle, printed name, and its pitch-class vertices). Triad names are printed directly inside the triangles — there are no pill buttons; the **entire triangle is clickable**. Every fully visible copy has its three edges color-coded and labeled directly on the lattice with clickable **P** (parallel, warm gold), **L** (leading-tone exchange, mint), and **R** (relative, coral) badges (also matched on the transform buttons); each move changes one note by a semitone and plays the new triad. Shows target chords on the P/L/R buttons, a clickable **Path** of recent triads, a move counter, and syncs with the synth scope (which names the active chord). `N` picks a random triad.
- **Scale degree finder** — inside Scales & Modes, a drill toggle asks for a random degree of the current scale/mode (“Find degree 5 of F# Major”) with no target dot on the keyboard; wrong notes identify which degree you actually played.
- **Exact chord detection** — a chord is confirmed only when every chord tone is held and no foreign note is sounding. Leftover notes from the previous chord block detection until released; octave doublings and inversions are fine. Legato playing works because detection is re-evaluated on note release too.
- **Built-in audio + synth scope** — `src/audio.rs` synthesizes PCM tones (additive sine partials with envelopes) and `src/player.rs` mixes/plays them through one persistent `cpal` output stream (CoreAudio on macOS) with linear resampling to the device rate; no subprocesses or temp files. Replacing a clip (e.g. changing chord while the previous one rings) crossfades the old clip out over 12 ms instead of cutting it off mid-waveform, avoiding clicks. Hear buttons, Ear Training clips, and every computer-keyboard or on-screen-piano note use it (notes can overlap for chords/arpeggios). A live **Synth Scope** above the sidebar tip plots the latest synthesized waveform directly from PCM samples and animates at 30 fps while sound is active. Overlapping computer-keyboard / on-screen-piano notes are summed as separate voices on a shared timeline, so held chords show the combined polyphonic waveform. It is note-aware: it picks the newest sounding block and lowest note as its trigger, locks the horizontal window to a whole number of that note's cycles (advancing only by whole periods), auto-gains the trace through the decay, and labels the active harmony: a chord name when multiple notes are sounding (with slash bass for inversions, e.g. `LIVE · Cmaj7/E`), joined note names if the set isn't a tertian chord, or the trigger note otherwise (`LIVE · C4`). Three full-width, evenly spaced control rows under the trace shape the actual synthesis: **WAVE** (Soft / Bright / Hollow / Pure), **TONE** (five harmonic-brightness steps), and **RING** (Short / Natural / Long decay). Playback is silenced in unit tests/simulator builds (the simulator asserts quiz/audio-question state, clip requests, and scope publishing).
- **Live guidance** — feedback shows the confirmed chord and the next target; the hint line tells you which chord tones are missing or which wrong notes to release. Expected tones are marked on the keyboard, held chord tones glow blue, and wrong held notes glow amber.
- **Engraved staff notation** — the progression is rendered on a treble staff (one bar per chord, stacked chord tones with stems, accidentals, clef, chord symbols and note names) and the scale is rendered ascending from root to octave with its proper key signature (diatonic notes omit inline accidentals). Notation glyphs (clef, noteheads, accidentals, key-signature sharps/flats, naturals) come from **Bravura**, the reference SMuFL engraving font (bundled under the SIL OFL), placed on the standard SMuFL em/staff-space grid with collision-avoiding accidental columns. Done/current/upcoming notes are color-coded on the stave.
- **MIDI input** — CoreMIDI ports via `midir` with a robust MIDI byte parser (running status, 1- and 2-byte channel messages, system common/realtime bytes), plus raw USB MIDI device detection and hotplug handling via `nusb`. Ports are polled every 2 seconds; click a port to connect or disconnect.
- **Works without hardware** — a clickable 2-octave on-screen piano and a computer-keyboard piano layout (`A W S E D F T G Y H U J K O L P ;` for C4–E5).
- **Teacher keyboard handling** — click the chat box to type; `Enter` sends and `Esc` (or **⌨ Play on keys**) returns computer keys to the piano. The on-screen and computer keyboards, plus MIDI, all answer the active lesson exercise immediately with local feedback.
- **Keyboard shortcuts** — every action button shows its key: `R` hears/replays the current clip or chord in Chord Builder/Intervals/Roman/Ear Training and plays the scale in Scales & Modes, `I` toggles Chord Builder inversions, and `N` advances the exercise (new key/root/chord/interval/numeral/question/exercise/random Tonnetz triad, or Next degree in Scales' Degree finder). In **Tonnetz**, `P` / `L` / `R` apply parallel / leading-tone / relative transforms (`P`/`L`/`R` are reserved there instead of playing piano notes). `1`–`8` pick a progression in Chord Progressions, `1`–`9` pick a scale in Scales & Modes, `1`–`3` pick a Voice Leading progression, and `1`–`4` answer an Ear Training multiple-choice question. `M` toggles Major/Minor on the same tonic. `A`–`;` play notes (with synth audio). `⌘Q` quits.
- **Collapsible sidebar** — collapse the left panel to a compact icon rail (with expand control, mode icons and MIDI status) to give the active lesson or trainer more horizontal room. Works everywhere, including AI Teacher, and persists across mode switches until expanded again.
- **Integrated window chrome** — no native titlebar strip and no extra header row: content starts near the top of the window (14 px page top padding), while the traffic lights sit directly over the sidebar's compact TheoryBox brand row. That brand row is fixed outside the sidebar's scroll region and is the drag handle, supporting double-click titlebar actions.
- **Resilient** — if MIDI isn't available the app still runs with the on-screen piano; stopping or losing a MIDI port releases any held notes so nothing gets stuck.

## Requirements

- macOS (gpui-kit's Apple gpui platform backend; the code is structured so other gpui platforms could be added).
- Rust **1.100.1** (pinned in `mise.toml`; gpui 0.3's macros use `str::trim_prefix_suffix`, stabilized in 1.100).

AI Teacher live inference needs an OpenCode Go subscription key. Save it in-app from **AI Teacher → ⚙**: it is stored securely in the **macOS login Keychain** (`service = com.theorybox.teacher`, `account = opencode-api-key`) and never written to the lesson profile or logs. Saving the key reconnects the teacher immediately without restarting. The `OPENCODE_API_KEY` environment variable remains a fallback for development:

```sh
export OPENCODE_API_KEY=...               # optional fallback when no in-app key is saved
export THEORYBOX_TEACHER_MODEL=deepseek-v4.1-flash   # optional model override
```

Without a key the app still runs and Teacher mode explains how to connect; the bundled interactive sample lesson works offline. Profiles live at `~/Library/Application Support/TheoryBox/teacher_profile.json` (override with `THEORYBOX_TEACHER_PROFILE` or `THEORYBOX_DATA_DIR`).

The app depends on `gpui-kit = "1.1.0"` alone for GPUI (imports use `gpui_kit::*`). Its default features enable `runtime_shaders` on `gpui_platform`, so Metal shaders compile at runtime and no full Xcode Metal toolchain is needed, and `font-kit`, required for text rendering on macOS. `main.rs` bootstraps with `gpui_kit::application().with_assets(gpui_kit::assets::Assets)`, calls `gpui_kit::init(cx)`, and opens the window through `gpui_kit::open_window`, which wraps the app view in `gpui_kit::base::Root`.

## Running

```sh
mise install        # installs Rust 1.100.1 from mise.toml
cargo run           # debug build
cargo run --release # optimized build
```

The window opens at 1200×860 (minimum size) and centers on the primary display. The Dock icon is embedded (`assets/icon.png`). For a proper `.app` bundle with `AppIcon.icns`:

```sh
scripts/bundle.sh       # builds dist/TheoryBox.app (release build + Info.plist + icon)
```

The icon is generated from code in `scripts/make_icon.swift`; regenerate assets with `scripts/make_icon.sh` (writes `assets/icon.png` and `assets/AppIcon.icns`).

The staff uses Bravura (SIL OFL, see `assets/fonts/Bravura-OFL.txt`). gpui's font loader rejects fonts without an `m` glyph, so `scripts/prepare_notation_font.py` (run via `scripts/make_notation_font.sh`, needs `fonttools`) creates the renamed derivative `assets/fonts/TheoryBoxNotation.otf` with an `m` mapping added; the app loads that via `staff::load_fonts`.

## Controls

| Action | How |
| --- | --- |
| Switch module | Click any of the 9 modes in the sidebar |
| Configure the AI teacher | In **AI Teacher**, click the **⚙** settings icon: store an OpenCode Go API key in the macOS Keychain, choose a model preset or type a model id, resume old lessons, or reset the lesson/chat/progress. Saving reconnects live inference immediately |
| See/change the model | The chat header shows **Model: deepseek-v4.1-flash** (or the current model). Open **⚙** to pick a preset or custom OpenCode Go model id (saved to `teacher_settings.json`; `THEORYBOX_TEACHER_MODEL` is the fallback) |
| Reset or resume a lesson | **⚙ → SESSION**: **Reset lesson & chat** archives the current lesson first, clears the workspace and shows it under **RESUME A RECENT LESSON**. **Clear progress history** resets student progress only. Two-step confirmation prevents accidents |
| Collapse the sidebar | Click the **‹** icon beside **MODE**; click **›** on the icon rail to restore it |
| Ask the AI teacher | In **AI Teacher**, type in the message composer at the bottom of the main panel and press `Enter` (or click **Send**); click a suggested prompt or **Open sample lesson** to start offline |
| Interrupt the teacher | Click **Stop** while it is thinking or waiting for an exercise |
| Pick a key / root | Click a node on the **circle of fifths**, or press **↻ New key** / **↻ New root** / `N` for a random one |
| Toggle Major / Minor | Click **Major**/**Minor** beside the circle in Chord Progressions, or press `M` |
| Pick a progression | Click a progression pill or press `1`–`8` (Voice Leading: `1`–`3`) |
| Pick a scale / mode | Click a scale pill or press `1`–`9`; use **Scale run** / **Degree finder** to switch drills |
| Hear a clip | Click **♪ Hear chord** / **♪ Hear interval** / **♪ Hear again**, or press `R` (Ear Training also plays automatically when you open or advance it) |
| Toggle inversions | Click **Inversions** in Chord Builder or press `I` |
| Answer a quiz | Click an option or press `1`–`4` in Ear Training |
| Next exercise | Click the module's **↻ New …** button or press `N` (in Degree finder, `N` is **Next degree**) |
| Explore the Tonnetz | Click anywhere inside a triad triangle, press `P`/`L`/`R` (or click the edge badges) to transform the current triad, press `N` for a random triad, or click a **Path** chip to revisit it |
| Play notes (MIDI) | Connect a MIDI keyboard, click its port in the sidebar, then play |
| Play notes (mouse) | Click and hold keys on the on-screen piano (synthesized note audio) |
| Play notes (computer keyboard) | `A W S E D F T G Y H U J K O L P ;` → C4–E5 (synthesized note audio; `R`/`I` are reserved for actions because `H` is A4) |
| Disconnect MIDI | Click the active port again or use **Stop listening** |
| Quit | `⌘Q` or close the window |

## Testing & simulation

```sh
cargo test                              # 128 unit tests: theory, MIDI parsing, staff, circle, scales, chords, interval/chord builder, Roman numerals, voice leading, tonnetz transforms/lattice/hit-testing, ear-training quizzes, WAV synth controls + polyphonic scope mixing + trigger + chord naming + cpal mixer/resampling/crossfade
scripts/simulate.sh                     # full offscreen E2E run, writes PNGs to sim-out/
cargo run --features sim -- --sim out   # same, custom output directory
```

The simulator (`src/sim.rs`, enabled by the `sim` cargo feature; 74 checks) boots the real `TheoryBox` view inside gpui's `VisualTestAppContext` under `gpui_kit::init` and `gpui_kit::base::Root` with offscreen Metal rendering and a deterministic scheduler. It drives a complete session with real events:

- synthetic MIDI note-on/note-off events through the chord-progression trainer, **Chord Builder** (inversions + bass validation), **Intervals**, **Roman Numerals**, **Voice Leading** (smooth and rejected motion), and Ear Training **Playback**,
- real mouse-down/up clicks on piano keys located from the painted scene (white key C4 and black key Db4 — including a regression check that the black key occludes the white key underneath it),
- computer-keyboard note presses and shortcuts (`A`, `3`, `N`, `M`, `R`, `I`, quiz number keys, and Scales shortcuts `1`, `N` including Degree finder),
- interactions across all nine modules: scale-degree finder, chord builder target playback, intervals, Roman numeral solve + stave reveal, Ear Training choice scoring + playback sequence, voice-leading completion, Tonnetz `R → L → P` keyboard transforms, and AI Teacher fixture + scripted Rig mock-agent lesson flow (construct lesson → await Cmaj7 → adapt to C7 → final explanation); plus circle-of-fifths key/root selection, mode switching, and all the earlier chord/scale assertions,
- real rendered PNG screenshots (`sim-out/01-start.png` … `34-collapsed-sidebar-scales.png`, including `24a-teacher-building-lesson.png`, `24-teacher-fixture.png`, `24b-teacher-rich-components.png`, `24c-teacher-melody-timeline.png`, `24d-teacher-staff-lab.png`, `24e-teacher-scale-theory.png`, `24f-teacher-reflection.png`, `24g-teacher-active-exercise.png`, `24h-teacher-practice-row1.png`, `24i-teacher-practice-row2.png`, `25-teacher-local-feedback.png`, `26-teacher-thinking.png`, `26a-teacher-activity.png`, `27-teacher-agent-lesson.png`, `27b-teacher-agent-exercise.png`, `28-teacher-adaptive.png`, `29-teacher-lesson-complete.png`, `30-teacher-settings.png`, `31-teacher-reset-history.png`, `32-teacher-resumed.png`, `33-teacher-collapsed-sidebar.png`, `34-collapsed-sidebar-scales.png`).

It needs no visible window, screen-recording permission, or accessibility permission.

## Architecture

| File | Responsibility |
| --- | --- |
| `src/main.rs` | gpui-kit bootstrap (`application` + assets, `init`, `open_window`/Root), window setup, global quit action, `--sim` entry point |
| `src/app.rs` | Root view: mode navigation, sidebar (MIDI ports, USB hardware), keyboard routing, background MIDI/USB tasks |
| `src/chords.rs` | Chord-progression trainer state machine, chord matching/live hints, key/progression controls |
| `src/circle.rs` | Shared interactive circle-of-fifths widget (large and compact styles) |
| `src/scales.rs` | Scales & Modes state machine, scale picker/root controls, step cards |
| `src/piano.rs` | Shared interactive two-octave on-screen piano |
| `src/staff.rs` | Treble-staff notation: pitch placement, chord/scale voicing, accidentals, ledger lines, stems |
| `src/theory.rs` | Keys, spellings, diatonic chords, progressions, scales/modes |
| `src/tonnetz.rs` | Neo-Riemannian Tonnetz explorer: 24-triad lattice geometry, P/L/R transforms, clickable triangles/vertices, path history, rendering |
| `src/midi.rs` | `midir` port enumeration/listening, pure MIDI byte parser, `nusb` USB MIDI scanning/hotplug |
| `src/audio.rs` | Built-in PCM synth with waveform/tone/ring controls, note/clip staging, voice-summed waveform snapshot for the sidebar scope |
| `src/player.rs` | Persistent `cpal` output stream, real-time clip/note mixer, 44.1 kHz → device-rate resampling, sample-format conversion (no-op in test/sim) |
| `src/icon.rs` | Sets the Dock icon from the embedded PNG at runtime |
| `src/theme.rs` | Shared color palette |
| `src/teacher/` | AI Teacher: `protocol.rs` (A2UI subset + catalogue + validation), `exercise.rs` (local engine), `music.rs` (theory lookup helpers), `credentials.rs` (macOS Keychain API-key store), `settings.rs` (model setting), `history.rs` (archived lesson history/resume), `fixtures.rs` + `lessons/maj7-dom7.json`, `progress.rs` (persistence + progress), `runtime.rs` (Rig/OpenCode Go agent, tools, channels, cancellation, reset/resume), `ui.rs` (native GPUI renderer + workspace + settings panel) |
| `src/sim.rs` | Offscreen E2E simulator + screenshot capture (`sim` feature only) |
| `assets/` | App icon PNG + `.icns`; `assets/fonts/` holds upstream `Bravura.otf`, its OFL license, and the renamed `TheoryBoxNotation.otf` derivative loaded by the app |
| `scripts/` | `simulate.sh`, `bundle.sh`, `make_icon.sh`/`make_icon.swift`, `make_notation_font.sh`/`prepare_notation_font.py` |

Background work runs on gpui's async runtime: a USB scan + hotplug watcher, a 2-second MIDI port poller, a 33 ms MIDI-event drain loop that forwards events into the active mode's trainer entity, and a 33 ms scope ticker that repaints only while synthesized audio is active. Audio runs on a dedicated `theorybox-audio` thread owning the `cpal` stream; the UI sends pre-rendered buffers to the shared mixer.

## Known limitations

- Chord Progressions remains a guided *reading/playing* trainer (staff and note names visible); the **Ear Training** module is the aural counterpart, using synthesized tones rather than a sampled piano.
- Audio output uses `cpal` (CoreAudio on macOS) and is deliberately silent in tests and the offscreen simulator.
- The Synth Scope visualizes the app's own latest synthesized PCM before device-rate resampling/mixing in `player.rs` (not captured system audio output or a resynthesis); it shows the most recent clip or note, phase-locked to the current block's lowest note.
- Progressions (8 major + 12 minor), scales (9), chord qualities (9) and quiz pools are fixed built-in libraries; no custom progression editor yet.
- AI Teacher's protocol is a documented A2UI v0.9 subset (no function-call expressions/list templates); live chat needs `OPENCODE_API_KEY`, while the bundled sample lesson and all local exercises work offline. Spaced repetition is agent-driven via `get_student_progress` rather than a separate scheduler.
- Computer/on-screen note audio uses fixed-length synthesized envelopes (not sampled piano, and not held until key-up); MIDI hardware uses its own sound. Shortcuts are not remappable yet.
- Scale detection matches pitch classes in order (any octave) rather than enforcing a specific register.
- Minor uses natural-minor scale notes with harmonic-minor `V7`. Staff/chord/scale spelling is properly diatonic and may show double accidentals in extreme keys (e.g. `F##` in G# harmonic minor); the on-screen piano labels use a single-accidental lookup table.
- macOS only for now (gpui-kit / gpui_platform Apple backend).
