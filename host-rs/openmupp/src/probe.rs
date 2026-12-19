// SPDX-License-Identifier: GPL-3.0-or-later
//! The protocol of the probe: the identity reply on EP0, the CMSIS-DAP vendor commands of the status view, and the
//! text of their replies. docs/usb-device.md and docs/cmsis-dap.md describe the commands. Port of
//! `host/src/openmupp/probe.py`.

use crate::usb::{
    IDENTITY_LENGTH, IDENTITY_REQUEST, IDENTITY_REQUEST_TYPE, IN_ENDPOINT, OUT_ENDPOINT,
    Personality, TIMEOUT_MS, UsbDevice, UsbError, get_string, personality_name,
    with_claimed_interface,
};
use std::fmt;

pub const DAP_INFO: u8 = 0x00;
pub const DAP_INFO_FIRMWARE_VERSION: u8 = 0x09;
pub const DAP_VENDOR1: u8 = 0x81;
pub const DAP_VENDOR2: u8 = 0x82;
pub const DAP_VENDOR4: u8 = 0x84;
pub const DAP_VENDOR6: u8 = 0x86;
pub const DAP_INVALID: u8 = 0xFF;
/// The mode of ID_DAP_Vendor1 that only reads the modes.
pub const BRIDGE_STATUS: u8 = 4;
/// The operation of ID_DAP_Vendor2 that only reads.
pub const POWER_STATUS: u8 = 2;
/// The operation of ID_DAP_Vendor6 that only reads.
pub const UART_STATUS: u8 = 2;
/// The fault bit of the state byte of ID_DAP_Vendor2.
pub const POWER_STATE_FAULT: u8 = 0x80;
/// The text of a supply fault in each view. mupp-gui finds a fault in the output of "mupp power" by this text.
pub const SUPPLY_FAULT_TEXT: &str = ", a fault switched it off";
/// The kind codes of ID_DAP_Vendor4.
pub const ID_OPEN: u8 = 0;
pub const ID_SLOT: u8 = 1;
pub const ID_FAULT: u8 = 2;
pub const ID_FREE_SLOT: u8 = 3;

/// The name of an image type of the identity reply (usb::ImageType).
fn image_type_name(code: u8) -> Option<&'static str> {
    ["standalone", "app-8k", "app-10k", "app-32k"]
        .get(usize::from(code))
        .copied()
}

/// The names of the bridge modes.
fn bridge_mode_name(code: u8) -> Option<&'static str> {
    ["off", "on", "auto"].get(usize::from(code)).copied()
}

/// The short names of the supply states for "status".
fn supply_name(code: u8) -> Option<&'static str> {
    ["off", "3.3V", "5V"].get(usize::from(code)).copied()
}

/// The short names of the UART modes for "status".
fn uart_mode_name(code: u8) -> Option<&'static str> {
    ["normal", "single"].get(usize::from(code)).copied()
}

/// The adapters by adapter ID slot (README of the openmupp-v1 repository).
fn adapter_name(slot: u8) -> Option<&'static str> {
    Some(match slot {
        1 => "AVR adapter, variant A (JTAG, ISP, debugWIRE)",
        3 => "AVR adapter, variant B (PDI)",
        5 => "AVR adapter, variant C (TPI, aWire)",
        6 => "Arm adapter",
        8 => "pin-header adapter",
        13 => "AVR high-voltage adapter",
        15 => "PIC high-voltage adapter",
        _ => return None,
    })
}

/// A reply that the tool does not accept, or a refusal of the firmware. The text is for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeError(pub String);

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProbeError {}

/// An error of a request to the probe: a failed transfer or a bad reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Usb(UsbError),
    Probe(ProbeError),
}

impl From<UsbError> for Error {
    fn from(error: UsbError) -> Error {
        Error::Usb(error)
    }
}

