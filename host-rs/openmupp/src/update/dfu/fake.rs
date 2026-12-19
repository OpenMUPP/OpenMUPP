// SPDX-License-Identifier: GPL-3.0-or-later
//! A fake DFU bootloader of OpenMUPP v1 for the tests. It follows src/protocol/DfuProtocol.cpp of
//! openmupp-bootloader. Port of `FakeDfuBootloader` in `host/tests/test_dfu.py`.

use super::*;
use crate::image::{self, Arch};
use crate::usb::UsbError;
use crate::usb::fake::{Call, ControlRequest, FakeDevice};
use std::sync::{Arc, Mutex};
use std::time::Duration;
pub const START: u64 = 0x0800_2000;
pub const AREA: usize = 248 * 1024;

/// The state of the OpenMUPP v1 DFU bootloader on EP0.
pub struct Bootloader {
    pub state: u8,
    pub status: u8,
    pub poll_ms: u32,
    pub flash: Vec<u8>,
    pub work: bool,
    /// The main loop does no flash work: the device stays busy.
    pub stuck: bool,
    /// The check of the image fails: the manifestation gives errVERIFY.
    pub refuse: bool,
    pub next_block: usize,
    pub block: Vec<u8>,
    pub manifested: bool,
    pub start_pending: bool,
}

impl Bootloader {
    fn stall(&mut self, status: u8) -> Result<Vec<u8>, UsbError> {
        (self.state, self.status, self.work) = (STATE_ERROR, status, false);
        Err(UsbError::Pipe)
    }

    fn control(&mut self, request: &ControlRequest) -> Result<Vec<u8>, UsbError> {
        assert_eq!(request.index, 0);
        if self.start_pending {
            // The status stage of the GETSTATUS that reported dfuIDLE
            return Err(UsbError::NoDevice);
        }
        match (request.request_type, request.request) {
            (REQUEST_OUT, DNLOAD) => self.dnload(request.value.into(), &request.data),
            (REQUEST_IN, GETSTATUS) => Ok(self.get_status()),
            (REQUEST_IN, GETSTATE) => Ok(vec![self.state]),
            (REQUEST_OUT, CLRSTATUS) if self.state == STATE_ERROR => {
                (self.state, self.status) = (STATE_IDLE, 0);
                Ok(Vec::new())
            }
            (REQUEST_OUT, ABORT)
                if [
                    STATE_IDLE,
                    STATE_DNLOAD_SYNC,
                    STATE_DNLOAD_IDLE,
                    STATE_MANIFEST_SYNC,
                    STATE_UPLOAD_IDLE,
                ]
                .contains(&self.state) =>
            {
                self.state = STATE_IDLE;
                Ok(Vec::new())
            }
            _ => self.stall(STATUS_STALLED_PACKET),
        }
    }

    fn dnload(&mut self, block: usize, data: &[u8]) -> Result<Vec<u8>, UsbError> {
        if self.state == STATE_IDLE {
            if data.is_empty() || block != 0 {
                return self.stall(STATUS_STALLED_PACKET);
            }
            self.next_block = 0;
            self.block.clear();
            self.manifested = false;
        } else if self.state != STATE_DNLOAD_IDLE {
            return self.stall(STATUS_STALLED_PACKET);
        }
        if data.is_empty() {
            self.state = STATE_MANIFEST_SYNC;
            return Ok(Vec::new());
        }
        let offset = block * TRANSFER_SIZE;
        if block != self.next_block
            || data.len() > TRANSFER_SIZE
            || !self.block.len().is_multiple_of(TRANSFER_SIZE)
        {
            return self.stall(STATUS_STALLED_PACKET);
        }
        if offset + data.len() > AREA {
            return self.stall(STATUS_ADDRESS);
        }
        self.block = data.to_vec();
        self.state = STATE_DNLOAD_SYNC;
        Ok(Vec::new())
    }

