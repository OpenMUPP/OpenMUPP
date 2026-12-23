// SPDX-License-Identifier: GPL-3.0-or-later
//! The protocol of the probe: the identity reply on EP0, the CMSIS-DAP vendor commands of the status view, and the
//! text of their replies. docs/usb-device.md and docs/cmsis-dap.md describe the commands.

use crate::usb::{
    IDENTITY_LENGTH, IDENTITY_REQUEST, IDENTITY_REQUEST_TYPE, IN_ENDPOINT, OUT_ENDPOINT,
    Personality, TIMEOUT_MS, UsbDevice, UsbError, get_string, personality_name,
    with_claimed_interface,
};
use std::fmt;

pub const DAP_INFO: u8 = 0x00;
pub const DAP_INFO_FIRMWARE_VERSION: u8 = 0x09;
pub const DAP_VENDOR0: u8 = 0x80;
pub const DAP_VENDOR1: u8 = 0x81;
pub const DAP_VENDOR2: u8 = 0x82;
pub const DAP_VENDOR3: u8 = 0x83;
pub const DAP_VENDOR4: u8 = 0x84;
pub const DAP_VENDOR5: u8 = 0x85;
pub const DAP_VENDOR6: u8 = 0x86;
pub const DAP_VENDOR7: u8 = 0x87;
/// The switch command of the Versaloon personality.
pub const SWITCH_PERSONALITY: u8 = 0x0E;
/// The firmware update command of the Versaloon personality, and its key.
pub const FW_UPDATE: u8 = 0x0F;
pub const FW_UPDATE_KEY: u8 = 0xAA;
/// The modes of ID_DAP_Vendor1 by name. "status" only reads the modes.
pub const BRIDGE_MODES: &[(&str, u8)] = &[
    ("off", 0),
    ("on", 1),
    ("auto", 2),
    ("stored", 3),
    ("status", 4),
];
/// The operations of ID_DAP_Vendor2 by name.
/// 3.3V is the operation of "on", which each firmware with the command has.
pub const POWER_OPS: &[(&str, u8)] = &[
    ("off", 0),
    ("on", 1),
    ("3.3V", 1),
    ("5V", POWER_SELECT),
    ("status", POWER_STATUS),
];
/// The operations of ID_DAP_Vendor6 by name.
/// The operations of ID_DAP_Vendor3, "VPP without an adapter".
pub const VPP_SETTING_OPS: &[(&str, u8)] = &[("off", 0), ("on", 1), ("status", 2)];
/// The operations of ID_DAP_Vendor5.
pub const VPP_OPS: &[(&str, u8)] = &[("off", 0), ("on", 1), ("status", 2)];
/// The status codes of ID_DAP_Vendor5.
const VPP_REFUSED: u8 = 1;
const VPP_NO_LEVEL: u8 = 2;
const VPP_TARGET_FAULT: u8 = 3;
/// A switch-on of VPP waits up to 2 s for the level.
pub const VPP_TIMEOUT_MS: u32 = 3000;
/// TargetPower::externalSupplyMillivolts (src/protocol/TargetPower.h): keep both equal.
const TARGET_SUPPLY_MV: u16 = 1000;
/// The level shifters isolate the target below this voltage, so a lower VTREF is no supply. With no target, the
/// offset of the ADC gives some mV.
const VTREF_MIN_MV: u16 = 100;
/// The board revisions that the firmware knows, by board ID slot.
fn board_revision(slot: u8) -> Option<&'static str> {
    match slot {
        1 => Some("OpenMUPP v1, revision 1"),
        2 => Some("OpenMUPP v1, revision 2 (pull-up on UART TX)"),
        _ => None,
    }
}
pub const UART_OPS: &[(&str, u8)] = &[("normal", 0), ("single", 1), ("status", 2)];
/// The modes of ID_DAP_Vendor7 by name. "status" only reads the mode.
pub const JTAG_MODES: &[(&str, u8)] = &[
    ("4-wire", 0),
    ("cjtag", 1),
    ("auto", 2),
    ("stored", 3),
    ("status", JTAG_STATUS),
];
const JTAG_AUTO: u8 = 2;
/// The mode of ID_DAP_Vendor7 that only reads the mode.
const JTAG_STATUS: u8 = 0x7F;
/// This bit of a bridge or JTAG mode also stores the mode.
const STORE_FLAG: u8 = 0x80;
const POWER_REFUSED: u8 = 1;
const POWER_NOT_SUPPORTED: u8 = 0xFF;
/// The wire byte of "auto" before the first port start.
const JTAG_WIRE_UNKNOWN: u8 = 0xFF;
pub const DAP_INVALID: u8 = 0xFF;
/// The mode of ID_DAP_Vendor1 that only reads the modes.
pub const BRIDGE_STATUS: u8 = 4;
/// The operation of ID_DAP_Vendor2 that only reads.
pub const POWER_STATUS: u8 = 2;
/// The operation of ID_DAP_Vendor2 that switches on at the voltage of the request.
const POWER_SELECT: u8 = 3;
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