impl From<ProbeError> for Error {
    fn from(error: ProbeError) -> Error {
        Error::Probe(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Usb(error) => error.fmt(f),
            Error::Probe(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

/// The bytes as lowercase hexadecimal digits without separators, as `bytes.hex()` of Python.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes as ASCII text, with U+FFFD for each byte above 0x7F.
pub(crate) fn ascii_text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| {
            if b.is_ascii() {
                char::from(b)
            } else {
                char::REPLACEMENT_CHARACTER
            }
        })
        .collect()
}

fn unexpected_response(reply: &[u8]) -> ProbeError {
    ProbeError(format!("unexpected response {}", hex(reply)))
}

/// The fields of an identity reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub format: u8,
    pub image: String,
    pub active: String,
    pub personalities: Vec<String>,
    pub board: String,
    pub version: String,
}

/// The name of a personality code of the identity reply.
fn code_name(code: u8) -> String {
    Personality::ALL
        .into_iter()
        .find(|p| *p != Personality::Bootloader && p.code() == code)
        .map_or_else(|| format!("code {code}"), |p| p.name().to_owned())
}

/// The fields of an identity reply.
///
/// The fields after the version string come from a later format version: the function ignores them.
pub fn parse_identity(reply: &[u8]) -> Result<Identity, ProbeError> {
    let bad = || ProbeError(format!("unexpected identity reply {}", hex(reply)));
    if reply.len() < 5 || reply[0] < 1 {
        return Err(bad());
    }
    let mut texts = Vec::new();
    let mut offset = 4;
    for _ in 0..2 {
        let length = usize::from(*reply.get(offset).ok_or_else(bad)?);
        let text = reply.get(offset + 1..offset + 1 + length).ok_or_else(bad)?;
        texts.push(ascii_text(text));
        offset += 1 + length;
    }
    let version = texts.pop().expect("two texts");
    let board = texts.pop().expect("two texts");
    Ok(Identity {
        format: reply[0],
        image: image_type_name(reply[1])
            .map_or_else(|| format!("image type {}", reply[1]), str::to_owned),
        active: code_name(reply[2]),
        personalities: (0..8)
            .filter(|code| reply[3] & (1 << code) != 0)
            .map(code_name)
            .collect(),
        board,
        version,
    })
}

/// One line with the fields of an identity.
pub fn identity_text(identity: &Identity) -> String {
    format!(
        "board {}, image {}, personalities {}, version {}",
        identity.board,
        identity.image,
        identity.personalities.join("+"),
        identity.version
    )
}

/// The identity request on EP0. None for firmware from before the request: it stalls the request.
pub fn request_identity<D: UsbDevice>(device: &mut D) -> Result<Option<Identity>, Error> {
    match device.control_in(
        IDENTITY_REQUEST_TYPE,
        IDENTITY_REQUEST,
        0,
        0,
        IDENTITY_LENGTH,
        TIMEOUT_MS,
    ) {
        Ok(reply) => Ok(Some(parse_identity(&reply)?)),
        Err(UsbError::Pipe) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The text of the identity request on EP0 for the show command.
pub fn read_identity<D: UsbDevice>(device: &mut D) -> String {
    match request_identity(device) {
        Ok(Some(identity)) => identity_text(&identity),
        Ok(None) => "no identity (firmware from before the identity request)".to_owned(),
        Err(error) => format!("no identity ({error})"),
    }
}

/// Checks a DAP_Info response.
pub fn check_info_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.len() < 2 || reply[0] != DAP_INFO || reply.len() < 2 + usize::from(reply[1]) {
        return Err(unexpected_response(reply));
    }
    Ok(())
}

/// The text of a checked DAP_Info response, empty when the firmware has none.
pub fn info_text(reply: &[u8]) -> String {
    let text = &reply[2..2 + usize::from(reply[1])];
    let end = text
        .iter()
        .rposition(|&b| b != 0)
        .map_or(0, |position| position + 1);
    ascii_text(&text[..end])
}

/// Checks an ID_DAP_Vendor4 response. ID_DAP_Invalid passes: the firmware or the board has no ID report.
pub fn check_id_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) {
        return Ok(());
    }
    if reply.len() < 7 || reply[0] != DAP_VENDOR4 {
        return Err(unexpected_response(reply));
    }
    Ok(())
}

/// The text of an ID reading: kind and slot of ID_DAP_Vendor4.
pub fn describe_id(
    kind: u8,
    slot: u8,
    names: impl Fn(u8) -> Option<&'static str>,
    open_text: &str,
    fault_text: &str,
) -> String {
    match kind {
        ID_OPEN => open_text.to_owned(),
        ID_FAULT => fault_text.to_owned(),
        ID_FREE_SLOT => format!("slot {slot}, unknown (free slot)"),
        ID_SLOT => match names(slot) {
            Some(name) => format!("slot {slot}, {name}"),
            None => format!("slot {slot}, unknown"),
        },
        _ => format!("unexpected kind {kind}"),
    }
}