    fn run_work(&mut self) {
        self.work = false;
        if self.stuck {
            return;
        }
        if self.state == STATE_DNBUSY {
            let offset = self.next_block * TRANSFER_SIZE;
            self.flash[offset..offset + self.block.len()].copy_from_slice(&self.block);
            self.next_block += 1;
            self.state = STATE_DNLOAD_IDLE;
        } else if self.state == STATE_MANIFEST {
            // ApplicationImage::isValid of the bootloader
            if !self.refuse
                && image::header_errors(&self.flash, START, AREA, Arch::RiscV).is_empty()
            {
                self.state = STATE_IDLE;
                self.manifested = true;
            } else {
                (self.state, self.status) = (STATE_ERROR, STATUS_VERIFY);
            }
        }
    }

    fn get_status(&mut self) -> Vec<u8> {
        if self.work {
            self.run_work(); // the main loop ran between two requests
        }
        let mut poll = 0;
        if [STATE_DNLOAD_SYNC, STATE_DNBUSY].contains(&self.state) {
            (self.state, poll, self.work) = (STATE_DNBUSY, self.poll_ms, true);
        } else if [STATE_MANIFEST_SYNC, STATE_MANIFEST].contains(&self.state) {
            (self.state, poll, self.work) = (STATE_MANIFEST, self.poll_ms, true);
        } else if self.state == STATE_IDLE && self.manifested {
            self.start_pending = true;
        }
        let poll = poll.to_le_bytes();
        vec![self.status, poll[0], poll[1], poll[2], self.state, 0]
    }
}

/// A fake DFU bootloader in this state, with the fake device that it answers on.
pub struct FakeDfuBootloader {
    pub boot: Arc<Mutex<Bootloader>>,
    pub device: FakeDevice,
}

impl FakeDfuBootloader {
    pub fn new(state: u8, status: u8) -> FakeDfuBootloader {
        FakeDfuBootloader::on(FakeDevice::new(0x1209, 0x0001), state, status)
    }

    pub fn on(device: FakeDevice, state: u8, status: u8) -> FakeDfuBootloader {
        let boot = Arc::new(Mutex::new(Bootloader {
            state,
            status,
            poll_ms: 5,
            flash: vec![0xFF; AREA],
            work: false,
            stuck: false,
            refuse: false,
            next_block: 0,
            block: Vec::new(),
            manifested: false,
            start_pending: false,
        }));
        let (handler_boot, handler_device) = (boot.clone(), device.clone());
        let device = device.on_control(move |request| {
            assert_eq!(
                handler_device.configuration(),
                1,
                "the device is not configured"
            );
            handler_boot.lock().unwrap().control(request)
        });
        FakeDfuBootloader { boot, device }
    }

    pub fn idle() -> FakeDfuBootloader {
        FakeDfuBootloader::new(STATE_IDLE, 0)
    }

    pub fn boot(&self) -> std::sync::MutexGuard<'_, Bootloader> {
        self.boot.lock().unwrap()
    }

    /// The (request type, request, wValue, data length) of each control transfer. The length is None for a
    /// transfer from the device.
    pub fn requests(&self) -> Vec<(u8, u8, u16, Option<usize>)> {
        self.device
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::ControlIn {
                    request_type,
                    request,
                    value,
                    ..
                } => Some((request_type, request, value, None)),
                Call::ControlOut {
                    request_type,
                    request,
                    value,
                    data,
                    ..
                } => Some((request_type, request, value, Some(data.len()))),
                _ => None,
            })
            .collect()
    }

    /// The download, with the sleeps that it asked for.
    pub fn download(&self, data: &[u8]) -> (Result<(), super::Error>, Vec<Duration>) {
        let mut sleeps = Vec::new();
        let result = super::download(
            &mut self.device.clone(),
            data,
            |_, _| {},
            |d| sleeps.push(d),
        );
        (result, sleeps)
    }

    pub fn dfu_error(&self, data: &[u8]) -> DfuError {
        match self.download(data).0 {
            Err(super::Error::Dfu(error)) => error,
            other => panic!("no DFU error: {other:?}"),
        }
    }
}
