// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of openmupp::update::an3155 with a fake serial port. Port of host/tests/test_an3155.py. The fake follows
//! src/protocol/An3155Protocol.cpp of openmupp-bootloader.

use flate2::read::GzDecoder;
use openmupp::image::{self, Arch};
use openmupp::update::an3155::{self, *};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::time::Duration;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../host/tests/data");
const FLASH_SIZE: usize = 64 * 1024;
const BOOTLOADER_SIZE: usize = 8 * 1024;
const SUPPORTED: &[u8] = &[
    0x00, 0x01, 0x02, 0x11, 0x21, 0x31, 0x44, 0x63, 0x73, 0x82, 0x92,
];

/// What the fake bootloader waits for after the bytes that it has.
#[derive(Clone, Copy)]
enum State {
    Command,
    Complement(u8),
    Address(u8),
    WriteData(u32),
    ReadLength(u32),
    ExtendedErase,
    Erase,
}

/// The USB serial port of openmupp-bootloader on a 64 KB STM32F103.
struct FakeBootloaderPort {
    commands: Vec<u8>,
    protected_pages: Vec<usize>,
    corrupt_reads: bool,
    silent: bool,
    flash: Vec<u8>,
    erased_pages: Vec<usize>,
    started: bool,
    timeouts: Vec<Duration>,
    input: VecDeque<u8>,
    output: VecDeque<u8>,
    state: State,
}

impl FakeBootloaderPort {
    fn new() -> FakeBootloaderPort {
        // The bootloader area and the settings page have content that must stay
        let mut flash = vec![0xAA; BOOTLOADER_SIZE];
        flash.resize(FLASH_SIZE - 1024, 0x00);
        flash.resize(FLASH_SIZE, 0x55);
        FakeBootloaderPort {
            commands: SUPPORTED.to_vec(),
            protected_pages: Vec::new(),
            corrupt_reads: false,
            silent: false,
            flash,
            erased_pages: Vec::new(),
            started: false,
            timeouts: Vec::new(),
            input: VecDeque::new(),
            output: VecDeque::new(),
            state: State::Command,
        }
    }

    fn commands(mut self, commands: &[u8]) -> FakeBootloaderPort {
        self.commands = commands.to_vec();
        self
    }

    fn put(&mut self, data: &[u8]) {
        if !self.silent {
            self.output.extend(data);
        }
    }

    /// The bytes that the bootloader needs in the current state, from the bytes that it has.
    fn needed(&self) -> usize {
        let peek = |index: usize| self.input.get(index).map_or(0, |&byte| usize::from(byte));
        match self.state {
            State::Command | State::Complement(_) => 1,
            State::Address(_) => 5,
            State::WriteData(_) => 1 + (peek(0) + 1) + 1,
            State::ReadLength(_) => 2,
            State::ExtendedErase => 2 + 2 * ((peek(0) << 8 | peek(1)) + 1) + 1,
            State::Erase => 1 + (peek(0) + 1) + 1,
        }
    }

    /// Handles the next complete part of a command. False when a byte is missing.
    fn step(&mut self) -> bool {
        // The size fields come first: wait for them before the needed count is known
        let size_bytes = match self.state {
            State::WriteData(_) | State::Erase => 1,
            State::ExtendedErase => 2,
            _ => 0,
        };
        if self.input.len() < size_bytes.max(1) || self.input.len() < self.needed() {
            return false;
        }
        let part: Vec<u8> = self.input.drain(..self.needed()).collect();
        self.state = match self.state {
            State::Command if part[0] == SYNC => {
                self.put(&[ACK]);
                State::Command
            }
            State::Command => State::Complement(part[0]),
            State::Complement(code) => self.command(code, part[0]),
            State::Address(code) => {
                if checksum(&part[..4]) != part[4] {
                    self.put(&[NACK]);
                    self.state = State::Command;
                    return true;
                }
                let address = u32::from_be_bytes(part[..4].try_into().unwrap());
                match code {
                    WRITE_MEMORY => self.write_address(address),
                    READ_MEMORY => {
                        self.put(&[ACK]);
                        State::ReadLength(address)
                    }
                    _ => self.go(address),
                }
            }
            State::WriteData(address) => self.write(address, &part),
            State::ReadLength(address) => self.read_memory(address, part[0], part[1]),
            State::ExtendedErase => {
                let pages = part[2..part.len() - 1]
                    .chunks(2)
                    .map(|page| usize::from(u16::from_be_bytes([page[0], page[1]])))
                    .collect();
                self.erase(&part, pages)
            }
            State::Erase => {
                let pages = part[1..part.len() - 1]
                    .iter()
                    .map(|&page| usize::from(page))
                    .collect();
                self.erase(&part, pages)
            }
        };
        true
    }

