//! Root view: device sidebar + mode content.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use gpui_kit::{
    canvas, div, point, prelude::*, px, rgb, AnyElement, ClickEvent, Context, ElementId, Entity,
    FocusHandle, FontWeight, KeyDownEvent, KeyUpEvent, MouseButton, PathBuilder, Render, Window,
};

use crate::audio::{self, Ring, Waveform};
use crate::chord_builder::ChordBuilder;
use crate::chords::ChordTrainer;
use crate::ear_training::EarTraining;
use crate::intervals::IntervalTrainer;
use crate::midi::{self, MidiEvent, MidiPortInfo, Scanner, UsbChange, UsbMidiDevice};
use crate::roman::RomanTrainer;
use crate::scales::ScalesTraining;
use crate::teacher::ui::TeacherWorkspace;
use crate::theme;
use crate::theory::pretty_accidentals;
use crate::tonnetz::{TonnetzTrainer, Transform};
use crate::voice_leading::VoiceLeading;

/// Computer-keyboard piano mapping: classic `A W S E D F T G Y H U J K` layout,
/// plus the next few keys up to E5.
const KEYBOARD_NOTES: &[(&str, u8)] = &[
    ("a", 60), // C4
    ("w", 61), // Db4
    ("s", 62), // D4
    ("e", 63), // Eb4
    ("d", 64), // E4
    ("f", 65), // F4
    ("t", 66), // Gb4
    ("g", 67), // G4
    ("y", 68), // Ab4
    ("h", 69), // A4
    ("u", 70), // Bb4
    ("j", 71), // B4
    ("k", 72), // C5
    ("o", 73), // Db5
    ("l", 74), // D5
    ("p", 75), // Eb5
    (";", 76), // E5
];

fn chevron_icon(points_left: bool) -> AnyElement {
    canvas(
        |_bounds, _, _| (),
        move |bounds, _, window, _| {
            let center_x = bounds.origin.x + bounds.size.width * 0.5;
            let center_y = bounds.origin.y + bounds.size.height * 0.5;
            let half_h = px(4.0);
            let half_w = px(2.4);
            let mut path = PathBuilder::stroke(px(1.8));
            if points_left {
                path.move_to(point(center_x + half_w, center_y - half_h));
                path.line_to(point(center_x - half_w, center_y));
                path.line_to(point(center_x + half_w, center_y + half_h));
            } else {
                path.move_to(point(center_x - half_w, center_y - half_h));
                path.line_to(point(center_x + half_w, center_y));
                path.line_to(point(center_x - half_w, center_y + half_h));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(theme::TEXT_SECONDARY));
            }
        },
    )
    .w(px(14.0))
    .h(px(14.0))
    .into_any_element()
}