/// The adapter in a checked ID_DAP_Vendor4 response.
pub fn adapter_text(reply: &[u8]) -> String {
    if reply[1] != 0 {
        return "the ADC failed".to_owned();
    }
    describe_id(
        reply[4],
        reply[5],
        adapter_name,
        "no adapter",
        "fault: pin shorted to GND",
    )
}

/// The target voltage of a checked ID_DAP_Vendor2 response. 0 without a Vref sense.
pub fn power_millivolts(reply: &[u8]) -> u16 {
    u16::from_le_bytes([reply[2], reply[3]])
}

/// Checks a power read. ID_DAP_Invalid passes.
pub fn check_power_status_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) {
        return Ok(());
    }
    // v0.13.0 sends no state byte
    if reply.len() < 4 || reply[0] != DAP_VENDOR2 || reply[1] != 0 {
        return Err(unexpected_response(reply));
    }
    Ok(())
}

/// Checks a bridge read ([0x81][4]).
///
/// ID_DAP_Invalid (no bridge) and [0x81][0xFF] (firmware without the read) pass.
pub fn check_bridge_status_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) || reply.starts_with(&[DAP_VENDOR1, DAP_INVALID]) {
        return Ok(());
    }
    if reply.len() < 5
        || reply[0] != DAP_VENDOR1
        || reply[1] != 0
        || bridge_mode_name(reply[2]).is_none()
        || bridge_mode_name(reply[3]).is_none()
    {
        return Err(unexpected_response(reply));
    }
    Ok(())
}

/// Checks a response that confirms the UART wire mode.
pub fn check_uart_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) {
        return Err(ProbeError(
            "the firmware does not know ID_DAP_Vendor6: the board has no UART_TX_DIR, or the firmware is too old".to_owned(),
        ));
    }
    if reply.len() < 3 || reply[0] != DAP_VENDOR6 || reply[1] != 0 || reply[2] > 1 {
        return Err(unexpected_response(reply));
    }
    Ok(())
}

/// Sends a CMSIS-DAP command on the claimed interface and returns the response.
pub fn dap_transfer<D: UsbDevice>(device: &mut D, request: &[u8]) -> Result<Vec<u8>, UsbError> {
    device.write(OUT_ENDPOINT, request, TIMEOUT_MS)?;
    device.read(IN_ENDPOINT, 64, TIMEOUT_MS)
}

/// The state of a probe. A field that the personality or the firmware does not have is None.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub personality: String,
    pub usb_id: String,
    pub serial: Option<String>,
    pub board: Option<String>,
    pub image: Option<String>,
    pub personalities: Option<Vec<String>>,
    pub version: Option<String>,
    pub adapter: Option<String>,
    /// "off", "3.3V" or "5V".
    pub supply: Option<String>,
    /// True when a fault switched the supply off.
    pub supply_fault: Option<bool>,
    pub vtref_mv: Option<u16>,
    pub bridge: Option<String>,
    pub uart: Option<String>,
    /// The reason when a request failed.
    pub error: Option<String>,
}

