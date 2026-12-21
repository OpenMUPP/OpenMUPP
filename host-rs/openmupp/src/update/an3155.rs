// SPDX-License-Identifier: GPL-3.0-or-later
//! ST AN3155 writer for openmupp-bootloader on the STM32F1 boards (USB CDC port 0483:5740). Port of
//! `host/src/openmupp/update/an3155.py`.
//!
//! The bootloader (dependencies/openmupp-bootloader, src/protocol/An3155Protocol.h) speaks AN3155 version 3.1 over
//! the USB serial port. It accepts Write Memory, the erase and Go only for the application area from 0x08002000, and
//! Go only for a valid image (header and CRC). It discards a command with a gap of more than 1 s between two bytes,
//! so each command goes out in one write.
//!
//! [`download`] erases only the 1 KB pages under the image, never the bootloader area or the settings page at the
//! end of the flash. It writes 256-byte blocks, reads each block back, and then sends Go.
//!
//! The writer uses the serial port through the [`Port`] trait. [`open`] gives a port of the `serialport` crate, the
//! tests use a fake port.

use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::time::{Duration, Instant};

#[cfg(any(test, feature = "fake"))]
pub mod fake;

pub const ACK: u8 = 0x79;
pub const NACK: u8 = 0x1F;
pub const SYNC: u8 = 0x7F;
pub const GET: u8 = 0x00;
pub const READ_MEMORY: u8 = 0x11;
pub const GO: u8 = 0x21;
pub const WRITE_MEMORY: u8 = 0x31;
pub const ERASE: u8 = 0x43;
pub const EXTENDED_ERASE: u8 = 0x44;

pub const USB_ID: (u16, u16) = (0x0483, 0x5740);
pub const PRODUCT: &str = "Bootloader";
pub const FLASH_BASE: u32 = 0x0800_0000;
pub const APP_START: u32 = 0x0800_2000;
pub const PAGE_SIZE: usize = 1024;
pub const BLOCK_SIZE: usize = 256;
/// Read timeout of one reply.
pub const TIMEOUT: Duration = Duration::from_secs(2);
/// The erase replies after the last page: about 20-40 ms for each page of the STM32F103.
pub const ERASE_TIMEOUT: Duration = Duration::from_secs(10);
/// The bootloader discards a half command after 1 s without a byte.
pub const COMMAND_TIMEOUT: Duration = Duration::from_millis(1100);
pub const SYNC_TRIES: usize = 3;

/// A refusal or a wrong reply of the bootloader, or a port that is not the bootloader. The text is for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct An3155Error(pub String);

impl fmt::Display for An3155Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for An3155Error {}

/// An error of the download: an error of the protocol, or of the serial port.
#[derive(Debug)]
pub enum Error {
    An3155(An3155Error),
    Port(io::Error),
}