/// The lines of the "adapter" command for a checked ID_DAP_Vendor4 response.
pub fn id_report_lines(reply: &[u8]) -> Vec<String> {
    if reply.first() == Some(&DAP_INVALID) {
        return vec![
            "Board:    no board ID and adapter ID (the board or the firmware has no ID_DAP_Vendor4)"
                .to_owned(),
        ];
    }
    let (status, board_kind, board_slot, adapter_kind) = (reply[1], reply[2], reply[3], reply[4]);
    let allowed = reply[6] != 0;
    let board = match board_revision(board_slot).filter(|_| board_kind == ID_SLOT) {
        Some(name) => name.to_owned(),
        // The firmware also gives a fault when the ADC failed at start-up
        None => format!(
            "unknown revision ({})",
            describe_id(
                board_kind,
                board_slot,
                |_| None,
                "no board ID resistor",
                "fault: pin shorted to GND, or the ADC failed"
            )
        ),
    };
    let connect = if allowed {
        "allowed"
    } else if status != 0 {
        "refused: the ADC failed"
    } else if adapter_kind == ID_FAULT {
        "refused: adapter fault"
    } else {
        // The firmware refuses only an ADC failure, an adapter fault or a board revision that it does not know
        "refused: unknown board revision"
    };
    vec![
        format!("Board:    {board}"),
        format!("Adapter:  {}", adapter_text(reply)),
        format!("Connect:  {connect}"),
    ]
}