fn sidebar_toggle_button<F>(
    id: &'static str,
    debug_id: &'static str,
    points_left: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
{
    div()
        .id(id)
        .debug_selector(move || debug_id.into())
        .w(px(28.0))
        .h(px(28.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_lg()
        .bg(rgb(theme::SURFACE_RAISED))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
        .active(|s| s.opacity(0.85))
        .on_click(on_click)
        .child(chevron_icon(points_left))
}

/// App modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    ChordTrainer,
    Scales,
    ChordBuilder,
    Intervals,
    RomanNumerals,
    EarTraining,
    VoiceLeading,
    Tonnetz,
    Teacher,
}

const MODES: [(Mode, &str, &str); 9] = [
    (Mode::Teacher, "✦", "AI Teacher"),
    (Mode::ChordTrainer, "♫", "Chord Progressions"),
    (Mode::Scales, "♩", "Scales & Modes"),
    (Mode::ChordBuilder, "♬", "Chord Builder"),
    (Mode::Intervals, "↔", "Intervals"),
    (Mode::RomanNumerals, "IV", "Roman Numerals"),
    (Mode::EarTraining, "♪", "Ear Training"),
    (Mode::VoiceLeading, "⇄", "Voice Leading"),
    (Mode::Tonnetz, "△", "Tonnetz"),
];

pub struct TheoryBox {
    chord_trainer: Entity<ChordTrainer>,
    scales: Entity<ScalesTraining>,
    chord_builder: Entity<ChordBuilder>,
    intervals: Entity<IntervalTrainer>,
    roman: Entity<RomanTrainer>,
    ear_training: Entity<EarTraining>,
    voice_leading: Entity<VoiceLeading>,
    tonnetz: Entity<TonnetzTrainer>,
    teacher: Entity<TeacherWorkspace>,
    mode: Mode,
    sidebar_collapsed: bool,
    focus_handle: FocusHandle,

    // USB hardware state
    usb_devices: Vec<UsbMidiDevice>,
    usb_error: Option<String>,

    // MIDI port state
    midi_ports: Vec<MidiPortInfo>,
    listening_port: Option<String>,
    midi_error: Option<String>,

    // MIDI plumbing
    scanner: Option<Scanner>,
    tx: Sender<MidiEvent>,
    rx: Receiver<MidiEvent>,
    listener: Option<midi::Listener>,
    title_set: bool,
}

impl TheoryBox {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::build(cx, true)
    }

    #[cfg(feature = "sim")]
    pub fn new_sim(cx: &mut Context<Self>) -> Self {
        Self::build(cx, false)
    }

    fn build(cx: &mut Context<Self>, hardware: bool) -> Self {
        let (tx, rx) = mpsc::channel();

        let (scanner, midi_error) = if hardware {
            match Scanner::new() {
                Ok(scanner) => (Some(scanner), None),
                Err(e) => (None, Some(format!("MIDI backend unavailable: {e}"))),
            }
        } else {
            (None, None)
        };
        let midi_ports = scanner.as_ref().map(|s| s.ports()).unwrap_or_default();
        let chord_trainer = cx.new(|_| ChordTrainer::new());
        let scales = cx.new(|_| ScalesTraining::new());
        let chord_builder = cx.new(|_| ChordBuilder::new());
        let intervals = cx.new(|_| IntervalTrainer::new());
        let roman = cx.new(|_| RomanTrainer::new());
        let ear_training = cx.new(|_| EarTraining::new());
        let voice_leading = cx.new(|_| VoiceLeading::new());
        let tonnetz = cx.new(|_| TonnetzTrainer::new());
        let teacher = cx.new(|cx| {
            #[cfg(feature = "sim")]
            let runtime = crate::teacher::runtime::spawn_mock(
                crate::teacher::fixtures::acceptance_script(),
                crate::teacher::runtime::RuntimeConfig::ephemeral(),
            );
            #[cfg(not(feature = "sim"))]
            let runtime = crate::teacher::runtime::spawn_live(
                crate::teacher::runtime::RuntimeConfig::default(),
            );
            TeacherWorkspace::new(cx, runtime)
        });
        let focus_handle = cx.focus_handle();

        if hardware {
            Self::spawn_usb_watcher(cx);
            Self::spawn_port_poller(cx);
            Self::spawn_midi_drain(cx);
            Self::spawn_scope_ticker(cx);
        }

        Self {
            chord_trainer,
            scales,
            chord_builder,
            intervals,
            roman,
            ear_training,
            voice_leading,
            tonnetz,
            teacher,
            mode: Mode::ChordTrainer,
            sidebar_collapsed: false,
            focus_handle,
            usb_devices: Vec::new(),
            usb_error: None,
            midi_ports,
            listening_port: None,
            midi_error,
            scanner,
            tx,
            rx,
            listener: None,
            title_set: false,
        }
    }

    fn spawn_usb_watcher(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // Start watching before the initial scan so devices attached in
            // between aren't missed.
            let watch = nusb::watch_devices();
            match midi::scan_usb_midi().await {
                Ok(devices) => {
                    let _ = this.update(cx, |this, cx| {
                        this.usb_devices = devices;
                        this.usb_error = None;
                        cx.notify();
                    });
                }
                Err(e) => {
                    let message = format!("USB scan failed: {e}");
                    let _ = this.update(cx, |this, cx| {
                        this.usb_error = Some(message);
                        cx.notify();
                    });
                }
            }

            match watch {
                Ok(mut stream) => {
                    use futures::StreamExt;
                    while let Some(event) = stream.next().await {
                        if let Some(change) = midi::classify_hotplug(event) {
                            let _ = this.update(cx, |this, cx| {
                                this.apply_usb_change(change);
                                cx.notify();
                            });
                        }
                    }
                }
                Err(e) => {
                    let message = format!("USB watch failed: {e}");
                    let _ = this.update(cx, |this, cx| {
                        this.usb_error = Some(message);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn spawn_port_poller(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut last = this
                .update(cx, |this, _| this.midi_ports.clone())
                .unwrap_or_default();
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let (fresh, alive) = this
                    .update(cx, |this, _| (this.scan_ports(), true))
                    .unwrap_or_else(|_| (Vec::new(), false));
                if !alive {
                    break;
                }
                if fresh != last {
                    last = fresh.clone();
                    let _ = this.update(cx, |this, cx| {
                        this.apply_port_list(fresh, cx);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn route_midi(&mut self, event: MidiEvent, cx: &mut Context<Self>) {
        match self.mode {
            Mode::ChordTrainer => {
                self.chord_trainer
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
            Mode::Scales => {
                self.scales
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
            Mode::ChordBuilder => {
                self.chord_builder
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
            Mode::Intervals => {
                self.intervals
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
            Mode::RomanNumerals => {
                self.roman
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
            Mode::EarTraining => {
                self.ear_training
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
            Mode::VoiceLeading => {
                self.voice_leading
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
            Mode::Tonnetz => {
                self.tonnetz
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
            Mode::Teacher => {
                self.teacher
                    .update(cx, |view, cx| view.handle_midi_event(event, cx));
            }
        }
    }

    fn spawn_scope_ticker(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut was_active = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let active = crate::audio::scope_animating();
                if (active || was_active) && this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                was_active = active;
            }
        })
        .detach();
    }

    fn spawn_midi_drain(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(33))
                .await;
            let events: Vec<MidiEvent> =
                match this.update(cx, |this, _| this.rx.try_iter().collect::<Vec<_>>()) {
                    Ok(events) => events,
                    Err(_) => break,
                };
            for event in events {
                let _ = this.update(cx, |this, cx| this.route_midi(event, cx));
            }
        })
        .detach();
    }

    fn scan_ports(&self) -> Vec<MidiPortInfo> {
        self.scanner
            .as_ref()
            .map(|scanner| scanner.ports())
            .unwrap_or_default()
    }

    fn apply_port_list(&mut self, fresh: Vec<MidiPortInfo>, cx: &mut Context<Self>) {
        self.midi_ports = fresh;
        if let Some(port_id) = &self.listening_port {
            if !self.midi_ports.iter().any(|p| &p.id == port_id) {
                self.listener = None;
                self.listening_port = None;
                self.midi_error = Some("MIDI input disconnected".into());
                self.clear_all_held(cx);
            }
        }
    }

    fn apply_usb_change(&mut self, change: UsbChange) {
        match change {
            UsbChange::Connected(device) => {
                if !self.usb_devices.iter().any(|d| d.id == device.id) {
                    self.usb_devices.push(device);
                }
                self.usb_devices.sort_by(|a, b| a.name.cmp(&b.name));
            }
            UsbChange::Disconnected(id) => {
                self.usb_devices.retain(|d| d.id != id);
            }
        }
    }

    fn toggle_listen(&mut self, port_id: &str, cx: &mut Context<Self>) {
        if self.listening_port.as_deref() == Some(port_id) {
            self.stop_listening(cx);
            return;
        }
        match midi::start_listener(port_id, self.tx.clone()) {
            Ok(listener) => {
                self.listener = Some(listener);
                self.listening_port = Some(port_id.to_string());
                self.midi_error = None;
                self.clear_all_held(cx);
            }
            Err(e) => {
                self.midi_error = Some(format!("Couldn't open MIDI port: {e}"));
            }
        }
        cx.notify();
    }

    fn stop_listening(&mut self, cx: &mut Context<Self>) {
        self.listener = None;
        self.listening_port = None;
        self.midi_error = None;
        self.clear_all_held(cx);
        cx.notify();
    }

    fn clear_all_held(&mut self, cx: &mut Context<Self>) {
        self.chord_trainer.update(cx, |v, cx| v.clear_held(cx));
        self.scales.update(cx, |v, cx| v.clear_held(cx));
        self.chord_builder.update(cx, |v, cx| v.clear_held(cx));
        self.intervals.update(cx, |v, cx| v.clear_held(cx));
        self.roman.update(cx, |v, cx| v.clear_held(cx));
        self.ear_training.update(cx, |v, cx| v.clear_held(cx));
        self.voice_leading.update(cx, |v, cx| v.clear_held(cx));
        self.tonnetz.update(cx, |v, cx| v.clear_held(cx));
        self.teacher.update(cx, |v, cx| v.clear_held(cx));
    }

    /// Collapse or expand the left navigation sidebar.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    pub fn set_sidebar_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.sidebar_collapsed != collapsed {
            self.sidebar_collapsed = collapsed;
            cx.notify();
        }
    }

    pub fn sidebar_collapsed(&self) -> bool {
        self.sidebar_collapsed
    }

    /// Switch the active training mode.
    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.clear_all_held(cx);
        self.mode = mode;
        if mode == Mode::EarTraining {
            self.ear_training.update(cx, |quiz, cx| quiz.activate(cx));
        } else if mode == Mode::Tonnetz {
            self.tonnetz.update(cx, |trainer, cx| trainer.activate(cx));
        }
        cx.notify();
    }

    #[cfg(feature = "sim")]
    pub fn chord_trainer(&self) -> Entity<ChordTrainer> {
        self.chord_trainer.clone()
    }

    #[cfg(feature = "sim")]
    pub fn scales(&self) -> Entity<ScalesTraining> {
        self.scales.clone()
    }

    #[cfg(feature = "sim")]
    pub fn chord_builder(&self) -> Entity<ChordBuilder> {
        self.chord_builder.clone()
    }

    #[cfg(feature = "sim")]
    pub fn intervals(&self) -> Entity<IntervalTrainer> {
        self.intervals.clone()
    }

    #[cfg(feature = "sim")]
    pub fn roman(&self) -> Entity<RomanTrainer> {
        self.roman.clone()
    }

    #[cfg(feature = "sim")]
    pub fn ear_training(&self) -> Entity<EarTraining> {
        self.ear_training.clone()
    }

    #[cfg(feature = "sim")]
    pub fn voice_leading(&self) -> Entity<VoiceLeading> {
        self.voice_leading.clone()
    }

    #[cfg(feature = "sim")]
    pub fn tonnetz(&self) -> Entity<TonnetzTrainer> {
        self.tonnetz.clone()
    }

    #[cfg(feature = "sim")]
    pub fn teacher(&self) -> Entity<TeacherWorkspace> {
        self.teacher.clone()
    }

    // ---- Simulator hooks (only compiled with the `sim` feature) ----

    #[cfg(feature = "sim")]
    pub fn sim_set_ports(&mut self, ports: Vec<MidiPortInfo>, listening: Option<&str>) {
        self.midi_ports = ports;
        self.listening_port = listening.map(str::to_string);
        self.midi_error = None;
    }

    #[cfg(feature = "sim")]
    pub fn sim_listening_port(&self) -> Option<&str> {
        self.listening_port.as_deref()
    }

    #[cfg(feature = "sim")]
    pub fn sim_midi_ports(&self) -> &[MidiPortInfo] {
        &self.midi_ports
    }

    fn note_for_key(key: &str) -> Option<u8> {
        KEYBOARD_NOTES
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, note)| *note)
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Teacher {
            let handled = self.teacher.update(cx, |teacher, cx| {
                teacher.handle_input_key(event, window, cx)
            });
            if handled {
                return;
            }
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        let key = event.keystroke.key.to_lowercase();
        match key.as_str() {
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                let index = key.parse::<usize>().unwrap_or(1) - 1;
                match self.mode {
                    Mode::ChordTrainer => {
                        self.chord_trainer
                            .update(cx, |view, cx| view.select_progression(index, cx));
                    }
                    Mode::Scales => {
                        self.scales
                            .update(cx, |view, cx| view.select_scale(index, cx));
                    }
                    Mode::EarTraining => {
                        self.ear_training
                            .update(cx, |view, cx| view.select_option(index, cx));
                    }
                    Mode::VoiceLeading => {
                        self.voice_leading
                            .update(cx, |view, cx| view.select_progression(index, cx));
                    }
                    _ => {}
                }
            }
            "r" => match self.mode {
                Mode::ChordBuilder => {
                    self.chord_builder.update(cx, |v, cx| {
                        v.hear_chord();
                        cx.notify();
                    });
                }
                Mode::Intervals => {
                    self.intervals.update(cx, |v, cx| {
                        v.hear_interval();
                        cx.notify();
                    });
                }
                Mode::RomanNumerals => {
                    self.roman.update(cx, |v, cx| {
                        v.hear_chord();
                        cx.notify();
                    });
                }
                Mode::EarTraining => {
                    self.ear_training.update(cx, |v, cx| v.hear_again(cx));
                }
                Mode::Scales => {
                    self.scales.update(cx, |v, _| v.play_scale());
                }
                Mode::Tonnetz => {
                    self.tonnetz
                        .update(cx, |v, cx| v.apply_transform(Transform::R, cx));
                }
                _ => {}
            },
            "p" if self.mode == Mode::Tonnetz => {
                self.tonnetz
                    .update(cx, |v, cx| v.apply_transform(Transform::P, cx));
            }
            "l" if self.mode == Mode::Tonnetz => {
                self.tonnetz
                    .update(cx, |v, cx| v.apply_transform(Transform::L, cx));
            }
            "i" => {
                if self.mode == Mode::ChordBuilder {
                    self.chord_builder
                        .update(cx, |v, cx| v.toggle_inversions(cx));
                }
            }
            "n" => match self.mode {
                Mode::ChordTrainer => {
                    self.chord_trainer.update(cx, |v, cx| v.new_key(cx));
                }
                Mode::Scales => {
                    self.scales.update(cx, |v, cx| v.next_action(cx));
                }
                Mode::ChordBuilder => {
                    self.chord_builder.update(cx, |v, cx| v.new_chord(cx));
                }
                Mode::Intervals => {
                    self.intervals.update(cx, |v, cx| v.new_interval(cx));
                }
                Mode::RomanNumerals => {
                    self.roman.update(cx, |v, cx| v.new_question(cx));
                }
                Mode::EarTraining => {
                    self.ear_training.update(cx, |v, cx| v.next_question(cx));
                }
                Mode::VoiceLeading => {
                    self.voice_leading.update(cx, |v, cx| v.new_exercise(cx));
                }
                Mode::Tonnetz => {
                    self.tonnetz.update(cx, |v, cx| v.new_triad(cx));
                }
                Mode::Teacher => {}
            },
            "m" => {
                if self.mode == Mode::ChordTrainer {
                    self.chord_trainer.update(cx, |v, cx| v.toggle_mode(cx));
                }
            }
            _ => {
                if let Some(note) = Self::note_for_key(&key) {
                    if !event.is_held {
                        crate::audio::play_note(note);
                    }
                    self.route_midi(
                        MidiEvent::NoteOn {
                            note,
                            velocity: 100,
                        },
                        cx,
                    );
                }
            }
        }
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Release notes even if modifiers changed while the key was held,
        // otherwise a modifier press could strand a held note.
        let key = event.keystroke.key.to_lowercase();
        if let Some(note) = Self::note_for_key(&key) {
            self.route_midi(MidiEvent::NoteOff { note }, cx);
        }
    }

    // ---- Rendering ----

    fn render_scope(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = audio::scope_snapshot();
        let synth = audio::settings();
        let entity = cx.entity();
        let active = frame.as_ref().map(|f| f.is_active()).unwrap_or(false);
        let window = if active {
            frame.as_ref().and_then(|f| f.window())
        } else {
            None
        };
        let status_color = if active {
            theme::SCOPE_TRACE
        } else {
            theme::TEXT_FAINT
        };
        let active_notes = frame.as_ref().map(|f| f.active_notes()).unwrap_or_default();
        let mut active_pcs: Vec<u8> = active_notes.iter().map(|midi| midi % 12).collect();
        active_pcs.sort_unstable();
        active_pcs.dedup();
        let status_label = if active {
            if let Some(chord) = crate::chord_builder::name_pitches(&active_notes) {
                format!("LIVE · {chord}")
            } else if active_pcs.len() >= 2 {
                let names: Vec<&str> = active_pcs
                    .iter()
                    .map(|pc| crate::theory::SHARP_NAMES[*pc as usize])
                    .collect();
                format!("LIVE · {}", names.join("+"))
            } else {
                match window.and_then(|w| w.trigger_midi) {
                    Some(midi) => format!(
                        "LIVE · {}{}",
                        crate::theory::SHARP_NAMES[(midi % 12) as usize],
                        midi as i32 / 12 - 1
                    ),
                    None => "LIVE".to_string(),
                }
            }
        } else {
            "IDLE".to_string()
        };
        let trace = match (frame, window) {
            (Some(frame), Some(win)) if active => Some((frame, win)),
            _ => None,
        };
        let scope_surface = div()
            .w_full()
            .h(px(42.0))
            .rounded_md()
            .bg(rgb(theme::SCOPE_BG))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        let left = bounds.origin.x + px(4.0);
                        let right = bounds.origin.x + bounds.size.width - px(4.0);
                        let mid = bounds.origin.y + bounds.size.height * 0.5;

                        let mut grid = PathBuilder::stroke(px(1.0));
                        grid.move_to(point(left, mid));
                        grid.line_to(point(right, mid));
                        if let Ok(path) = grid.build() {
                            window.paint_path(path, rgb(theme::SCOPE_GRID));
                        }

                        let Some((frame, win)) = trace else {
                            return;
                        };
                        let slice = &frame.samples[win.start..win.end];
                        if slice.len() < 2 {
                            return;
                        }
                        // Auto-gain keeps the triggered trace readable through
                        // the synth's decay instead of shrinking to a flat line.
                        let peak = slice
                            .iter()
                            .fold(0.0_f32, |max, sample| max.max(sample.abs()));
                        let gain = if peak > 1e-4 {
                            (0.82 / peak).clamp(1.0, 12.0)
                        } else {
                            1.0
                        };

                        let width_px = (right - left).as_f32().max(1.0);
                        let steps = (width_px as usize).clamp(96, 320);
                        let half_h = bounds.size.height.as_f32() * 0.44;
                        let mut trace = PathBuilder::stroke(px(1.5));
                        for i in 0..steps {
                            let t = i as f32 / (steps - 1) as f32;
                            let idx = (t * (slice.len() - 1) as f32).round() as usize;
                            let sample = slice[idx];
                            let x = left + px(t * width_px);
                            let y = mid - px((sample * gain).clamp(-1.0, 1.0) * half_h);
                            if i == 0 {
                                trace.move_to(point(x, y));
                            } else {
                                trace.line_to(point(x, y));
                            }
                        }
                        if let Ok(path) = trace.build() {
                            window.paint_path(path, rgb(theme::SCOPE_TRACE));
                        }
                    },
                )
                .size_full(),
            );

        div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_lg()
            .bg(rgb(theme::SURFACE))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(section_label("SYNTH SCOPE"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .w(px(5.0))
                                    .h(px(5.0))
                                    .rounded_full()
                                    .bg(rgb(status_color)),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(status_color))
                                    .child(pretty_accidentals(&status_label)),
                            ),
                    ),
            )
            .child(scope_surface)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(scope_label("WAVE"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .children(Waveform::ALL.into_iter().enumerate().map(
                                        |(i, wave)| {
                                            let entity = entity.clone();
                                            synth_pill(
                                                ("synth-wave", i),
                                                format!(
                                                    "synth-wave-{}",
                                                    wave.label().to_lowercase()
                                                ),
                                                wave.label(),
                                                synth.waveform == wave,
                                                move |_, _, cx| {
                                                    audio::set_waveform(wave);
                                                    entity.update(cx, |_, cx| cx.notify());
                                                },
                                            )
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(scope_label("TONE"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .children((0..5u8).map(|step| {
                                        let entity = entity.clone();
                                        synth_tone_step(
                                            ("synth-tone", step as usize),
                                            format!("synth-tone-{step}"),
                                            step <= synth.tone,
                                            step == synth.tone,
                                            move |_, _, cx| {
                                                audio::set_tone(step);
                                                entity.update(cx, |_, cx| cx.notify());
                                            },
                                        )
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(scope_label("RING"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .children(Ring::ALL.into_iter().enumerate().map(
                                        |(i, ring)| {
                                            let entity = entity.clone();
                                            synth_pill(
                                                ("synth-ring", i),
                                                format!(
                                                    "synth-ring-{}",
                                                    ring.label().to_lowercase()
                                                ),
                                                ring.label(),
                                                synth.ring == ring,
                                                move |_, _, cx| {
                                                    audio::set_ring(ring);
                                                    entity.update(cx, |_, cx| cx.notify());
                                                },
                                            )
                                        },
                                    )),
                            ),
                    ),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.sidebar_collapsed {
            return self.render_collapsed_sidebar(cx);
        }
        let scope = self.render_scope(cx);
        let listening_port = self.listening_port.clone();
        let status = if self.listening_port.is_some() {
            ("Listening", theme::SUCCESS)
        } else if self.midi_error.is_some() {
            ("Attention", theme::WARNING)
        } else if self.midi_ports.is_empty() {
            ("No inputs", theme::TEXT_MUTED)
        } else {
            ("Ready", theme::ACCENT)
        };

        let port_rows: Vec<_> =
            self.midi_ports
                .iter()
                .enumerate()
                .map(|(i, port)| {
                    let selected = self.listening_port.as_deref() == Some(port.id.as_str());
                    let entity = cx.entity();
                    let port_id = port.id.clone();
                    div()
                        .id(("port", i))
                        .debug_selector(move || format!("port-{i}"))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_3()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(if selected {
                            theme::ACCENT
                        } else {
                            theme::BORDER
                        }))
                        .bg(rgb(if selected {
                            theme::ACCENT_DIM
                        } else {
                            theme::SURFACE_RAISED
                        }))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                        .active(|s| s.opacity(0.9))
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| this.toggle_listen(&port_id, cx));
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(8.0)).h(px(8.0)).flex_none().rounded_full().bg(
                                    rgb(if selected {
                                        theme::SUCCESS
                                    } else {
                                        theme::TEXT_FAINT
                                    }),
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme::TEXT))
                                        .child(port.name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .pl(px(16.0))
                                .text_size(px(11.0))
                                .text_color(rgb(if selected {
                                    theme::ACCENT_BRIGHT
                                } else {
                                    theme::TEXT_MUTED
                                }))
                                .child(if selected {
                                    "Active · click to stop"
                                } else {
                                    "Click to listen"
                                }),
                        )
                })
                .collect();

        let stop_entity = cx.entity();
        let usb_rows: Vec<_> = self
            .usb_devices
            .iter()
            .map(|device| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(theme::SURFACE_RAISED))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .flex_none()
                            .rounded_full()
                            .bg(rgb(theme::SUCCESS)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT))
                                    .child(device.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(format!("{:04x}:{:04x}", device.vid, device.pid)),
                            ),
                    )
            })
            .collect();

        div()
            .id("sidebar")
            .w(px(300.0))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_3()
            .bg(rgb(theme::SIDEBAR_BG))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            // Brand row doubles as the draggable window handle; the traffic
            // lights sit to its left in the sidebar padding. Keep it outside
            // the scroll region so the window can always be moved.
            .child(
                div().px_4().pt(px(6.0)).flex_none().child(
                    div()
                        .id("sidebar-brand")
                        .debug_selector(|| "sidebar-brand".to_string())
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .pl(px(72.0))
                        .on_mouse_down(MouseButton::Left, |event, window, _| {
                            if event.click_count == 2 {
                                window.titlebar_double_click();
                            } else {
                                window.start_window_move();
                            }
                        })
                        .child(
                            div()
                                .w(px(28.0))
                                .h(px(28.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .bg(rgb(theme::ACCENT_SOFT))
                                .border_1()
                                .border_color(rgb(theme::ACCENT))
                                .text_sm()
                                .text_color(rgb(theme::ACCENT_BRIGHT))
                                .child("♪"),
                        )
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT))
                                .child("TheoryBox"),
                        ),
                ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .pb_4()
                    // Mode
                    .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child({
                        let collapse_entity = cx.entity();
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(section_label("MODE"))
                            .child(sidebar_toggle_button(
                                "sidebar-collapse",
                                "sidebar-collapse",
                                true,
                                move |_, _, cx| {
                                    collapse_entity.update(cx, |this, cx| {
                                        this.toggle_sidebar(cx);
                                    });
                                },
                            ))
                    })
                    .children({
                        MODES.into_iter().enumerate().map(move |(i, (mode, icon, title))| {
                            let selected = self.mode == mode;
                            let entity = cx.entity();
                            div()
                                .id(("mode-nav", i))
                                .debug_selector(move || format!("mode-{}", i))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .rounded_lg()
                                .bg(rgb(if selected {
                                    theme::ACCENT_DIM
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
                                .active(|s| s.opacity(0.9))
                                .on_click(move |_, _, cx| {
                                    entity.update(cx, |this, cx| this.set_mode(mode, cx));
                                })
                                .child(
                                    div()
                                        .w(px(22.0))
                                        .h(px(22.0))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_md()
                                        .bg(rgb(if selected {
                                            theme::ACCENT_SOFT
                                        } else {
                                            theme::SURFACE_HOVER
                                        }))
                                        .text_size(px(11.0))
                                        .text_color(rgb(if selected {
                                            theme::ACCENT_BRIGHT
                                        } else {
                                            theme::TEXT_SECONDARY
                                        }))
                                        .child(icon),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(rgb(if selected {
                                            theme::TEXT
                                        } else {
                                            theme::TEXT_SECONDARY
                                        }))
                                        .child(title),
                                )
                        })
                    }),
            )
            // MIDI input
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(section_label("MIDI INPUT"))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(6.0))
                                            .h(px(6.0))
                                            .rounded_full()
                                            .bg(rgb(status.1)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(theme::TEXT_MUTED))
                                            .child(status.0),
                                    ),
                            ),
                    )
                    .when_some(listening_port, |this, _| {
                        let stop_entity = stop_entity.clone();
                        this.child(
                            div()
                                .id("stop-listening")
                                .debug_selector(|| "stop-listening".to_string())
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(theme::DANGER_DIM))
                                .border_1()
                                .border_color(rgb(0x5a2a2c))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(0x452427)))
                                .active(|s| s.opacity(0.85))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::DANGER))
                                .on_click(move |_, _, cx| {
                                    stop_entity.update(cx, |this, cx| this.stop_listening(cx));
                                })
                                .child("Stop listening"),
                        )
                    })
                    .when(!self.midi_ports.is_empty(), |this| {
                        this.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .children(port_rows),
                        )
                    })
                    .when(self.midi_ports.is_empty(), |this| {
                        this.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .p_3()
                                .rounded_lg()
                                .bg(rgb(theme::SURFACE_RAISED))
                                .border_1()
                                .border_color(rgb(theme::BORDER))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child("No MIDI inputs found"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child("Connect a keyboard, or use the on-screen piano."),
                                ),
                        )
                    })
                    .when_some(self.midi_error.clone(), |this, error| {
                        this.child(
                            div()
                                .p_3()
                                .rounded_lg()
                                .bg(rgb(theme::DANGER_DIM))
                                .text_size(px(11.0))
                                .text_color(rgb(theme::DANGER))
                                .child(error),
                        )
                    }),
            )
            // USB hardware — only shown when devices are present or an
            // error needs attention; the empty state is redundant with the
            // MIDI INPUT section above.
            .when(
                !self.usb_devices.is_empty() || self.usb_error.is_some(),
                |this| {
                    this.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(section_label("USB HARDWARE"))
                            .when(!self.usb_devices.is_empty(), |this| {
                                this.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .children(usb_rows),
                                )
                            })
                            .when_some(self.usb_error.clone(), |this, error| {
                                this.child(
                                    div()
                                        .p_3()
                                        .rounded_lg()
                                        .bg(rgb(theme::DANGER_DIM))
                                        .text_size(px(11.0))
                                        .text_color(rgb(theme::DANGER))
                                        .child(error),
                                )
                            }),
                    )
                },
            )
            .child(div().flex_1())
            .child(scope)
            // Footer tip
            .child(
                div()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(theme::SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("Tip"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(match self.mode {
                                Mode::ChordTrainer => {
                                    "Play all four notes of each chord together. Keys: 1–8 progression · M major/minor · N new key · A–K notes."
                                }
                                Mode::Scales => {
                                    "Play each scale note in order, root to root. Keys: 1–9 scale · N new root / next degree · A–K notes."
                                }
                                Mode::ChordBuilder => {
                                    "Build the named chord with the right bass for its inversion. N new chord · I inversions · R hear chord · A–K notes."
                                }
                                Mode::Intervals => {
                                    "Play the root plus the interval above or below it. N new interval · R hear interval · A–K notes."
                                }
                                Mode::RomanNumerals => {
                                    "Play the four chord tones for the Roman numeral in the shown key. N new numeral · R hear chord · A–K notes."
                                }
                                Mode::EarTraining => {
                                    "Listen, pick the answer or play back the notes. N next question · R hear again · 1–4 answer · A–K playback."
                                }
                                Mode::VoiceLeading => {
                                    "Connect the chords in order; keep every voice within 2 semitones. N new exercise · 1–3 progression · A–K notes."
                                }
                                Mode::Tonnetz => {
                                    "Move around the Tonnetz with P (parallel), L (leading-tone), R (relative). N random triad · click any triangle."
                                }
                                Mode::Teacher => {
                                    "Ask the teacher or try a prompt. Play on the on-screen piano, computer keys or MIDI. Press Esc to return computer keys to the piano after typing."
                                }
                            }),
                    ),
                )
            )
            .into_any_element()
    }

    fn render_collapsed_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let expand_entity = cx.entity();
        let mode_buttons: Vec<AnyElement> = MODES
            .into_iter()
            .enumerate()
            .map(|(i, (mode, icon, _title))| {
                let selected = self.mode == mode;
                let entity = cx.entity();
                div()
                    .id(("mode-rail", i))
                    .debug_selector(move || format!("mode-rail-{i}"))
                    .w(px(40.0))
                    .h(px(34.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .bg(rgb(if selected {
                        theme::ACCENT_DIM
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
                    .text_size(px(14.0))
                    .text_color(rgb(if selected {
                        theme::ACCENT_BRIGHT
                    } else {
                        theme::TEXT_SECONDARY
                    }))
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| this.set_mode(mode, cx));
                    })
                    .child(icon)
                    .into_any_element()
            })
            .collect();
        let status_dot = if self.listening_port.is_some() {
            theme::SUCCESS
        } else if self.midi_error.is_some() {
            theme::WARNING
        } else {
            theme::TEXT_FAINT
        };
        div()
            .id("sidebar-collapsed")
            .debug_selector(|| "sidebar-collapsed".into())
            .w(px(72.0))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .pb_3()
            .bg(rgb(theme::SIDEBAR_BG))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .id("sidebar-collapsed-drag")
                    .w_full()
                    .h(px(40.0))
                    .flex_none()
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .child(sidebar_toggle_button(
                "sidebar-expand",
                "sidebar-expand",
                false,
                move |_, _, cx| {
                    expand_entity.update(cx, |this, cx| {
                        this.toggle_sidebar(cx);
                    });
                },
            ))
            .child(div().w(px(32.0)).h(px(1.0)).bg(rgb(theme::BORDER)))
            .children(mode_buttons)
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded_full()
                            .bg(rgb(status_dot)),
                    )
                    .child(
                        div()
                            .text_size(px(8.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(if self.listening_port.is_some() {
                                "MIDI"
                            } else {
                                "OFF"
                            }),
                    ),
            )
            .into_any_element()
    }
}

