# TheoryBox — agent notes

- **Stack**: Rust 1.100.1 (mise), gpui 0.3 + gpui_platform 0.3 (`runtime_shaders`, `font-kit` features), midir 0.11, nusb 0.2, rand 0.10.
- **Run**: `cargo run` (macOS desktop app, 1200×860 min size). App icon: `assets/icon.png` + `assets/AppIcon.icns`, regenerated with `scripts/make_icon.sh`; `.app` bundle via `scripts/bundle.sh` (outputs `dist/TheoryBox.app`).
- **Test**: `cargo test` (40 unit tests).
- **Visual/E2E simulation**: `scripts/simulate.sh` or `cargo run --features sim -- --sim sim-out`. Boots the real view offscreen in gpui's `VisualTestAppContext`, drives MIDI/mouse/keyboard input, asserts state, saves real rendered PNGs to `sim-out/` (gitignored). Read the PNGs to review visual changes. Details: `.opencode/skills/theorybox-sim/SKILL.md`.
- **Key invariants**:
  - Keep `font-kit` on `gpui_platform` — without it macOS text is a no-op and screenshots show no text.
  - Keep `runtime_shaders` on `gpui_platform` — avoids needing the full Xcode Metal toolchain.
  - Keys have a `Mode` (`Major` / `Minor`); spelling follows the relative major for minor keys, and minor chords use natural-minor scale roots with harmonic-minor `V7` / half-diminished `iiø7`. Use `theory::progressions_for(mode)` for the 8 major / 8 minor progression lists.
  - Chord detection requires the exact pitch-class set of the expected chord (all four seventh-chord tones, no foreign notes); re-evaluated on note-on and note-off. `detected_on` prevents double-advancing on the same held set.
  - Two modules live in `TheoryBox` (`app::Mode::EarTraining`, `app::Mode::Scales`); MIDI drain and keyboard shortcuts route to the active one, and all held notes are cleared on mode switch / MIDI disconnect. The shared piano is `src/piano.rs`.
  - Scales/chords are spelled diatonically (`theory::spell_letter`/`spell_scale`), supporting double accidentals; `staff.rs` maps names+octaves to treble staff positions and voices chords/scales. Scale detection matches pitch classes in order, ignores auto-repeat while a note is held, and requires 8 steps (root to octave).
  - Both training views render `staff::render_progression_staff` / `staff::render_scale_staff`; staff geometry constants (`STAFF_TOP=18`, `STAFF_BOTTOM=66`, `HALF_GAP=6`, `LINE_GAP=12`) match the note coordinate math.
  - Black piano keys must keep `.occlude()` so clicks don't also trigger the white key underneath.
  - MIDI parser data lengths: 1 byte for `0xC_` program change and `0xD_` channel pressure, 2 for others; realtime bytes (`>= 0xF8`) don't affect running status; system common clears it.
- **Commits**: commit working increments as you go.