impl From<An3155Error> for Error {
    fn from(error: An3155Error) -> Error {
        Error::An3155(error)
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        Error::Port(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::An3155(error) => error.fmt(f),
            Error::Port(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

fn fail<T>(message: String) -> Result<T, Error> {
    Err(Error::An3155(An3155Error(message)))
}

/// The serial port of the bootloader.
pub trait Port {
    /// Sends all bytes.
    fn write(&mut self, data: &[u8]) -> io::Result<()>;

    /// Reads up to size bytes. Returns fewer bytes when the timeout ends first.
    fn read(&mut self, size: usize, timeout: Duration) -> io::Result<Vec<u8>>;

    /// Discards the received bytes that were not read.
    fn clear_input(&mut self) -> io::Result<()>;
}

impl Port for Box<dyn serialport::SerialPort> {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        io::Write::write_all(self, data)?;
        io::Write::flush(self)
    }

    fn read(&mut self, size: usize, timeout: Duration) -> io::Result<Vec<u8>> {
        // The timeout of serialport is for each read call: keep one deadline for all bytes, as pyserial does
        let deadline = Instant::now() + timeout;
        let mut data = vec![0; size];
        let mut done = 0;
        while done < size {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            self.set_timeout(left)?;
            match io::Read::read(self, &mut data[done..]) {
                Ok(0) => break,
                Ok(count) => done += count,
                Err(error) if error.kind() == io::ErrorKind::TimedOut => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        data.truncate(done);
        Ok(data)
    }

    fn clear_input(&mut self) -> io::Result<()> {
        self.clear(serialport::ClearBuffer::Input)?;
        Ok(())
    }
}

/// Opens the serial port device of the bootloader.
pub fn open(device: &str) -> serialport::Result<Box<dyn serialport::SerialPort>> {
    // USB CDC ignores the baud rate
    serialport::new(device, 115_200).timeout(TIMEOUT).open()
}

/// The USB fields of a serial port, as [`find_port`] uses them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortInfo {
    pub device: String,
    pub vid: u16,
    pub pid: u16,
    pub serial_number: Option<String>,
    pub product: Option<String>,
}

/// The USB serial ports of the system.
pub fn usb_ports() -> serialport::Result<Vec<PortInfo>> {
    Ok(serialport::available_ports()?
        .into_iter()
        .filter_map(|port| match port.port_type {
            serialport::SerialPortType::UsbPort(usb) => Some(PortInfo {
                device: port.port_name,
                vid: usb.vid,
                pid: usb.pid,
                serial_number: usb.serial_number,
                // On Windows, serialport puts the friendly name here ("USB Serial Device (COM5)"), not the USB product
                product: if cfg!(windows) { None } else { usb.product },
            }),
            _ => None,
        })
        .collect())
}

/// The serial port device of the bootloader, with this USB serial number if given. ports is [`usb_ports`], or a
/// fake list for the tests.
pub fn find_port(serial_number: Option<&str>, ports: &[PortInfo]) -> Result<String, An3155Error> {
    // Other devices use 0483:5740 too (the ST virtual COM port). Not each OS gives the product string, so it only
    // excludes a port that has another one.
    let found: Vec<&PortInfo> = ports
        .iter()
        .filter(|port| {
            (port.vid, port.pid) == USB_ID
                && port
                    .product
                    .as_deref()
                    .is_none_or(|product| product == PRODUCT)
                && serial_number.is_none_or(|serial| port.serial_number.as_deref() == Some(serial))
        })
        .collect();
    match found.as_slice() {
        [] => Err(An3155Error(format!(
            "no openmupp-bootloader serial port ({:04x}:{:04x}{})",
            USB_ID.0,
            USB_ID.1,
            serial_number.map_or(String::new(), |serial| format!(", serial number {serial}"))
        ))),
        [port] => Ok(port.device.clone()),
        _ => Err(An3155Error(format!(
            "more than one openmupp-bootloader serial port ({}): give the serial number",
            found
                .iter()
                .map(|port| port.device.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// The XOR of the bytes.
pub fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0, |result, byte| result ^ byte)
}

fn with_checksum(data: &[u8]) -> Vec<u8> {
    let mut result = data.to_vec();
    result.push(checksum(data));
    result
}

struct Session<'a, P: Port> {
    port: &'a mut P,
}

impl<P: Port> Session<'_, P> {
    fn read(&mut self, size: usize, what: &str, timeout: Duration) -> Result<Vec<u8>, Error> {
        let reply = self.port.read(size, timeout)?;
        if reply.len() != size {
            return fail(format!("{what}: no reply from the bootloader"));
        }
        Ok(reply)
    }

    fn expect_ack(&mut self, what: &str, refused: &str, timeout: Duration) -> Result<(), Error> {
        match self.read(1, what, timeout)?[0] {
            ACK => Ok(()),
            NACK => fail(format!(
                "{what}: the bootloader refused it (NACK): {refused}"
            )),
            reply => fail(format!("{what}: unexpected reply 0x{reply:02X}")),
        }
    }

    fn command(&mut self, code: u8, what: &str) -> Result<(), Error> {
        self.port.write(&[code, code ^ 0xFF])?;
        self.expect_ack(what, "unknown command", TIMEOUT)
    }

    fn address(&mut self, address: u32, what: &str, refused: &str) -> Result<(), Error> {
        self.port.write(&with_checksum(&address.to_be_bytes()))?;
        self.expect_ack(what, refused, TIMEOUT)
    }

    fn sync(&mut self, sleep: &mut impl FnMut(Duration)) -> Result<(), Error> {
        for _ in 0..SYNC_TRIES {
            self.port.clear_input()?;
            self.port.write(&[SYNC])?;
            if self.port.read(1, TIMEOUT)? == [ACK] {
                return Ok(());
            }
            // A half command from an earlier try: the bootloader drops it after 1 s
            sleep(COMMAND_TIMEOUT);
        }
        fail(
            "no ACK to the synchronisation byte 0x7F: is this the openmupp-bootloader port?"
                .to_owned(),
        )
    }

    /// The bootloader version and the command codes (Get).
    fn get_commands(&mut self) -> Result<(u8, BTreeSet<u8>), Error> {
        self.command(GET, "Get")?;
        let count = self.read(1, "Get", TIMEOUT)?[0];
        let reply = self.read(usize::from(count) + 1, "Get", TIMEOUT)?;
        self.expect_ack("Get", "", TIMEOUT)?;
        Ok((reply[0], reply[1..].iter().copied().collect()))
    }

    fn erase(&mut self, pages: &[u16], extended: bool) -> Result<(), Error> {
        let what = format!("erase of pages {}-{}", pages[0], pages[pages.len() - 1]);
        let refused = "a page is write-protected or outside the application area";
        let count = pages.len() - 1;
        let payload: Vec<u8> = if extended {
            self.command(EXTENDED_ERASE, &what)?;
            let mut payload = (count as u16).to_be_bytes().to_vec();
            payload.extend(pages.iter().flat_map(|page| page.to_be_bytes()));
            payload
        } else {
            // The legacy erase has one byte for the count and for each page number
            let Ok(payload) = std::iter::once(count as u16)
                .chain(pages.iter().copied())
                .map(u8::try_from)
                .collect::<Result<Vec<u8>, _>>()
            else {
                return fail(format!("{what}: the legacy erase takes only pages 0-255"));
            };
            self.command(ERASE, &what)?;
            payload
        };
        self.port.write(&with_checksum(&payload))?;
        self.expect_ack(&what, refused, ERASE_TIMEOUT)
    }

    fn write_block(&mut self, address: u32, block: &[u8]) -> Result<(), Error> {
        let what = format!("write at 0x{address:08X}");
        self.command(WRITE_MEMORY, &what)?;
        self.address(address, &what, "outside the application area")?;
        let mut payload = vec![(block.len() - 1) as u8];
        payload.extend_from_slice(block);
        self.port.write(&with_checksum(&payload))?;
        self.expect_ack(&what, "write-protected, or the flash write failed", TIMEOUT)
    }

    fn read_block(&mut self, address: u32, size: usize) -> Result<Vec<u8>, Error> {
        let what = format!("read at 0x{address:08X}");
        self.command(READ_MEMORY, &what)?;
        self.address(address, &what, "not readable")?;
        let length = (size - 1) as u8;
        self.port.write(&[length, length ^ 0xFF])?;
        self.expect_ack(&what, "not readable", TIMEOUT)?;
        self.read(size, &what, TIMEOUT)
    }
}

/// Writes the image data from 0x08002000, reads it back, and starts it with Go.
///
/// port is the open serial port of the bootloader. progress gets (bytes done, total bytes) after each block; the
/// total counts the write and the read-back. sleep waits (std::thread::sleep, or a fake for the tests). After an
/// error, the probe stays in the bootloader and a new download can start.
pub fn download<P: Port>(
    port: &mut P,
    data: &[u8],
    mut progress: impl FnMut(usize, usize),
    mut sleep: impl FnMut(Duration),
) -> Result<(), Error> {
    if data.is_empty() {
        return fail("the image is empty".to_owned());
    }
    // The flash takes whole words; the bootloader pads with 0xFF too
    let mut data = data.to_vec();
    data.resize(data.len().next_multiple_of(4), 0xFF);
    let mut session = Session { port };
    session.sync(&mut sleep)?;
    let (_version, commands) = session.get_commands()?;
    if ![WRITE_MEMORY, READ_MEMORY, GO]
        .iter()
        .all(|code| commands.contains(code))
        || !(commands.contains(&ERASE) || commands.contains(&EXTENDED_ERASE))
    {
        return fail(
            "the bootloader does not have the commands Write Memory, Read Memory, Go and an erase"
                .to_owned(),
        );
    }

    // The page numbers fit in a u16: the image check limits the size to the flash of the board
    let first = (APP_START - FLASH_BASE) as usize / PAGE_SIZE;
    let pages: Vec<u16> = (first..first + data.len().div_ceil(PAGE_SIZE))
        .map(|page| page as u16)
        .collect();
    session.erase(&pages, commands.contains(&EXTENDED_ERASE))?;

    let total = 2 * data.len();
    let address = |offset: usize| APP_START + offset as u32;
    for (index, block) in data.chunks(BLOCK_SIZE).enumerate() {
        let offset = index * BLOCK_SIZE;
        session.write_block(address(offset), block)?;
        progress(offset + block.len(), total);
    }
    for (index, block) in data.chunks(BLOCK_SIZE).enumerate() {
        let offset = index * BLOCK_SIZE;
        if session.read_block(address(offset), block.len())? != block {
            return fail(format!(
                "the read-back at 0x{:08X} is not equal to the image",
                address(offset)
            ));
        }
        progress(data.len() + offset + block.len(), total);
    }

    session.command(GO, "Go")?;
    session.address(APP_START, "Go", "the image header or the CRC is not valid")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;

    /// The serialport implementation of Port, on a pseudo terminal pair.
    #[test]
    fn serialport_read_waits_for_all_bytes_until_the_timeout() {
        let (master, slave) = serialport::TTYPort::pair().unwrap();
        let mut port: Box<dyn serialport::SerialPort> = Box::new(slave);
        let mut other = master;
        other.write_all(b"\x79\x1f").unwrap();
        other.flush().unwrap();
        // Fewer bytes than asked: the read ends with the timeout and returns them
        let start = Instant::now();
        assert_eq!(
            port.read(3, Duration::from_millis(300)).unwrap(),
            b"\x79\x1f"
        );
        assert!(start.elapsed() >= Duration::from_millis(250));
        // A byte that comes later in the timeout counts
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            other.write_all(b"\x7f").unwrap();
            other
        });
        assert_eq!(port.read(1, Duration::from_secs(2)).unwrap(), b"\x7f");
        let mut other = writer.join().unwrap();
        other.write_all(b"\x01\x02").unwrap();
        other.flush().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        Port::clear_input(&mut port).unwrap();
        assert!(port.read(1, Duration::from_millis(50)).unwrap().is_empty());
        Port::write(&mut port, b"\x7f").unwrap();
        let mut byte = [0];
        std::io::Read::read_exact(&mut other, &mut byte).unwrap();
        assert_eq!(byte, [0x7f]);
    }
}
