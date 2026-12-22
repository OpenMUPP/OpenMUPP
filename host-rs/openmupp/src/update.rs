// SPDX-License-Identifier: GPL-3.0-or-later
//! The firmware update procedure of "mupp update" (docs/firmware-update.md, "Update with mupp"). Port of
//! `host/src/openmupp/update/`.
//!
//! [`update`] reads the identity of the probe, checks the image for its board, starts the bootloader, writes the
//! image with the writer of the board (DFU on OpenMUPP v1, AN3155 on the STM32F1 boards), waits for the firmware with
//! the same serial number, and compares the version of the firmware with the image.
//!
//! A failure after the start of the bootloader leaves the probe in the bootloader. The same update again, with the
//! board (the bootloader of the STM32F1 boards cannot tell it), then completes it.

pub mod an3155;
pub mod dfu;
#[cfg(any(test, feature = "fake"))]
pub mod fake;

use crate::image::{self, APP_8K, Arch, Image};
use crate::probe::{self, Identity};
use crate::usb::{
    ENUMERATION_TIMEOUT, Ep0Result, Personality, Selection, Usb, UsbDevice, find_devices,
    get_string, send_ep0_request,
};
use an3155::PortInfo;
use std::fmt;
use std::io;
use std::time::{Duration, Instant};

/// The USB ID of the DFU bootloader of OpenMUPP v1.
pub const DFU_ID: (u16, u16) = (0x1209, 0x0001);
const POLL_INTERVAL: Duration = Duration::from_millis(200);

/// A step of the update, in this order, for the progress callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Check,
    Bootloader,
    Write,
    Restart,
    Version,
}

/// A failed update.
///
/// in_bootloader: the probe is (or can be) in the bootloader now. retry: the failure came in or after the write, so
/// the same update again can complete it; board and serial are then the board and the serial number of the probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateError {
    pub message: String,
    pub in_bootloader: bool,
    pub retry: bool,
    pub board: Option<String>,
    pub serial: Option<String>,
}

impl UpdateError {
    fn new(message: String, in_bootloader: bool) -> UpdateError {
        UpdateError {
            message,
            in_bootloader,
            retry: false,
            board: None,
            serial: None,
        }
    }
}

fn fail<T>(message: String) -> Result<T, UpdateError> {
    Err(UpdateError::new(message, false))
}

fn fail_in_bootloader<T>(message: String) -> Result<T, UpdateError> {
    Err(UpdateError::new(message, true))
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UpdateError {}

/// The serial ports of the host, for the AN3155 writer.
pub trait SerialPorts {
    type Port: an3155::Port;

    /// The USB serial ports. An error counts as no port: the wait tries again.
    fn ports(&mut self) -> Vec<PortInfo>;

    fn open(&mut self, device: &str) -> io::Result<Self::Port>;
}

/// The serial ports of the operating system (the `serialport` crate).
pub struct SystemPorts;

impl SerialPorts for SystemPorts {
    type Port = Box<dyn serialport::SerialPort>;

    fn ports(&mut self) -> Vec<PortInfo> {
        an3155::usb_ports().unwrap_or_default()
    }

    fn open(&mut self, device: &str) -> io::Result<Self::Port> {
        Ok(an3155::open(device)?)
    }
}

/// The host side of an update: the progress callback, the timeout of each wait, the sleep and the serial ports.
pub struct Context<'a, S> {
    /// Gets each step with done and total 0, and the bytes of [`Step::Write`].
    pub progress: &'a mut dyn FnMut(Step, usize, usize),
    /// How long each wait for the bootloader or the firmware can take.
    pub timeout: Duration,
    /// std::thread::sleep, or a fake for the tests.
    pub sleep: &'a mut dyn FnMut(Duration),
    pub ports: S,
}

impl<S> Context<'_, S> {
    fn report(&mut self, step: Step) {
        (self.progress)(step, 0, 0);
    }

    /// Calls find until it gives a value. what names the awaited device in the error after the timeout.
    fn wait<T>(
        &mut self,
        what: &str,
        mut find: impl FnMut(&mut Self) -> Option<T>,
    ) -> Result<T, UpdateError> {
        let deadline = Instant::now() + self.timeout;
        loop {
            if let Some(found) = find(self) {
                return Ok(found);
            }
            if Instant::now() >= deadline {
                return fail_in_bootloader(format!(
                    "{what} did not show in {:.0} s",
                    self.timeout.as_secs_f64()
                ));
            }
            (self.sleep)(POLL_INTERVAL);
        }
    }
}

