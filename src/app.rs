//! Root view: device sidebar + mode content.

use std::sync::mpsc;

use gpui::{div, prelude::*, px, rgb, Context, Entity, Render};
use mpsc::{Receiver, Sender};

use crate::ear_training::EarTraining;
use crate::midi::{self, MidiEvent, MidiPortInfo, Scanner, UsbMidiDevice};

/// App modes. More will be added later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    EarTraining,
}

pub struct TheoryBox {
    ear_training: Entity<EarTraining>,
    mode: Mode,

    // Device state
    usb_devices: Vec<UsbMidiDevice>,
    usb_status: String,
    midi_ports: Vec<MidiPortInfo>,
    listening_port: Option<String>,

    // MIDI plumbing
    scanner: Scanner,
    tx: Sender<MidiEvent>,
    rx: Option<Receiver<MidiEvent>>,
    listener: Option<midi::Listener>,
    title_set: bool,
}

impl TheoryBox {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (tx, rx) = mpsc::channel();
        let scanner = Scanner::new().expect("MIDI backend unavailable");
        let this = cx.entity();

        // Initial MIDI port scan.
        let ports = scanner.ports();

        let ear_training = cx.new(|_| EarTraining::new());

        // Background task: USB scan + hotplug watch.
        cx.spawn(|_this, cx: &mut gpui::AsyncApp| {
            let mut cx = cx.clone();
            async move {
            match midi::scan_usb_midi().await {
                Ok(devices) => {
                    cx.update_entity(&this, |this, cx| {
                        this.usb_devices = devices;
                        this.usb_status = format!("{} USB MIDI device(s) found", this.usb_devices.len());
                        cx.notify();
                    })
                    .ok();
                }
                Err(e) => {
                    let msg = e.to_string();
                    cx.update_entity(&this, |this, cx| {
                        this.usb_status = format!("USB scan failed: {msg}");
                        cx.notify();
                    })
                    .ok();
                }
            }

            // Then watch for hotplug events forever.
            match nusb::watch_devices() {
                Ok(mut stream) => {
                    use futures::StreamExt;
                    while let Some(event) = stream.next().await {
                        if let Some(device) = midi::classify_hotplug(event) {
                            cx.update_entity(&this, |this, cx| {
                                if !this.usb_devices.contains(&device) {
                                    this.usb_devices.push(device.clone());
                                }
                                this.usb_status =
                                    format!("{} connected: {}", "🔌", device.name);
                                cx.notify();
                            })
                            .ok();
                        }
                    }
                }
                Err(e) => {
                    let msg = e.to_string();
                    cx.update_entity(&this, |this, cx| {
                        this.usb_status = format!("USB watch failed: {msg}");
                        cx.notify();
                    })
                    .ok();
                }
            }
            }
        })
        .detach();