    fn command(&mut self, code: u8, complement: u8) -> State {
        if complement != code ^ 0xFF || !self.commands.contains(&code) {
            self.put(&[NACK]);
            return State::Command;
        }
        self.put(&[ACK]);
        match code {
            GET => {
                let mut reply = vec![self.commands.len() as u8, 0x31];
                reply.extend(&self.commands);
                reply.push(ACK);
                self.put(&reply);
                State::Command
            }
            WRITE_MEMORY | READ_MEMORY | GO => State::Address(code),
            EXTENDED_ERASE => State::ExtendedErase,
            ERASE => State::Erase,
            _ => State::Command,
        }
    }

    /// part is the count, the pages and the checksum.
    fn erase(&mut self, part: &[u8], pages: Vec<usize>) -> State {
        // All pages are checked before the first erase
        let (payload, sum) = part.split_at(part.len() - 1);
        if checksum(payload) != sum[0]
            || pages.iter().any(|page| {
                *page < BOOTLOADER_SIZE / 1024
                    || *page >= FLASH_SIZE / 1024
                    || self.protected_pages.contains(page)
            })
        {
            self.put(&[NACK]);
            return State::Command;
        }
        for &page in &pages {
            self.flash[page * 1024..(page + 1) * 1024].fill(0xFF);
        }
        self.erased_pages.extend(pages);
        self.put(&[ACK]);
        State::Command
    }

    fn offset(address: u32, size: usize) -> Option<usize> {
        let offset = address.checked_sub(FLASH_BASE)? as usize;
        (BOOTLOADER_SIZE <= offset && offset + size <= FLASH_SIZE).then_some(offset)
    }

    fn write_address(&mut self, address: u32) -> State {
        if !address.is_multiple_of(4) || Self::offset(address, 1).is_none() {
            self.put(&[NACK]);
            return State::Command;
        }
        self.put(&[ACK]);
        State::WriteData(address)
    }

    /// part is the length - 1, the data and the checksum.
    fn write(&mut self, address: u32, part: &[u8]) -> State {
        let (payload, sum) = part.split_at(part.len() - 1);
        let data = &payload[1..];
        let offset = Self::offset(address, data.len());
        match offset {
            Some(offset)
                if checksum(payload) == sum[0]
                    && !self.protected_pages.contains(&(offset / 1024)) =>
            {
                // The flash can only clear bits
                for (cell, byte) in self.flash[offset..offset + data.len()].iter_mut().zip(data) {
                    *cell &= byte;
                }
                self.put(&[ACK]);
            }
            _ => self.put(&[NACK]),
        }
        State::Command
    }

    fn read_memory(&mut self, address: u32, length: u8, complement: u8) -> State {
        if complement != length ^ 0xFF {
            self.put(&[NACK]);
            return State::Command;
        }
        let offset = (address - FLASH_BASE) as usize;
        let mut reply = vec![ACK];
        reply.extend(&self.flash[offset..offset + usize::from(length) + 1]);
        if self.corrupt_reads {
            reply[1] ^= 1;
        }
        self.put(&reply);
        State::Command
    }