/// The standard timeout: the time of the probe to enumerate again.
pub const TIMEOUT: Duration = ENUMERATION_TIMEOUT;

fn usb_id<D: UsbDevice>(device: &D) -> (u16, u16) {
    let info = device.info();
    (info.vendor_id, info.product_id)
}

fn target(board: &str) -> Option<&'static image::Target> {
    image::TARGETS.iter().find(|t| t.board == board)
}

/// The STM32F1 boards, the boards with the serial bootloader.
fn cortex_m3_boards() -> Vec<&'static str> {
    image::TARGETS
        .iter()
        .filter(|t| t.arch == Arch::CortexM3)
        .map(|t| t.board)
        .collect()
}

/// True when the bootloader of the board cannot tell the board: the STM32F1 boards. An unknown board counts as
/// OpenMUPP v1.
pub fn needs_board(board: &str) -> bool {
    target(board).is_some_and(|t| t.arch == Arch::CortexM3)
}

/// The board of a probe that runs the bootloader: from the USB ID, or from --board.
fn board_of_bootloader<D: UsbDevice>(
    device: &D,
    board: Option<&str>,
) -> Result<String, UpdateError> {
    let id = usb_id(device);
    if id == DFU_ID {
        if let Some(board) = board.filter(|&board| board != "openmuppv1") {
            return fail_in_bootloader(format!(
                "the probe runs the DFU bootloader of OpenMUPP v1, not the bootloader of {board}"
            ));
        }
        return Ok("openmuppv1".to_owned());
    }
    if id != an3155::USB_ID {
        return fail_in_bootloader(format!(
            "the probe runs a bootloader that mupp cannot write ({:04x}:{:04x}). Use dfu-util",
            id.0, id.1
        ));
    }
    let Some(board) = board else {
        return fail_in_bootloader(format!(
            "the probe runs the bootloader, which cannot tell its board: give it with --board ({})",
            cortex_m3_boards().join(", ")
        ));
    };
    if !needs_board(board) {
        return fail_in_bootloader(format!(
            "the probe runs the serial bootloader of the STM32F1 boards, not the bootloader of {board}"
        ));
    }
    Ok(board.to_owned())
}

/// The board from the identity request, checked against --board.
fn board_of_firmware<D: UsbDevice>(
    device: &mut D,
    board: Option<&str>,
) -> Result<String, UpdateError> {
    let identity = match probe::request_identity(device) {
        Ok(identity) => identity,
        Err(error) => return fail(format!("cannot read the identity of the probe: {error}")),
    };
    let Some(identity) = identity else {
        return board.map(str::to_owned).ok_or_else(|| {
            UpdateError::new(
                "the firmware is from before the identity request, so mupp cannot read the board: give it with --board"
                    .to_owned(),
                false,
            )
        });
    };
    if identity.image != APP_8K {
        return fail(format!(
            "the probe runs the {} image, which has no bootloader for mupp. Write the app-8k image with a debug probe, or as docs/firmware-update.md tells",
            identity.image
        ));
    }
    if let Some(board) = board
        && board != identity.board
    {
        return fail(format!("the probe is a {}, not a {board}", identity.board));
    }
    Ok(identity.board)
}

fn start_bootloader<D: UsbDevice>(device: &mut D, active: Personality) -> Result<(), UpdateError> {
    let result = match send_ep0_request(device, u16::from(Personality::Bootloader.code())) {
        // InProgress: the request can have gone out, so the bootloader can start: the wait tells
        Ok(Ep0Result::Accepted | Ep0Result::InProgress(_)) => Ok(()),
        // Firmware from before the EP0 request: the command on the command interface. No reply: the command went
        // out, the wait tells
        Ok(Ep0Result::Stalled) => {
            probe::send_command(device, active, Personality::Bootloader).map(|_| ())
        }
        Err(error) => Err(probe::Error::Usb(error)),
    };
    device.close();
    match result {
        Ok(()) => Ok(()),
        Err(probe::Error::Probe(error)) => fail(format!(
            "the firmware refused the start of the bootloader: {error}"
        )),
        Err(probe::Error::Usb(error)) => {
            fail(format!("cannot send the bootloader request: {error}"))
        }
    }
}

