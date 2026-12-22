//! MIDI device discovery and input listening.
//!
//! Two layers:
//! - `nusb` for raw USB enumeration + hotplug (confirms physical MIDI hardware)
//! - `midir` (CoreMIDI on macOS) for the logical MIDI ports we can actually read from

use std::sync::mpsc;

use midir::{Ignore, MidiInput};
use nusb::{hotplug::HotplugEvent, DeviceInfo};

/// USB-USB MIDI class codes: interface class 0x01 (Audio), subclass 0x03 (MIDI).
const AUDIO_INTERFACE_CLASS: u8 = 0x01;
const MIDI_SUBCLASS: u8 = 0x03;

/// A USB device that looks like USB MIDI hardware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbMidiDevice {
    pub name: String,
    pub vid: u16,
    pub pid: u16,
}

fn is_usb_midi(dev: &DeviceInfo) -> bool {
    dev.interfaces()
        .any(|i| i.class() == AUDIO_INTERFACE_CLASS && i.subclass() == MIDI_SUBCLASS)
}

fn describe(dev: &DeviceInfo) -> UsbMidiDevice {
    let name = match (dev.manufacturer_string(), dev.product_string()) {
        (Some(m), Some(p)) if !m.is_empty() => format!("{m} {p}"),
        (_, Some(p)) if !p.is_empty() => p.to_string(),
        (Some(m), _) if !m.is_empty() => m.to_string(),
        _ => "USB MIDI device".to_string(),
    };
    UsbMidiDevice {
        name,
        vid: dev.vendor_id(),
        pid: dev.product_id(),
    }
}

/// Scan for USB MIDI hardware right now.
pub async fn scan_usb_midi() -> anyhow::Result<Vec<UsbMidiDevice>> {
    let mut out = vec![];
    for dev in nusb::list_devices().await? {
        if is_usb_midi(&dev) {
            out.push(describe(&dev));
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Classify a hotplug event; returns Some(device) when a MIDI device connected.
pub fn classify_hotplug(event: HotplugEvent) -> Option<UsbMidiDevice> {
    match event {
        HotplugEvent::Connected(dev) if is_usb_midi(&dev) => Some(describe(&dev)),
        _ => None,
    }
}

/// A logical MIDI input port (CoreMIDI endpoint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiPortInfo {
    pub id: String,
    pub name: String,
}

/// Keeps a `MidiInput` client alive for port enumeration.
pub struct Scanner {
    input: MidiInput,
}

impl Scanner {
    pub fn new() -> anyhow::Result<Self> {
        let input = MidiInput::new("theorybox")?;
        Ok(Self { input })
    }

    pub fn ports(&self) -> Vec<MidiPortInfo> {
        let mut ports: Vec<MidiPortInfo> = self
            .input
            .ports()
            .iter()
            .filter_map(|p| {
                self.input
                    .port_name(p)
                    .ok()
                    .map(|name| MidiPortInfo {
                        id: p.id(),
                        name,
                    })
            })
            .collect();
        ports.sort_by(|a, b| a.name.cmp(&b.name));
        ports
    }
}

/// A live MIDI input subscription. Dropping it closes the connection.
pub struct Listener {
    // Owned so the connection (and underlying client) stays alive until drop.
    _connection: midir::MidiInputConnection<mpsc::Sender<MidiEvent>>,
}

/// A parsed MIDI event we care about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MidiEvent {
    NoteOn { note: u8, velocity: u8 },
    NoteOff { note: u8 },
}

/// Connect to a port by id and forward parsed note events to `tx`.
pub fn start_listener(port_id: &str, tx: mpsc::Sender<MidiEvent>) -> anyhow::Result<Listener> {
    let mut input = MidiInput::new("theorybox-input")?;
    input.ignore(Ignore::SysexAndTime);
    let owned_port = input
        .find_port_by_id(port_id)
        .ok_or_else(|| anyhow::anyhow!("port {port_id} not found"))?;
    let connection = input.connect(&owned_port, "theorybox", midi_callback, tx)?;
    Ok(Listener {
        _connection: connection,
    })
}

/// Build the midir callback: parses raw bytes (handling running status)
/// and sends NoteOn/NoteOff events.
fn midi_callback(_ts: u64, msg: &[u8], tx: &mut mpsc::Sender<MidiEvent>) {
    // Per-callback status tracking for running status.
    thread_local! {
        static LAST_STATUS: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    }
    LAST_STATUS.with(|status| {
        let mut i = 0;
        while i < msg.len() {
            let b = msg[i];
            if b >= 0x80 {
                status.set(b);
                i += 1;
            }
            let st = status.get();
            if st == 0 || st >= 0xF0 {
                // System messages: skip the rest (sysex consumed by Ignore anyway)
                return;
            }
            match st & 0xF0 {
                0x90 => {
                    if i + 1 < msg.len() {
                        let (note, vel) = (msg[i], msg[i + 1]);
                        let _ = tx.send(if vel == 0 {
                            MidiEvent::NoteOff { note }
                        } else {
                            MidiEvent::NoteOn { note, velocity: vel }
                        });
                        i += 2;
                    } else {
                        return;
                    }
                }
                0x80 => {
                    if i + 1 < msg.len() {
                        let _ = tx.send(MidiEvent::NoteOff { note: msg[i] });
                        i += 2;
                    } else {
                        return;
                    }
                }
                // Control change, program change etc: not interesting, skip 2 bytes
                _ => i += 2,
            }
        }
    });
}