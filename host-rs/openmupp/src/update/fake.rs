// SPDX-License-Identifier: GPL-3.0-or-later
//! A fake probe for the tests of the update: the USB devices and the serial port of one probe that goes from the
//! firmware to the bootloader and to the new firmware. Port of `World` in `host/tests/test_update.py`.

use super::SerialPorts;
use super::an3155::fake::FakeBootloaderPort;
use super::an3155::{Port, PortInfo};
use super::dfu::STATE_IDLE;
use super::dfu::fake::FakeDfuBootloader;
use crate::usb::fake::{Call, FakeDevice};
use crate::usb::{Usb, UsbError};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SERIAL: &str = "0123456789AB";
pub const V1_VERSION: &str = "v0.15.0-201-gc304b75";
pub const MINI_VERSION: &str = "v0.15.0-192-g9bb0762";

/// An identity reply of format 1 with the CMSIS-DAP personality.
pub fn identity_reply(board: &str, version: &str, image_type: &str) -> Vec<u8> {
    let code = if image_type == "app-8k" { 1 } else { 0 };
    let mut reply = vec![1, code, 1, 0x02, board.len() as u8];
    reply.extend(board.as_bytes());
    reply.push(version.len() as u8);
    reply.extend(version.as_bytes());
    reply
}

/// What the probe runs: the old firmware, the bootloader, the new firmware, or nothing (it is gone).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Firmware,
    Bootloader,
    New,
    Gone,
}

/// The firmware (CMSIS-DAP personality) with the identity and the switch request on EP0. None: no identity request.
pub fn fake_probe(state: Arc<Mutex<State>>, identity: Arc<Mutex<Option<Vec<u8>>>>) -> FakeDevice {
    FakeDevice::new(0x1209, 0x0001)
        .product("OpenMUPP CMSIS-DAP")
        .serial(SERIAL)
        .on_control(
            move |request| match (request.request_type, request.request, request.value) {
                (0xC0, 0x10, _) => identity.lock().unwrap().clone().ok_or(UsbError::Pipe),
                (0x40, 0x0E, 0xB0) => {
                    *state.lock().unwrap() = State::Bootloader;
                    Ok(Vec::new())
                }
                _ => Err(UsbError::Pipe),
            },
        )
}

/// The USB devices and serial ports of one probe: the firmware, then the bootloader, then the new firmware.
pub struct World {
    pub state: Arc<Mutex<State>>,
    pub restarts: bool,
    pub identity: Arc<Mutex<Option<Vec<u8>>>>,
    pub new_identity: Arc<Mutex<Option<Vec<u8>>>>,
    pub firmware: FakeDevice,
    pub new_firmware: FakeDevice,
    pub bootloader: FakeDevice,
    pub dfu: Option<FakeDfuBootloader>,
    pub port: Arc<Mutex<FakeBootloaderPort>>,
    pub opened: Arc<Mutex<Vec<String>>>,
    /// The number of opens that fail, as before udev sets the permissions of the port.
    pub denied_opens: Arc<Mutex<usize>>,
}

impl World {
    pub fn new(board: &'static str) -> World {
        let state = Arc::new(Mutex::new(State::Firmware));
        let identity = Arc::new(Mutex::new(Some(identity_reply(board, "v0.14.0", "app-8k"))));
        let version = if board == "openmuppv1" {
            V1_VERSION
        } else {
            MINI_VERSION
        };
        let new_identity = Arc::new(Mutex::new(Some(identity_reply(board, version, "app-8k"))));
        let (bootloader, dfu) = if board == "openmuppv1" {
            let device = FakeDevice::new(0x1209, 0x0001)
                .product("OpenMUPP Bootloader")
                .serial(SERIAL);
            let dfu = FakeDfuBootloader::on(device.clone(), STATE_IDLE, 0);
            (dfu.device.clone(), Some(dfu))
        } else {
            let device = FakeDevice::new(0x0483, 0x5740)
                .product("Bootloader")
                .serial(SERIAL);
            (device, None)
        };
        World {
            firmware: fake_probe(state.clone(), identity.clone()),
            new_firmware: fake_probe(state.clone(), new_identity.clone()),
            state,
            restarts: true,
            identity,
            new_identity,
            bootloader,
            dfu,
            port: Arc::new(Mutex::new(FakeBootloaderPort::new())),
            opened: Arc::new(Mutex::new(Vec::new())),
            denied_opens: Arc::new(Mutex::new(0)),
        }
    }