/// Adds the fields of the CMSIS-DAP vendor commands to status. A command that the firmware does not know leaves its
/// field None.
fn read_dap_status<D: UsbDevice>(device: &mut D, status: &mut Status) -> Result<(), Error> {
    if status.version.is_none() {
        let reply = dap_transfer(device, &[DAP_INFO, DAP_INFO_FIRMWARE_VERSION])?;
        check_info_reply(&reply)?;
        status.version = Some(info_text(&reply)).filter(|text| !text.is_empty());
    }
    let reply = dap_transfer(device, &[DAP_VENDOR4])?;
    check_id_reply(&reply)?;
    if reply[0] != DAP_INVALID {
        status.adapter = Some(adapter_text(&reply));
    }
    let reply = dap_transfer(device, &[DAP_VENDOR2, POWER_STATUS])?;
    check_power_status_reply(&reply)?;
    if reply[0] != DAP_INVALID {
        // v0.13.0 sends no state byte
        if let Some(&state) = reply.get(4) {
            let supply = state & 0x03;
            status.supply =
                Some(supply_name(supply).map_or_else(|| format!("state {supply}"), str::to_owned));
            status.supply_fault = Some(state & POWER_STATE_FAULT != 0);
        }
        status.vtref_mv = Some(power_millivolts(&reply));
    }
    let reply = dap_transfer(device, &[DAP_VENDOR1, BRIDGE_STATUS])?;
    check_bridge_status_reply(&reply)?;
    // [0x81][0xFF]: firmware without the read
    if reply[0] != DAP_INVALID && reply[1] == 0 {
        status.bridge = bridge_mode_name(reply[2]).map(str::to_owned);
    }
    let reply = dap_transfer(device, &[DAP_VENDOR6, UART_STATUS])?;
    if reply.first() != Some(&DAP_INVALID) {
        check_uart_reply(&reply)?;
        status.uart = uart_mode_name(reply[2]).map(str::to_owned);
    }
    Ok(())
}