/// The devices of the probe with this serial number, or None when the host cannot list them.
fn probes<U: Usb>(usb: &U, serial: Option<&str>) -> Option<Vec<(Personality, U::Device)>> {
    let selection = Selection {
        serial,
        ..Selection::default()
    };
    let found = find_devices(usb, &selection).ok()?;
    // Without --id, each found device has a personality
    Some(
        found
            .devices
            .into_iter()
            .filter_map(|(personality, device)| Some((personality?, device)))
            .collect(),
    )
}

/// The one element of the list, or None.
fn one<T>(mut found: Vec<T>) -> Option<T> {
    if found.len() == 1 { found.pop() } else { None }
}

fn write_dfu<U: Usb, S>(
    usb: &U,
    serial: &str,
    data: &[u8],
    context: &mut Context<'_, S>,
) -> Result<(), UpdateError> {
    let mut device = context.wait("the DFU bootloader", |_| {
        one(probes(usb, Some(serial))?
            .into_iter()
            .filter(|(personality, device)| {
                *personality == Personality::Bootloader && usb_id(device) == DFU_ID
            })
            .map(|(_, device)| device)
            .collect())
    })?;
    let total = data.len();
    let result = dfu::download(
        &mut device,
        data,
        |done, _| (context.progress)(Step::Write, done, total),
        &mut *context.sleep,
    );
    device.close();
    result.or_else(|error| fail_in_bootloader(format!("the DFU write failed: {error}")))
}

fn write_an3155<S: SerialPorts>(
    serial: &str,
    data: &[u8],
    context: &mut Context<'_, S>,
) -> Result<(), UpdateError> {
    let mut open_error = None;
    let port = context.wait("the serial port of the bootloader", |context| {
        open_error = None;
        let path = an3155::find_port(Some(serial), &context.ports.ports()).ok()?;
        match context.ports.open(&path) {
            Ok(port) => Some(port),
            Err(error) => {
                // The port shows before udev sets its owner and mode, so the open can fail at first
                let hint = if error.kind() == io::ErrorKind::PermissionDenied {
                    ". On Linux, run 'mupp setup'"
                } else {
                    ""
                };
                open_error = Some(format!(
                    "cannot open {path} in {:.0} s: {error}{hint}",
                    context.timeout.as_secs_f64()
                ));
                None
            }
        }
    });
    let mut port = match (port, open_error) {
        (Ok(port), _) => port,
        (Err(_), Some(message)) => return fail_in_bootloader(message),
        (Err(error), None) => return Err(error),
    };
    let progress = &mut *context.progress;
    an3155::download(
        &mut port,
        data,
        |done, total| progress(Step::Write, done, total),
        &mut *context.sleep,
    )
    .or_else(|error| fail_in_bootloader(format!("the write failed: {error}")))
}

fn find_probe<U: Usb>(
    usb: &U,
    serial: Option<&str>,
) -> Result<(Personality, U::Device), UpdateError> {
    let selection = Selection {
        serial,
        ..Selection::default()
    };
    let found = match find_devices(usb, &selection) {
        Ok(found) => found.devices,
        Err(error) => return fail(format!("cannot list the USB devices: {error}")),
    };
    let mut found: Vec<(Personality, U::Device)> = found
        .into_iter()
        .filter_map(|(personality, device)| Some((personality?, device)))
        .collect();
    match found.len() {
        0 => fail(format!(
            "no probe found{}",
            serial.map_or(String::new(), |serial| format!(
                " with the serial number {serial}"
            ))
        )),
        1 => Ok(found.pop().expect("one probe")),
        _ => fail("more than one probe: select one with --serial".to_owned()),
    }
}

