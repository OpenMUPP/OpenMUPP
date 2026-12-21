// SPDX-License-Identifier: GPL-3.0-or-later
//! DFU 1.1 writer for the DFU bootloader of OpenMUPP v1 (1209:0001, "OpenMUPP Bootloader"). Port of
//! `host/src/openmupp/update/dfu.py`.
//!
//! The bootloader (dependencies/openmupp-bootloader, src/protocol/DfuProtocol.h) writes block n of a download at the
//! application start + n * 1024. Each block has wTransferSize (1024) bytes, only the last block can be shorter. After
//! a DNLOAD, GETSTATUS reports dfuDNBUSY with bwPollTimeout until the block is in the flash. The zero-length DNLOAD
//! starts the manifestation: the bootloader checks the image header and the CRC. A valid image gives dfuIDLE
//! (bitManifestationTolerant), and after that GETSTATUS the bootloader starts the application. An image that is not
//! valid gives dfuERROR with errVERIFY, and the device stays in DFU mode.
//!
//! dfu-util 0.11 exits with 0 also after errVERIFY (issue #159). [`download`] returns a [`DfuError`] for each error
//! state.

use crate::usb::{UsbDevice, UsbError, with_claimed_interface};
use std::fmt;
use std::time::Duration;

#[cfg(any(test, feature = "fake"))]
pub mod fake;

/// wTransferSize of the bootloader (dfu::transferSize). The bootloader stalls a block of another size, so the value
/// must be the same.
pub const TRANSFER_SIZE: usize = 1024;
/// Class, host to device, recipient interface.
pub const REQUEST_OUT: u8 = 0x21;
/// Class, device to host, recipient interface.
pub const REQUEST_IN: u8 = 0xA1;
pub const INTERFACE: u8 = 0;
pub const DNLOAD: u8 = 1;
pub const GETSTATUS: u8 = 3;
pub const CLRSTATUS: u8 = 4;
pub const GETSTATE: u8 = 5;
pub const ABORT: u8 = 6;
pub const TIMEOUT_MS: u32 = 5000;
/// The bootloader asks for a few ms for each block; a device that stays busy for this many GETSTATUS requests does
/// not answer correctly.
pub const MAX_POLLS: usize = 1000;
/// The configuration in which the bootloader answers DFU requests.
const CONFIGURATION: u8 = 1;

pub const STATE_IDLE: u8 = 2;
pub const STATE_DNLOAD_SYNC: u8 = 3;
pub const STATE_DNBUSY: u8 = 4;
pub const STATE_DNLOAD_IDLE: u8 = 5;
pub const STATE_MANIFEST_SYNC: u8 = 6;
pub const STATE_MANIFEST: u8 = 7;
pub const STATE_MANIFEST_WAIT_RESET: u8 = 8;
pub const STATE_UPLOAD_IDLE: u8 = 9;
pub const STATE_ERROR: u8 = 10;
pub const STATUS_ADDRESS: u8 = 0x08;
pub const STATUS_VERIFY: u8 = 0x07;
pub const STATUS_STALLED_PACKET: u8 = 0x0F;

/// The name of a DFU state (DFU 1.1, section 6.1.2).
pub fn state_name(state: u8) -> String {
    const NAMES: [&str; 11] = [
        "appIDLE",
        "appDETACH",
        "dfuIDLE",
        "dfuDNLOAD-SYNC",
        "dfuDNBUSY",
        "dfuDNLOAD-IDLE",
        "dfuMANIFEST-SYNC",
        "dfuMANIFEST",
        "dfuMANIFEST-WAIT-RESET",
        "dfuUPLOAD-IDLE",
        "dfuERROR",
    ];
    NAMES
        .get(usize::from(state))
        .map_or_else(|| format!("state {state}"), |name| (*name).to_owned())
}

