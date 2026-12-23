---
name: theorybox-sim
description: Boot TheoryBox and simulate it end to end offscreen without human interaction — real rendered screenshots, synthetic MIDI/keyboard/mouse input, and state assertions. Use when changing TheoryBox's UI, chord-progression trainer, scales/modes, MIDI handling, or when verifying that the app still looks and works right.
---

# TheoryBox simulator

TheoryBox is a macOS gpui-kit 1.1.0 (gpui 0.3) app. You can verify UI and behavior without a visible window, screen-recording permission, or accessibility access by running the built-in offscreen simulator.

## Commands

```sh
cargo test                 # unit tests (theory, MIDI parser, all trainers, staff, circle, quizzes, WAV synth)
scripts/simulate.sh        # full E2E offscreen run → screenshots in sim-out/
cargo run --features sim -- --sim <out_dir>
```

The simulator boots the real `TheoryBox` view in gpui's `VisualTestAppContext` (offscreen Metal rendering, deterministic scheduler), drives a session, asserts state at each step, and saves real rendered PNGs (`01-start.png` … `34-collapsed-sidebar-scales.png`, including `24b-teacher-rich-components.png` … `24i-teacher-practice-row2.png`, `26a-teacher-activity.png` and `27b-teacher-agent-exercise.png`), covering every mode including chord builder, intervals, Roman numerals, Ear Training, playback dictation, voice leading, the Neo-Riemannian Tonnetz, and AI Teacher with its unified lesson + conversation stream, composer, playable chord/progression cards, key-signed melody staff and timeline. The simulator drives all nine entities (`chords_read`, `scales_read`, plus `update_builder`, `update_intervals`, `update_roman`, `update_ear`, `update_voice`, `update_tonnetz` and matching `*_read`/`send_*_midi` helpers; Teacher uses `update_teacher`/`teacher_read`/`pump_teacher`/`send_teacher_midi`/`wait_teacher`); audio playback is compiled out under the `sim` feature, so quiz/audio-question generation is asserted through state and the synth-scope waveform snapshot (`audio::scope_snapshot()`) instead. Inspect those images with the read/image tool to check visual changes.

## How the simulator works (src/sim.rs)

- `Sim` owns the `VisualTestAppContext`, window handle, root `TheoryBox` entity and `ChordTrainer` entity.
- `update_chords` / `chords_read` / `send_midi` / `play_chord` / `release_chord` drive the same state handlers used by real MIDI events. `update_builder`, `update_intervals`, `update_roman`, `update_ear`, `update_voice` and their send/read helpers do the same for the other modules; deterministic targets come from `set_target`/`set_exercise`/`set_drill`.
- `update_scales` / `send_scales_midi` / `scales_read` do the same for the Scales & Modes module; switch modules with `root.update(&mut cx, |app, cx| app.set_mode(AppMode::Scales, cx))`. The shared circle-of-fifths widget is `src/circle.rs`; key/root selection is also asserted through `ChordTrainer::select_key` and `ScalesTraining::select_root`.
- `find_quad_center(color, min_w, min_h)` inspects `window.painted_quads()` and returns the center of the leftmost matching solid-color quad. It is used to turn the painted piano keys into real mouse click targets; `mouse_down` / `mouse_up` then send real pointer events through gpui hit-testing.
- AI Teacher in sim uses `spawn_mock` with the real Rig agent loop and tool registry; `sim.teacher_read(|t| ...)` inspects surfaces/exercises/transcript, `sim.update_teacher(|t, cx| t.load_fixture(cx))` loads the bundled JSON lesson, and `t.sim_send_message(...)` drives the scripted acceptance flow. `wait_teacher(ms, |t| ...)` pumps runtime events and polls runtime state (steps 24a–34). `t.sim_apply_surface_message(ServerMessage::create(...), cx)` previews the pending-surface state (24a); `t.sim_scroll_lesson_y(px, cx)` scrolls the lesson pane for rich-component screenshots (24b–24i). `t.sim_preview_activity(cx)`/`t.sim_clear_activity_preview(cx)` drive the deterministic activity-telemetry preview (`26a`); live telemetry is checked through `t.token_usage()`, `t.tool_activity_count()` and elapsed state. Auto-scroll captures bounds during a screenshot paint, so tests capture/pump a tick before asserting `t.sim_lesson_scroll_y() > 0`; pending scroll targets align the active exercise card near the top. The fixture completeness test in `fixtures.rs` asserts all 38 catalogue component kinds are present; `R` in Scales plays the scale through the synth (asserted with `audio::test_play_requests`). The simulator has 74 checks. `t.sim_show_credentials_panel(cx)` previews the in-app Keychain/model/history settings panel without touching the real Keychain; `t.sim_reset_session(cx)` / `t.sim_resume_lesson(id, cx)` exercise archive/resume using the in-memory archive. Sidebar collapse is tested via `app.set_sidebar_collapsed(true, cx)` and `app.sidebar_collapsed()`.
- `screenshot(name)` calls `VisualTestAppContext::capture_screenshot` and writes PNG to the output directory.
- `check(condition, description)` records an assertion and returns an error on failure; all checks use `?` so the run exits non-zero on failure.

## Adding steps

In `run()` in `src/sim.rs`:

```rust
sim.update_chords(|chords, cx| chords.select_progression(2, cx)); // UI handler path
sim.update_scales(|s, cx| s.set_drill(ScaleDrill::Degree, cx));
sim.send_midi(MidiEvent::NoteOn { note: 60, velocity: 100 });
sim.cx.simulate_keystrokes(sim.window, "3");             // keyboard shortcut ("m" toggles mode, "r" hears, "i" inverts)
sim.screenshot("11-my-new-state")?;
sim.check(sim.ear_read(|ear| ear.detected() == 1), "detected first chord")?;
```

If you add a new clickable visual element that should be tested by real clicks, either give it a distinctive solid color to locate via `find_quad_center`, or simulate it through its state handler and rely on the screenshot for visual verification. Teacher audio buttons use accent-blue Play pills and debug selectors (`teacher-chord-play-*`, `teacher-staff-play-*`, `teacher-progression-play-*`); tests/sim should not trigger live decision-model or Keychain access (`spawn_mock` keeps quick feedback disabled).

## Gotchas

- The app uses `gpui-kit` defaults that enable `font-kit` and `runtime_shaders` on `gpui_platform`; keep those features on (don't depend directly on `gpui_platform` or disable gpui-kit defaults). Without `font-kit`, macOS text is a no-op and every screenshot has zero text; without `runtime_shaders`, gpui's build script invokes `xcrun metal`, which isn't available with only Command Line Tools.
- The staff uses the bundled Bravura-derived font via `staff::load_fonts`; the simulator calls it before opening the window. If notation glyphs render as tofu, check that font registration happened and that `TheoryBoxNotation.otf` includes the `m` mapping added by `scripts/prepare_notation_font.py`.
- Requires Rust 1.100.1 (`mise.toml`) for gpui 0.3 macros.
- The simulator is compiled only with `--features sim` on macOS. Normal `cargo run` launches the real app (no `--sim` handling).

## Real app smoke test

```sh
cargo build
./target/debug/theorybox > /tmp/theorybox.log 2>&1 & pid=$!
sleep 3
ps -p $pid            # should still be running (window open)
kill $pid
```