/// The supply and VTREF lines of the "adapter" command for a checked response to [0x82][2].
pub fn power_report_lines(reply: &[u8]) -> Vec<String> {
    if reply.first() == Some(&DAP_INVALID) {
        return vec!["Supply:   unknown (the firmware has no ID_DAP_Vendor2)".to_owned()];
    }
    let millivolts = power_millivolts(reply);
    let (supply, target) = match (supply_text(reply), reply.get(4)) {
        (Some(text), Some(state)) => {
            let target = if state & 0x03 != 0 {
                format!("{millivolts} mV, from the probe supply")
            } else if millivolts == 0 {
                // TargetPower::millivolts() gives 0 without a sense or after a failed measurement
                "0 mV (no sense, or the measurement failed)".to_owned()
            } else if millivolts > TARGET_SUPPLY_MV {
                format!("{millivolts} mV, target supply found (above {TARGET_SUPPLY_MV} mV)")
            } else {
                format!("{millivolts} mV, no target supply ({TARGET_SUPPLY_MV} mV or less)")
            };
            (text, target)
        }
        _ => (
            "unknown (the firmware sends no state: update it)".to_owned(),
            format!("{millivolts} mV"),
        ),
    };
    vec![format!("Supply:   {supply}"), format!("VTREF:    {target}")]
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

/// The code of a mode or operation in one of the tables above.
pub fn table_code(table: &[(&str, u8)], name: &str) -> Option<u8> {
    table
        .iter()
        .find(|(n, _)| *n == name)
        .map(|&(_, code)| code)
}

/// The names of a table, for the command line.
pub fn table_names(table: &[(&'static str, u8)]) -> Vec<&'static str> {
    table.iter().map(|&(name, _)| name).collect()
}

/// The in-protocol command that switches from the active personality to target. Only Versaloon and CMSIS-DAP have
/// one.
pub fn switch_request(active: Personality, target: Personality) -> Result<Vec<u8>, ProbeError> {
    match active {
        Personality::Versaloon if target == Personality::Bootloader => {
            Ok(vec![FW_UPDATE, FW_UPDATE_KEY])
        }
        Personality::Versaloon => Ok(vec![SWITCH_PERSONALITY, target.code()]),
        Personality::CmsisDap => Ok(vec![DAP_VENDOR0, target.code()]),
        _ => Err(ProbeError(format!(
            "the {active} personality has no switch command"
        ))),
    }
}

/// The reason why the firmware refuses a switch to target.
pub fn refusal(target: Personality) -> String {
    if target == Personality::Bootloader {
        "the image has no bootloader entry (only the app-8k image and the STM32H5 images have one)"
            .to_owned()
    } else {
        format!("the image has one personality, or it does not have the {target} personality")
    }
}

/// Checks the reply to the in-protocol switch command.
pub fn check_reply(
    active: Personality,
    reply: &[u8],
    target: Personality,
) -> Result<(), ProbeError> {
    if active == Personality::Versaloon {
        if reply.len() != 1 {
            return Err(unexpected_reply(reply));
        }
        if reply[0] != 0 {
            return Err(ProbeError(format!(
                "the firmware refused the switch: {}",
                refusal(target)
            )));
        }
        return Ok(());
    }
    if reply.first() == Some(&DAP_INVALID) {
        // Only an image with one personality and no bootloader entry
        return Err(ProbeError(
            "the firmware does not know ID_DAP_Vendor0: the image has one personality and no bootloader entry".to_owned(),
        ));
    }
    if reply.len() < 2 || reply[0] != DAP_VENDOR0 {
        return Err(unexpected_response(reply));
    }
    if reply[1] != 0 {
        return Err(ProbeError(format!(
            "the firmware refused the switch (status {}): {}",
            reply[1],
            refusal(target)
        )));
    }
    Ok(())
}

fn unexpected_reply(reply: &[u8]) -> ProbeError {
    ProbeError(format!("unexpected reply {}", hex(reply)))
}

/// Sends the in-protocol switch command on the interface with [`OUT_ENDPOINT`].
///
/// Returns the error of the read when the dongle sent no reply: the command went out, so the switch can be in
/// progress. A refusal is an [`Error::Probe`], and a command that does not go out is an [`Error::Usb`].
pub fn send_command<D: UsbDevice>(
    device: &mut D,
    active: Personality,
    target: Personality,
) -> Result<Option<UsbError>, Error> {
    let request = switch_request(active, target)?;
    with_claimed_interface(device, None, |device| {
        device.write(OUT_ENDPOINT, &request, TIMEOUT_MS)?;
        match device.read(IN_ENDPOINT, 64, TIMEOUT_MS) {
            Ok(reply) => check_reply(active, &reply, target)
                .map(|()| None)
                .map_err(Error::from),
            Err(error) => Ok(Some(error)),
        }
    })
}

/// The request that sets a bridge mode.
pub fn bridge_request(mode: u8, store: bool) -> Vec<u8> {
    vec![DAP_VENDOR1, mode | if store { STORE_FLAG } else { 0 }]
}

/// Checks a response that confirms the bridge mode.
pub fn check_bridge_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) {
        return Err(ProbeError(
            "the firmware does not know ID_DAP_Vendor1: the image has no RISC-V bridge (MUPP_CMSIS_DAP_RV_BRIDGE)".to_owned(),
        ));
    }
    if reply.len() < 2 || reply[0] != DAP_VENDOR1 {
        return Err(unexpected_response(reply));
    }
    if reply[1] != 0 {
        return Err(ProbeError(format!(
            "the firmware refused the mode (status {}): a mode that it does not know, or a failed store. A firmware without the stored mode refuses --store",
            reply[1]
        )));
    }
    Ok(())
}

/// The bridge mode in a response that [`check_bridge_status_reply`] accepted.
pub fn bridge_status_text(reply: &[u8]) -> String {
    if reply.first() == Some(&DAP_INVALID) {
        return "none (the image has no RISC-V bridge)".to_owned();
    }
    if reply[1] != 0 {
        return "unknown (the firmware cannot read the mode: update it)".to_owned();
    }
    let port = if reply[4] != 0 {
        "emulated TAP"
    } else {
        "board JTAG port"
    };
    let name = |code: u8| bridge_mode_name(code).unwrap_or("unknown");
    format!("{} ({port}), stored {}", name(reply[2]), name(reply[3]))
}

/// The state of the target supply in a response to [0x82][2], or None when the firmware sends no state.
pub fn supply_text(reply: &[u8]) -> Option<String> {
    let state = *reply.get(4)?;
    let supply = state & 0x03;
    let mut text = match supply {
        0 => "off".to_owned(),
        1 => "on at 3.3 V".to_owned(),
        2 => "on at 5 V".to_owned(),
        _ => format!("unknown state {supply}"),
    };
    if state & POWER_STATE_FAULT != 0 {
        text.push_str(SUPPLY_FAULT_TEXT);
    }
    Some(text)
}

/// True when the board with this name of the identity reply has a 5 V target supply (targetSupply in src/board/boards).
/// The supply reply does not tell it. An unknown board gives false.
pub fn has_5v_supply(board: Option<&str>) -> bool {
    board == Some("openmuppv1")
}

/// The request of the power command, for an operation of [`POWER_OPS`].
pub fn power_request(operation: u8) -> Vec<u8> {
    let mut request = vec![DAP_VENDOR2, operation];
    if operation == POWER_SELECT {
        request.extend(5000u16.to_le_bytes());
    }
    request
}

/// Checks a response that confirms the power operation.
pub fn check_power_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) {
        return Err(ProbeError(
            "the firmware does not know ID_DAP_Vendor2: update it to v0.13.0 or later".to_owned(),
        ));
    }
    if reply.len() < 4 || reply[0] != DAP_VENDOR2 {
        return Err(unexpected_response(reply));
    }
    let millivolts = power_millivolts(reply);
    // The firmware sends the one-shot fault report in the reply of each operation, also on and off
    if reply.len() >= 5 && reply[4] & POWER_STATE_FAULT != 0 {
        return Err(ProbeError(format!(
            "the target supply is {} (target voltage {millivolts} mV): a short circuit or an overload",
            supply_text(reply).unwrap_or_default()
        )));
    }
    match reply[1] {
        0 => Ok(()),
        POWER_REFUSED => Err(ProbeError(format!(
            "the firmware refused the switch-on, the target voltage is {millivolts} mV. Causes: the target has its own supply (above 1.0 V before the switch-on), the rail did not discharge yet, a short circuit, an overload, a failed measurement, or for 5 V a USB supply below 4.4 V or above 5.5 V"
        ))),
        POWER_NOT_SUPPORTED => Err(ProbeError(
            "the firmware refused the operation: the board has no power switch, or no 5 V supply. 5 V needs OpenMUPP v1 with firmware v0.16.0 or later".to_owned(),
        )),
        _ => Err(unexpected_response(reply)),
    }
}

