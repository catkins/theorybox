---
name: theorybox-sim
description: Boot TheoryBox and simulate it end to end offscreen without human interaction — real rendered screenshots, synthetic MIDI/keyboard/mouse input, and state assertions. Use when changing TheoryBox's UI, ear-training logic, MIDI handling, or when verifying that the app still looks and works right.
---

# TheoryBox simulator

TheoryBox is a macOS gpui 0.3 app. You can verify UI and behavior without a visible window, screen-recording permission, or accessibility access by running the built-in offscreen simulator.

## Commands

```sh
cargo test                 # unit tests (theory, MIDI parser, ear-training state machine)
scripts/simulate.sh        # full E2E offscreen run → screenshots in sim-out/
cargo run --features sim -- --sim <out_dir>
```

The simulator boots the real `TheoryBox` view in gpui's `VisualTestAppContext` (offscreen Metal rendering, deterministic scheduler), drives a session, asserts state at each step, and saves real rendered PNGs (`01-start.png`, `02-key-held.png`, …, `12-midi-connected.png`, `13-scales-start.png`, `14-scales-progress.png`, `15-scales-complete.png`); the chord and scale staves are visible in `01-start.png` and `13-scales-start.png`.. Inspect those images with the read/image tool to check visual changes.

## How the simulator works (src/sim.rs)

- `Sim` owns the `VisualTestAppContext`, window handle, root `TheoryBox` entity and `EarTraining` entity.
- `update_ear` / `send_midi` / `play_chord` / `release_chord` drive the same state handlers used by real MIDI events.
- `update_scales` / `send_scales_midi` / `scales_read` do the same for the Scales & Modes module; switch modules with `root.update(&mut cx, |app, cx| app.set_mode(AppMode::Scales, cx))`.
- `find_quad_center(color, min_w, min_h)` inspects `window.painted_quads()` and returns the center of the leftmost matching solid-color quad. It is used to turn the painted piano keys into real mouse click targets; `mouse_down` / `mouse_up` then send real pointer events through gpui hit-testing.
- `screenshot(name)` calls `VisualTestAppContext::capture_screenshot` and writes PNG to the output directory.
- `check(condition, description)` records an assertion and returns an error on failure; all checks use `?` so the run exits non-zero on failure.

## Adding steps

In `run()` in `src/sim.rs`:

```rust
sim.update_ear(|ear, cx| ear.select_progression(2, cx)); // UI handler path
sim.send_midi(MidiEvent::NoteOn { note: 60, velocity: 100 });
sim.cx.simulate_keystrokes(sim.window, "3");             // keyboard shortcut ("m" toggles mode)
sim.screenshot("11-my-new-state")?;
sim.check(sim.ear_read(|ear| ear.detected() == 1), "detected first chord")?;
```

If you add a new clickable visual element that should be tested by real clicks, either give it a distinctive solid color to locate via `find_quad_center`, or simulate it through its state handler and rely on the screenshot for visual verification.

## Gotchas

- `gpui_platform` must keep the `font-kit` feature enabled. Without it macOS uses a no-op text system and every screenshot has zero text.
- Keep `runtime_shaders` enabled; otherwise gpui's build script invokes `xcrun metal`, which isn't available with only Command Line Tools.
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