/// The identity of the one probe (with this serial number), for the selection of a release image.
pub fn read_probe<U: Usb>(usb: &U, serial: Option<&str>) -> Result<Identity, UpdateError> {
    let (active, mut device) = find_probe(usb, serial)?;
    if active == Personality::Bootloader {
        return fail_in_bootloader(
            "the probe runs the bootloader, which cannot tell its personalities: give the image with --file"
                .to_owned(),
        );
    }
    let identity = probe::request_identity(&mut device);
    device.close();
    match identity {
        Ok(Some(identity)) => Ok(identity),
        Ok(None) => fail(
            "the firmware is from before the identity request, so mupp cannot select the image: give it with --file"
                .to_owned(),
        ),
        Err(error) => fail(format!("cannot read the identity of the probe: {error}")),
    }
}

/// The version text as `encode("ascii", "replace")` of Python gives it.
fn ascii_bytes(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
        .collect()
}

/// Writes the firmware to the one probe (with this serial number) and checks the result. Returns the version of the
/// new firmware.
pub fn update<U: Usb, S: SerialPorts>(
    usb: &U,
    firmware: &Image,
    board: Option<&str>,
    serial: Option<&str>,
    context: &mut Context<'_, S>,
) -> Result<String, UpdateError> {
    let (active, mut device) = find_probe(usb, serial)?;
    let in_bootloader = active == Personality::Bootloader;
    let info = device.info();
    let Some(serial) = get_string(&mut device, info.serial_index).filter(|s| !s.is_empty()) else {
        device.close();
        return Err(UpdateError::new(
            "cannot read the serial number of the probe: on Linux, run 'mupp setup'".to_owned(),
            in_bootloader,
        ));
    };

    context.report(Step::Check);
    let board = if in_bootloader {
        board_of_bootloader(&device, board)
    } else {
        board_of_firmware(&mut device, board)
    };
    let board = board.inspect_err(|_| device.close())?;
    let header = image::check(firmware, &board, APP_8K).map_err(|error| {
        device.close();
        UpdateError::new(
            format!("the image is not for this probe: {error}"),
            in_bootloader,
        )
    })?;
    let data = &firmware.data[..header.length as usize];

    if in_bootloader {
        device.close();
    } else {
        context.report(Step::Bootloader);
        start_bootloader(&mut device, active)?;
    }

    let written = (|| {
        (context.progress)(Step::Write, 0, data.len());
        // The writer of the board: the DFU bootloader of the CH32V307, the AN3155 bootloader of the STM32F1
        if needs_board(&board) {
            write_an3155(&serial, data, context)?;
        } else {
            write_dfu(usb, &serial, data, context)?;
        }
        context.report(Step::Restart);
        context.wait(
            "the firmware (the image is written, but it did not start)",
            |_| {
                one(probes(usb, Some(&serial))?
                    .into_iter()
                    .filter(|(personality, _)| *personality != Personality::Bootloader)
                    .collect())
            },
        )
    })();
    let (active, mut device) = written.map_err(|mut error| {
        if error.in_bootloader {
            (error.retry, error.board) = (true, Some(board.clone()));
            error.serial = Some(serial.clone());
        }
        error
    })?;

    context.report(Step::Version);
    let identity = probe::request_identity(&mut device);
    device.close();
    let identity = match identity {
        Ok(Some(identity)) => identity,
        Ok(None) => {
            return fail(format!(
                "the firmware runs ({active}), but it has no identity request: is it an old image?"
            ));
        }
        Err(error) => {
            return fail(format!(
                "the firmware runs ({active}), but its identity is not readable: {error}"
            ));
        }
    };
    let version = ascii_bytes(&identity.version);
    if !version.is_empty() && !data.windows(version.len()).any(|w| w == version) {
        return fail(format!(
            "the firmware reports version {}, which is not the version of the image",
            identity.version
        ));
    }
    Ok(identity.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_bytes_replace_other_characters() {
        assert_eq!(ascii_bytes("v1.2"), b"v1.2");
        assert_eq!(ascii_bytes("v\u{fffd}1"), b"v?1");
    }

    #[test]
    fn boards_that_need_the_board_option() {
        assert!(needs_board("mini"));
        assert!(!needs_board("openmuppv1"));
        assert!(!needs_board("unknown"));
    }
}
