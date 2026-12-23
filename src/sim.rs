//! Headless end-to-end simulator (built with `--features sim`).
//!
//! Boots the real `TheoryBox` view inside gpui's `VisualTestAppContext`
//! (offscreen Metal rendering, deterministic scheduler), drives a full
//! chord-progression and scales/modes session with synthetic MIDI events and UI state changes,
//! captures real rendered PNG screenshots, and asserts the app state at each
//! step. Runs without a visible window or any accessibility permissions.
//!
//! Usage:
//!   cargo run --features sim -- --sim [out_dir]

use std::path::{Path, PathBuf};

use anyhow::{anyhow, ensure, Result};
use gpui_kit::{
    point, px, rgb, size, AnyWindowHandle, AppContext, Entity, Hsla, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseButton, Pixels, Point, VisualTestAppContext,
};

use crate::app::{Mode as AppMode, TheoryBox};
use crate::chord_builder::ChordBuilder;
use crate::chords::ChordTrainer;
use crate::ear_training::{EarTraining, QuizKind};
use crate::intervals::IntervalTrainer;
use crate::midi::{MidiEvent, MidiPortInfo};
use crate::roman::RomanTrainer;
use crate::scales::{ScaleDrill, ScalesTraining};
use crate::staff;
use crate::teacher::exercise::ExerciseStatus;
use crate::teacher::runtime::AgentStatus;
use crate::teacher::ui::TeacherWorkspace;
use crate::theme;
use crate::theory::{self, Key, Mode, SCALES};
use crate::tonnetz::{TonnetzTrainer, Triad, TriadQuality};
use crate::voice_leading::VoiceLeading;

pub fn requested_output_dir() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    let first = args.next()?;
    if first != "--sim" {
        return None;
    }
    Some(
        args.next()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("sim-out")),
    )
}

struct Sim {
    cx: VisualTestAppContext,
    window: AnyWindowHandle,
    root: Entity<TheoryBox>,
    chords: Entity<ChordTrainer>,
    scales: Entity<ScalesTraining>,
    builder: Entity<ChordBuilder>,
    intervals: Entity<IntervalTrainer>,
    roman: Entity<RomanTrainer>,
    ear: Entity<EarTraining>,
    voice: Entity<VoiceLeading>,
    tonnetz: Entity<TonnetzTrainer>,
    teacher: Entity<TeacherWorkspace>,
    out_dir: PathBuf,
    checks: usize,
}

