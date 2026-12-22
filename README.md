# TheoryBox

A little music theory trainer for macOS, built in Rust on [gpui](https://gpui.rs) (Zed's GPU-accelerated UI framework).

Pick a key, pick a chord progression, and play each seventh chord in order on a MIDI keyboard — or right on the on-screen piano. TheoryBox listens to note events, confirms each chord as you complete its tones, and guides you with live feedback.

There's also a **Scales & Modes** module: choose a root and a scale, then play its notes in order from root to octave.

## Features

- **Two modules** — switch between **Ear Training** (chord progressions) and **Scales & Modes** from the sidebar.
- **Ear training mode** — 16 diatonic progressions (8 major, 8 minor) in all 12 major and 12 minor keys, with correctly spelled seventh chords (key signatures follow the relative major, e.g. D minor uses `Bb`, Bb minor uses flats).
  - Major: `ii–V–I`, `I–vi–IV–V`, `I–V–vi–IV`, `vi–IV–I–V`, `I–IV–V`, `I–ii–IV–V`, `I–vi–ii–V`, `iii–vi–ii–V`.
  - Minor: `i–iv–V–i`, `i–VI–III–VII`, `i–VII–VI–VII`, `i–iv–VII–III`, `iiø–V–i`, `i–VI–iv–V`, `i–III–VII–iv`, `VI–VII–i`. Minor uses the natural minor scale with a harmonic-minor `V7` (and half-diminished `iiø7`).
- **Scales & Modes** — nine scales in every root: Major, Natural Minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian, Harmonic Minor, and Melodic Minor. Roots are picked from an interactive **circle of fifths** (click any of the 12 nodes, or use **↻ New root** / `N` for a random root). Play each degree in order from root to octave; the scale staff ticks off notes as you go (green done, blue current, grey upcoming), the next note is dotted on the piano, wrong notes are explained, and the scale's whole/half/augmented-step pattern is shown. Note spelling follows each scale's parent major key signature using proper diatonic letters (e.g. C Dorian shows `Eb`/`Bb`, A harmonic minor shows `G#`, and extreme keys show double accidentals where theory requires them).
- **Exact chord detection** — a chord is confirmed only when every chord tone is held and no foreign note is sounding. Leftover notes from the previous chord block detection until released; octave doublings and inversions are fine. Legato playing works because detection is re-evaluated on note release too.
- **Live guidance** — feedback shows the confirmed chord and the next target; the hint line tells you which chord tones are missing or which wrong notes to release. Expected tones are marked on the keyboard, held chord tones glow blue, and wrong held notes glow amber.
- **Engraved staff notation** — the progression is rendered on a treble staff (one bar per chord, stacked chord tones with stems, accidentals, clef, chord symbols and note names) and the scale is rendered ascending from root to octave. Notation glyphs (clef, noteheads, accidentals) come from **Bravura**, the reference SMuFL engraving font (bundled under the SIL OFL), placed on the standard SMuFL em/staff-space grid with collision-avoiding accidental columns. Done/current/upcoming notes are color-coded on the stave.
- **MIDI input** — CoreMIDI ports via `midir` with a robust MIDI byte parser (running status, 1- and 2-byte channel messages, system common/realtime bytes), plus raw USB MIDI device detection and hotplug handling via `nusb`. Ports are polled every 2 seconds; click a port to connect or disconnect.
- **Works without hardware** — a clickable 2-octave on-screen piano and a computer-keyboard piano layout (`A W S E D F T G Y H U J K O L P ;` for C4–E5).
- **Keyboard shortcuts** — `1`–`8` pick a progression in Ear Training, `M` toggles Major/Minor on the same tonic, `N` picks a new key; in Scales & Modes `1`–`9` pick a scale and `N` picks a new root. `⌘Q` quits.
- **Resilient** — if MIDI isn't available the app still runs with the on-screen piano; stopping or losing a MIDI port releases any held notes so nothing gets stuck.

## Requirements

- macOS (gpui's Apple backend; the code is structured so other gpui platforms could be added).
- Rust **1.100.1** (pinned in `mise.toml`; gpui 0.3's macros use `str::trim_prefix_suffix`, stabilized in 1.100).

The build uses gpui's `runtime_shaders` feature, which compiles Metal shaders at runtime, so no full Xcode Metal toolchain is needed at build time. The `font-kit` feature on `gpui_platform` is also required — without it gpui's macOS backend falls back to a no-op text system and renders no text.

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
| Switch module | Click **Ear Training** or **Scales & Modes** in the sidebar |
| Pick a new key / root | Click **↻ New key** / **↻ New root** or press `N` |
| Toggle Major / Minor (ear training) | Click **Major**/**Minor** in the key card, or press `M` |
| Pick a progression | Click a progression pill or press `1`–`8` |
| Pick a scale / mode | Click a scale pill or press `1`–`9` |
| Play notes (MIDI) | Connect a MIDI keyboard, click its port in the sidebar, then play |
| Play notes (mouse) | Click and hold keys on the on-screen piano |
| Play notes (computer keyboard) | `A W S E D F T G Y H U J K O L P ;` → C4–E5 |
| Disconnect MIDI | Click the active port again or use **Stop listening** |
| Quit | `⌘Q` or close the window |

## Testing & simulation

```sh
cargo test                              # 41 unit tests: theory, MIDI parsing, ear-training, scales, staff voicing
scripts/simulate.sh                     # full offscreen E2E run, writes PNGs to sim-out/
cargo run --features sim -- --sim out   # same, custom output directory
```

The simulator (`src/sim.rs`, enabled by the `sim` cargo feature) boots the real `TheoryBox` view inside gpui's `VisualTestAppContext` with offscreen Metal rendering and a deterministic scheduler. It drives a complete session with real events:

- synthetic MIDI note-on/note-off events through the ear-training model,
- real mouse-down/up clicks on piano keys located from the painted scene (white key C4 and black key Db4 — including a regression check that the black key occludes the white key underneath it),
- computer-keyboard note presses and shortcuts (`A`, `3`, `N`, `M`, and Scales shortcuts `1`, `N`),
- state assertions at every step (chord detection, hints, solved state, reset on progression/key change, major/minor toggle, minor progression spelling/detection, wrong-note hints, scale note ordering, wrong scale note feedback, scale completion, staff voicing ranges/ascending order),
- real rendered PNG screenshots (`sim-out/01-start.png` … `15-scales-complete.png`, including `10-minor-mode.png`, `11-minor-chord.png`, `13-scales-start.png`).

It needs no visible window, screen-recording permission, or accessibility permission.

## Architecture

| File | Responsibility |
| --- | --- |
| `src/main.rs` | Window setup, global quit action, `--sim` entry point |
| `src/app.rs` | Root view: mode navigation, sidebar (MIDI ports, USB hardware), keyboard routing, background MIDI/USB tasks |
| `src/ear_training.rs` | Ear-training state machine, chord matching/live hints, key/progression controls |
| `src/scales.rs` | Scales & Modes state machine, scale picker/root controls, step cards |
| `src/piano.rs` | Shared interactive two-octave on-screen piano |
| `src/staff.rs` | Treble-staff notation: pitch placement, chord/scale voicing, accidentals, ledger lines, stems |
| `src/theory.rs` | Keys, spellings, diatonic chords, progressions, scales/modes |
| `src/midi.rs` | `midir` port enumeration/listening, pure MIDI byte parser, `nusb` USB MIDI scanning/hotplug |
| `src/icon.rs` | Sets the Dock icon from the embedded PNG at runtime |
| `src/theme.rs` | Shared color palette |
| `src/sim.rs` | Offscreen E2E simulator + screenshot capture (`sim` feature only) |
| `assets/` | App icon PNG + `.icns`; `assets/fonts/` holds upstream `Bravura.otf`, its OFL license, and the renamed `TheoryBoxNotation.otf` derivative loaded by the app |
| `scripts/` | `simulate.sh`, `bundle.sh`, `make_icon.sh`/`make_icon.swift`, `make_notation_font.sh`/`prepare_notation_font.py` |

Background work runs on gpui's async runtime: a USB scan + hotplug watcher, a 2-second MIDI port poller, and a 33 ms MIDI-event drain loop that forwards events into the ear-training entity.

## Known limitations

- Progressions (8 major + 8 minor) and scales (9) are fixed built-in libraries; no custom progression editor yet.
- Scale detection matches pitch classes in order (any octave) rather than enforcing a specific register.
- Minor uses natural-minor scale notes with harmonic-minor `V7`. Staff/chord/scale spelling is properly diatonic and may show double accidentals in extreme keys (e.g. `F##` in G# harmonic minor); the on-screen piano labels use a single-accidental lookup table.
- The on-screen piano is silent — it's a visual/input fallback; pair with a MIDI keyboard or external synth for sound.
- macOS only for now (gpui_platform Apple backend).