    fn go(&mut self, address: u32) -> State {
        let application = &self.flash[BOOTLOADER_SIZE..];
        if address != APP_START
            || !image::header_errors(
                application,
                address.into(),
                application.len(),
                Arch::CortexM3,
            )
            .is_empty()
        {
            self.put(&[NACK]);
        } else {
            self.put(&[ACK]);
            self.started = true;
        }
        State::Command
    }
}

impl Port for FakeBootloaderPort {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.input.extend(data);
        while self.step() {}
        Ok(())
    }

    fn read(&mut self, size: usize, timeout: Duration) -> io::Result<Vec<u8>> {
        self.timeouts.push(timeout);
        let size = size.min(self.output.len());
        Ok(self.output.drain(..size).collect())
    }

    fn clear_input(&mut self) -> io::Result<()> {
        self.output.clear();
        Ok(())
    }
}

fn mini_image() -> Vec<u8> {
    let mut text = String::new();
    GzDecoder::new(std::fs::File::open(format!("{DATA}/mini-cmsis-dap-app-8k.hex.gz")).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    image::read_hex(&text, "mini-cmsis-dap-app-8k.hex")
        .unwrap()
        .data
}

/// Runs download with a fake sleep. Returns the result and the sleeps.
fn download(port: &mut FakeBootloaderPort, data: &[u8]) -> (Result<(), Error>, Vec<Duration>) {
    let mut sleeps = Vec::new();
    let result = an3155::download(port, data, |_, _| {}, |time| sleeps.push(time));
    (result, sleeps)
}

/// The error text of a failed download.
fn error_of(port: &mut FakeBootloaderPort, data: &[u8]) -> String {
    match download(port, data).0 {
        Err(Error::An3155(error)) => error.0,
        other => panic!("expected an An3155Error, got {other:?}"),
    }
}

#[test]
fn real_image() {
    let mut port = FakeBootloaderPort::new();
    let data = mini_image();
    let mut progress = Vec::new();
    an3155::download(
        &mut port,
        &data,
        |done, total| progress.push((done, total)),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        &port.flash[BOOTLOADER_SIZE..BOOTLOADER_SIZE + data.len()],
        &data[..]
    );
    assert!(port.started);
    assert_eq!(progress.last(), Some(&(2 * data.len(), 2 * data.len())));
    assert_eq!(progress.len(), 2 * data.len().div_ceil(256));
    // Only the pages under the image: not the bootloader, not the settings page
    assert_eq!(
        port.erased_pages,
        (8..8 + data.len().div_ceil(1024)).collect::<Vec<_>>()
    );
    assert!(
        port.flash[..BOOTLOADER_SIZE]
            .iter()
            .all(|&byte| byte == 0xAA)
    );
    assert!(
        port.flash[FLASH_SIZE - 1024..]
            .iter()
            .all(|&byte| byte == 0x55)
    );
    assert!(port.timeouts.contains(&ERASE_TIMEOUT));
}

#[test]
fn legacy_erase() {
    let mut port = FakeBootloaderPort::new().commands(&[0x00, 0x11, 0x21, 0x31, 0x43]);
    download(&mut port, &mini_image()).0.unwrap();
    assert!(port.started);
}

#[test]
fn legacy_erase_page_limit() {
    // An image above page 255 does not fit in the page bytes of the legacy erase
    let mut port = FakeBootloaderPort::new().commands(&[0x00, 0x11, 0x21, 0x31, 0x43]);
    let error = error_of(&mut port, &vec![0; 256 * 1024]);
    assert_eq!(
        error,
        "erase of pages 8-263: the legacy erase takes only pages 0-255"
    );
    assert!(port.erased_pages.is_empty());
}

#[test]
fn padding_to_words() {
    let mut port = FakeBootloaderPort::new();
    let error = error_of(&mut port, b"\x01\x02\x03\x04\x05");
    assert!(
        error.starts_with("Go: the bootloader refused it"),
        "{error}"
    );
    assert!(error.contains("header or the CRC"), "{error}");
    assert_eq!(
        &port.flash[BOOTLOADER_SIZE..BOOTLOADER_SIZE + 8],
        b"\x01\x02\x03\x04\x05\xff\xff\xff"
    );
}

#[test]
fn bad_crc_is_refused_by_go() {
    let mut port = FakeBootloaderPort::new();
    let mut data = mini_image();
    data[0x1000] ^= 1;
    let error = error_of(&mut port, &data);
    assert!(
        error.starts_with("Go: the bootloader refused it"),
        "{error}"
    );
    assert!(!port.started);
}

#[test]
fn write_protected_page() {
    let mut port = FakeBootloaderPort::new();
    port.protected_pages = vec![20];
    let error = error_of(&mut port, &mini_image());
    assert!(error.starts_with("erase of pages 8-52: "), "{error}");
    assert!(error.contains("write-protected"), "{error}");
    assert!(port.erased_pages.is_empty());
}

#[test]
fn read_back_differs() {
    let mut port = FakeBootloaderPort::new();
    port.corrupt_reads = true;
    let error = error_of(&mut port, &mini_image());
    assert!(error.contains("read-back at 0x08002000"), "{error}");
    assert!(!port.started);
}

#[test]
fn no_reply() {
    let mut port = FakeBootloaderPort::new();
    port.silent = true;
    let (result, sleeps) = download(&mut port, &mini_image());
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("no ACK to the synchronisation byte"),
        "{error}"
    );
    // It waits for the bootloader to drop a half command between the tries
    assert_eq!(sleeps, vec![COMMAND_TIMEOUT; SYNC_TRIES]);
}

