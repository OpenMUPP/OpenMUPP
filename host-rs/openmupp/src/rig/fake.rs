// SPDX-License-Identifier: GPL-3.0-or-later
//! Fakes for the tests of the rig run: serial ports of a rig and a DUT, and a host with a fake wchisp and a fake
//! operator. They follow docs/rig-protocol.md. Port of the fakes in `host/tests/test_rig_host.py`.

use super::protocol::{Decoder, Endpoint, Frame, encode, make_reply, status};
use super::{RigError, RigHost, RigPort};
use crate::update::an3155::PortInfo;
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const RIG_PRODUCT: &str = "OpenMUPP test rig";
pub const DUT_PRODUCT: &str = "OpenMUPP DUT test image";

type Script = Box<dyn FnMut(&Frame) -> Vec<Frame> + Send>;

struct PortState {
    role: Option<Endpoint>,
    script: Option<Script>,
    /// The frames of the rig that follow its reply to the discovery Ping.
    queued: Vec<u8>,
    rx: VecDeque<u8>,
    received: Vec<Frame>,
    raw: Vec<Vec<u8>>,
    decoder: Decoder,
    closed: bool,
    empty_reads: u32,
    write_error: bool,
}

/// A serial port. The script gives the frames that the device sends after a frame from the host program. A clone is
/// a handle to the same port, so a test can look at it after the run.
#[derive(Clone)]
pub struct FakePort(Arc<Mutex<PortState>>);

impl FakePort {
    /// A port of the endpoint role (None: it never replies to a Ping).
    pub fn new(role: Option<Endpoint>) -> FakePort {
        FakePort(Arc::new(Mutex::new(PortState {
            role,
            script: None,
            queued: Vec::new(),
            rx: VecDeque::new(),
            received: Vec::new(),
            raw: Vec::new(),
            decoder: Decoder::new(),
            closed: false,
            empty_reads: 0,
            write_error: false,
        })))
    }

    pub fn script(self, script: impl FnMut(&Frame) -> Vec<Frame> + Send + 'static) -> FakePort {
        self.0.lock().unwrap().script = Some(Box::new(script));
        self
    }

    /// The frames of the rig that follow its reply to the discovery Ping.
    pub fn queued(self, frames: &[Frame]) -> FakePort {
        let mut state = self.0.lock().unwrap();
        for frame in frames {
            state.queued.extend(encode(frame).unwrap());
        }
        drop(state);
        self
    }

    /// Bytes for the next read.
    pub fn push(&self, frame: &Frame) {
        self.0.lock().unwrap().rx.extend(encode(frame).unwrap());
    }

    /// A port that fails each write.
    pub fn broken(self) -> FakePort {
        let mut state = self.0.lock().unwrap();
        state.write_error = true;
        state.role = None;
        drop(state);
        self
    }

    /// The frames that the host program sent.
    pub fn received(&self) -> Vec<Frame> {
        self.0.lock().unwrap().received.clone()
    }

    /// The bytes of each write.
    pub fn raw(&self) -> Vec<Vec<u8>> {
        self.0.lock().unwrap().raw.clone()
    }

    pub fn closed(&self) -> bool {
        self.0.lock().unwrap().closed
    }
}

/// The port that the host gets: it counts as closed when it drops.
pub struct OpenPort(FakePort);

impl Drop for OpenPort {
    fn drop(&mut self) {
        (self.0).0.lock().unwrap().closed = true;
    }
}

impl RigPort for OpenPort {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        let mut state = (self.0).0.lock().unwrap();
        if state.write_error {
            return Err(io::Error::other("gone"));
        }
        state.raw.push(data.to_vec());
        let frames = state.decoder.feed(data);
        for frame in frames {
            state.received.push(frame.clone());
            if let (0, Some(role)) = (frame.code, state.role) {
                let reply = make_reply(&frame, role, status::OK, &[1, role as u8]).unwrap();
                state.rx.extend(encode(&reply).unwrap());
                let queued = std::mem::take(&mut state.queued);
                state.rx.extend(queued);
            } else if let Some(script) = state.script.as_mut() {
                let out = script(&frame);
                for frame in out {
                    state.rx.extend(encode(&frame).unwrap());
                }
            }
        }
        Ok(())
    }

    fn read(&mut self) -> io::Result<Vec<u8>> {
        let mut state = (self.0).0.lock().unwrap();
        if state.rx.is_empty() {
            state.empty_reads += 1;
            assert!(state.empty_reads < 200_000, "the relay does not end");
            drop(state);
            std::thread::sleep(Duration::from_micros(10));
            return Ok(Vec::new());
        }
        Ok(state.rx.drain(..).collect())
    }
}

