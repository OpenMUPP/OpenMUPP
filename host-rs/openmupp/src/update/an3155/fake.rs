// SPDX-License-Identifier: GPL-3.0-or-later
//! A fake serial port of openmupp-bootloader on a 64 KB STM32F103 for the tests. It follows
//! src/protocol/An3155Protocol.cpp of openmupp-bootloader. Port of `FakeBootloaderPort` in
//! `host/tests/test_an3155.py`.

use super::*;
use crate::image::{self, Arch};
use std::collections::VecDeque;
use std::io;
use std::time::Duration;
pub const FLASH_SIZE: usize = 64 * 1024;
pub const BOOTLOADER_SIZE: usize = 8 * 1024;
pub const SUPPORTED: &[u8] = &[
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
pub struct FakeBootloaderPort {
    pub commands: Vec<u8>,
    pub protected_pages: Vec<usize>,
    pub corrupt_reads: bool,
    pub silent: bool,
    pub flash: Vec<u8>,
    pub erased_pages: Vec<usize>,
    pub started: bool,
    pub timeouts: Vec<Duration>,
    input: VecDeque<u8>,
    output: VecDeque<u8>,
    state: State,
}

impl FakeBootloaderPort {
    pub fn new() -> FakeBootloaderPort {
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

    pub fn commands(mut self, commands: &[u8]) -> FakeBootloaderPort {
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

impl Default for FakeBootloaderPort {
    fn default() -> FakeBootloaderPort {
        FakeBootloaderPort::new()
    }
}