/// The text of a DFU status, with its name.
pub fn status_text(status: u8) -> String {
    let (name, text) = match status {
        0x00 => ("OK", "no error"),
        0x01 => ("errTARGET", "the file is not for this device"),
        0x02 => ("errFILE", "the file is not valid"),
        0x03 => ("errWRITE", "the device cannot write the flash"),
        0x04 => ("errERASE", "the flash erase failed"),
        0x05 => ("errCHECK_ERASED", "the flash erase check failed"),
        0x06 => ("errPROG", "the program function failed"),
        0x07 => (
            "errVERIFY",
            "the bootloader refused the image: the image header or the CRC is not valid",
        ),
        0x08 => (
            "errADDRESS",
            "the image is larger than the application area",
        ),
        0x09 => ("errNOTDONE", "the download ended too early"),
        0x0A => ("errFIRMWARE", "the device firmware is corrupt"),
        0x0B => ("errVENDOR", "vendor error"),
        0x0C => ("errUSBR", "unexpected USB reset"),
        0x0D => ("errPOR", "unexpected power-on reset"),
        0x0E => ("errUNKNOWN", "unknown error"),
        0x0F => ("errSTALLEDPKT", "the device stalled an unexpected request"),
        _ => return format!("unknown status (status 0x{status:02X})"),
    };
    format!("{text} ({name})")
}

/// A failed download. status and state are the last DFU status and state, or None.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DfuError {
    pub message: String,
    pub status: Option<u8>,
    pub state: Option<u8>,
}

impl DfuError {
    fn new(message: String) -> DfuError {
        DfuError {
            message,
            status: None,
            state: None,
        }
    }
}

impl fmt::Display for DfuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DfuError {}

/// An error of the download: an error state of the device, or a USB failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Dfu(DfuError),
    Usb(UsbError),
}

impl From<UsbError> for Error {
    fn from(error: UsbError) -> Error {
        Error::Usb(error)
    }
}