/// The state of a probe.
///
/// personality is the result of the device search, None for an unknown one. dap=false reads only the identity on
/// EP0 and does not claim the interface, so a debugger can keep the probe. The error field is the reason when a
/// request failed. The power read takes the fault report of the supply, as the "adapter" command does. The function
/// closes the device at the end.
pub fn read_status<D: UsbDevice>(
    personality: Option<Personality>,
    device: &mut D,
    dap: bool,
) -> Status {
    let info = device.info();
    let mut status = Status {
        personality: personality_name(personality).to_owned(),
        usb_id: format!("{:04x}:{:04x}", info.vendor_id, info.product_id),
        serial: get_string(device, info.serial_index),
        ..Status::default()
    };
    if personality == Some(Personality::Bootloader) {
        return status;
    }
    let result = (|| -> Result<(), Error> {
        if let Some(identity) = request_identity(device)? {
            if personality.is_none() {
                status.personality = identity.active;
            }
            status.board = Some(identity.board);
            status.image = Some(identity.image);
            status.personalities = Some(identity.personalities);
            status.version = Some(identity.version);
        }
        if dap && status.personality == Personality::CmsisDap.name() {
            with_claimed_interface(device, None, |device| read_dap_status(device, &mut status))?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        status.error = Some(error.to_string());
    }
    device.close();
    status
}

/// The lines of the status view of one probe. "-" is a field that the probe does not have.
pub fn status_text(status: &Status) -> Vec<String> {
    let mut supply = status.supply.clone();
    if let (Some(text), Some(true)) = (&mut supply, status.supply_fault) {
        text.push_str(SUPPLY_FAULT_TEXT);
    }
    let fields = [
        ("Personality", Some(status.personality.clone())),
        ("USB ID", Some(status.usb_id.clone())),
        ("Serial", status.serial.clone()),
        ("Board", status.board.clone()),
        ("Image", status.image.clone()),
        (
            "Personalities",
            status.personalities.as_ref().map(|names| names.join("+")),
        ),
        ("Version", status.version.clone()),
        ("Adapter", status.adapter.clone()),
        ("Supply", supply),
        ("VTREF", status.vtref_mv.map(|mv| format!("{mv} mV"))),
        ("Bridge", status.bridge.clone()),
        ("UART", status.uart.clone()),
    ];
    let mut lines: Vec<String> = fields
        .into_iter()
        .map(|(label, value)| {
            format!(
                "{:<14} {}",
                format!("{label}:"),
                value.as_deref().unwrap_or("-")
            )
        })
        .collect();
    if let Some(error) = &status.error {
        lines.push(format!("{:<14} {error}", "Error:"));
    }
    lines
}

/// A JSON string, with the escapes of `json.dumps()` of Python: each character outside the printable ASCII range is
/// a `\u` escape.
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

fn json_option(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

/// The states as a JSON list, as `json.dumps(states, indent=2)` of the Python tool writes it.
pub fn status_json(states: &[Status]) -> String {
    if states.is_empty() {
        return "[]".to_owned();
    }
    let objects: Vec<String> = states
        .iter()
        .map(|status| {
            let personalities = status.personalities.as_ref().map(|names| {
                if names.is_empty() {
                    "[]".to_owned()
                } else {
                    let items: Vec<String> = names
                        .iter()
                        .map(|name| format!("      {}", json_string(name)))
                        .collect();
                    format!("[\n{}\n    ]", items.join(",\n"))
                }
            });
            let fields = [
                ("personality", Some(json_string(&status.personality))),
                ("usb_id", Some(json_string(&status.usb_id))),
                ("serial", status.serial.as_deref().map(json_string)),
                ("board", status.board.as_deref().map(json_string)),
                ("image", status.image.as_deref().map(json_string)),
                ("personalities", personalities),
                ("version", status.version.as_deref().map(json_string)),
                ("adapter", status.adapter.as_deref().map(json_string)),
                ("supply", status.supply.as_deref().map(json_string)),
                (
                    "supply_fault",
                    status.supply_fault.map(|fault| fault.to_string()),
                ),
                ("vtref_mv", status.vtref_mv.map(|mv| mv.to_string())),
                ("bridge", status.bridge.as_deref().map(json_string)),
                ("uart", status.uart.as_deref().map(json_string)),
                ("error", status.error.as_deref().map(json_string)),
            ];
            let lines: Vec<String> = fields
                .into_iter()
                .map(|(key, value)| format!("    \"{key}\": {}", json_option(value)))
                .collect();
            format!("  {{\n{}\n  }}", lines.join(",\n"))
        })
        .collect();
    format!("[\n{}\n]", objects.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::fake::{Call, FakeDevice};
    use std::collections::HashMap;

    /// Format 1: app-8k, active CMSIS-DAP, Versaloon and CMSIS-DAP in the image.
    pub(crate) const IDENTITY_REPLY: &[u8] = b"\x01\x01\x01\x03\x09stlinkv21\x07v0.13.0";
    /// Format 1: app-8k, active CMSIS-DAP, Versaloon, CMSIS-DAP and WCH-Link in the image.
    pub(crate) const DAP_IDENTITY_REPLY: &[u8] = b"\x01\x01\x01\x07\x0aopenmuppv1\x07v0.16.0";

    fn strings(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn identity_fields() {
        assert_eq!(
            parse_identity(IDENTITY_REPLY),
            Ok(Identity {
                format: 1,
                image: "app-8k".into(),
                active: "cmsis-dap".into(),
                personalities: strings(&["versaloon", "cmsis-dap"]),
                board: "stlinkv21".into(),
                version: "v0.13.0".into(),
            })
        );
    }

    #[test]
    fn identity_of_a_later_format_with_more_fields() {
        let reply = [&[2], &IDENTITY_REPLY[1..], b"\x05\x06"].concat();
        let identity = parse_identity(&reply).unwrap();
        assert_eq!(
            (
                identity.format,
                identity.board.as_str(),
                identity.version.as_str()
            ),
            (2, "stlinkv21", "v0.13.0")
        );
    }

    #[test]
    fn identity_with_unknown_codes() {
        let identity = parse_identity(b"\x01\x09\x05\x24\x01x\x00").unwrap();
        assert_eq!(identity.image, "image type 9");
        assert_eq!(identity.active, "code 5");
        assert_eq!(identity.personalities, strings(&["wch-link", "code 5"]));
    }

    #[test]
    fn identity_with_non_ascii_text() {
        let identity = parse_identity(b"\x01\x00\x00\x01\x02a\xff\x00").unwrap();
        assert_eq!(identity.board, "a\u{fffd}");
    }

    #[test]
    fn bad_identity_replies() {
        for reply in [
            &b""[..],
            b"\x00\x01\x01\x03\x00\x00",
            &IDENTITY_REPLY[..IDENTITY_REPLY.len() - 1],
            &IDENTITY_REPLY[..13],
        ] {
            assert_eq!(
                parse_identity(reply),
                Err(ProbeError(format!(
                    "unexpected identity reply {}",
                    hex(reply)
                ))),
                "{reply:02x?}"
            );
        }
    }

    #[test]
    fn identity_request() {
        let mut device = FakeDevice::new(0x0483, 0xA038).control_reply(IDENTITY_REPLY);
        assert_eq!(
            read_identity(&mut device),
            "board stlinkv21, image app-8k, personalities versaloon+cmsis-dap, version v0.13.0"
        );
        assert_eq!(
            device.calls(),
            [Call::ControlIn {
                request_type: 0xC0,
                request: 0x10,
                value: 0,
                index: 0,
                length: 64,
                timeout_ms: TIMEOUT_MS
            }]
        );
    }

    #[test]
    fn identity_errors() {
        let mut stall = FakeDevice::new(0x0483, 0xA038).control_error(UsbError::Pipe);
        assert_eq!(
            read_identity(&mut stall),
            "no identity (firmware from before the identity request)"
        );
        let mut timeout = FakeDevice::new(0x0483, 0xA038).control_error(UsbError::Timeout);
        assert_eq!(
            read_identity(&mut timeout),
            "no identity (Operation timed out)"
        );
        let mut bad = FakeDevice::new(0x0483, 0xA038).control_reply(b"\x00\x01");
        assert_eq!(
            read_identity(&mut bad),
            "no identity (unexpected identity reply 0001)"
        );
    }

    #[test]
    fn info_reply() {
        assert_eq!(check_info_reply(b"\x00\x08v0.12.0\x00"), Ok(()));
        assert_eq!(info_text(b"\x00\x08v0.12.0\x00"), "v0.12.0");
        assert_eq!(info_text(b"\x00\x00"), "");
        assert!(check_info_reply(b"\x00\x08v0").is_err());
        assert!(check_info_reply(b"\x01\x00").is_err());
    }

    #[test]
    fn adapter_texts() {
        assert_eq!(
            adapter_text(b"\x84\x00\x01\x02\x01\x06\x01"),
            "slot 6, Arm adapter"
        );
        assert_eq!(
            adapter_text(b"\x84\x00\x01\x02\x01\x07\x01"),
            "slot 7, unknown"
        );
        assert_eq!(adapter_text(b"\x84\x00\x01\x02\x00\x00\x00"), "no adapter");
        assert_eq!(
            adapter_text(b"\x84\x00\x01\x02\x02\x00\x00"),
            "fault: pin shorted to GND"
        );
        assert_eq!(
            adapter_text(b"\x84\x00\x01\x02\x03\x04\x00"),
            "slot 4, unknown (free slot)"
        );
        assert_eq!(
            adapter_text(b"\x84\x00\x01\x02\x09\x04\x00"),
            "unexpected kind 9"
        );
        assert_eq!(
            adapter_text(b"\x84\x01\x01\x02\x01\x06\x00"),
            "the ADC failed"
        );
    }

    fn dap_replies() -> HashMap<Vec<u8>, Vec<u8>> {
        HashMap::from([
            (vec![0x00, 0x09], b"\x00\x08v0.12.0\x00".to_vec()),
            (vec![0x84], vec![0x84, 0, 1, 2, 1, 6, 1]),
            (vec![0x82, 0x02], vec![0x82, 0, 0xE4, 0x0C, 1]),
            (vec![0x81, 0x04], vec![0x81, 0, 2, 2, 1]),
            (vec![0x86, 0x02], vec![0x86, 0, 1]),
        ])
    }

    /// Firmware without the commands: ID_DAP_Invalid, and [0x81][0xFF] for the bridge read.
    fn old_dap_replies() -> HashMap<Vec<u8>, Vec<u8>> {
        let mut replies: HashMap<_, _> = dap_replies()
            .into_keys()
            .map(|request| (request, vec![0xFF]))
            .collect();
        replies.insert(vec![0x00, 0x09], dap_replies()[&vec![0x00, 0x09]].clone());
        replies.insert(vec![0x81, 0x04], vec![0x81, 0xFF]);
        replies
    }

    fn cmsis_dap(replies: HashMap<Vec<u8>, Vec<u8>>) -> FakeDevice {
        FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .replies(replies)
    }

    #[test]
    fn status_of_cmsis_dap() {
        let mut device = cmsis_dap(dap_replies()).control_reply(DAP_IDENTITY_REPLY);
        let status = read_status(Some(Personality::CmsisDap), &mut device, true);
        assert_eq!(
            status,
            Status {
                personality: "cmsis-dap".into(),
                usb_id: "1209:0001".into(),
                serial: Some("SN1".into()),
                board: Some("openmuppv1".into()),
                image: Some("app-8k".into()),
                personalities: Some(strings(&["versaloon", "cmsis-dap", "wch-link"])),
                version: Some("v0.16.0".into()),
                adapter: Some("slot 6, Arm adapter".into()),
                supply: Some("3.3V".into()),
                supply_fault: Some(false),
                vtref_mv: Some(3300),
                bridge: Some("auto".into()),
                uart: Some("single".into()),
                error: None,
            }
        );
        // The version comes from the identity: no DAP_Info
        assert_eq!(
            device.writes(),
            [
                vec![0x84],
                vec![0x82, 0x02],
                vec![0x81, 0x04],
                vec![0x86, 0x02]
            ]
        );
        let calls = device.calls();
        assert_eq!(calls[1], Call::Claim(0));
        assert_eq!(calls[calls.len() - 2..], [Call::Release(0), Call::Close]);
    }

    #[test]
    fn status_of_the_identity_only() {
        let mut device = cmsis_dap(dap_replies()).control_reply(DAP_IDENTITY_REPLY);
        let status = read_status(Some(Personality::CmsisDap), &mut device, false);
        assert_eq!(
            (
                status.board.as_deref(),
                status.version.as_deref(),
                status.adapter,
                status.error
            ),
            (Some("openmuppv1"), Some("v0.16.0"), None, None)
        );
        assert_eq!(device.calls()[1..], [Call::Close]);
    }

    #[test]
    fn status_of_old_cmsis_dap_firmware() {
        let mut device = cmsis_dap(old_dap_replies()).control_error(UsbError::Pipe);
        let status = read_status(Some(Personality::CmsisDap), &mut device, true);
        assert_eq!(
            status,
            Status {
                personality: "cmsis-dap".into(),
                usb_id: "1209:0001".into(),
                serial: Some("SN1".into()),
                version: Some("v0.12.0".into()),
                ..Status::default()
            }
        );
    }

    #[test]
    fn status_of_firmware_without_the_supply_state() {
        let mut replies = dap_replies();
        replies.insert(vec![0x82, 0x02], vec![0x82, 0, 0xE4, 0x0C]);
        let mut device = cmsis_dap(replies).control_reply(DAP_IDENTITY_REPLY);
        let status = read_status(Some(Personality::CmsisDap), &mut device, true);
        assert_eq!(
            (status.supply, status.supply_fault, status.vtref_mv),
            (None, None, Some(3300))
        );
    }

    #[test]
    fn status_with_a_supply_fault() {
        let mut replies = dap_replies();
        replies.insert(vec![0x82, 0x02], vec![0x82, 0, 0, 0, 0x80]);
        let mut device = cmsis_dap(replies).control_reply(DAP_IDENTITY_REPLY);
        let status = read_status(Some(Personality::CmsisDap), &mut device, true);
        assert_eq!(
            (status.supply.as_deref(), status.supply_fault),
            (Some("off"), Some(true))
        );
        assert!(
            status_text(&status)
                .contains(&"Supply:        off, a fault switched it off".to_owned())
        );
    }

    #[test]
    fn status_with_an_unknown_supply_state() {
        let mut replies = dap_replies();
        replies.insert(vec![0x82, 0x02], vec![0x82, 0, 0, 0, 3]);
        let mut device = cmsis_dap(replies).control_reply(DAP_IDENTITY_REPLY);
        assert_eq!(
            read_status(Some(Personality::CmsisDap), &mut device, true)
                .supply
                .as_deref(),
            Some("state 3")
        );
    }

    #[test]
    fn status_of_firmware_without_the_version_in_dap_info() {
        let mut replies = old_dap_replies();
        replies.insert(vec![0x00, 0x09], vec![0x00, 0x00]);
        let mut device = cmsis_dap(replies).control_error(UsbError::Pipe);
        let status = read_status(Some(Personality::CmsisDap), &mut device, true);
        assert_eq!((status.version, status.error), (None, None));
    }

    #[test]
    fn status_with_a_bad_reply() {
        let mut replies = dap_replies();
        replies.insert(vec![0x81, 0x04], vec![0x81, 0, 7, 2, 1]);
        let mut device = cmsis_dap(replies).control_reply(DAP_IDENTITY_REPLY);
        let status = read_status(Some(Personality::CmsisDap), &mut device, true);
        assert_eq!(
            status.error.as_deref(),
            Some("unexpected response 8100070201")
        );
        assert_eq!(
            (status.adapter.as_deref(), status.bridge),
            (Some("slot 6, Arm adapter"), None)
        );
    }

    #[test]
    fn status_with_an_empty_uart_reply() {
        let mut replies = dap_replies();
        replies.insert(vec![0x86, 0x02], vec![]);
        let mut device = cmsis_dap(replies).control_reply(DAP_IDENTITY_REPLY);
        let status = read_status(Some(Personality::CmsisDap), &mut device, true);
        assert_eq!(status.error.as_deref(), Some("unexpected response "));
    }

    #[test]
    fn status_with_a_claim_error() {
        let mut device = cmsis_dap(dap_replies())
            .control_reply(DAP_IDENTITY_REPLY)
            .claim_error(UsbError::Busy);
        let status = read_status(Some(Personality::CmsisDap), &mut device, true);
        assert_eq!(status.error.as_deref(), Some("Resource busy"));
        assert_eq!(device.calls()[1..], [Call::Claim(0), Call::Close]);
    }

    #[test]
    fn status_of_the_bootloader() {
        let mut device = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP Bootloader");
        let status = read_status(Some(Personality::Bootloader), &mut device, true);
        assert_eq!(
            (
                status.personality.as_str(),
                status.usb_id.as_str(),
                status.version
            ),
            ("bootloader", "1209:0001", None)
        );
        assert_eq!(device.calls(), []);
    }

    #[test]
    fn status_of_an_unknown_personality_takes_the_identity() {
        let mut device = cmsis_dap(dap_replies()).control_reply(DAP_IDENTITY_REPLY);
        let status = read_status(None, &mut device, true);
        assert_eq!(
            (status.personality.as_str(), status.uart.as_deref()),
            ("cmsis-dap", Some("single"))
        );
    }

    #[test]
    fn status_text_lines() {
        let status = Status {
            personality: "versaloon".into(),
            usb_id: "0483:a038".into(),
            serial: Some("SN1".into()),
            personalities: Some(strings(&["versaloon", "cmsis-dap"])),
            vtref_mv: Some(3300),
            error: Some("Operation timed out".into()),
            ..Status::default()
        };
        assert_eq!(
            status_text(&status),
            [
                "Personality:   versaloon",
                "USB ID:        0483:a038",
                "Serial:        SN1",
                "Board:         -",
                "Image:         -",
                "Personalities: versaloon+cmsis-dap",
                "Version:       -",
                "Adapter:       -",
                "Supply:        -",
                "VTREF:         3300 mV",
                "Bridge:        -",
                "UART:          -",
                "Error:         Operation timed out",
            ]
        );
    }

    #[test]
    fn json_of_python() {
        // json.dumps([...], indent=2) of the Python tool
        let status = Status {
            personality: "cmsis-dap".into(),
            usb_id: "1209:0001".into(),
            serial: Some("S\"N\\1\u{e9}\u{1f600}\u{7f}".into()),
            personalities: Some(strings(&["versaloon", "cmsis-dap"])),
            supply: Some("3.3V".into()),
            supply_fault: Some(false),
            vtref_mv: Some(3300),
            ..Status::default()
        };
        let other = Status {
            personalities: Some(Vec::new()),
            supply_fault: Some(true),
            ..Status::default()
        };
        assert_eq!(
            status_json(&[status, other]),
            r#"[
  {
    "personality": "cmsis-dap",
    "usb_id": "1209:0001",
    "serial": "S\"N\\1\u00e9\ud83d\ude00\u007f",
    "board": null,
    "image": null,
    "personalities": [
      "versaloon",
      "cmsis-dap"
    ],
    "version": null,
    "adapter": null,
    "supply": "3.3V",
    "supply_fault": false,
    "vtref_mv": 3300,
    "bridge": null,
    "uart": null,
    "error": null
  },
  {
    "personality": "",
    "usb_id": "",
    "serial": null,
    "board": null,
    "image": null,
    "personalities": [],
    "version": null,
    "adapter": null,
    "supply": null,
    "supply_fault": true,
    "vtref_mv": null,
    "bridge": null,
    "uart": null,
    "error": null
  }
]"#
        );
        assert_eq!(status_json(&[]), "[]");
    }
}