    pub fn in_state(self, state: State) -> World {
        *self.state.lock().unwrap() = state;
        self
    }

    pub fn state(&self) -> State {
        *self.state.lock().unwrap()
    }

    pub fn written(&self) -> bool {
        match &self.dfu {
            Some(dfu) => dfu.boot().start_pending,
            None => self.port.lock().unwrap().started,
        }
    }

    pub fn ports(&self) -> WorldPorts {
        WorldPorts {
            state: self.state.clone(),
            dfu: self.dfu.is_some(),
            port: self.port.clone(),
            opened: self.opened.clone(),
            denied_opens: self.denied_opens.clone(),
        }
    }

    /// True when the firmware got the EP0 request that starts the bootloader.
    pub fn bootloader_requested(&self) -> bool {
        self.firmware.calls().iter().any(|call| {
            matches!(
                call,
                Call::ControlOut {
                    request_type: 0x40,
                    request: 0x0E,
                    value: 0xB0,
                    ..
                }
            )
        })
    }
}

impl Usb for World {
    type Device = FakeDevice;

    fn devices(&self) -> Result<Vec<FakeDevice>, UsbError> {
        if self.state() == State::Bootloader && self.written() {
            *self.state.lock().unwrap() = if self.restarts {
                State::New
            } else {
                State::Gone
            };
        }
        Ok(match self.state() {
            State::Firmware => vec![self.firmware.clone()],
            State::Bootloader => vec![self.bootloader.clone()],
            State::New => vec![self.new_firmware.clone()],
            State::Gone => Vec::new(),
        })
    }
}

pub fn port_info(device: &str) -> PortInfo {
    PortInfo {
        device: device.to_owned(),
        vid: 0x0483,
        pid: 0x5740,
        serial_number: Some(SERIAL.to_owned()),
        product: Some("Bootloader".to_owned()),
    }
}

/// The serial ports of a [`World`]. A clone shares the port and the state.
#[derive(Clone)]
pub struct WorldPorts {
    state: Arc<Mutex<State>>,
    dfu: bool,
    port: Arc<Mutex<FakeBootloaderPort>>,
    opened: Arc<Mutex<Vec<String>>>,
    denied_opens: Arc<Mutex<usize>>,
}

/// The open fake port. It notes "closed" when it is dropped.
pub struct OpenPort {
    port: Arc<Mutex<FakeBootloaderPort>>,
    opened: Arc<Mutex<Vec<String>>>,
}

impl Port for OpenPort {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.port.lock().unwrap().write(data)
    }

    fn read(&mut self, size: usize, timeout: Duration) -> io::Result<Vec<u8>> {
        self.port.lock().unwrap().read(size, timeout)
    }

    fn clear_input(&mut self) -> io::Result<()> {
        self.port.lock().unwrap().clear_input()
    }
}

impl Drop for OpenPort {
    fn drop(&mut self) {
        self.opened.lock().unwrap().push("closed".to_owned());
    }
}

impl SerialPorts for WorldPorts {
    type Port = OpenPort;

    fn ports(&mut self) -> Vec<PortInfo> {
        if *self.state.lock().unwrap() == State::Bootloader && !self.dfu {
            vec![port_info("/dev/ttyACM0")]
        } else {
            Vec::new()
        }
    }

    fn open(&mut self, device: &str) -> io::Result<OpenPort> {
        let mut denied = self.denied_opens.lock().unwrap();
        if *denied > 0 {
            *denied -= 1;
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.opened.lock().unwrap().push(device.to_owned());
        Ok(OpenPort {
            port: self.port.clone(),
            opened: self.opened.clone(),
        })
    }
}