        // Background task: poll MIDI ports (CoreMIDI has no cheap hotplug API
        // via midir, so we just re-scan every 2s).
        cx.spawn(|this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
            let mut cx = cx.clone();
            async move {
            let mut last: Vec<MidiPortInfo> = this
                .update(&mut cx, |this, _| this.midi_ports.clone())
                .unwrap_or_default();
            loop {
                gpui::Timer::after(std::time::Duration::from_secs(2)).await;
                let fresh: Vec<MidiPortInfo> = this
                    .update(&mut cx, |this, _| this.scanner.ports())
                    .unwrap_or_default();
                if fresh != last {
                    last = fresh.clone();
                    this.update(&mut cx, |this, cx| {
                        this.midi_ports = fresh.clone();
                        // Drop the listener if its port vanished.
                        if let Some(port) = &this.listening_port {
                            if !fresh.iter().any(|p| &p.id == port) {
                                this.listener = None;
                                this.listening_port = None;
                                this.rx = None;
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                }
            }
            }
        })
        .detach();

        // Background task: drain MIDI events into the ear-training model.
        cx.spawn(|this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
            let mut cx = cx.clone();
            async move {
            loop {
                gpui::Timer::after(std::time::Duration::from_millis(33)).await;
                if let Ok(events) = this.update(&mut cx, |this, _| -> Vec<MidiEvent> {
                    this.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default()
                }) {
                    for event in events {
                        this.update(&mut cx, |this, cx| {
                            this.ear_training
                                .update(cx, |ear, cx| ear.handle_midi_event(event, cx));
                        })
                        .ok();
                    }
                }
            }
            }
        })
        .detach();

        Self {
            ear_training,
            mode: Mode::EarTraining,
            usb_devices: vec![],
            usb_status: "Scanning USB…".into(),
            midi_ports: ports,
            listening_port: None,
            scanner,
            tx,
            rx: Some(rx),
            listener: None,
            title_set: false,
        }
    }

    fn listen(&mut self, port_id: &str, cx: &mut Context<Self>) {
        match midi::start_listener(port_id, self.tx.clone()) {
            Ok(listener) => {
                let name = self
                    .midi_ports
                    .iter()
                    .find(|p| p.id == port_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| port_id.to_string());
                self.listener = Some(listener);
                self.listening_port = Some(port_id.to_string());
                self.usb_status = format!("Listening on {name}");
            }
            Err(e) => {
                self.usb_status = format!("Listen failed: {e}");
            }
        }
        cx.notify();
    }

    fn stop_listening(&mut self, cx: &mut Context<Self>) {
        self.listener = None;
        self.listening_port = None;
        self.usb_status = "Not listening".into();
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let port_rows: Vec<_> = self
            .midi_ports
            .iter()
            .enumerate()
            .map(|(i, port)| {
                let selected = self.listening_port.as_deref() == Some(port.id.as_str());
                let entity = cx.entity();
                let port_id = port.id.clone();
                div()
                    .id(("port", i))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .bg(if selected {
                        rgb(0x2c5d3a)
                    } else {
                        rgb(0x2a2d32)
                    })
                    .hover(|this| this.bg(rgb(0x353940)))
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| this.listen(&port_id, cx));
                    })
                    .child(port.name.clone())
                    .into_any()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(260.))
            .p_4()
            .bg(rgb(0x1e2024))
            .child(
                div()
                    .text_lg()
                    .text_color(rgb(0xffffff))
                    .child("Devices"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x9a9a9a))
                            .child("USB MIDI hardware"),
                    )
                    .when(self.usb_devices.is_empty(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x6a6d72))
                                .child("none detected"),
                        )
                    })
                    .children(self.usb_devices.iter().map(|d| {
                        div()
                            .text_sm()
                            .text_color(rgb(0x7fd78a))
                            .child(format!("✓ {} ({:04x}:{:04x})", d.name, d.vid, d.pid))
                            .into_any()
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x9a9a9a))
                            .child("MIDI inputs (click to listen)"),
                    )
                    .children(port_rows),
            )
            .when(self.listening_port.is_some(), |this| {
                let entity = cx.entity();
                this.child(
                    div()
                        .id("btn-stop")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(rgb(0x5d2c2c))
                        .hover(|this| this.bg(rgb(0x7a3535)))
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| this.stop_listening(cx));
                        })
                        .child("Stop listening"),
                )
            })
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x8a8a8a))
                    .child(self.usb_status.clone()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x6a6d72))
                    .child(format!("Mode: {}", self.mode_label())),
            )
    }

    fn mode_label(&self) -> &'static str {
        match self.mode {
            Mode::EarTraining => "Ear Training",
        }
    }
}

impl Render for TheoryBox {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.title_set {
            window.set_window_title("TheoryBox");
            self.title_set = true;
        }
        div()
            .flex()
            .flex_row()
            .size_full()
            .bg(rgb(0x24262b))
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(self.ear_training.clone()),
            )
    }
}