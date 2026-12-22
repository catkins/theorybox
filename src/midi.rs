//! MIDI device discovery and input listening.
//!
//! Two layers:
//! - `nusb` for raw USB enumeration + hotplug (confirms physical MIDI hardware)
//! - `midir` (CoreMIDI on macOS) for the logical MIDI ports we can actually read from

use std::cell::Cell;
use std::sync::mpsc;

use midir::{Ignore, MidiInput};
use nusb::{hotplug::HotplugEvent, DeviceId, DeviceInfo};

/// USB-USB MIDI class codes: interface class 0x01 (Audio), subclass 0x03 (MIDI).
const AUDIO_INTERFACE_CLASS: u8 = 0x01;
const MIDI_SUBCLASS: u8 = 0x03;

/// A USB device that looks like USB MIDI hardware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbMidiDevice {
    pub id: DeviceId,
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
        id: dev.id(),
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

/// A change in the set of attached USB MIDI hardware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsbChange {
    Connected(UsbMidiDevice),
    Disconnected(DeviceId),
}

/// Classify a hotplug event. Disconnect events are reported for every device;
/// the device list simply ignores IDs it doesn't track.
pub fn classify_hotplug(event: HotplugEvent) -> Option<UsbChange> {
    match event {
        HotplugEvent::Connected(dev) if is_usb_midi(&dev) => {
            Some(UsbChange::Connected(describe(&dev)))
        }
        HotplugEvent::Connected(_) => None,
        HotplugEvent::Disconnected(id) => Some(UsbChange::Disconnected(id)),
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    thread_local! {
        static RUNNING_STATUS: Cell<u8> = const { Cell::new(0) };
    }
    let mut events = Vec::new();
    RUNNING_STATUS.with(|status| {
        let mut st = status.get();
        parse_midi_bytes(msg, &mut st, &mut events);
        status.set(st);
    });
    for event in events {
        let _ = tx.send(event);
    }
}

/// Parse raw MIDI bytes into note events, maintaining running status between
/// calls. Non-note channel messages are skipped correctly according to their
/// data length (1 byte for program change / channel pressure, 2 otherwise).
pub fn parse_midi_bytes(bytes: &[u8], running_status: &mut u8, out: &mut Vec<MidiEvent>) {
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];

        // System real-time bytes may appear anywhere and don't affect running status.
        if b >= 0xF8 {
            i += 1;
            continue;
        }

        if b >= 0x80 {
            if b >= 0xF0 {
                // System common: cancels running status.
                *running_status = 0;
                i += 1;
                match b {
                    0xF0 => {
                        // SysEx: skip through the terminating 0xF7 if present.
                        while i < bytes.len() && bytes[i] != 0xF7 {
                            i += 1;
                        }
                        if i < bytes.len() {
                            i += 1;
                        }
                    }
                    0xF1 | 0xF3 => i += 1,
                    0xF2 => i += 2,
                    _ => {}
                }
                continue;
            }
            *running_status = b;
            i += 1;
        }

        let st = *running_status;
        if st < 0x80 {
            // Stray data byte with no status to interpret it; skip.
            i += 1;
            continue;
        }

        let data_len = match st & 0xF0 {
            0xC0 | 0xD0 => 1,
            _ => 2,
        };
        if i + data_len > bytes.len() {
            break;
        }

        match st & 0xF0 {
            0x90 => {
                let note = bytes[i];
                let velocity = bytes[i + 1];
                if velocity == 0 {
                    out.push(MidiEvent::NoteOff { note });
                } else {
                    out.push(MidiEvent::NoteOn { note, velocity });
                }
            }
            0x80 => out.push(MidiEvent::NoteOff { note: bytes[i] }),
            // Control change, program change, pressure, pitch bend: ignored.
            _ => {}
        }
        i += data_len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(chunks: &[&[u8]]) -> Vec<MidiEvent> {
        let mut status = 0;
        let mut out = Vec::new();
        for chunk in chunks {
            parse_midi_bytes(chunk, &mut status, &mut out);
        }
        out
    }

    #[test]
    fn note_on_and_off() {
        let events = parse_all(&[&[0x90, 60, 100, 0x80, 60, 0]]);
        assert_eq!(
            events,
            vec![
                MidiEvent::NoteOn {
                    note: 60,
                    velocity: 100
                },
                MidiEvent::NoteOff { note: 60 }
            ]
        );
    }

    #[test]
    fn note_on_velocity_zero_is_note_off() {
        let events = parse_all(&[&[0x90, 64, 0]]);
        assert_eq!(events, vec![MidiEvent::NoteOff { note: 64 }]);
    }

    #[test]
    fn running_status_within_packet() {
        let events = parse_all(&[&[0x90, 60, 100, 64, 100, 60, 0]]);
        assert_eq!(
            events,
            vec![
                MidiEvent::NoteOn {
                    note: 60,
                    velocity: 100
                },
                MidiEvent::NoteOn {
                    note: 64,
                    velocity: 100
                },
                MidiEvent::NoteOff { note: 60 },
            ]
        );
    }

    #[test]
    fn running_status_across_callbacks() {
        let events = parse_all(&[&[0x90, 60, 100], &[64, 100, 60, 0]]);
        assert_eq!(
            events,
            vec![
                MidiEvent::NoteOn {
                    note: 60,
                    velocity: 100
                },
                MidiEvent::NoteOn {
                    note: 64,
                    velocity: 100
                },
                MidiEvent::NoteOff { note: 60 },
            ]
        );
    }

    #[test]
    fn program_change_and_pressure_have_one_data_byte() {
        let events = parse_all(&[
            &[0xC0, 5, 0x90, 60, 100],
            &[0xD0, 64, 0x90, 62, 100],
        ]);
        assert_eq!(
            events,
            vec![
                MidiEvent::NoteOn {
                    note: 60,
                    velocity: 100
                },
                MidiEvent::NoteOn {
                    note: 62,
                    velocity: 100
                },
            ]
        );
    }

    #[test]
    fn two_data_byte_messages_are_skipped_cleanly() {
        let events = parse_all(&[
            &[0xB0, 7, 100, 0x90, 60, 100],
            &[0xE0, 0, 64, 0x90, 64, 100],
        ]);
        assert_eq!(
            events,
            vec![
                MidiEvent::NoteOn {
                    note: 60,
                    velocity: 100
                },
                MidiEvent::NoteOn {
                    note: 64,
                    velocity: 100
                },
            ]
        );
    }

    #[test]
    fn realtime_bytes_preserve_running_status() {
        let events = parse_all(&[&[0x90, 60, 100, 0xF8, 64, 100]]);
        assert_eq!(
            events,
            vec![
                MidiEvent::NoteOn {
                    note: 60,
                    velocity: 100
                },
                MidiEvent::NoteOn {
                    note: 64,
                    velocity: 100
                },
            ]
        );
    }

    #[test]
    fn system_common_cancels_running_status() {
        // Song position pointer (0xF2) has 2 data bytes and cancels running status.
        let events = parse_all(&[&[0x90, 60, 100, 0xF2, 1, 2, 64, 100]]);
        assert_eq!(
            events,
            vec![MidiEvent::NoteOn {
                note: 60,
                velocity: 100
            }]
        );
    }

    #[test]
    fn stray_data_bytes_are_ignored() {
        let events = parse_all(&[&[42, 43, 0x90, 60, 100]]);
        assert_eq!(
            events,
            vec![MidiEvent::NoteOn {
                note: 60,
                velocity: 100
            }]
        );
    }
}