fn scope_label(text: &'static str) -> impl IntoElement {
    div()
        .w(px(36.0))
        .flex_none()
        .text_size(px(9.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::TEXT_MUTED))
        .child(text)
}

fn synth_pill<F>(
    id: impl Into<ElementId>,
    debug: String,
    label: &'static str,
    selected: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
{
    div()
        .id(id)
        .debug_selector(move || debug.clone())
        .flex_1()
        .min_w(px(0.0))
        .h(px(22.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .border_color(rgb(if selected {
            theme::ACCENT
        } else {
            theme::BORDER
        }))
        .bg(rgb(if selected {
            theme::ACCENT_SOFT
        } else {
            theme::SURFACE_RAISED
        }))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
        .active(|s| s.opacity(0.85))
        .text_size(px(9.0))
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
        .on_click(on_click)
        .child(label)
}

fn synth_tone_step<F>(
    id: impl Into<ElementId>,
    debug: String,
    filled: bool,
    current: bool,
    on_click: F,
) -> impl IntoElement
where
    F: Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
{
    div()
        .id(id)
        .debug_selector(move || debug.clone())
        .flex_1()
        .min_w(px(0.0))
        .h(px(22.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(if filled { theme::ACCENT } else { theme::BORDER }))
        .bg(rgb(if current {
            theme::ACCENT_BRIGHT
        } else if filled {
            theme::ACCENT_SOFT
        } else {
            theme::SURFACE_RAISED
        }))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
        .active(|s| s.opacity(0.85))
        .on_click(on_click)
}

fn section_label(text: &'static str) -> impl IntoElement {
    div()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::TEXT_MUTED))
        .child(text)
}

impl Render for TheoryBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.title_set {
            window.set_window_title("TheoryBox");
            window.focus(&self.focus_handle, cx);
            self.title_set = true;
        }
        div()
            .id("theorybox-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .flex()
            .flex_row()
            .size_full()
            .bg(rgb(theme::BG))
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .child(match self.mode {
                        Mode::ChordTrainer => self.chord_trainer.clone().into_any_element(),
                        Mode::Scales => self.scales.clone().into_any_element(),
                        Mode::ChordBuilder => self.chord_builder.clone().into_any_element(),
                        Mode::Intervals => self.intervals.clone().into_any_element(),
                        Mode::RomanNumerals => self.roman.clone().into_any_element(),
                        Mode::EarTraining => self.ear_training.clone().into_any_element(),
                        Mode::VoiceLeading => self.voice_leading.clone().into_any_element(),
                        Mode::Tonnetz => self.tonnetz.clone().into_any_element(),
                        Mode::Teacher => self.teacher.clone().into_any_element(),
                    }),
            )
    }
}