/// Checks a response that confirms the setting "VPP without an adapter".
pub fn check_vpp_setting_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) {
        return Err(ProbeError(
            "the firmware does not know ID_DAP_Vendor3: the board has no adapter ID, the image has no RISC-V bridge, or the firmware is too old".to_owned(),
        ));
    }
    if reply.len() >= 2 && reply[0] == DAP_VENDOR3 && reply[1] == DAP_INVALID {
        return Err(ProbeError(
            "the firmware could not store the setting".to_owned(),
        ));
    }
    if reply.len() < 3 || reply[0] != DAP_VENDOR3 || reply[1] != 0 || reply[2] > 1 {
        return Err(unexpected_response(reply));
    }
    Ok(())
}

/// The request of the vpp command. millivolts is the level of "on".
pub fn vpp_request(operation: u8, millivolts: Option<u16>) -> Vec<u8> {
    let mut request = vec![DAP_VENDOR5, operation];
    if let Some(millivolts) = millivolts {
        request.extend(millivolts.to_le_bytes());
    }
    request
}

/// The level, VPP_SENSE and VPP_SENSE2 in mV of a checked ID_DAP_Vendor5 response.
pub fn vpp_fields(reply: &[u8]) -> (u16, u16, u16) {
    let field = |i: usize| u16::from_le_bytes([reply[i], reply[i + 1]]);
    (field(2), field(4), field(6))
}

/// Checks a response that confirms the VPP operation.
pub fn check_vpp_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) {
        return Err(ProbeError(
            "the firmware does not know ID_DAP_Vendor5: the board has no VPP, or the firmware is too old".to_owned(),
        ));
    }
    if reply.len() < 8 || reply[0] != DAP_VENDOR5 {
        return Err(unexpected_response(reply));
    }
    let (_, sense, sense2) = vpp_fields(reply);
    let senses = format!(" VPP_SENSE {sense} mV, VPP_SENSE2 {sense2} mV");
    match reply[1] {
        0 => Ok(()),
        VPP_REFUSED => Err(ProbeError(format!(
            "the firmware refused VPP: the level is out of range (5500 mV to 14700 mV) or above the limit of the adapter, the adapter does not allow VPP (see the adapter command), or another interface owns the target pins.{senses}"
        ))),
        VPP_NO_LEVEL => Err(ProbeError(format!(
            "VPP_SENSE did not show the level in 2 s, or the ADC failed: VPP is off.{senses}"
        ))),
        VPP_TARGET_FAULT => Err(ProbeError(format!(
            "VPP_SENSE2 shows a short or an overload on J4 pin 19: VPP is off.{senses}"
        ))),
        _ => Err(unexpected_response(reply)),
    }
}

/// The name of a UART mode for the "uart" command.
pub fn uart_mode_text(code: u8) -> Option<&'static str> {
    ["normal (two wires)", "single wire"]
        .get(usize::from(code))
        .copied()
}

/// The request that sets a JTAG wire mode.
pub fn jtag_mode_request(mode: u8, store: bool) -> Vec<u8> {
    vec![DAP_VENDOR7, mode | if store { STORE_FLAG } else { 0 }]
}

fn jtag_name(code: u8) -> Option<&'static str> {
    ["4-wire", "cJTAG", "auto"].get(usize::from(code)).copied()
}

fn jtag_reply_is_valid(reply: &[u8]) -> bool {
    reply.len() >= 4
        && reply[0] == DAP_VENDOR7
        && jtag_name(reply[2]).is_some()
        && matches!(reply[3], 0 | 1 | JTAG_WIRE_UNKNOWN)
}

/// Checks a response that confirms the JTAG wire mode.
pub fn check_jtag_mode_reply(reply: &[u8]) -> Result<(), ProbeError> {
    if reply.first() == Some(&DAP_INVALID) {
        return Err(ProbeError(
            "the firmware does not know ID_DAP_Vendor7: only OpenMUPP v1 has cJTAG, or the firmware is too old".to_owned(),
        ));
    }
    if !jtag_reply_is_valid(reply) {
        return Err(unexpected_response(reply));
    }
    if reply[1] != 0 {
        return Err(ProbeError(format!(
            "the firmware refused the mode (status {}): a mode that it does not know, a failed store, or the other CMSIS-DAP interface uses the target pins. The mode is now {}",
            reply[1],
            jtag_mode_text(reply)
        )));
    }
    Ok(())
}