impl Sim {
    fn new(out_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(out_dir)?;
        let platform = gpui_kit::platform::current_platform(false);
        let mut cx = VisualTestAppContext::new(platform);
        cx.update(|app| {
            gpui_kit::init(app);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, app);
            staff::load_fonts(app);
        });
        let view_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = view_slot.clone();
        let window = cx.open_offscreen_window(size(px(1200.0), px(860.0)), move |window, cx| {
            let view = cx.new(TheoryBox::new_sim);
            *slot.borrow_mut() = Some(view.clone());
            cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
        })?;
        let root = view_slot
            .borrow_mut()
            .take()
            .ok_or_else(|| anyhow!("window build closure did not create TheoryBox"))?;
        let chords = cx.update(|app| root.read(app).chord_trainer());
        let scales = cx.update(|app| root.read(app).scales());
        let builder = cx.update(|app| root.read(app).chord_builder());
        let intervals = cx.update(|app| root.read(app).intervals());
        let roman = cx.update(|app| root.read(app).roman());
        let ear = cx.update(|app| root.read(app).ear_training());
        let voice = cx.update(|app| root.read(app).voice_leading());
        let tonnetz = cx.update(|app| root.read(app).tonnetz());
        let teacher = cx.update(|app| root.read(app).teacher());
        let handle: AnyWindowHandle = window.into();
        cx.run_until_parked();
        Ok(Self {
            cx,
            window: handle,
            root,
            chords,
            scales,
            builder,
            intervals,
            roman,
            ear,
            voice,
            tonnetz,
            teacher,
            out_dir: out_dir.to_path_buf(),
            checks: 0,
        })
    }

    fn check(&mut self, condition: bool, description: &str) -> Result<()> {
        self.checks += 1;
        if condition {
            println!("  ✓ {description}");
            Ok(())
        } else {
            Err(anyhow!("check failed: {description}"))
        }
    }

    fn update_chords(
        &mut self,
        f: impl FnOnce(&mut ChordTrainer, &mut gpui_kit::Context<ChordTrainer>),
    ) {
        self.chords.update(&mut self.cx, |chords, cx| {
            f(chords, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn send_midi(&mut self, event: MidiEvent) {
        self.update_chords(|ear, cx| ear.handle_midi_event(event, cx));
    }

    fn note_on(&mut self, note: u8) {
        self.send_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
    }

    fn note_off(&mut self, note: u8) {
        self.send_midi(MidiEvent::NoteOff { note });
    }

    fn play_chord(&mut self, notes: &[u8]) {
        for &note in notes {
            self.note_on(note);
        }
    }

    fn release_chord(&mut self, notes: &[u8]) {
        for &note in notes {
            self.note_off(note);
        }
    }

    fn chords_read<R>(&self, f: impl FnOnce(&ChordTrainer) -> R) -> R {
        let chords = self.chords.clone();
        self.cx.read(|app| f(chords.read(app)))
    }

    fn update_scales(
        &mut self,
        f: impl FnOnce(&mut ScalesTraining, &mut gpui_kit::Context<ScalesTraining>),
    ) {
        self.scales.update(&mut self.cx, |scales, cx| {
            f(scales, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn send_scales_midi(&mut self, event: MidiEvent) {
        self.update_scales(|scales, cx| scales.handle_midi_event(event, cx));
    }

    fn scales_read<R>(&self, f: impl FnOnce(&ScalesTraining) -> R) -> R {
        let scales = self.scales.clone();
        self.cx.read(|app| f(scales.read(app)))
    }

    fn update_builder(
        &mut self,
        f: impl FnOnce(&mut ChordBuilder, &mut gpui_kit::Context<ChordBuilder>),
    ) {
        self.builder.update(&mut self.cx, |v, cx| {
            f(v, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn builder_read<R>(&self, f: impl FnOnce(&ChordBuilder) -> R) -> R {
        let e = self.builder.clone();
        self.cx.read(|app| f(e.read(app)))
    }

    fn send_builder_midi(&mut self, event: MidiEvent) {
        self.update_builder(|v, cx| v.handle_midi_event(event, cx));
    }

    fn update_intervals(
        &mut self,
        f: impl FnOnce(&mut IntervalTrainer, &mut gpui_kit::Context<IntervalTrainer>),
    ) {
        self.intervals.update(&mut self.cx, |v, cx| {
            f(v, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn intervals_read<R>(&self, f: impl FnOnce(&IntervalTrainer) -> R) -> R {
        let e = self.intervals.clone();
        self.cx.read(|app| f(e.read(app)))
    }

    fn send_intervals_midi(&mut self, event: MidiEvent) {
        self.update_intervals(|v, cx| v.handle_midi_event(event, cx));
    }

    fn update_roman(
        &mut self,
        f: impl FnOnce(&mut RomanTrainer, &mut gpui_kit::Context<RomanTrainer>),
    ) {
        self.roman.update(&mut self.cx, |v, cx| {
            f(v, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn roman_read<R>(&self, f: impl FnOnce(&RomanTrainer) -> R) -> R {
        let e = self.roman.clone();
        self.cx.read(|app| f(e.read(app)))
    }

    fn send_roman_midi(&mut self, event: MidiEvent) {
        self.update_roman(|v, cx| v.handle_midi_event(event, cx));
    }

    fn update_ear(
        &mut self,
        f: impl FnOnce(&mut EarTraining, &mut gpui_kit::Context<EarTraining>),
    ) {
        self.ear.update(&mut self.cx, |v, cx| {
            f(v, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn ear_read<R>(&self, f: impl FnOnce(&EarTraining) -> R) -> R {
        let e = self.ear.clone();
        self.cx.read(|app| f(e.read(app)))
    }

    fn send_ear_midi(&mut self, event: MidiEvent) {
        self.update_ear(|v, cx| v.handle_midi_event(event, cx));
    }

    fn update_voice(
        &mut self,
        f: impl FnOnce(&mut VoiceLeading, &mut gpui_kit::Context<VoiceLeading>),
    ) {
        self.voice.update(&mut self.cx, |v, cx| {
            f(v, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn voice_read<R>(&self, f: impl FnOnce(&VoiceLeading) -> R) -> R {
        let e = self.voice.clone();
        self.cx.read(|app| f(e.read(app)))
    }

    fn send_voice_midi(&mut self, event: MidiEvent) {
        self.update_voice(|v, cx| v.handle_midi_event(event, cx));
    }

    fn update_tonnetz(
        &mut self,
        f: impl FnOnce(&mut TonnetzTrainer, &mut gpui_kit::Context<TonnetzTrainer>),
    ) {
        self.tonnetz.update(&mut self.cx, |v, cx| {
            f(v, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn tonnetz_read<R>(&self, f: impl FnOnce(&TonnetzTrainer) -> R) -> R {
        let e = self.tonnetz.clone();
        self.cx.read(|app| f(e.read(app)))
    }

    fn update_teacher(
        &mut self,
        f: impl FnOnce(&mut TeacherWorkspace, &mut gpui_kit::Context<TeacherWorkspace>),
    ) {
        self.teacher.update(&mut self.cx, |v, cx| {
            f(v, cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn teacher_read<R>(&self, f: impl FnOnce(&TeacherWorkspace) -> R) -> R {
        let e = self.teacher.clone();
        self.cx.read(|app| f(e.read(app)))
    }

    fn pump_teacher(&mut self) -> Result<()> {
        self.teacher.update(&mut self.cx, |v, cx| {
            v.pump_runtime(cx);
        });
        self.cx.run_until_parked();
        Ok(())
    }

    fn send_teacher_midi(&mut self, event: MidiEvent) {
        self.update_teacher(|v, cx| v.handle_midi_event(event, cx));
    }

    fn play_teacher_chord(&mut self, notes: &[u8], hold: bool) {
        for &note in notes {
            self.send_teacher_midi(MidiEvent::NoteOn {
                note,
                velocity: 100,
            });
        }
        if !hold {
            for &note in notes {
                self.send_teacher_midi(MidiEvent::NoteOff { note });
            }
        }
    }

    fn wait_teacher<F>(&mut self, timeout_ms: u64, mut condition: F) -> Result<()>
    where
        F: FnMut(&TeacherWorkspace) -> bool,
    {
        let start = std::time::Instant::now();
        loop {
            self.pump_teacher()?;
            if self.teacher_read(|t| condition(t)) {
                return Ok(());
            }
            if start.elapsed() >= std::time::Duration::from_millis(timeout_ms) {
                return Err(anyhow!(
                    "timed out waiting for teacher state (active={:?}, busy={}, transcript={}, status={:?})",
                    self.teacher_read(|t| t.active_exercise_id().map(str::to_string)),
                    self.teacher_read(|t| t.is_busy()),
                    self.teacher_read(|t| t.transcript_len()),
                    self.teacher_read(|t| t.status())
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn screenshot(&mut self, name: &str) -> Result<()> {
        self.cx.run_until_parked();
        let image = self.cx.capture_screenshot(self.window)?;
        let path = self.out_dir.join(format!("{name}.png"));
        image.save(&path)?;
        println!("  📸 {}", path.display());
        Ok(())
    }

    /// Locate the leftmost rendered quad with the given solid color that is at
    /// least `min_w` × `min_h` logical pixels, and return its center. Used to
    /// turn real painted piano keys into mouse click targets.
    fn find_quad_center(&mut self, color: u32, min_w: f32, min_h: f32) -> Result<Point<Pixels>> {
        let target = Hsla::from(rgb(color));
        let (quads, scale) = self.cx.update_window(self.window, |_, window, _| {
            (window.painted_quads(), window.scale_factor())
        })?;
        let mut matching: Vec<_> = quads
            .into_iter()
            .filter(|q| q.background.as_solid() == Some(target))
            .filter(|q| {
                q.bounds.size.width.0 / scale >= min_w && q.bounds.size.height.0 / scale >= min_h
            })
            .collect();
        matching.sort_by(|a, b| {
            a.bounds
                .origin
                .x
                .0
                .partial_cmp(&b.bounds.origin.x.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(
                    a.bounds
                        .origin
                        .y
                        .0
                        .partial_cmp(&b.bounds.origin.y.0)
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
        });
        let quad = matching
            .first()
            .ok_or_else(|| anyhow!("no painted quad found for color #{color:06x}"))?;
        let x = (quad.bounds.origin.x.0 + quad.bounds.size.width.0 / 2.0) / scale;
        let y = (quad.bounds.origin.y.0 + quad.bounds.size.height.0 / 2.0) / scale;
        Ok(point(px(x), px(y)))
    }

    fn mouse_down(&mut self, position: Point<Pixels>) {
        self.cx.simulate_mouse_down(
            self.window,
            position,
            MouseButton::Left,
            Modifiers::default(),
        );
        self.cx.run_until_parked();
    }

    fn mouse_up(&mut self, position: Point<Pixels>) {
        self.cx.simulate_mouse_up(
            self.window,
            position,
            MouseButton::Left,
            Modifiers::default(),
        );
        self.cx.run_until_parked();
    }
}

pub fn run(out_dir: &Path) -> Result<()> {
    println!("TheoryBox simulation → {}", out_dir.display());
    let mut sim = Sim::new(out_dir)?;

    // ---- 1. Start state: Bb major, ii – V – I ----
    sim.update_chords(|ear, _| {
        ear.set_key(Key::major(10)); // Bb major
        ear.set_progression(0); // ii – V – I
    });
    sim.check(
        sim.chords_read(|ear| ear.key().label()) == "Bb major",
        "key is Bb major",
    )?;
    sim.check(
        sim.chords_read(|ear| ear.chords().len() == 3 && ear.detected() == 0),
        "ii–V–I loaded with 3 chords and nothing detected",
    )?;
    sim.check(
        sim.chords_read(|ear| ear.live_hint()) == "Next up: ii Cm7 — C · Eb · G · Bb",
        "hint prompts for the first chord tones",
    )?;
    sim.screenshot("01-start")?;

    // ---- 2. Real mouse interaction with the on-screen piano ----
    // Click-and-hold the first white key (C4).
    let c4 = sim.find_quad_center(theme::PIANO_WHITE, 30.0, 100.0)?;
    sim.mouse_down(c4);
    sim.check(
        sim.chords_read(|ear| ear.held() == [60]),
        "mouse down on the C4 key holds MIDI note 60",
    )?;
    sim.screenshot("02-key-held")?;
    sim.mouse_up(c4);
    sim.check(
        sim.chords_read(|ear| ear.held().is_empty()),
        "mouse up on the C4 key releases the note",
    )?;

    // Click the first black key (Db4, a wrong note for Cm7).
    let db4 = sim.find_quad_center(theme::PIANO_BLACK, 15.0, 50.0)?;
    sim.mouse_down(db4);
    sim.check(
        sim.chords_read(|ear| ear.held() == [61]),
        "mouse down on the Db4 key holds only MIDI note 61",
    )?;
    sim.check(
        sim.chords_read(|ear| ear.live_hint()) == "Held Db — add C · Eb · G · Bb · release Db",
        "wrong held note is called out in the live hint",
    )?;
    sim.screenshot("03-wrong-note")?;
    sim.mouse_up(db4);
    sim.check(
        sim.chords_read(|ear| ear.held().is_empty()),
        "releasing the black key clears held notes",
    )?;

    // Computer keyboard piano: press "a" (C4), then release it.
    let key_down = |key: &str| KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: Some(key.to_string()),
        },
        is_held: false,
        prefer_character_input: false,
    };
    let key_up = |key: &str| KeyUpEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: Some(key.to_string()),
        },
    };
    sim.cx.simulate_event(sim.window, key_down("a"));
    sim.cx.run_until_parked();
    sim.check(
        sim.chords_read(|ear| ear.held() == [60]),
        "computer key 'a' plays C4",
    )?;
    sim.cx.simulate_event(sim.window, key_up("a"));
    sim.cx.run_until_parked();
    sim.check(
        sim.chords_read(|ear| ear.held().is_empty()),
        "releasing 'a' stops C4",
    )?;

    // ---- 3. Partial chord via MIDI: C Eb G held, missing Bb ----
    sim.play_chord(&[60, 63, 67]);
    sim.check(
        sim.chords_read(|ear| ear.detected() == 0 && ear.held().len() == 3),
        "partial chord does not advance",
    )?;
    sim.check(
        sim.chords_read(|ear| ear.live_hint()) == "Held C · Eb · G — add Bb",
        "live hint lists the missing chord tone",
    )?;
    sim.screenshot("04-partial-chord")?;

    // ---- 3. Complete ii: Cm7 ----
    sim.note_on(70); // Bb
    sim.check(
        sim.chords_read(|ear| ear.detected() == 1),
        "completing Cm7 advances to chord 2",
    )?;
    sim.check(
        sim.chords_read(|ear| ear.feedback().to_string()) == "ii Cm7 ✓",
        "feedback confirms chord ii",
    )?;
    sim.screenshot("05-first-chord")?;

    // ---- 4. Play V: F7 ----
    sim.release_chord(&[60, 63, 67, 70]);
    sim.check(
        sim.chords_read(|ear| ear.detected() == 1 && ear.held().is_empty()),
        "releasing notes clears held state without advancing",
    )?;
    sim.play_chord(&[65, 69, 72, 75]); // F A C Eb
    sim.check(
        sim.chords_read(|ear| ear.detected() == 2),
        "playing F7 advances to chord 3",
    )?;
    sim.screenshot("06-second-chord")?;

    // ---- 5. Play I: Bbmaj7 → solved ----
    sim.release_chord(&[65, 69, 72, 75]);
    sim.play_chord(&[58, 62, 65, 69]); // Bb D F A
    sim.check(
        sim.chords_read(|ear| ear.solved() && ear.detected() == 3),
        "playing Bbmaj7 solves the progression",
    )?;
    sim.check(
        sim.chords_read(|ear| ear.feedback().starts_with("Nice! You played ii – V – I")),
        "solved feedback celebrates completion",
    )?;
    sim.screenshot("07-solved")?;

    // ---- 6. Switch progression via keyboard shortcut (resets progress) ----
    sim.release_chord(&[58, 62, 65, 69]);
    sim.cx.simulate_keystrokes(sim.window, "3");
    sim.cx.run_until_parked();
    sim.check(
        sim.chords_read(|ear| {
            ear.progression_index() == 2
                && ear.chords().len() == 4
                && ear.detected() == 0
                && !ear.solved()
                && ear.held().is_empty()
        }),
        "pressing '3' switches to I–V–vi–IV and resets progress",
    )?;
    sim.screenshot("08-progression-switched")?;

    // ---- 7. New key via keyboard shortcut ----
    let previous_key = sim.chords_read(|ear| ear.key());
    sim.cx.simulate_keystrokes(sim.window, "n");
    sim.cx.run_until_parked();
    let new_key = sim.chords_read(|ear| ear.key());
    sim.check(
        new_key != previous_key && sim.chords_read(|ear| ear.detected() == 0),
        "pressing 'n' picks a different key and resets progress",
    )?;
    sim.screenshot("09-new-key")?;

    // ---- 8. Minor mode and minor progressions ----
    let mode_before = sim.chords_read(|ear| ear.key().mode);
    sim.cx.simulate_keystrokes(sim.window, "m");
    sim.cx.run_until_parked();
    sim.check(
        sim.chords_read(|ear| {
            ear.key().mode == mode_before.other()
                && ear.detected() == 0
                && theory::progressions_for(ear.key().mode).len() >= 8
        }),
        "pressing 'm' switches mode, loads the minor progressions, and resets progress",
    )?;
    sim.screenshot("10-minor-mode")?;

    // A minor, i – iv – V – i: check spelling, chord names, and detection.
    sim.update_chords(|ear, _| {
        ear.set_key(Key::minor(9));
        ear.set_progression(0);
    });
    sim.check(
        sim.chords_read(|ear| {
            let names: Vec<_> = ear.chords().iter().map(|c| c.name.as_str()).collect();
            ear.key().label() == "A minor" && names == ["Am7", "Dm7", "E7", "Am7"]
        }),
        "A minor i–iv–V–i spells Am7 Dm7 E7 Am7",
    )?;
    sim.play_chord(&[57, 60, 64, 67]); // A C E G
    sim.check(
        sim.chords_read(|ear| ear.detected() == 1 && ear.feedback() == "i Am7 ✓"),
        "playing Am7 advances the minor progression",
    )?;
    sim.screenshot("11-minor-chord")?;
    sim.release_chord(&[57, 60, 64, 67]);

    // ---- 9. Sidebar with connected MIDI port (visual fixture state) ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.sim_set_ports(
            vec![
                MidiPortInfo {
                    id: "sim-port-1".into(),
                    name: "Keystation 49 MK3".into(),
                },
                MidiPortInfo {
                    id: "sim-port-2".into(),
                    name: "TheoryBox Loopback".into(),
                },
            ],
            Some("sim-port-2"),
        );
        cx.notify();
    });
    sim.cx.run_until_parked();
    sim.check(
        sim.root.read_with(&sim.cx, |app, _| {
            app.sim_listening_port() == Some("sim-port-2") && app.sim_midi_ports().len() == 2
        }),
        "sidebar shows connected MIDI ports",
    )?;
    sim.screenshot("12-midi-connected")?;

    // Chord-mode circle of fifths: selecting a tonic keeps mode/progression.
    sim.update_chords(|chords, cx| chords.select_key(2, cx)); // D
    sim.check(
        sim.chords_read(|c| {
            c.key().tonic == 2
                && c.key().mode == Mode::Minor
                && c.progression_index() == 0
                && c.detected() == 0
        }),
        "selecting a key on the chord-mode circle of fifths keeps mode and progression",
    )?;

    // ---- 10. Scales & Modes module ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::Scales, cx);
    });
    sim.cx.run_until_parked();
    sim.update_scales(|scales, _| {
        scales.set_root(2); // D
        scales.set_scale(2); // Dorian
    });
    sim.check(
        sim.scales_read(|s| {
            s.root() == 2
                && s.scale_index() == 2
                && s.step() == 0
                && s.feedback() == "Play D Dorian from D to D."
                && s.live_hint() == "Next: D — 1 of 8"
        }),
        "switching to Scales & Modes shows D Dorian from root to octave",
    )?;
    sim.screenshot("13-scales-start")?;
    let scale_plays_before = crate::audio::test_play_requests();
    sim.cx.simulate_keystrokes(sim.window, "r");
    sim.check(
        crate::audio::test_play_requests() == scale_plays_before + 1,
        "pressing 'r' in Scales & Modes plays the current scale through the synth",
    )?;

    // Wrong note first: E is rejected with helpful feedback.
    sim.send_scales_midi(MidiEvent::NoteOn {
        note: 64,
        velocity: 100,
    });
    sim.send_scales_midi(MidiEvent::NoteOff { note: 64 });
    sim.check(
        sim.scales_read(|s| s.step() == 0 && s.feedback() == "Not quite — expected D, played E."),
        "wrong scale note is rejected and explained",
    )?;

    // Play D E F G (first four steps).
    for note in [62u8, 64, 65, 67] {
        sim.send_scales_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
        sim.send_scales_midi(MidiEvent::NoteOff { note });
    }
    sim.check(
        sim.scales_read(|s| {
            s.step() == 4 && s.held().is_empty() && s.live_hint() == "Next: A — 5 of 8"
        }),
        "playing D E F G advances to step 5",
    )?;
    sim.screenshot("14-scales-progress")?;

    // Finish A B C D.
    for note in [69u8, 71, 72, 74] {
        sim.send_scales_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
        sim.send_scales_midi(MidiEvent::NoteOff { note });
    }
    sim.check(
        sim.scales_read(|s| {
            s.solved() && s.step() == 8 && s.feedback() == "Nice! You played D Dorian."
        }),
        "completing the scale solves Scales & Modes",
    )?;
    sim.screenshot("15-scales-complete")?;

    // Keyboard shortcuts route to the active module.
    sim.cx.simulate_keystrokes(sim.window, "1");
    sim.cx.run_until_parked();
    sim.check(
        sim.scales_read(|s| s.scale_index() == 0 && s.step() == 0 && !s.solved()),
        "pressing '1' in Scales mode selects Major and resets progress",
    )?;
    let root_before = sim.scales_read(|s| s.root());
    sim.cx.simulate_keystrokes(sim.window, "n");
    sim.cx.run_until_parked();
    sim.check(
        sim.scales_read(|s| s.root() != root_before && s.step() == 0),
        "pressing 'n' in Scales mode picks a new root",
    )?;

    // ---- 11. Scale degree finder ----
    sim.update_scales(|s, cx| s.set_drill(ScaleDrill::Degree, cx));
    let (s_root, s_idx, deg) = sim.scales_read(|s| (s.root(), s.scale_index(), s.target_degree()));
    let offsets = SCALES[s_idx].intervals;
    let expected_pc = (s_root + offsets[deg]) % 12;
    let wrong_pc = (s_root + offsets[(deg + 1) % 7]) % 12;
    sim.send_scales_midi(MidiEvent::NoteOn {
        note: 60 + wrong_pc,
        velocity: 100,
    });
    sim.send_scales_midi(MidiEvent::NoteOff {
        note: 60 + wrong_pc,
    });
    sim.check(
        sim.scales_read(|s| !s.solved() && s.feedback().contains("degree")),
        "wrong scale degree is explained",
    )?;
    sim.send_scales_midi(MidiEvent::NoteOn {
        note: 60 + expected_pc,
        velocity: 100,
    });
    sim.send_scales_midi(MidiEvent::NoteOff {
        note: 60 + expected_pc,
    });
    sim.check(
        sim.scales_read(|s| s.solved() && s.feedback().starts_with("Degree ")),
        "playing the requested scale degree solves the degree drill",
    )?;
    sim.screenshot("16-scale-degree")?;
    let degree_before = sim.scales_read(|s| s.target_degree());
    sim.cx.simulate_keystrokes(sim.window, "n");
    sim.check(
        sim.scales_read(|s| s.target_degree() != degree_before && !s.solved()),
        "pressing 'n' in degree finder picks a new degree",
    )?;
    sim.update_scales(|s, cx| s.set_drill(ScaleDrill::FullScale, cx));

    // ---- 12. Chord Builder ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::ChordBuilder, cx);
    });
    sim.cx.run_until_parked();
    sim.update_builder(|b, _| b.set_target(10, 4, 1)); // Bb Major 7th, 1st inversion
    let target = sim.builder_read(|b| b.target_midi());
    for &note in &target {
        sim.send_builder_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
    }
    sim.check(
        sim.builder_read(|b| b.solved() && b.feedback().contains("Bb Major 7th")),
        "building Bb Major 7th in 1st inversion succeeds",
    )?;
    sim.screenshot("17-chord-builder")?;
    for note in target {
        sim.send_builder_midi(MidiEvent::NoteOff { note });
    }
    let inv_before = sim.builder_read(|b| b.target_midi());
    sim.cx.simulate_keystrokes(sim.window, "i");
    sim.check(
        sim.builder_read(|b| b.target_midi() != inv_before),
        "pressing 'i' toggles Chord Builder inversions",
    )?;

    // ---- 13. Intervals ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::Intervals, cx);
    });
    sim.cx.run_until_parked();
    sim.update_intervals(|t, _| t.set_target(0, 3, true)); // Major 3rd above C
    sim.send_intervals_midi(MidiEvent::NoteOn {
        note: 60,
        velocity: 100,
    });
    sim.send_intervals_midi(MidiEvent::NoteOn {
        note: 64,
        velocity: 100,
    });
    sim.check(
        sim.intervals_read(|t| t.solved() && t.feedback() == "Major 3rd above C ✓"),
        "playing C and E solves a Major 3rd above C",
    )?;
    let plays_before = crate::audio::test_play_requests();
    sim.cx.simulate_keystrokes(sim.window, "r");
    sim.check(
        crate::audio::test_play_requests() == plays_before + 1,
        "pressing 'r' in Intervals triggers Hear interval",
    )?;
    sim.check(
        crate::audio::scope_snapshot()
            .map(|f| f.samples.len() > 1000 && f.duration_secs > 0.5)
            .unwrap_or(false),
        "Hear interval publishes the synthesized waveform to the scope",
    )?;
    // Let the waveform advance into its sustained portion for the screenshot.
    std::thread::sleep(std::time::Duration::from_millis(150));
    sim.screenshot("18-intervals")?;

    // ---- 14. Roman Numerals ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::RomanNumerals, cx);
    });
    sim.cx.run_until_parked();
    sim.update_roman(|r, _| r.set_target(Key::major(10), 1)); // ii in Bb = Cm7
    for note in [60u8, 63, 67, 70] {
        sim.send_roman_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
    }
    sim.check(
        sim.roman_read(|r| r.solved() && r.feedback() == "ii in Bb major is Cm7 ✓"),
        "building ii in Bb major succeeds",
    )?;
    sim.screenshot("19-roman-numerals")?;

    // ---- 15. True Ear Training ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::EarTraining, cx);
    });
    sim.cx.run_until_parked();
    sim.check(
        sim.ear_read(|q| {
            q.kind() == QuizKind::Intervals
                && q.options().len() == 4
                && !q.prompt().is_empty()
                && q.score() == (0, 0)
        }),
        "ear training starts with a four-option interval question",
    )?;
    sim.screenshot("20-ear-training")?;
    let correct = sim.ear_read(|q| q.correct_index());
    let wrong = (correct + 1) % 4;
    sim.cx
        .simulate_keystrokes(sim.window, &format!("{}", wrong + 1));
    sim.check(
        sim.ear_read(|q| q.answered() && !q.solved() && q.score() == (0, 1)),
        "wrong quiz answer via number key is scored and revealed",
    )?;
    sim.update_ear(|q, cx| q.set_kind(QuizKind::Playback, cx));
    let playback = sim.ear_read(|q| q.playback_target().to_vec());
    sim.check(
        playback.len() == 4 && sim.ear_read(|q| q.kind() == QuizKind::Playback),
        "Playback quiz generates a four-note pattern",
    )?;
    for note in playback {
        sim.send_ear_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
        sim.send_ear_midi(MidiEvent::NoteOff { note });
    }
    sim.check(
        sim.ear_read(|q| q.solved() && q.score() == (1, 2)),
        "playing the heard pattern back solves the Playback quiz",
    )?;
    sim.screenshot("21-ear-playback")?;

    // ---- 16. Voice Leading ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::VoiceLeading, cx);
    });
    sim.cx.run_until_parked();
    sim.update_voice(|vl, _| vl.set_exercise(Key::major(10), 0)); // Bb ii–V–I
    for note in [60u8, 63, 67, 70] {
        sim.send_voice_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
    }
    for note in [60u8, 63, 67, 70] {
        sim.send_voice_midi(MidiEvent::NoteOff { note });
    }
    sim.check(
        sim.voice_read(|v| v.detected() == 1),
        "voice leading accepts the first chord",
    )?;
    for note in [60u8, 63, 65, 69] {
        sim.send_voice_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
    }
    for note in [60u8, 63, 65, 69] {
        sim.send_voice_midi(MidiEvent::NoteOff { note });
    }
    sim.check(
        sim.voice_read(|v| v.detected() == 2),
        "smooth F7 connects from Cm7",
    )?;
    for note in [58u8, 62, 65, 69] {
        sim.send_voice_midi(MidiEvent::NoteOn {
            note,
            velocity: 100,
        });
    }
    sim.check(
        sim.voice_read(|v| v.solved() && v.detected() == 3),
        "smooth Bbmaj7 completes the voice-leading progression",
    )?;
    sim.screenshot("22-voice-leading")?;

    // ---- 17. Neo-Riemannian Tonnetz ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::Tonnetz, cx);
    });
    sim.cx.run_until_parked();
    sim.update_tonnetz(|t, _| t.set_triad(Triad::new(0, TriadQuality::Major)));
    sim.check(
        sim.tonnetz_read(|t| t.current().name() == "C" && t.history_len() == 1),
        "Tonnetz starts from a clean C major triad",
    )?;
    sim.cx.simulate_keystrokes(sim.window, "r");
    sim.check(
        sim.tonnetz_read(|t| t.current().name() == "Am" && t.moves() == 1 && t.history_len() == 2),
        "pressing 'r' applies the Relative transform C → Am",
    )?;
    sim.cx.simulate_keystrokes(sim.window, "l");
    sim.check(
        sim.tonnetz_read(|t| t.current().name() == "F" && t.moves() == 2),
        "pressing 'l' on Am gives F major",
    )?;
    sim.cx.simulate_keystrokes(sim.window, "p");
    sim.check(
        sim.tonnetz_read(|t| t.current().name() == "Fm" && t.moves() == 3 && t.history_len() == 4),
        "pressing 'p' on F gives F minor",
    )?;
    std::thread::sleep(std::time::Duration::from_millis(120));
    sim.screenshot("23-tonnetz")?;

    // ---- 18. AI Teacher ----
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::Teacher, cx);
    });
    sim.cx.run_until_parked();
    sim.wait_teacher(3_000, |t| t.backend_label().contains("mock"))?;
    sim.check(
        sim.teacher_read(|t| t.surfaces().is_empty()),
        "teacher starts with an empty lesson workspace and a scripted mock backend",
    )?;

    // Live tool streams send createSurface before updateComponents; the
    // intermediate empty surface must render a building state, not an error.
    sim.update_teacher(|t, cx| {
        t.sim_apply_surface_message(
            crate::teacher::protocol::ServerMessage::create("pending-lesson", "theorybox"),
            cx,
        );
    });
    sim.check(
        sim.teacher_read(|t| {
            t.surfaces()
                .active()
                .map(|s| s.id == "pending-lesson" && s.components.is_empty())
                .unwrap_or(false)
        }),
        "empty createSurface shows a calm pending-lesson state",
    )?;
    sim.screenshot("24a-teacher-building-lesson")?;

    // Static JSON fixture rendered through the same native component renderer.
    sim.update_teacher(|t, cx| t.load_fixture(cx));
    sim.check(
        sim.teacher_read(|t| {
            t.surfaces()
                .active()
                .map(|s| s.id == "sample-maj7-dom7" && s.component("exercise").is_some())
                .unwrap_or(false)
        }),
        "bundled JSON lesson fixture builds a validated surface",
    )?;
    sim.check(
        sim.teacher_read(|t| t.active_exercise_id() == Some("play-maj7")),
        "fixture exercise component becomes the active local exercise",
    )?;
    sim.screenshot("24-teacher-fixture")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_y(365.0, cx));
    sim.screenshot("24b-teacher-rich-components")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_y(930.0, cx));
    sim.screenshot("24c-teacher-melody-timeline")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_y(1450.0, cx));
    sim.screenshot("24d-teacher-staff-lab")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_y(1900.0, cx));
    sim.screenshot("24e-teacher-scale-theory")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_y(2500.0, cx));
    sim.screenshot("24f-teacher-reflection")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_y(2900.0, cx));
    sim.screenshot("24g-teacher-active-exercise")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_y(3320.0, cx));
    sim.screenshot("24h-teacher-practice-row1")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_y(3680.0, cx));
    sim.screenshot("24i-teacher-practice-row2")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_top(cx));

    // Local MIDI feedback: a wrong chord is captured without inference.
    sim.play_teacher_chord(&[60, 64, 67, 70], false); // C7 instead of Cmaj7
    let fixture_result = sim.teacher_read(|t| t.exercise_result("play-maj7").unwrap());
    sim.check(
        fixture_result.attempts == 1
            && fixture_result.mistakes.len() == 1
            && fixture_result.mistakes[0].unexpected == vec!["Bb".to_string()]
            && fixture_result.mistakes[0].missing == vec!["B".to_string()],
        "wrong chord produces structured local feedback (unexpected Bb, missing B)",
    )?;
    sim.check(
        sim.teacher_read(|t| t.exercise_status("play-maj7") == Some(ExerciseStatus::Pending)),
        "wrong attempt leaves the exercise pending for a retry",
    )?;
    sim.update_teacher(|t, cx| t.sim_activate_exercise("play-maj7", cx));
    // First capture lays out the expanded active exercise so bounds are known;
    // the auto-scroll tick then brings it into place.
    sim.screenshot("25-teacher-local-feedback")?;
    sim.wait_teacher(2_000, |t| t.sim_lesson_scroll_y() > 1.0)?;
    sim.screenshot("25-teacher-local-feedback")?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_top(cx));

    // Rich activity preview (deterministic UI state) showing elapsed time,
    // model/token usage and tool call history in the thinking bubble.
    sim.update_teacher(|t, cx| t.sim_preview_activity(cx));
    sim.check(
        sim.teacher_read(|t| {
            let usage = t.token_usage();
            t.tool_activity_count() == 3
                && usage.requests == 2
                && usage.input_tokens == Some(4760)
                && usage.output_tokens == Some(612)
                && t.turn_elapsed_ms() >= 6800
        }),
        "teacher activity preview exposes tokens, elapsed time and tool calls",
    )?;
    sim.screenshot("26a-teacher-activity")?;
    sim.update_teacher(|t, cx| t.sim_clear_activity_preview(cx));

    // End-to-end acceptance flow through the real Rig agent loop with the
    // deterministic mock model. The agent constructs the lesson at runtime.
    sim.update_teacher(|t, cx| {
        t.sim_send_message(
            "Teach me the difference between a major seventh and a dominant seventh chord.",
            cx,
        );
    });
    sim.check(
        sim.teacher_read(|t| {
            t.status() == AgentStatus::Thinking && t.is_busy() && t.thinking_phase() == 0
        }),
        "sending a prompt immediately shows an animated teacher thinking state",
    )?;
    sim.screenshot("26-teacher-thinking")?;
    sim.wait_teacher(8_000, |t| {
        t.surfaces()
            .active()
            .map(|s| s.id == "lesson-maj7-dom7")
            .unwrap_or(false)
            && t.active_exercise_id() == Some("play-maj7")
            && t.status() == AgentStatus::WaitingForStudent
    })?;
    sim.check(
        sim.teacher_read(|t| {
            t.surfaces()
                .active()
                .map(|s| {
                    s.components.len() == 38
                        && s.component("keyboard").is_some()
                        && s.component("comparison").is_some()
                        && s.component("demo").is_some()
                })
                .unwrap_or(false)
        }),
        "mock agent constructs the comparison lesson via A2UI tools",
    )?;
    sim.check(
        sim.teacher_read(|t| {
            let usage = t.token_usage();
            usage.requests >= 1
                && usage.reported()
                && usage.input_tokens.unwrap_or(0) > 0
                && t.tool_activity_count() >= 6
        }),
        "agent turn reports token usage and tool activity in telemetry",
    )?;
    sim.screenshot("27-teacher-agent-lesson")?;
    // Paint/capture above records exercise bounds; pump the foreground ticker
    // so the pending auto-scroll brings the active exercise into place.
    sim.wait_teacher(2_000, |t| t.sim_lesson_scroll_y() > 1.0)?;
    sim.check(
        sim.teacher_read(|t| t.sim_lesson_scroll_y() > 1.0),
        "new interactive exercise auto-scrolls into view",
    )?;
    sim.screenshot("27b-teacher-agent-exercise")?;

    // Student plays Cmaj7: the app evaluates locally and returns the result.
    sim.play_teacher_chord(&[60, 64, 67, 71], false);
    sim.wait_teacher(8_000, |t| {
        t.active_exercise_id() == Some("play-dom7")
            && t.status() == AgentStatus::WaitingForStudent
            && t.surfaces()
                .active()
                .map(|s| {
                    s.component("exercise")
                        .map(|c| c.exercise_ref().as_deref() == Some("play-dom7"))
                        .unwrap_or(false)
                })
                .unwrap_or(false)
    })?;
    sim.check(
        sim.teacher_read(|t| t.exercise_status("play-maj7") == Some(ExerciseStatus::Completed)),
        "playing Cmaj7 completes the agent-built exercise",
    )?;
    sim.check(
        sim.teacher_read(|t| t.exercise_status("play-dom7") == Some(ExerciseStatus::Pending)),
        "teacher adapts the exercise to a dominant seventh after the result",
    )?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_bottom(cx));
    sim.screenshot("28-teacher-adaptive")?;

    // Student plays C7; the agent explains the difference in its final reply.
    sim.play_teacher_chord(&[60, 64, 67, 70], false);
    sim.wait_teacher(8_000, |t| {
        !t.is_busy()
            && t.status() == AgentStatus::Idle
            && t.last_assistant_text()
                .map(|text| text.contains("That's it!"))
                .unwrap_or(false)
    })?;
    sim.check(
        sim.teacher_read(|t| t.exercise_status("play-dom7") == Some(ExerciseStatus::Completed)),
        "playing C7 completes the adaptive follow-up exercise",
    )?;
    sim.check(
        sim.teacher_read(|t| t.active_exercise_id() == Some("play-maj3")),
        "completing an exercise auto-advances to the next pending practice exercise",
    )?;
    sim.check(
        sim.teacher_read(|t| {
            t.last_assistant_text()
                .map(|text| text.contains("B natural") && text.contains("B♭"))
                .unwrap_or(false)
        }),
        "teacher's final explanation reflects the completed lesson",
    )?;
    sim.screenshot("29-teacher-lesson-complete")?;
    sim.check(
        sim.teacher_read(|t| t.current_model() == "deepseek-v4.1-flash"),
        "teacher reports the active model (deepseek-v4.1-flash default for the mock)",
    )?;

    // In-app settings panel: Keychain key + model picker + history/reset
    // (previewed without touching the real Keychain or settings file).
    sim.update_teacher(|t, cx| t.sim_show_credentials_panel(cx));
    sim.check(
        sim.teacher_read(|t| t.credentials_panel_open()),
        "teacher shows the in-app settings panel with key and model picker",
    )?;
    sim.screenshot("30-teacher-settings")?;

    // Reset archives the lesson, clears the session and shows recent lessons.
    sim.update_teacher(|t, cx| t.sim_reset_session(cx));
    sim.wait_teacher(4_000, |t| {
        t.surfaces().is_empty() && t.transcript_len() == 0 && !t.saved_lesson_ids().is_empty()
    })?;
    sim.check(
        sim.teacher_read(|t| {
            t.saved_lesson_titles()
                .iter()
                .any(|title| title == "Major seventh vs dominant seventh")
        }),
        "reset archives the completed lesson for later resumption",
    )?;
    sim.screenshot("31-teacher-reset-history")?;

    // Resume the archived lesson into the workspace.
    let lesson_id = sim.teacher_read(|t| t.saved_lesson_ids()[0].clone());
    sim.update_teacher(|t, cx| t.sim_resume_lesson(&lesson_id, cx));
    sim.wait_teacher(4_000, |t| {
        t.surfaces()
            .active()
            .map(|s| s.id == "lesson-maj7-dom7")
            .unwrap_or(false)
            && t.last_assistant_text()
                .map(|text| text.contains("That's it!"))
                .unwrap_or(false)
    })?;
    sim.check(
        sim.teacher_read(|t| t.saved_lesson_ids().is_empty()),
        "resuming an archived lesson restores its surfaces and transcript",
    )?;
    sim.update_teacher(|t, cx| t.sim_scroll_lesson_top(cx));
    sim.screenshot("32-teacher-resumed")?;

    // Collapsible sidebar works globally, including while staying in Teacher.
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_sidebar_collapsed(true, cx);
    });
    sim.cx.run_until_parked();
    sim.check(
        sim.cx.read(|app| sim.root.read(app).sidebar_collapsed()),
        "sidebar collapses to a compact icon rail",
    )?;
    sim.screenshot("33-teacher-collapsed-sidebar")?;
    sim.root.update(&mut sim.cx, |app, cx| {
        app.set_mode(AppMode::Scales, cx);
    });
    sim.cx.run_until_parked();
    sim.check(
        sim.cx.read(|app| sim.root.read(app).sidebar_collapsed()),
        "collapsed sidebar stays available across other modes",
    )?;
    sim.screenshot("34-collapsed-sidebar-scales")?;

    ensure!(sim.checks > 0, "simulation should have performed checks");
    println!(
        "simulation OK — {} checks passed, screenshots in {}",
        sim.checks,
        sim.out_dir.display()
    );
    Ok(())
}