/// A serial port of the host: the port and its USB fields.
struct Entry {
    info: PortInfo,
    port: FakePort,
}

/// The host of a test run: serial ports, a fake wchisp and a fake operator.
pub struct FakeRigHost {
    entries: Vec<Entry>,
    /// The device that shows up at the first sleep (the DUT that enumerates after the image write).
    late: Option<Entry>,
    answers: VecDeque<String>,
    pub questions: Vec<String>,
    pub flashed: Vec<String>,
    pub opened: Vec<String>,
    pub sleeps: Vec<Duration>,
    pub flash_error: Option<RigError>,
}

impl Default for FakeRigHost {
    fn default() -> FakeRigHost {
        FakeRigHost::new()
    }
}

impl FakeRigHost {
    pub fn new() -> FakeRigHost {
        FakeRigHost {
            entries: Vec::new(),
            late: None,
            answers: ["y".to_owned()].into(),
            questions: Vec::new(),
            flashed: Vec::new(),
            opened: Vec::new(),
            sleeps: Vec::new(),
            flash_error: None,
        }
    }

    fn entry(device: &str, vid: u16, pid: u16, product: Option<&str>, port: &FakePort) -> Entry {
        Entry {
            info: PortInfo {
                device: device.to_owned(),
                vid,
                pid,
                serial_number: None,
                product: product.map(str::to_owned),
            },
            port: port.clone(),
        }
    }

    /// A port with the USB ID and the product string that belong to the product.
    pub fn port(mut self, device: &str, product: &str, port: &FakePort) -> FakeRigHost {
        let pid = if product == RIG_PRODUCT {
            0x0003
        } else {
            0x0001
        };
        self.entries
            .push(FakeRigHost::entry(device, 0x1209, pid, Some(product), port));
        self
    }

    /// A port with any USB ID and product string.
    pub fn port_with(
        mut self,
        device: &str,
        id: (u16, u16),
        product: Option<&str>,
        port: &FakePort,
    ) -> FakeRigHost {
        self.entries
            .push(FakeRigHost::entry(device, id.0, id.1, product, port));
        self
    }

    /// The DUT port shows up at the first sleep.
    pub fn late_dut(mut self, device: &str, port: &FakePort) -> FakeRigHost {
        self.late = Some(FakeRigHost::entry(
            device,
            0x1209,
            0x0001,
            Some(DUT_PRODUCT),
            port,
        ));
        self
    }

    pub fn answers(mut self, answers: &[&str]) -> FakeRigHost {
        self.answers = answers.iter().map(|a| (*a).to_owned()).collect();
        self
    }
}

impl RigHost for FakeRigHost {
    type Port = OpenPort;

    fn ports(&mut self) -> Vec<PortInfo> {
        self.entries.iter().map(|e| e.info.clone()).collect()
    }

    fn open(&mut self, device: &str) -> io::Result<OpenPort> {
        self.opened.push(device.to_owned());
        let entry = self.entries.iter().find(|e| e.info.device == device);
        Ok(OpenPort(entry.expect("a listed port").port.clone()))
    }

    fn flash(&mut self, image: &str) -> Result<(), RigError> {
        self.flashed.push(image.to_owned());
        self.flash_error.clone().map_or(Ok(()), Err)
    }

    fn ask(&mut self, text: &str) -> io::Result<String> {
        self.questions.push(text.to_owned());
        self.answers
            .pop_front()
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no answer left"))
    }

    fn sleep(&mut self, duration: Duration) {
        self.sleeps.push(duration);
        self.entries.extend(self.late.take());
    }
}