/// The JTAG wire mode of a valid ID_DAP_Vendor7 response.
pub fn jtag_mode_text(reply: &[u8]) -> String {
    let mut text = jtag_name(reply[2]).unwrap_or("unknown").to_owned();
    if reply[2] == JTAG_AUTO {
        let wire = if reply[3] == JTAG_WIRE_UNKNOWN {
            "no port start yet".to_owned()
        } else {
            format!(
                "{} at the last port start",
                jtag_name(reply[3]).unwrap_or("unknown")
            )
        };
        text.push_str(&format!(" ({wire})"));
    }
    text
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
    /// The mode of the RISC-V bridge now.
    pub bridge: Option<String>,
    /// The mode of the RISC-V bridge at power-up and after a USB reset.
    pub bridge_stored: Option<String>,
    /// The JTAG wire mode now: "4-wire", "cJTAG" or "auto". The firmware does not tell the stored mode.
    pub jtag_mode: Option<String>,
    /// The wire that the auto mode found at the last port start. None: no port start yet, or another mode.
    pub jtag_wire: Option<String>,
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
        status.bridge_stored = bridge_mode_name(reply[3]).map(str::to_owned);
    }
    let reply = dap_transfer(device, &[DAP_VENDOR6, UART_STATUS])?;
    if reply.first() != Some(&DAP_INVALID) {
        check_uart_reply(&reply)?;
        status.uart = uart_mode_name(reply[2]).map(str::to_owned);
    }
    // Only the read: mode 3 ("stored") sets the mode
    let reply = dap_transfer(device, &[DAP_VENDOR7, JTAG_STATUS])?;
    if reply.first() != Some(&DAP_INVALID) {
        check_jtag_mode_reply(&reply)?;
        status.jtag_mode = jtag_name(reply[2]).map(str::to_owned);
        if reply[2] == JTAG_AUTO {
            status.jtag_wire = jtag_name(reply[3]).map(str::to_owned);
        }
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

/// The mode of the RISC-V bridge and the stored mode, for example "on, stored auto". None: no bridge, or not read.
fn bridge_text(status: &Status) -> Option<String> {
    let mode = status.bridge.as_ref()?;
    Some(match &status.bridge_stored {
        Some(stored) => format!("{mode}, stored {stored}"),
        None => mode.clone(),
    })
}

/// The JTAG wire mode and the wire that the auto mode found, for example "auto (cJTAG at the last port start)". None: no such mode, or
/// not read.
fn jtag_text(status: &Status) -> Option<String> {
    let mode = status.jtag_mode.as_ref()?;
    Some(match &status.jtag_wire {
        Some(wire) => format!("{mode} ({wire} at the last port start)"),
        None => mode.clone(),
    })
}

/// VTREF for a status view, for example "3300 mV". Below VTREF_MIN_MV it is "0 mV"; status_json() has the measured value.
pub fn vtref_text(status: &Status) -> Option<String> {
    let mv = status.vtref_mv?;
    Some(format!("{} mV", if mv < VTREF_MIN_MV { 0 } else { mv }))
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
        ("VTREF", vtref_text(status)),
        ("RISC-V bridge", bridge_text(status)),
        ("UART", status.uart.clone()),
        ("JTAG wire", jtag_text(status)),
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

/// The states as a JSON list, with an indent of 2 spaces.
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
                (
                    "bridge_stored",
                    status.bridge_stored.as_deref().map(json_string),
                ),
                ("uart", status.uart.as_deref().map(json_string)),
                ("jtag_mode", status.jtag_mode.as_deref().map(json_string)),
                ("jtag_wire", status.jtag_wire.as_deref().map(json_string)),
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
            (vec![0x87, 0x7F], vec![0x87, 0, 2, 1]),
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
                bridge_stored: Some("auto".into()),
                uart: Some("single".into()),
                jtag_mode: Some("auto".into()),
                jtag_wire: Some("cJTAG".into()),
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
                vec![0x86, 0x02],
                vec![0x87, 0x7F]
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
    fn status_of_the_jtag_wire_mode() {
        for (reply, mode, wire, text) in [
            (&[0x87, 0, 0, 0][..], Some("4-wire"), None, "4-wire"),
            (&[0x87, 0, 1, 1], Some("cJTAG"), None, "cJTAG"),
            (
                &[0x87, 0, 2, 0],
                Some("auto"),
                Some("4-wire"),
                "auto (4-wire at the last port start)",
            ),
            (&[0x87, 0, 2, 0xFF], Some("auto"), None, "auto"),
            // Another board, or firmware from before the command
            (&[0xFF], None, None, "-"),
        ] {
            let mut replies = dap_replies();
            replies.insert(vec![0x87, 0x7F], reply.to_vec());
            let mut device = cmsis_dap(replies).control_reply(DAP_IDENTITY_REPLY);
            let status = read_status(Some(Personality::CmsisDap), &mut device, true);
            assert_eq!(status.error, None, "{reply:02x?}");
            assert_eq!(
                (status.jtag_mode.as_deref(), status.jtag_wire.as_deref()),
                (mode, wire)
            );
            assert_eq!(status.uart.as_deref(), Some("single"));
            assert!(status_text(&status).contains(&format!("JTAG wire:     {text}")));
        }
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
                "RISC-V bridge: -",
                "UART:          -",
                "JTAG wire:     -",
                "Error:         Operation timed out",
            ]
        );
    }

    #[test]
    fn small_vtref_shows_zero() {
        let status = |vtref_mv| Status {
            vtref_mv,
            ..Status::default()
        };
        let text = |vtref_mv| vtref_text(&status(vtref_mv));
        assert_eq!(text(None), None);
        assert_eq!(text(Some(5)).as_deref(), Some("0 mV"));
        assert_eq!(text(Some(99)).as_deref(), Some("0 mV"));
        assert_eq!(text(Some(100)).as_deref(), Some("100 mV"));
        // The JSON keeps the measured value
        assert!(status_json(&[status(Some(5))]).contains("\"vtref_mv\": 5,"));
    }

    #[test]
    fn json_layout() {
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
    "bridge_stored": null,
    "uart": null,
    "jtag_mode": null,
    "jtag_wire": null,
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
    "bridge_stored": null,
    "uart": null,
    "jtag_mode": null,
    "jtag_wire": null,
    "error": null
  }
]"#
        );
        assert_eq!(status_json(&[]), "[]");
    }

    fn error_text<T>(result: Result<T, ProbeError>) -> String {
        result.err().expect("an error").0
    }

    #[test]
    fn switch_requests() {
        use Personality::*;
        assert_eq!(switch_request(Versaloon, WchLink), Ok(vec![0x0E, 2]));
        assert_eq!(switch_request(Versaloon, Swim), Ok(vec![0x0E, 3]));
        assert_eq!(switch_request(Versaloon, Bootloader), Ok(vec![0x0F, 0xAA]));
        assert_eq!(switch_request(CmsisDap, Versaloon), Ok(vec![0x80, 0]));
        assert_eq!(switch_request(CmsisDap, Bootloader), Ok(vec![0x80, 0xB0]));
        assert!(switch_request(Swim, CmsisDap).is_err());
        assert!(switch_request(WchLink, CmsisDap).is_err());
    }

    #[test]
    fn switch_replies() {
        use Personality::*;
        assert_eq!(check_reply(Versaloon, &[0], CmsisDap), Ok(()));
        assert!(error_text(check_reply(Versaloon, &[1], CmsisDap)).contains("refused the switch"));
        assert!(
            error_text(check_reply(Versaloon, &[0, 0], CmsisDap)).contains("unexpected reply 0000")
        );
        assert_eq!(check_reply(CmsisDap, &[0x80, 0], Versaloon), Ok(()));
        assert!(
            error_text(check_reply(CmsisDap, &[0xFF], Bootloader)).contains("no bootloader entry")
        );
        assert!(error_text(check_reply(CmsisDap, &[0x80, 1], Bootloader)).contains("status 1"));
        assert!(
            error_text(check_reply(CmsisDap, &[0x80, 1], Swim))
                .contains("does not have the swim personality")
        );
        assert!(
            error_text(check_reply(CmsisDap, &[0x00, 0], Swim)).contains("unexpected response")
        );
    }

    #[test]
    fn bridge_requests() {
        let code = |mode| table_code(BRIDGE_MODES, mode).unwrap();
        assert_eq!(bridge_request(code("on"), false), [0x81, 1]);
        assert_eq!(bridge_request(code("stored"), false), [0x81, 3]);
        assert_eq!(bridge_request(code("status"), false), [0x81, 4]);
        assert_eq!(bridge_request(code("off"), true), [0x81, 0x80]);
        assert_eq!(bridge_request(code("auto"), true), [0x81, 0x82]);
    }

    #[test]
    fn bridge_replies() {
        assert_eq!(check_bridge_reply(&[0x81, 0]), Ok(()));
        assert!(error_text(check_bridge_reply(&[0xFF])).contains("no RISC-V bridge"));
        assert!(error_text(check_bridge_reply(&[0x81, 0xFF])).contains("status 255"));
        for reply in [&[][..], &[0x80, 0], &[0x81]] {
            assert!(check_bridge_reply(reply).is_err(), "{reply:02x?}");
        }
        assert_eq!(
            bridge_status_text(&[0x81, 0, 2, 0, 1]),
            "auto (emulated TAP), stored off"
        );
        assert_eq!(
            bridge_status_text(&[0x81, 0, 1, 2, 0]),
            "on (board JTAG port), stored auto"
        );
        assert!(bridge_status_text(&[0x81, 0xFF]).starts_with("unknown"));
        assert!(bridge_status_text(&[0xFF]).starts_with("none"));
    }

    #[test]
    fn power_replies() {
        assert_eq!(check_power_reply(&[0x82, 0, 0xE4, 0x0C]), Ok(()));
        assert!(error_text(check_power_reply(&[0xFF])).contains("v0.13.0"));
        let refused = error_text(check_power_reply(&[0x82, 1, 0xE4, 0x0C]));
        assert!(
            refused.contains("refused the switch-on, the target voltage is 3300 mV"),
            "{refused}"
        );
        assert!(refused.contains("a USB supply below 4.4 V"), "{refused}");
        let unsupported = error_text(check_power_reply(&[0x82, 0xFF, 0, 0]));
        assert!(
            unsupported.contains("no power switch, or no 5 V supply"),
            "{unsupported}"
        );
        for reply in [&[][..], &[0x81, 0, 0, 0], &[0x82, 0], &[0x82, 2, 0, 0]] {
            assert!(check_power_reply(reply).is_err(), "{reply:02x?}");
        }
    }

    #[test]
    fn only_openmupp_v1_has_5v() {
        for target in crate::image::TARGETS {
            assert_eq!(
                has_5v_supply(Some(target.board)),
                target.board == "openmuppv1"
            );
        }
        assert!(!has_5v_supply(None));
    }

    /// The rule of the reviews: a supply fault in any reply is an error, also in the reply of "on" and "off".
    #[test]
    fn power_fault_is_an_error() {
        for status in [0, 1] {
            let text = error_text(check_power_reply(&[0x82, status, 0, 0, 0x80]));
            assert_eq!(
                text,
                "the target supply is off, a fault switched it off (target voltage 0 mV): a short circuit or an overload"
            );
        }
        assert_eq!(
            supply_text(&[0x82, 0, 0, 0, 0x02]).as_deref(),
            Some("on at 5 V")
        );
        assert_eq!(
            supply_text(&[0x82, 0, 0, 0, 0x03]).as_deref(),
            Some("unknown state 3")
        );
        assert_eq!(supply_text(&[0x82, 0, 0, 0]), None);
    }

    #[test]
    fn uart_modes() {
        assert_eq!(uart_mode_text(0), Some("normal (two wires)"));
        assert_eq!(uart_mode_text(1), Some("single wire"));
        assert_eq!(uart_mode_text(2), None);
    }

    #[test]
    fn jtag_requests() {
        let code = |mode| table_code(JTAG_MODES, mode).unwrap();
        for (mode, byte) in [
            ("4-wire", 0),
            ("cjtag", 1),
            ("auto", 2),
            ("stored", 3),
            ("status", 0x7F),
        ] {
            assert_eq!(jtag_mode_request(code(mode), false), [0x87, byte]);
        }
        assert_eq!(jtag_mode_request(code("cjtag"), true), [0x87, 0x81]);
        assert_eq!(jtag_mode_request(code("auto"), true), [0x87, 0x82]);
    }

    #[test]
    fn jtag_replies() {
        assert_eq!(check_jtag_mode_reply(&[0x87, 0, 1, 1]), Ok(()));
        assert_eq!(check_jtag_mode_reply(&[0x87, 0, 2, 0xFF]), Ok(()));
        assert!(error_text(check_jtag_mode_reply(&[0xFF])).contains("ID_DAP_Vendor7"));
        let refused = error_text(check_jtag_mode_reply(&[0x87, 0xFF, 1, 1]));
        assert!(
            refused.contains("status 255") && refused.ends_with("now cJTAG"),
            "{refused}"
        );
        for reply in [
            &[][..],
            &[0x86, 0, 0, 0],
            &[0x87, 0, 0],
            &[0x87, 0, 3, 0],
            &[0x87, 0, 2, 2],
        ] {
            assert!(check_jtag_mode_reply(reply).is_err(), "{reply:02x?}");
        }
        assert_eq!(jtag_mode_text(&[0x87, 0, 0, 0]), "4-wire");
        assert_eq!(
            jtag_mode_text(&[0x87, 0, 2, 0xFF]),
            "auto (no port start yet)"
        );
        assert_eq!(
            jtag_mode_text(&[0x87, 0, 2, 0]),
            "auto (4-wire at the last port start)"
        );
    }

    #[test]
    fn send_command_of_each_personality() {
        use Personality::*;
        let mut device = FakeDevice::new(0x0483, 0xA038).reply(&[0]);
        assert_eq!(send_command(&mut device, Versaloon, CmsisDap), Ok(None));
        assert_eq!(device.writes(), [vec![0x0E, 1]]);
        let mut device = FakeDevice::new(0x1209, 0x0001).reply(&[0x80, 0]);
        assert_eq!(send_command(&mut device, CmsisDap, Versaloon), Ok(None));
        let mut refused = FakeDevice::new(0x0483, 0xA038).reply(&[1]);
        assert!(matches!(
            send_command(&mut refused, Versaloon, CmsisDap),
            Err(Error::Probe(_))
        ));
        // No reply: the command went out, the switch can be in progress
        let mut silent = FakeDevice::new(0x0483, 0xA038);
        assert_eq!(
            send_command(&mut silent, Versaloon, CmsisDap),
            Ok(Some(UsbError::Timeout))
        );
    }

    #[test]
    fn vpp_setting_reply_checks() {
        assert!(check_vpp_setting_reply(&[0x83, 0, 1]).is_ok());
        let error = check_vpp_setting_reply(&[0xFF]).unwrap_err();
        assert!(error.0.contains("ID_DAP_Vendor3"));
        let error = check_vpp_setting_reply(&[0x83, 0xFF, 0]).unwrap_err();
        assert!(error.0.contains("store"));
        for reply in [&[][..], &[0x84, 0, 0], &[0x83, 0], &[0x83, 0, 2]] {
            assert!(check_vpp_setting_reply(reply).is_err(), "{reply:02x?}");
        }
    }

    #[test]
    fn vpp_reply_checks() {
        let done = [0x85, 0x00, 0xE0, 0x2E, 0xE5, 0x2E, 0xC8, 0x2E];
        assert!(check_vpp_reply(&done).is_ok());
        assert_eq!(vpp_fields(&done), (12000, 12005, 11976));
        assert!(
            check_vpp_reply(&[0xFF])
                .unwrap_err()
                .0
                .contains("ID_DAP_Vendor5")
        );
        for (status, text) in [(1, "refused"), (2, "did not show the level"), (3, "short")] {
            let error = check_vpp_reply(&[0x85, status, 0, 0, 0xF8, 0x11, 0, 0]).unwrap_err();
            assert!(error.0.contains(text), "{error}");
            assert!(
                error.0.ends_with(" VPP_SENSE 4600 mV, VPP_SENSE2 0 mV"),
                "{error}"
            );
        }
        let other: [&[u8]; 4] = [
            &[],
            &[0x84, 0, 0, 0, 0, 0, 0, 0],
            &[0x85, 0, 0],
            &[0x85, 4, 0, 0, 0, 0, 0, 0],
        ];
        for reply in other {
            assert!(check_vpp_reply(reply).is_err(), "{reply:02x?}");
        }
    }

    #[test]
    fn vpp_requests() {
        assert_eq!(vpp_request(1, Some(12000)), [0x85, 1, 0xE0, 0x2E]);
        assert_eq!(vpp_request(0, None), [0x85, 0]);
    }

    #[test]
    fn id_report() {
        let lines = |reply: &[u8]| id_report_lines(reply);
        assert_eq!(
            lines(&[0x84, 0, 1, 1, 1, 8, 1]),
            [
                "Board:    OpenMUPP v1, revision 1",
                "Adapter:  slot 8, pin-header adapter",
                "Connect:  allowed"
            ]
        );
        assert_eq!(lines(&[0x84, 0, 1, 1, 0, 0, 1])[1], "Adapter:  no adapter");
        assert_eq!(
            lines(&[0x84, 0, 1, 1, 3, 7, 1])[1],
            "Adapter:  slot 7, unknown (free slot)"
        );
        assert_eq!(
            lines(&[0x84, 0, 1, 1, 3, 12, 1])[1],
            "Adapter:  slot 12, unknown (free slot)"
        );
        assert_eq!(
            lines(&[0x84, 0, 1, 1, 2, 0, 0])[1..],
            [
                "Adapter:  fault: pin shorted to GND",
                "Connect:  refused: adapter fault"
            ]
        );
        assert_eq!(
            lines(&[0x84, 0, 1, 2, 1, 8, 1])[0],
            "Board:    OpenMUPP v1, revision 2 (pull-up on UART TX)"
        );
        let unknown = lines(&[0x84, 0, 1, 3, 1, 6, 0]);
        assert_eq!(unknown[0], "Board:    unknown revision (slot 3, unknown)");
        assert_eq!(unknown[2], "Connect:  refused: unknown board revision");
        assert_eq!(
            lines(&[0x84, 0, 1, 3, 2, 0, 0])[2],
            "Connect:  refused: adapter fault"
        );
        assert_eq!(
            lines(&[0x84, 0, 2, 0, 1, 8, 0])[0],
            "Board:    unknown revision (fault: pin shorted to GND, or the ADC failed)"
        );
        assert_eq!(
            lines(&[0x84, 0xFF, 1, 1, 0, 0, 0])[1..],
            [
                "Adapter:  the ADC failed",
                "Connect:  refused: the ADC failed"
            ]
        );
        let none = lines(&[0xFF]);
        assert!(none.len() == 1 && none[0].contains("no board ID"));
    }

    #[test]
    fn power_report() {
        let lines = |millivolts: u16, state: u8| {
            let [low, high] = millivolts.to_le_bytes();
            power_report_lines(&[0x82, 0, low, high, state])
        };
        assert_eq!(
            lines(3300, 0),
            [
                "Supply:   off",
                "VTREF:    3300 mV, target supply found (above 1000 mV)"
            ]
        );
        assert_eq!(
            lines(1000, 0)[1],
            "VTREF:    1000 mV, no target supply (1000 mV or less)"
        );
        assert_eq!(
            lines(1001, 0)[1],
            "VTREF:    1001 mV, target supply found (above 1000 mV)"
        );
        assert_eq!(
            lines(3290, 1),
            [
                "Supply:   on at 3.3 V",
                "VTREF:    3290 mV, from the probe supply"
            ]
        );
        assert_eq!(lines(4950, 2)[0], "Supply:   on at 5 V");
        assert_eq!(lines(0, 0x80)[0], "Supply:   off, a fault switched it off");
        assert_eq!(
            lines(0, 0)[1],
            "VTREF:    0 mV (no sense, or the measurement failed)"
        );
        assert_eq!(
            power_report_lines(&[0x82, 0, 0xE4, 0x0C]),
            [
                "Supply:   unknown (the firmware sends no state: update it)",
                "VTREF:    3300 mV"
            ]
        );
        let none = power_report_lines(&[0xFF]);
        assert!(none.len() == 1 && none[0].contains("no ID_DAP_Vendor2"));
    }
}