#[test]
fn missing_commands() {
    let mut port = FakeBootloaderPort::new().commands(&[0x00, 0x11, 0x31, 0x44]);
    let error = error_of(&mut port, &mini_image());
    assert!(error.contains("does not have the commands"), "{error}");
}

#[test]
fn empty_image() {
    let error = error_of(&mut FakeBootloaderPort::new(), b"");
    assert!(error.contains("empty"), "{error}");
}

fn port_info(device: &str, serial_number: &str) -> PortInfo {
    PortInfo {
        device: device.to_owned(),
        vid: 0x0483,
        pid: 0x5740,
        serial_number: Some(serial_number.to_owned()),
        product: Some("Bootloader".to_owned()),
    }
}

#[test]
fn find_port_by_serial_number() {
    let ports = [
        port_info("/dev/ttyACM0", "A"),
        port_info("/dev/ttyACM1", "B"),
    ];
    assert_eq!(find_port(Some("B"), &ports).unwrap(), "/dev/ttyACM1");
}

#[test]
fn find_port_other_product_on_the_st_id() {
    let ports = [
        PortInfo {
            product: Some("STM32 Virtual ComPort".to_owned()),
            ..port_info("COM3", "SN1")
        },
        PortInfo {
            product: None,
            ..port_info("COM4", "SN1")
        },
    ];
    assert_eq!(find_port(None, &ports).unwrap(), "COM4");
}

#[test]
fn find_port_two_ports_need_the_serial_number() {
    let ports = [
        port_info("/dev/ttyACM0", "A"),
        port_info("/dev/ttyACM1", "B"),
    ];
    let error = find_port(None, &ports).unwrap_err().0;
    assert!(error.contains("give the serial number"), "{error}");
}

#[test]
fn find_port_no_port() {
    let ports = [PortInfo {
        vid: 0x1A86,
        pid: 0x7523,
        ..port_info("/dev/ttyUSB0", "SN1")
    }];
    assert_eq!(
        find_port(Some("X"), &ports).unwrap_err().0,
        "no openmupp-bootloader serial port (0483:5740, serial number X)"
    );
}
