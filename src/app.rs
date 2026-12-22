//! Root view: device sidebar + mode content.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use gpui::{
    div, prelude::*, px, rgb, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, KeyUpEvent,
    Render, Window,
};

use crate::ear_training::EarTraining;
use crate::midi::{self, MidiEvent, MidiPortInfo, Scanner, UsbChange, UsbMidiDevice};
use crate::scales::ScalesTraining;
use crate::theme;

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

/// App modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    EarTraining,
    Scales,
}

pub struct TheoryBox {
    ear_training: Entity<EarTraining>,
    scales: Entity<ScalesTraining>,
    mode: Mode,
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
        let ear_training = cx.new(|_| EarTraining::new());
        let scales = cx.new(|_| ScalesTraining::new());
        let focus_handle = cx.focus_handle();

        if hardware {
            Self::spawn_usb_watcher(cx);
            Self::spawn_port_poller(cx);
            Self::spawn_midi_drain(cx);
        }

        Self {
            ear_training,
            scales,
            mode: Mode::EarTraining,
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
                let _ = this.update(cx, |this, cx| match this.mode {
                    Mode::EarTraining => {
                        this.ear_training
                            .update(cx, |ear, cx| ear.handle_midi_event(event, cx));
                    }
                    Mode::Scales => {
                        this.scales
                            .update(cx, |scales, cx| scales.handle_midi_event(event, cx));
                    }
                });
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
        self.ear_training.update(cx, |ear, cx| ear.clear_held(cx));
        self.scales.update(cx, |scales, cx| scales.clear_held(cx));
    }

    /// Switch the active training mode.
    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.clear_all_held(cx);
        self.mode = mode;
        cx.notify();
    }

    #[cfg(feature = "sim")]
    pub fn ear_training(&self) -> Entity<EarTraining> {
        self.ear_training.clone()
    }

    #[cfg(feature = "sim")]
    pub fn scales(&self) -> Entity<ScalesTraining> {
        self.scales.clone()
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

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let key = event.keystroke.key.to_lowercase();
        match key.as_str() {
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                let index = key.parse::<usize>().unwrap_or(1) - 1;
                match self.mode {
                    Mode::EarTraining => {
                        self.ear_training
                            .update(cx, |ear, cx| ear.select_progression(index, cx));
                    }
                    Mode::Scales => {
                        self.scales
                            .update(cx, |scales, cx| scales.select_scale(index, cx));
                    }
                }
            }
            "n" => match self.mode {
                Mode::EarTraining => {
                    self.ear_training.update(cx, |ear, cx| ear.new_key(cx));
                }
                Mode::Scales => {
                    self.scales.update(cx, |scales, cx| scales.new_root(cx));
                }
            },
            "m" => {
                if self.mode == Mode::EarTraining {
                    self.ear_training.update(cx, |ear, cx| ear.toggle_mode(cx));
                }
            }
            _ => {
                if let Some(note) = Self::note_for_key(&key) {
                    let event = MidiEvent::NoteOn {
                        note,
                        velocity: 100,
                    };
                    match self.mode {
                        Mode::EarTraining => {
                            self.ear_training
                                .update(cx, |ear, cx| ear.handle_midi_event(event, cx));
                        }
                        Mode::Scales => {
                            self.scales
                                .update(cx, |scales, cx| scales.handle_midi_event(event, cx));
                        }
                    }
                }
            }
        }
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Release notes even if modifiers changed while the key was held,
        // otherwise a modifier press could strand a held note.
        let key = event.keystroke.key.to_lowercase();
        if let Some(note) = Self::note_for_key(&key) {
            let event = MidiEvent::NoteOff { note };
            match self.mode {
                Mode::EarTraining => {
                    self.ear_training
                        .update(cx, |ear, cx| ear.handle_midi_event(event, cx));
                }
                Mode::Scales => {
                    self.scales
                        .update(cx, |scales, cx| scales.handle_midi_event(event, cx));
                }
            }
        }
    }

    // ---- Rendering ----

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
            .w(px(300.0))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_5()
            .p_5()
            .bg(rgb(theme::SIDEBAR_BG))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            // Brand
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(38.0))
                            .h(px(38.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_lg()
                            .bg(rgb(theme::ACCENT_SOFT))
                            .border_1()
                            .border_color(rgb(theme::ACCENT))
                            .text_lg()
                            .text_color(rgb(theme::ACCENT_BRIGHT))
                            .child("♪"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT))
                                    .child("TheoryBox"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child("Music theory, hands on"),
                            ),
                    ),
            )
            // Mode
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(section_label("MODE"))
                    .children(
                        [
                            (Mode::EarTraining, "♫", "Ear Training", "Chord progressions"),
                            (Mode::Scales, "♩", "Scales & Modes", "Scales & intervals"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (mode, icon, title, subtitle))| {
                            let selected = self.mode == mode;
                            let entity = cx.entity();
                            div()
                                .id(("mode-nav", i))
                                .debug_selector(move || {
                                    format!(
                                        "mode-{}",
                                        if mode == Mode::EarTraining {
                                            "ear"
                                        } else {
                                            "scales"
                                        }
                                    )
                                })
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .p_3()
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
                                        .w(px(28.0))
                                        .h(px(28.0))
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
                                        .text_base()
                                        .text_color(rgb(if selected {
                                            theme::ACCENT_BRIGHT
                                        } else {
                                            theme::TEXT_SECONDARY
                                        }))
                                        .child(icon),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(if selected {
                                                    theme::TEXT
                                                } else {
                                                    theme::TEXT_SECONDARY
                                                }))
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(rgb(theme::TEXT_MUTED))
                                                .child(subtitle),
                                        ),
                                )
                        }),
                    ),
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
            // USB hardware
            .child(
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
                    .when(self.usb_devices.is_empty(), |this| {
                        this.child(
                            div()
                                .p_3()
                                .rounded_lg()
                                .bg(rgb(theme::SURFACE_RAISED))
                                .border_1()
                                .border_color(rgb(theme::BORDER))
                                .text_sm()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child("No USB MIDI devices detected"),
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
            .child(div().flex_1())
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
                                Mode::EarTraining => {
                                    "Play all four notes of each chord together. Keys: 1–8 progression · M major/minor · N new key · A–K notes."
                                }
                                Mode::Scales => {
                                    "Play each scale note in order, root to root. Keys: 1–9 scale · N new root · A–K notes."
                                }
                            }),
                    ),
            )
    }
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
                        Mode::EarTraining => self.ear_training.clone().into_any_element(),
                        Mode::Scales => self.scales.clone().into_any_element(),
                    }),
            )
    }
}