impl From<DfuError> for Error {
    fn from(error: DfuError) -> Error {
        Error::Dfu(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Dfu(error) => error.fmt(f),
            Error::Usb(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

/// The reply to GETSTATUS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub status: u8,
    pub poll_ms: u32,
    pub state: u8,
}

pub fn get_status<D: UsbDevice>(device: &mut D) -> Result<Status, Error> {
    let reply = device.control_in(REQUEST_IN, GETSTATUS, 0, INTERFACE.into(), 6, TIMEOUT_MS)?;
    if reply.len() != 6 {
        return Err(DfuError::new(format!("GETSTATUS gave {} bytes, not 6", reply.len())).into());
    }
    Ok(Status {
        status: reply[0],
        poll_ms: u32::from_le_bytes([reply[1], reply[2], reply[3], 0]),
        state: reply[4],
    })
}

fn get_state<D: UsbDevice>(device: &mut D) -> Result<u8, Error> {
    let reply = device.control_in(REQUEST_IN, GETSTATE, 0, INTERFACE.into(), 1, TIMEOUT_MS)?;
    if reply.len() != 1 {
        return Err(DfuError::new(format!("GETSTATE gave {} bytes, not 1", reply.len())).into());
    }
    Ok(reply[0])
}

fn fail(status: Status, what: &str) -> Error {
    Error::Dfu(DfuError {
        message: format!(
            "{what}: {}, state {}",
            status_text(status.status),
            state_name(status.state)
        ),
        status: Some(status.status),
        state: Some(status.state),
    })
}

/// GETSTATUS until the state is in done_states. The bootloader does the flash work between the requests.
fn wait<D: UsbDevice>(
    device: &mut D,
    done_states: &[u8],
    what: &str,
    sleep: &mut impl FnMut(Duration),
) -> Result<(), Error> {
    for _ in 0..MAX_POLLS {
        let status = get_status(device)?;
        if status.state == STATE_ERROR || status.status != 0 {
            return Err(fail(status, what));
        }
        if done_states.contains(&status.state) {
            return Ok(());
        }
        if status.state != STATE_DNBUSY && status.state != STATE_MANIFEST {
            return Err(fail(status, &format!("{what}: unexpected state")));
        }
        sleep(Duration::from_millis(status.poll_ms.into()));
    }
    Err(DfuError::new(format!(
        "{what}: the device is still busy after {MAX_POLLS} status requests"
    ))
    .into())
}

fn start_in_idle<D: UsbDevice>(device: &mut D) -> Result<(), Error> {
    // GETSTATE, not GETSTATUS: GETSTATUS in dfuIDLE after a valid manifestation starts the application.
    let state = get_state(device)?;
    if state == STATE_ERROR {
        device.control_out(REQUEST_OUT, CLRSTATUS, 0, INTERFACE.into(), &[], TIMEOUT_MS)?;
    } else if state != STATE_IDLE {
        device.control_out(REQUEST_OUT, ABORT, 0, INTERFACE.into(), &[], TIMEOUT_MS)?;
    }
    let state = get_state(device)?;
    if state != STATE_IDLE {
        return Err(DfuError {
            message: format!("the device is in {}, not in dfuIDLE", state_name(state)),
            status: None,
            state: Some(state),
        }
        .into());
    }
    Ok(())
}

fn configure<D: UsbDevice>(device: &mut D) -> Result<(), Error> {
    // The bootloader answers DFU requests only in configuration 1. The operating system sets it on most hosts.
    if device.active_configuration().unwrap_or(0) == 0 {
        device.set_configuration(CONFIGURATION)?;
    }
    Ok(())
}

fn download_block<D: UsbDevice>(
    device: &mut D,
    block: u16,
    data: &[u8],
    what: &str,
) -> Result<(), Error> {
    match device.control_out(
        REQUEST_OUT,
        DNLOAD,
        block,
        INTERFACE.into(),
        data,
        TIMEOUT_MS,
    ) {
        Ok(_) => Ok(()),
        // A stalled DNLOAD puts the device into dfuERROR: the status tells why
        Err(UsbError::Pipe) => Err(fail(get_status(device)?, what)),
        Err(error) => Err(error.into()),
    }
}

/// Writes the image data to the application area and checks the manifestation.
///
/// device is the DFU bootloader. progress gets (bytes written, total bytes) after each block, sleep waits for the
/// bwPollTimeout of the device. On success, the bootloader starts the application. Returns [`Error::Dfu`] when the
/// device reports an error, and [`Error::Usb`] for a USB failure. After an error, the probe stays in the bootloader
/// and a new download can start.
pub fn download<D: UsbDevice>(
    device: &mut D,
    data: &[u8],
    mut progress: impl FnMut(usize, usize),
    mut sleep: impl FnMut(Duration),
) -> Result<(), Error> {
    if data.is_empty() {
        return Err(DfuError::new("the image is empty".to_owned()).into());
    }
    // wValue holds the block number, also the one of the zero-length DNLOAD: 64 MiB is far above each application area
    let Ok(end) = u16::try_from(data.len().div_ceil(TRANSFER_SIZE)) else {
        return Err(DfuError::new("the image is too large for DFU".to_owned()).into());
    };
    configure(device)?;
    with_claimed_interface(device, Some(INTERFACE), |device| {
        start_in_idle(device)?;
        for (block, chunk) in (0..end).zip(data.chunks(TRANSFER_SIZE)) {
            let offset = usize::from(block) * TRANSFER_SIZE;
            let what = format!("block {block} (offset 0x{offset:X})");
            download_block(device, block, chunk, &what)?;
            wait(device, &[STATE_DNLOAD_IDLE], &what, &mut sleep)?;
            progress(offset + chunk.len(), data.len());
        }
        download_block(device, end, &[], "the end of the download")?;
        wait(
            device,
            &[STATE_IDLE, STATE_MANIFEST_WAIT_RESET],
            "the check of the image",
            &mut sleep,
        )
    })
}
