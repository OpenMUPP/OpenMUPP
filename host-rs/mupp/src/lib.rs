// SPDX-License-Identifier: GPL-3.0-or-later
//! `mupp`: command line tool for OpenMUPP probes.
//!
//! A library, so that `mupp-gui` runs the same commands as the command line.

use clap::builder::PossibleValuesParser;
use clap::{Args, CommandFactory, Parser, Subcommand};
use openmupp::image;
use openmupp::probe::{
    self, Error, ProbeError, identity_text, read_identity, read_status, status_json, status_text,
};
use openmupp::releases::{self, Fetch, GitHub};
use openmupp::rig::{self, RigHost, SystemRig};
use openmupp::setup::{self, InstallHost, SystemHost};
use openmupp::update::{self as updater, SerialPorts, Step, SystemPorts, UpdateError};
use openmupp::usb::{
    self, ENUMERATION_TIMEOUT, Ep0Result, Found, IN_ENDPOINT, LibUsb, OUT_ENDPOINT, Personality,
    RESET_CODE, Selection, TIMEOUT_MS, Usb, UsbDevice, UsbError, find_devices, get_string,
    personality_name, personality_of, send_ep0_request, wait_for, wait_for_reset,
    with_claimed_interface,
};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const ABOUT: &str = "Command line tool for OpenMUPP probes";

const LONG_ABOUT: &str = "Command line tool for OpenMUPP probes.

\"show\" lists the dongles. For each dongle that is not in a bootloader, it also sends the identity request on EP0 \
(bmRequestType 0xC0, bRequest 0x10, wValue 0, wIndex 0, wLength 64) and shows the reply: the board, the image type, \
the personalities of the image and the firmware version. Firmware from before the request stalls it. See \
docs/usb-device.md, \"Identity request on EP0\".

\"status\" shows one view per dongle: the personality, the USB ID, the serial number, the board, the image type, the \
personalities of the image, the firmware version, the adapter, the target supply, the target voltage (VTREF), the \
mode of the RISC-V bridge with its stored mode, the wire mode of the UART and the JTAG wire mode. A field that the personality or the firmware does not have \
shows \"-\". Only the CMSIS-DAP personality has the adapter, the supply, VTREF, the bridge, the UART and the JTAG wire mode. For firmware \
without the identity request, the version comes from DAP_Info. A dongle in the bootloader shows only the USB fields. \
A VTREF below 100 mV shows as 0 mV. \
--json writes the same fields as a JSON list, with null for \"-\" and the measured VTREF in mV (vtref_mv). The command takes the \
fault report of the target supply: the fault shows one time.

\"update --file <image>\" writes an app-8k image (.bin or .hex) to the probe: it reads the identity, checks the image \
header, the CRC and the size limit of the board, starts the bootloader, writes the image (DFU on OpenMUPP v1, AN3155 \
on the STM32F1 boards), waits for the firmware with the same serial number and compares its version with the image. \
A probe that runs the bootloader of an STM32F1 board needs --board, because that bootloader cannot tell the board. \
After a failure, the probe stays in the bootloader: run the same command again. See docs/firmware-update.md, \
\"Update with mupp\".

    mupp update --file openmupp-mini-dual-app-8k-Release-v0.16.0.bin
    mupp update --file openmupp-app-8k.hex --board mini --serial 0123456789AB

\"update latest\" reads manifest.json of the latest GitHub Release (or of the release --version vX.Y.Z), selects the \
image for the board, the image type and the personalities of the probe, downloads it to the cache directory, checks \
its SHA-256 and writes it as \"update --file\" does. \"update --check\" shows the installed and the latest version and \
changes nothing. Without network access, download the image and use --file. GITHUB_TOKEN gives access to a draft \
release. See docs/firmware-update.md, \"Update from the releases\".

    mupp update latest
    mupp update --check

\"adapter\" shows the firmware version (DAP_Info 0x09), the board revision (board ID) and the target adapter on J4 \
(adapter ID) of the CMSIS-DAP personality. It sends ID_DAP_Vendor4 on the command interface:

    [0x84] -> response [0x84][status][board kind][board slot]
              [adapter kind][adapter slot][allowed]
    kind: 0 open, 1 slot, 2 fault (short), 3 free slot

The firmware reads the adapter ID for this command, but the command is not a connect. \"Connect\" shows if a \
connect would start a protocol now. Only a board with an adapter ID (OpenMUPP v1) has the command. See \
docs/cmsis-dap.md, \"Board ID and adapter ID\".

\"adapter\" also shows the target supply, the target voltage (VTREF) and the mode of the RISC-V bridge. It reads \
them with [0x82][2] (as \"power status\") and [0x81][4] (as \"bridge status\"). With the supply off, a target \
voltage above 1000 mV is a target with its own supply: the threshold of the firmware for an external supply. 0 mV \
gives no result: the board has no sense, or the measurement failed. Firmware v0.13.0 sends no supply state. A board \
or an image without the command gives a line that tells this. The read takes the fault report of the supply: the \
next read does not show the fault again.

\"power\" switches the target supply and reads the target voltage: \"3.3V\" or \"on\" selects 3.3 V, \"5V\" \
selects 5 V, and \"off\" switches it off. Only OpenMUPP v1 has the 5 V supply. 5 V can damage a 3.3 V target: the \
command does not ask for a confirmation. The firmware refuses to switch on a target that has its own supply, and it \
refuses 5 V when the USB supply is out of range. A target voltage below 100 mV shows as 0 mV. See docs/cmsis-dap.md, \"Target power\".

    mupp power 3.3V
    mupp power 5V
    mupp power off

\"vpp\" sets VPP on J4 pin 19 of OpenMUPP v1 for the hardware test, switches it off, or reads the VPP senses. The \
script sends the vendor command ID_DAP_Vendor5 of the CMSIS-DAP personality on the command interface:

    [0x85][0] off, [0x85][1][mV u16] on at mV, [0x85][2] only read
    -> response [0x85][status][level mV u16][sense mV u16][sense2 mV u16],
       0 = done, 1 = refused, 2 = no level in 2 s, 3 = short on pin 19

The firmware accepts 5500 mV to 14700 mV. It refuses VPP when the adapter does not allow it: only adapter ID 13 \
(12.5 V at most), ID 15 (13.5 V at most), and no adapter with the setting \"VPP without an adapter\" on. VPP stays \
on after the script ends, until \"vpp off\", a USB reset or a suspend of the dongle. See docs/cmsis-dap.md, \"VPP \
control\".

\"vpp-setting\" stores the setting \"VPP without an adapter\" on or off, or reads it. When it is on, \"vpp\" works \
with no adapter on J4 (pin 16 open), up to 14700 mV. It never allows VPP for an adapter fault or an unknown \
adapter. The script sends ID_DAP_Vendor3 on the command interface:

    [0x83][0] store off, [0x83][1] store on, [0x83][2] only read
    -> response [0x83][status][setting], 0 = done, 0xFF = failed store

The setting stays after a reset and a power cycle. Only a board with an adapter ID (OpenMUPP v1), with an image \
that has the RISC-V bridge, has the command. See docs/cmsis-dap.md, \"VPP without an adapter\".

\"rig\" is the host program of the factory test rig. It finds the rig and the DUT by a Ping on their serial ports, \
writes the DUT test image with wchisp (--image), relays the frames between the rig and the DUT, and shows the log \
lines and the result of the rig. It has no test logic. The exit code is 0 for PASS, 1 for FAIL and 2 for an error. \
See docs/rig-protocol.md.

A device with a known ID, but with strings that the tool cannot read, is reported with its bus and address. On Linux \
this is a missing udev rule, and --id does not help: the tool cannot open the device either.";

/// The personalities that --active accepts: all but the bootloader, sorted.
const ACTIVE_NAMES: [&str; 4] = ["cmsis-dap", "swim", "versaloon", "wch-link"];
/// The targets of "switch": all personalities, sorted.
const SWITCH_NAMES: [&str; 5] = ["bootloader", "cmsis-dap", "swim", "versaloon", "wch-link"];
/// The boards of "update --board", sorted.
fn board_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = image::TARGETS.iter().map(|t| t.board).collect();
    names.sort_unstable();
    names
}

#[derive(Parser)]
#[command(name = "mupp", version = openmupp::VERSION, about = ABOUT, long_about = LONG_ABOUT)]
struct Cli {
    #[command(flatten)]
    selection: SelectionArgs,
    #[command(subcommand)]
    command: Command,
}

/// The selection of the dongle. The options also work after the command.
#[derive(Args)]
struct SelectionArgs {
    /// the serial number of the dongle (the chip UID)
    #[arg(long, global = true)]
    serial: Option<String>,
    /// select the dongle by this USB ID (hexadecimal), without the product string check
    #[arg(long, global = true, value_name = "VID:PID", value_parser = parse_usb_id)]
    id: Option<(u16, u16)>,
    /// the personality of a dongle with an unknown --id
    #[arg(long, global = true, value_parser = ACTIVE_NAMES)]
    active: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// list the dongles with their personality, board, image type and firmware version
    Show,
    /// show the state of each dongle: personality, board, image, version, adapter, supply, VTREF, bridge, UART mode and JTAG wire mode
    Status {
        /// write the fields as JSON
        #[arg(long)]
        json: bool,
    },
    /// install the udev rules (Linux), or check the host with --check
    Setup {
        /// report the problems of the host: libusb, udev rules, old firmware, and devices without access
        #[arg(long)]
        check: bool,
    },
    /// switch to a personality
    Switch {
        #[arg(value_parser = PossibleValuesParser::new(SWITCH_NAMES))]
        personality: String,
    },
    /// set or show the mode of the RISC-V bridge (CMSIS-DAP personality)
    Bridge {
        #[arg(value_parser = PossibleValuesParser::new(probe::table_names(probe::BRIDGE_MODES)))]
        mode: String,
        /// also store the mode: the mode at power-up and after a USB reset
        #[arg(long)]
        store: bool,
    },
    /// set or show the JTAG wire mode: 4-wire, cJTAG or auto (CMSIS-DAP personality, OpenMUPP v1)
    JtagMode {
        #[arg(value_parser = PossibleValuesParser::new(probe::table_names(probe::JTAG_MODES)))]
        mode: String,
        /// also store the mode: the mode at power-up and after a USB reset
        #[arg(long)]
        store: bool,
    },
    /// switch the target supply to 3.3 V, 5 V or off, or read the target voltage (CMSIS-DAP personality)
    Power {
        /// on is the same as 3.3V. 5V can damage a 3.3 V target, and only OpenMUPP v1 has it
        #[arg(value_parser = PossibleValuesParser::new(probe::table_names(probe::POWER_OPS)))]
        operation: String,
    },
    /// set or show the wire mode of the UART (CMSIS-DAP personality)
    Uart {
        #[arg(value_parser = PossibleValuesParser::new(probe::table_names(probe::UART_OPS)))]
        mode: String,
    },
    /// show the firmware version, the board revision, the adapter, the target supply and voltage, and the bridge mode (CMSIS-DAP personality)
    Adapter,
    /// set VPP on J4 pin 19, switch it off or read the VPP senses, for the hardware test (OpenMUPP v1)
    Vpp {
        #[arg(value_parser = PossibleValuesParser::new(probe::table_names(probe::VPP_OPS)))]
        operation: String,
        /// the VPP level for on, 5500 to 14700
        #[arg(allow_negative_numbers = true)]
        millivolts: Option<i64>,
    },
    /// store or show the setting "VPP without an adapter" (OpenMUPP v1)
    VppSetting {
        #[arg(value_parser = PossibleValuesParser::new(probe::table_names(probe::VPP_SETTING_OPS)))]
        operation: String,
    },
    /// run the factory test rig: write the DUT test image, relay the rig to the DUT and show the result (OpenMUPP v1)
    Rig {
        /// the DUT test image (.bin or .hex): write it to the DUT with wchisp before the test. Without it, the DUT runs the image already.
        #[arg(long)]
        image: Option<String>,
    },
    /// reset the dongle
    Reset,
    /// write an app-8k firmware image through the bootloader and check the new firmware
    Update(UpdateArgs),
}

#[derive(Args)]
struct UpdateArgs {
    /// latest: the image of the latest GitHub Release for the board and the personalities of the probe
    #[arg(value_parser = ["latest"])]
    source: Option<String>,
    /// the image, .bin or .hex
    #[arg(long)]
    file: Option<PathBuf>,
    /// show the installed and the latest version, and change nothing
    #[arg(long)]
    check: bool,
    /// with latest or --check: the release with this tag (vX.Y.Z), not the latest release
    #[arg(long)]
    version: Option<String>,
    /// the board, for a probe that runs the bootloader of an STM32F1 board or firmware without the identity request
    #[arg(long, value_parser = PossibleValuesParser::new(board_names()))]
    board: Option<String>,
}

/// (VID, PID) of a "VID:PID" text in hexadecimal.
fn parse_usb_id(text: &str) -> Result<(u16, u16), String> {
    let invalid = || format!("'{text}' is not a VID:PID in hexadecimal, for example 1209:0001");
    let parts: Vec<&str> = text.split(':').collect();
    let [vid, pid] = parts[..] else {
        return Err(invalid());
    };
    let number = |part: &str| {
        // u32::from_str_radix accepts a sign, int(part, 16) of Python accepts "0x" and "_": both are rare
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        u32::from_str_radix(part, 16).map_err(|_| format!("'{text}' is out of range"))
    };
    let (vid, pid) = (number(vid)?, number(pid)?);
    match (u16::try_from(vid), u16::try_from(pid)) {
        (Ok(vid), Ok(pid)) => Ok((vid, pid)),
        _ => Err(format!("'{text}' is out of range")),
    }
}

/// The output streams of a command.
struct Output<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    /// How long the commands wait for a dongle to enumerate again.
    enumeration_timeout: Duration,
}

/// The dongles for the command line. Reports the devices without access. None after a message.
fn find_selected<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    output: &mut Output,
) -> io::Result<Option<Found<U::Device>>> {
    let selection = Selection {
        serial: args.serial.as_deref(),
        any_serial_ids: &[],
        usb_id: args.id,
    };
    let found = match find_devices(usb, &selection) {
        Ok(found) => found,
        Err(error) => {
            report_list_error(error, output)?;
            return Ok(None);
        }
    };
    report_unreadable(&found.unreadable, output)?;
    Ok(Some(found))
}

/// Tells about the devices with a known ID whose strings the host cannot read.
fn report_unreadable(unreadable: &[usb::DeviceInfo], output: &mut Output) -> io::Result<()> {
    for info in unreadable {
        writeln!(
            output.err,
            "{:04x}:{:04x} on bus {} address {}: cannot read its strings, so it is not checked. Without access on \
             Linux, run 'mupp setup' (udev rules 70-openmupp-*.rules)",
            info.vendor_id, info.product_id, info.bus, info.address
        )?;
    }
    Ok(())
}

fn report_send_error(error: UsbError, output: &mut Output) -> io::Result<()> {
    writeln!(output.err, "Cannot send the request: {error}")?;
    if error == UsbError::Access {
        writeln!(
            output.err,
            "No access to the device: on Linux, run 'mupp setup' (udev rules 70-openmupp-*.rules)"
        )?;
    }
    Ok(())
}

fn report_list_error(error: UsbError, output: &mut Output) -> io::Result<()> {
    writeln!(output.err, "Cannot list the USB devices: {error}")
}

/// A Python value in the output: the text, or None.
fn python_text(value: Option<&str>) -> &str {
    value.unwrap_or("None")
}

fn command_show<U: Usb>(usb: &U, args: &SelectionArgs, output: &mut Output) -> io::Result<u8> {
    let Some(found) = find_selected(usb, args, output)? else {
        return Ok(1);
    };
    if found.devices.is_empty() {
        writeln!(output.out, "No dongle found")?;
        return Ok(1);
    }
    for (personality, mut device) in found.devices {
        let info = device.info();
        let serial = get_string(&mut device, info.serial_index);
        writeln!(
            output.out,
            "{}  {:04x}:{:04x}  serial {}",
            personality_name(personality),
            info.vendor_id,
            info.product_id,
            python_text(serial.as_deref())
        )?;
        if personality != Some(Personality::Bootloader) {
            writeln!(output.out, "    {}", read_identity(&mut device))?;
        }
        device.close();
    }
    Ok(0)
}

fn command_status<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    json: bool,
    output: &mut Output,
) -> io::Result<u8> {
    let Some(found) = find_selected(usb, args, output)? else {
        return Ok(1);
    };
    let active = args.active.as_deref().and_then(Personality::from_name);
    let states: Vec<_> = found
        .devices
        .into_iter()
        .map(|(personality, mut device)| read_status(personality.or(active), &mut device, true))
        .collect();
    if json {
        writeln!(output.out, "{}", status_json(&states))?;
    } else if !states.is_empty() {
        let views: Vec<String> = states
            .iter()
            .map(|status| status_text(status).join("\n"))
            .collect();
        writeln!(output.out, "{}", views.join("\n\n"))?;
    }
    if states.is_empty() {
        writeln!(output.err, "No dongle found")?;
        return Ok(1);
    }
    Ok(if states.iter().any(|status| status.error.is_some()) {
        1
    } else {
        0
    })
}

/// `mupp setup`, with the udev rule directories of the check (None: a system without udev). sudo_commands: a failed
/// installation shows the commands for sudo and keeps the files that they use.
fn command_setup<U: Usb>(
    usb: &U,
    host: &dyn InstallHost,
    rules_dirs: Option<&[&Path]>,
    check: bool,
    sudo_commands: bool,
    output: &mut Output,
) -> io::Result<u8> {
    if check {
        let result = setup::check(usb, rules_dirs);
        writeln!(output.out, "Probes found: {}", result.count)?;
        for problem in &result.problems {
            writeln!(output.out, "{problem}")?;
        }
        for note in &result.notes {
            writeln!(output.out, "Note: {note}")?;
        }
        if !result.problems.is_empty() {
            return Ok(1);
        }
        writeln!(output.out, "No problems found")?;
        return Ok(0);
    }
    if !setup::is_linux() {
        writeln!(
            output.out,
            "On this system, mupp setup has nothing to install. Run mupp setup --check to find problems"
        )?;
        return Ok(0);
    }
    let (directory, sources) = match setup::stage_rules() {
        Ok(staged) => staged,
        Err(error) => {
            writeln!(output.err, "Cannot write the udev rules: {error}")?;
            return Ok(1);
        }
    };
    if setup::install_rules(host, &sources, setup::RULES_DIR, output.err)? {
        let _ = std::fs::remove_dir_all(&directory);
        writeln!(
            output.out,
            "The udev rules are installed in {}. Plug in the probe again",
            setup::RULES_DIR
        )?;
        return Ok(0);
    }
    if !sudo_commands {
        let _ = std::fs::remove_dir_all(&directory);
        return Ok(1);
    }
    // The directory stays: the commands for sudo use its files
    writeln!(
        output.err,
        "Run these commands to install the udev rules, then plug in the probe again:"
    )?;
    for command in setup::install_commands(&sources, setup::RULES_DIR) {
        writeln!(output.err, "    sudo {command}")?;
    }
    Ok(1)
}

/// The one selected dongle with the CMSIS-DAP personality, or None after a message.
fn find_cmsis_dap<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    output: &mut Output,
) -> io::Result<Option<U::Device>> {
    let Some(found) = find_selected(usb, args, output)? else {
        return Ok(None);
    };
    let any_unknown = found.devices.iter().any(|(p, _)| p.is_none());
    let mut devices: Vec<U::Device> = found
        .devices
        .into_iter()
        .filter(|(p, _)| {
            *p == Some(Personality::CmsisDap)
                || (p.is_none() && args.active.as_deref() == Some("cmsis-dap"))
        })
        .map(|(_, device)| device)
        .collect();
    if devices.is_empty() {
        if args.active.is_none() && any_unknown {
            writeln!(
                output.err,
                "The personality of this ID is unknown: select it with --active"
            )?;
        } else {
            writeln!(output.err, "No dongle with the CMSIS-DAP personality found")?;
        }
        return Ok(None);
    }
    if devices.len() > 1 {
        writeln!(output.err, "More than one dongle: select one with --serial")?;
        return Ok(None);
    }
    Ok(devices.pop())
}

/// Sends a CMSIS-DAP vendor command to the selected dongle.
///
/// Returns the response after check accepts it, or None after a message.
fn run_dap_command<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    request: &[u8],
    check: fn(&[u8]) -> Result<(), ProbeError>,
    output: &mut Output,
) -> io::Result<Option<Vec<u8>>> {
    run_dap_command_timeout(usb, args, request, check, TIMEOUT_MS, output)
}

/// [`run_dap_command`] with the timeout of the read, for a command that takes longer than [`TIMEOUT_MS`].
fn run_dap_command_timeout<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    request: &[u8],
    check: fn(&[u8]) -> Result<(), ProbeError>,
    read_timeout_ms: u32,
    output: &mut Output,
) -> io::Result<Option<Vec<u8>>> {
    let Some(mut device) = find_cmsis_dap(usb, args, output)? else {
        return Ok(None);
    };
    let result = with_claimed_interface(&mut device, None, |device| {
        device.write(OUT_ENDPOINT, request, TIMEOUT_MS)?;
        let reply = device
            .read(IN_ENDPOINT, 64, read_timeout_ms)
            .map_err(|error| {
                ProbeError(format!(
                    "No response ({error}): the command can have run, so the state is not known"
                ))
            })?;
        check(&reply)?;
        Ok::<_, Error>(reply)
    });
    device.close();
    match result {
        Ok(reply) => Ok(Some(reply)),
        Err(Error::Probe(error)) => {
            writeln!(output.err, "{error}")?;
            Ok(None)
        }
        Err(Error::Usb(error)) => {
            report_send_error(error, output)?;
            Ok(None)
        }
    }
}

/// The one selected dongle for switch and reset, or None after a message.
fn find_one<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    output: &mut Output,
) -> io::Result<Option<(Option<Personality>, U::Device)>> {
    let Some(found) = find_selected(usb, args, output)? else {
        return Ok(None);
    };
    let mut devices = found.devices;
    if devices.is_empty() {
        writeln!(output.err, "No dongle found")?;
        return Ok(None);
    }
    if devices.len() > 1 {
        writeln!(output.err, "More than one dongle: select one with --serial")?;
        return Ok(None);
    }
    Ok(devices.pop())
}

fn command_switch<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    target: Personality,
    output: &mut Output,
) -> io::Result<u8> {
    let Some((personality, mut device)) = find_one(usb, args, output)? else {
        return Ok(1);
    };
    let active = personality.or(args.active.as_deref().and_then(Personality::from_name));
    let active_name = personality_name(active);
    if active == Some(target) {
        writeln!(
            output.out,
            "The dongle has the {active_name} personality already"
        )?;
        return Ok(0);
    }
    if active == Some(Personality::Bootloader) {
        writeln!(
            output.err,
            "The dongle runs the bootloader: reset it to start the firmware"
        )?;
        return Ok(1);
    }
    let info = device.info();
    let serial = get_string(&mut device, info.serial_index);
    let sent = send_switch(&mut device, active, target, output);
    device.close();
    if !sent? {
        return Ok(1);
    }
    writeln!(output.out, "Switching from {active_name} to {target} ...")?;
    if !wait_for(usb, target, serial.as_deref(), output.enumeration_timeout) {
        writeln!(output.err, "The dongle did not enumerate as {target}")?;
        let selection = Selection {
            serial: serial.as_deref(),
            ..Selection::default()
        };
        if let Ok(found) = find_devices(usb, &selection) {
            report_unreadable(&found.unreadable, output)?;
        }
        if target == Personality::Bootloader {
            // The tool reads the product string and the serial number, which needs access to the device
            writeln!(
                output.err,
                "If the bootloader runs, check the access to 0483:5740 or 1209:0001: on Linux, run 'mupp setup' (udev rules 70-openmupp-bootloader.rules)"
            )?;
        }
        return Ok(1);
    }
    if target == Personality::Bootloader {
        writeln!(output.out, "The dongle runs the bootloader")?;
    } else {
        writeln!(output.out, "The dongle has the {target} personality")?;
    }
    Ok(0)
}

/// Sends the switch request on EP0, and the in-protocol command after a stall. False after a message.
fn send_switch<D: UsbDevice>(
    device: &mut D,
    active: Option<Personality>,
    target: Personality,
    output: &mut Output,
) -> io::Result<bool> {
    match send_ep0_request(device, u16::from(target.code())) {
        Ok(Ep0Result::Accepted) => return Ok(true),
        Ok(Ep0Result::InProgress(error)) => {
            // The request can have gone out, so the switch can be in progress: wait for the target device
            writeln!(
                output.err,
                "No status stage ({error}), waiting for the device"
            )?;
            return Ok(true);
        }
        Ok(Ep0Result::Stalled) => {}
        Err(error) => {
            report_send_error(error, output)?;
            return Ok(false);
        }
    }
    let active = match active {
        Some(Personality::WchLink | Personality::Swim) => {
            writeln!(
                output.err,
                "The firmware refused the switch: {}",
                probe::refusal(target)
            )?;
            return Ok(false);
        }
        None => {
            writeln!(
                output.err,
                "The request stalled and the personality of this ID is unknown: select it with --active"
            )?;
            return Ok(false);
        }
        Some(active) => active,
    };
    // A stall: the firmware refused the switch, or it is from before the EP0 request. The in-protocol command tells
    // which one.
    match probe::send_command(device, active, target) {
        Ok(None) => Ok(true),
        Ok(Some(error)) => {
            // The command went out, so the switch can be in progress: wait for the target device
            writeln!(output.err, "No reply ({error}), waiting for the device")?;
            Ok(true)
        }
        Err(Error::Probe(error)) => {
            writeln!(output.err, "{error}")?;
            Ok(false)
        }
        Err(Error::Usb(error)) => {
            report_send_error(error, output)?;
            Ok(false)
        }
    }
}

fn command_reset<U: Usb>(usb: &U, args: &SelectionArgs, output: &mut Output) -> io::Result<u8> {
    let Some((personality, mut device)) = find_one(usb, args, output)? else {
        return Ok(1);
    };
    if personality == Some(Personality::Bootloader) {
        writeln!(
            output.err,
            "The dongle runs the bootloader, which has no reset request"
        )?;
        return Ok(1);
    }
    let info = device.info();
    let serial = get_string(&mut device, info.serial_index);
    let sent = send_ep0_request(&mut device, RESET_CODE);
    device.close();
    match sent {
        Ok(Ep0Result::Stalled) => {
            writeln!(
                output.err,
                "The firmware refused the reset: it is from before the reset code. Unplug the dongle to reset it"
            )?;
            return Ok(1);
        }
        Ok(Ep0Result::InProgress(error)) => {
            writeln!(
                output.err,
                "No status stage ({error}), waiting for the device"
            )?;
        }
        Ok(Ep0Result::Accepted) => {}
        Err(error) => {
            report_send_error(error, output)?;
            return Ok(1);
        }
    }
    writeln!(output.out, "Resetting the dongle ...")?;
    let location = (info.bus, info.address);
    let Some(personality) = wait_for_reset(
        usb,
        serial.as_deref(),
        args.id,
        location,
        output.enumeration_timeout,
    ) else {
        writeln!(
            output.err,
            "The dongle did not enumerate again. If the key of the dongle is down, release it: the reset waits for the release"
        )?;
        return Ok(1);
    };
    writeln!(
        output.out,
        "The dongle has the {} personality",
        personality_name(personality)
    )?;
    Ok(0)
}

fn command_bridge<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    mode: &str,
    store: bool,
    output: &mut Output,
) -> io::Result<u8> {
    let code = probe::table_code(probe::BRIDGE_MODES, mode).expect("clap checks the mode");
    if mode == "status" {
        let request = probe::bridge_request(code, false);
        let Some(reply) = run_dap_command(
            usb,
            args,
            &request,
            probe::check_bridge_status_reply,
            output,
        )?
        else {
            return Ok(1);
        };
        writeln!(
            output.out,
            "The RISC-V bridge is {}",
            probe::bridge_status_text(&reply)
        )?;
        return Ok(if reply.get(1) == Some(&0) { 0 } else { 1 });
    }
    let request = probe::bridge_request(code, store);
    if run_dap_command(usb, args, &request, probe::check_bridge_reply, output)?.is_none() {
        return Ok(1);
    }
    writeln!(
        output.out,
        "The RISC-V bridge is {mode}{}",
        if store { ", stored" } else { "" }
    )?;
    Ok(0)
}

fn command_jtag_mode<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    mode: &str,
    store: bool,
    output: &mut Output,
) -> io::Result<u8> {
    let code = probe::table_code(probe::JTAG_MODES, mode).expect("clap checks the mode");
    let request = probe::jtag_mode_request(code, store);
    let Some(reply) = run_dap_command(usb, args, &request, probe::check_jtag_mode_reply, output)?
    else {
        return Ok(1);
    };
    writeln!(
        output.out,
        "JTAG wire mode: {}{}",
        probe::jtag_mode_text(&reply),
        if store { ", stored" } else { "" }
    )?;
    Ok(0)
}

fn command_power<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    operation: &str,
    output: &mut Output,
) -> io::Result<u8> {
    let code = probe::table_code(probe::POWER_OPS, operation).expect("clap checks the operation");
    let request = probe::power_request(code);
    let Some(reply) = run_dap_command(usb, args, &request, probe::check_power_reply, output)?
    else {
        return Ok(1);
    };
    if operation != "status" {
        writeln!(output.out, "The target power is {operation}")?;
    }
    writeln!(
        output.out,
        "Target voltage: {}",
        probe::vtref_text(probe::power_millivolts(&reply))
    )?;
    Ok(0)
}

fn command_uart<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    mode: &str,
    output: &mut Output,
) -> io::Result<u8> {
    let code = probe::table_code(probe::UART_OPS, mode).expect("clap checks the mode");
    let request = [probe::DAP_VENDOR6, code];
    let Some(reply) = run_dap_command(usb, args, &request, probe::check_uart_reply, output)? else {
        return Ok(1);
    };
    let text = probe::uart_mode_text(reply[2]).expect("check_uart_reply checks the mode");
    writeln!(output.out, "UART mode: {text}")?;
    Ok(0)
}

fn command_adapter<U: Usb>(usb: &U, args: &SelectionArgs, output: &mut Output) -> io::Result<u8> {
    let info = [probe::DAP_INFO, probe::DAP_INFO_FIRMWARE_VERSION];
    let Some(version) = run_dap_command(usb, args, &info, probe::check_info_reply, output)? else {
        return Ok(1);
    };
    let Some(ids) = run_dap_command(
        usb,
        args,
        &[probe::DAP_VENDOR4],
        probe::check_id_reply,
        output,
    )?
    else {
        return Ok(1);
    };
    let power_request = [probe::DAP_VENDOR2, probe::POWER_STATUS];
    let Some(power) = run_dap_command(
        usb,
        args,
        &power_request,
        probe::check_power_status_reply,
        output,
    )?
    else {
        return Ok(1);
    };
    let bridge_request = probe::bridge_request(
        probe::table_code(probe::BRIDGE_MODES, "status").expect("the table has status"),
        false,
    );
    let Some(bridge) = run_dap_command(
        usb,
        args,
        &bridge_request,
        probe::check_bridge_status_reply,
        output,
    )?
    else {
        return Ok(1);
    };
    let text = probe::info_text(&version);
    writeln!(
        output.out,
        "Firmware: {}",
        if text.is_empty() { "unknown" } else { &text }
    )?;
    for line in probe::id_report_lines(&ids)
        .into_iter()
        .chain(probe::power_report_lines(&power))
    {
        writeln!(output.out, "{line}")?;
    }
    writeln!(
        output.out,
        "Bridge:   {}",
        probe::bridge_status_text(&bridge)
    )?;
    Ok(0)
}

fn command_vpp<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    operation: &str,
    millivolts: Option<u16>,
    output: &mut Output,
) -> io::Result<u8> {
    let code = probe::table_code(probe::VPP_OPS, operation).expect("clap checks the operation");
    let request = probe::vpp_request(code, millivolts);
    let Some(reply) = run_dap_command_timeout(
        usb,
        args,
        &request,
        probe::check_vpp_reply,
        probe::VPP_TIMEOUT_MS,
        output,
    )?
    else {
        return Ok(1);
    };
    let (level, sense, sense2) = probe::vpp_fields(&reply);
    if level != 0 {
        writeln!(output.out, "VPP: on at {level} mV")?;
    } else {
        writeln!(output.out, "VPP: off")?;
    }
    writeln!(output.out, "VPP_SENSE:  {sense} mV (boost output)")?;
    writeln!(output.out, "VPP_SENSE2: {sense2} mV (J4 pin 19)")?;
    Ok(0)
}

fn command_vpp_setting<U: Usb>(
    usb: &U,
    args: &SelectionArgs,
    operation: &str,
    output: &mut Output,
) -> io::Result<u8> {
    let code =
        probe::table_code(probe::VPP_SETTING_OPS, operation).expect("clap checks the operation");
    let request = [probe::DAP_VENDOR3, code];
    let Some(reply) = run_dap_command(usb, args, &request, probe::check_vpp_setting_reply, output)?
    else {
        return Ok(1);
    };
    writeln!(
        output.out,
        "VPP without an adapter: {}",
        if reply[2] != 0 { "on" } else { "off" }
    )?;
    Ok(0)
}

/// The rig command: 0 for PASS, 1 for FAIL and 2 for an error.
fn command_rig<H: RigHost>(
    host: &mut H,
    image: Option<&str>,
    timing: rig::Timing,
    output: &mut Output,
) -> io::Result<u8> {
    let mut failure = None;
    let outcome = rig::run(host, image, timing, &mut |line| {
        if let Err(error) = writeln!(output.out, "{line}") {
            failure.get_or_insert(error);
        }
    });
    if let Some(error) = failure {
        return Err(error);
    }
    match outcome {
        Ok(passed) => Ok(if passed { 0 } else { 1 }),
        Err(error) => {
            writeln!(output.err, "{error}")?;
            Ok(2)
        }
    }
}

/// The host services of "update": the release API, the cache directory (None: [`releases::cache_dir`]), the serial
/// ports, the sleep, whether stdout is a terminal (for the percentage), and a progress callback that gets the steps
/// of [`updater::Context::progress`] (for the GUI).
pub struct UpdateHost<'a, S> {
    pub releases: &'a dyn Fetch,
    pub cache: Option<PathBuf>,
    pub ports: S,
    pub sleep: &'a mut dyn FnMut(Duration),
    pub tty: bool,
    pub progress: Option<&'a mut dyn FnMut(Step, usize, usize)>,
}

/// A text as one word of a command line: shell quotes, or double quotes on Windows (cmd and PowerShell). Limit: in
/// double quotes, PowerShell expands `$name` and cmd expands `%NAME%`. Such paths are rare; quote for each shell if
/// they occur.
pub fn quote_word(text: &str) -> String {
    if !cfg!(windows) {
        return setup::shell_quote(text);
    }
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || r"\:./-_".contains(c))
    {
        text.to_owned()
    } else {
        format!("\"{text}\"")
    }
}

/// The text of an update step in the output.
pub fn step_text(step: Step) -> &'static str {
    match step {
        Step::Check => "Checking the image",
        Step::Bootloader => "Starting the bootloader",
        Step::Write => "Writing",
        Step::Restart => "Starting the firmware",
        Step::Version => "Reading the version",
    }
}

/// A release error as an update error, for one report of both.
fn release_error(error: releases::ReleaseError) -> UpdateError {
    UpdateError {
        message: error.0,
        in_bootloader: false,
        retry: false,
        board: None,
        serial: None,
    }
}

/// The path of the release image for the probe, None after --check.
fn release_image<U: Usb, S>(
    usb: &U,
    serial: Option<&str>,
    args: &UpdateArgs,
    output: &mut Output,
    host: &UpdateHost<S>,
) -> io::Result<Result<Option<PathBuf>, UpdateError>> {
    let identity = match updater::read_probe(usb, serial) {
        Ok(identity) => identity,
        Err(error) => return Ok(Err(error)),
    };
    let version = args.version.as_deref();
    let selected = releases::release(host.releases, version).and_then(|found| {
        let manifest = releases::manifest(host.releases, &found)?;
        let entry = releases::select(
            &manifest,
            &identity.board,
            &identity.image,
            &identity.personalities,
        )?
        .clone();
        Ok((found, manifest, entry))
    });
    let (found, manifest, entry) = match selected {
        Ok(selected) => selected,
        Err(error) => return Ok(Err(release_error(error))),
    };
    let file = entry["file"].as_str().unwrap_or("");
    if args.check {
        let latest = manifest["version"].as_str().unwrap_or("");
        writeln!(
            output.out,
            "Installed: {} ({})",
            identity.version,
            identity_text(&identity)
        )?;
        let label = if version.is_some() {
            "Release"
        } else {
            "Latest"
        };
        writeln!(output.out, "{label}: {latest} ({file})")?;
        if identity.version != latest {
            let option = version.map_or(String::new(), |v| format!(" --version {v}"));
            writeln!(
                output.out,
                "Run 'mupp update latest{option}' to install it."
            )?;
        }
        return Ok(Ok(None));
    }
    writeln!(output.out, "Downloading {file} ...")?;
    Ok(
        releases::download(host.releases, &found, &entry, host.cache.as_deref())
            .map(Some)
            .map_err(release_error),
    )
}

/// The hint after a failed update, or None.
fn recovery_hint(
    error: &UpdateError,
    args: &UpdateArgs,
    serial: Option<&str>,
    path: &Path,
) -> Option<String> {
    let board = error.board.as_deref().unwrap_or("");
    if error.retry && args.file.is_none() {
        // The bootloader cannot tell the personalities: write the downloaded image. The serial number keeps the
        // command on this probe when other probes are connected.
        let serial = serial.or(error.serial.as_deref());
        let serial = serial.map_or(String::new(), |s| format!(" --serial {}", quote_word(s)));
        Some(format!(
            "The probe stays in the bootloader. Run: mupp update --file {} --board {board}{serial}",
            quote_word(&path.display().to_string())
        ))
    } else if error.retry {
        // The STM32F1 bootloader cannot tell the board
        let option = if args.board.is_none() && updater::needs_board(board) {
            format!(" with --board {board}")
        } else {
            String::new()
        };
        Some(format!(
            "The probe stays in the bootloader. Run the same command again{option}"
        ))
    } else if error.in_bootloader {
        Some("The probe runs the bootloader.".to_owned())
    } else {
        None
    }
}

fn command_update<U: Usb, S: SerialPorts>(
    usb: &U,
    serial: Option<&str>,
    args: &UpdateArgs,
    output: &mut Output,
    host: UpdateHost<S>,
) -> io::Result<u8> {
    let path = match &args.file {
        Some(path) => path.clone(),
        None => match release_image(usb, serial, args, output, &host)? {
            Ok(Some(path)) => path,
            Ok(None) => return Ok(0),
            Err(error) => {
                let what = if args.check {
                    "check the release"
                } else {
                    "get the release image"
                };
                writeln!(output.err, "Cannot {what}: {error}")?;
                if error.in_bootloader {
                    writeln!(output.err, "The probe runs the bootloader.")?;
                }
                return Ok(1);
            }
        },
    };
    let firmware = match image::load(&path) {
        Ok(firmware) => firmware,
        Err(error) => {
            writeln!(output.err, "Cannot read the image: {error}")?;
            return Ok(1);
        }
    };
    let tty = host.tty;
    let mut observer = host.progress;
    // True while the percentage line has no newline
    let mut open_line = false;
    let mut write_error = None;
    let out = &mut *output.out;
    let mut progress = |step: Step, done: usize, total: usize| {
        if let Some(observer) = &mut observer {
            observer(step, done, total);
        }
        let result = if step != Step::Write {
            writeln!(out, "{} ...", step_text(step))
        } else if done == 0 {
            writeln!(out, "Writing {total} bytes ...")
        } else if tty {
            open_line = done != total;
            let end = if open_line { "" } else { "\n" };
            write!(out, "\r{:3} %{end}", 100 * done / total).and_then(|()| out.flush())
        } else {
            Ok(())
        };
        if let Err(error) = result {
            write_error.get_or_insert(error);
        }
    };
    let mut context = updater::Context {
        progress: &mut progress,
        timeout: output.enumeration_timeout,
        sleep: &mut *host.sleep,
        ports: host.ports,
    };
    let result = updater::update(usb, &firmware, args.board.as_deref(), serial, &mut context);
    if let Some(error) = write_error {
        return Err(error);
    }
    match result {
        Ok(version) => {
            writeln!(output.out, "The probe runs firmware {version}")?;
            Ok(0)
        }
        Err(error) => {
            if open_line {
                writeln!(output.out)?;
            }
            writeln!(output.err, "The update failed: {error}")?;
            if let Some(hint) = recovery_hint(&error, args, serial, &path) {
                writeln!(output.err, "{hint}")?;
            }
            Ok(1)
        }
    }
}

/// Checks the options that clap cannot check. The text of the error, or None.
fn check_options(cli: &Cli) -> Option<&'static str> {
    let selection = &cli.selection;
    if selection.active.is_some()
        && selection
            .id
            .is_none_or(|(vid, pid)| personality_of(vid, pid).is_some())
    {
        return Some("--active needs --id with an ID that is unknown or shared");
    }
    match &cli.command {
        Command::Update(_) if selection.id.is_some() || selection.active.is_some() => {
            Some("update finds the probe by its standard IDs: use --serial, not --id or --active")
        }
        Command::Update(args)
            if usize::from(args.source.is_some())
                + usize::from(args.file.is_some())
                + usize::from(args.check)
                != 1 =>
        {
            Some("update needs one of latest, --file and --check")
        }
        Command::Update(args) if args.version.is_some() && args.file.is_some() => {
            Some("--version selects a release: use it with latest or --check, not with --file")
        }
        Command::Bridge { mode, store: true } if matches!(mode.as_str(), "stored" | "status") => {
            Some("--store needs off, on or auto")
        }
        Command::JtagMode { mode, store: true } if matches!(mode.as_str(), "stored" | "status") => {
            Some("--store needs 4-wire, cjtag or auto")
        }
        Command::Vpp {
            operation,
            millivolts,
        } if (operation == "on") != millivolts.is_some() => {
            Some("give the level in mV with on, and only with on")
        }
        Command::Vpp {
            millivolts: Some(level),
            ..
        } if u16::try_from(*level).is_err() => Some("the level is 0 to 65535 mV"),
        _ => None,
    }
}

/// Runs a parsed command line. Returns the exit code.
fn run<U: Usb, S: SerialPorts>(
    usb: &U,
    cli: &Cli,
    output: &mut Output,
    host: UpdateHost<S>,
) -> io::Result<u8> {
    match &cli.command {
        Command::Show => command_show(usb, &cli.selection, output),
        Command::Status { json } => command_status(usb, &cli.selection, *json, output),
        Command::Setup { check } => {
            let dirs: Vec<&Path> = setup::RULES_SEARCH_DIRS.iter().map(Path::new).collect();
            let rules_dirs = setup::is_linux().then_some(&dirs[..]);
            command_setup(usb, &SystemHost, rules_dirs, *check, true, output)
        }
        Command::Switch { personality } => {
            let target = Personality::from_name(personality).expect("clap checks the name");
            command_switch(usb, &cli.selection, target, output)
        }
        Command::Bridge { mode, store } => {
            command_bridge(usb, &cli.selection, mode, *store, output)
        }
        Command::JtagMode { mode, store } => {
            command_jtag_mode(usb, &cli.selection, mode, *store, output)
        }
        Command::Power { operation } => command_power(usb, &cli.selection, operation, output),
        Command::Uart { mode } => command_uart(usb, &cli.selection, mode, output),
        Command::Adapter => command_adapter(usb, &cli.selection, output),
        Command::Vpp {
            operation,
            millivolts,
        } => {
            // check_options checked the range
            let level = millivolts.map(|level| u16::try_from(level).expect("checked"));
            command_vpp(usb, &cli.selection, operation, level, output)
        }
        Command::VppSetting { operation } => {
            command_vpp_setting(usb, &cli.selection, operation, output)
        }
        // The rig uses serial ports, not libusb
        Command::Rig { image } => command_rig(
            &mut SystemRig,
            image.as_deref(),
            rig::Timing::default(),
            output,
        ),
        Command::Reset => command_reset(usb, &cli.selection, output),
        Command::Update(args) => {
            command_update(usb, cli.selection.serial.as_deref(), args, output, host)
        }
    }
}

/// One output stream of [`run_arguments`]: stdout and stderr go to the same buffer, in the order of the writes.
struct SharedOutput<'a>(&'a std::cell::RefCell<Vec<u8>>);

impl Write for SharedOutput<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Runs `mupp <arguments>` on usb and gives (exit code, output). The output has stdout and stderr together, without
/// the white space at the start and at the end. A bad command line gives exit code 2 and the message of the parser.
pub fn run_arguments<U: Usb>(usb: &U, arguments: &[&str]) -> (u8, String) {
    let github = GitHub::new();
    let mut sleep = std::thread::sleep;
    let host = UpdateHost {
        releases: &github,
        cache: None,
        ports: SystemPorts,
        sleep: &mut sleep,
        tty: false,
        progress: None,
    };
    run_arguments_with(usb, arguments, host, ENUMERATION_TIMEOUT)
}

/// [`run_arguments`] with the host services of "update" and the timeout of each wait for the probe.
pub fn run_arguments_with<U: Usb, S: SerialPorts>(
    usb: &U,
    arguments: &[&str],
    host: UpdateHost<S>,
    enumeration_timeout: Duration,
) -> (u8, String) {
    let cli = match Cli::try_parse_from(std::iter::once("mupp").chain(arguments.iter().copied())) {
        Ok(cli) => cli,
        Err(error) => return (2, error.to_string().trim_end().to_owned()),
    };
    if let Some(message) = check_options(&cli) {
        return (2, message.to_owned());
    }
    capture(enumeration_timeout, |output| run(usb, &cli, output, host))
}

/// `mupp setup` (check false) or `mupp setup --check` with the installation host and the udev rule directories of the
/// check (None: a system without udev). Gives (exit code, output) as [`run_arguments`]. For the tests of mupp-gui,
/// which cannot install the rules as root. A failed installation gives only the reason: mupp-gui names `mupp setup`,
/// which shows the commands for sudo.
pub fn run_setup<U: Usb>(
    usb: &U,
    host: &dyn InstallHost,
    rules_dirs: Option<&[&Path]>,
    check: bool,
) -> (u8, String) {
    capture(Duration::ZERO, |output| {
        command_setup(usb, host, rules_dirs, check, false, output)
    })
}

/// Runs the command with one buffer for stdout and stderr. Gives (exit code, output without the white space at the
/// start and at the end).
fn capture(
    enumeration_timeout: Duration,
    command: impl FnOnce(&mut Output) -> io::Result<u8>,
) -> (u8, String) {
    let buffer = std::cell::RefCell::new(Vec::new());
    let code = command(&mut Output {
        out: &mut SharedOutput(&buffer),
        err: &mut SharedOutput(&buffer),
        enumeration_timeout,
    })
    .expect("a write to a buffer does not fail");
    let text = String::from_utf8_lossy(&buffer.into_inner())
        .trim()
        .to_owned();
    (code, text)
}

/// The `mupp` program: parses the command line of the process and runs the command.
pub fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(message) = check_options(&cli) {
        Cli::command()
            .error(clap::error::ErrorKind::ArgumentConflict, message)
            .exit();
    }
    let tty = io::stdout().is_terminal();
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    let github = GitHub::new();
    let mut sleep = std::thread::sleep;
    let host = UpdateHost {
        releases: &github,
        cache: None,
        ports: SystemPorts,
        sleep: &mut sleep,
        tty,
        progress: None,
    };
    match run(
        &LibUsb::new(),
        &cli,
        &mut Output {
            out: &mut out,
            err: &mut err,
            enumeration_timeout: ENUMERATION_TIMEOUT,
        },
        host,
    ) {
        Ok(code) => ExitCode::from(code),
        // For example a closed pipe on stdout
        Err(error) => {
            let _ = writeln!(err, "Cannot write the output: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openmupp::releases::fake::FakeGitHub;
    use openmupp::update::an3155::fake::FakeBootloaderPort;
    use openmupp::usb::fake::{FakeDevice, FakeUsb};
    use std::collections::HashMap;

    /// Format 1: app-8k, active CMSIS-DAP, Versaloon and CMSIS-DAP in the image.
    const IDENTITY_REPLY: &[u8] = b"\x01\x01\x01\x03\x09stlinkv21\x07v0.13.0";
    /// Format 1: app-8k, active CMSIS-DAP, Versaloon, CMSIS-DAP and WCH-Link in the image.
    const DAP_IDENTITY_REPLY: &[u8] = b"\x01\x01\x01\x07\x0aopenmuppv1\x07v0.16.0";

    struct FakeHost {
        code: i32,
        runs: std::cell::RefCell<Vec<Vec<String>>>,
    }

    impl InstallHost for FakeHost {
        fn euid(&self) -> Option<u32> {
            Some(0)
        }
        fn has_pkexec(&self) -> bool {
            false
        }
        fn run(&self, argv: &[&str]) -> io::Result<Option<i32>> {
            let run = argv.iter().map(|part| (*part).to_owned()).collect();
            self.runs.borrow_mut().push(run);
            Ok(Some(self.code))
        }
    }

    fn setup_with(code: i32) -> (u8, String, String, Vec<Vec<String>>) {
        let host = FakeHost {
            code,
            runs: Default::default(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let result = command_setup(
            &FakeUsb::new(&[]),
            &host,
            None,
            false,
            true,
            &mut Output {
                out: &mut out,
                err: &mut err,
                enumeration_timeout: Duration::ZERO,
            },
        )
        .unwrap();
        (
            result,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
            host.runs.into_inner(),
        )
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn setup_installs_the_rules() {
        let (code, out, err, runs) = setup_with(0);
        assert_eq!(code, 0);
        assert_eq!(
            out,
            "The udev rules are installed in /etc/udev/rules.d. Plug in the probe again\n"
        );
        assert_eq!(err, "");
        assert_eq!(runs.len(), 1);
        // the staging directory is gone after success
        let script = runs[0].last().unwrap();
        let first = script.split_whitespace().nth(3).unwrap();
        assert!(!Path::new(first).exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_run_setup_gives_only_the_reason() {
        let host = FakeHost {
            code: 1,
            runs: Default::default(),
        };
        assert_eq!(
            run_setup(&FakeUsb::new(&[]), &host, None, false),
            (1, "The installation failed (exit code 1)".to_owned())
        );
        // No command uses the staging directory
        let runs = host.runs.borrow();
        let first = runs[0].last().unwrap().split_whitespace().nth(3).unwrap();
        assert!(!Path::new(first).parent().unwrap().exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_setup_prints_the_sudo_commands() {
        let (code, out, err, runs) = setup_with(1);
        assert_eq!(code, 1);
        assert_eq!(out, "");
        assert!(err.starts_with("The installation failed (exit code 1)\n"));
        assert!(err.contains(
            "Run these commands to install the udev rules, then plug in the probe again:\n"
        ));
        assert!(err.contains("    sudo install -m 644 "));
        assert!(err.contains("70-openmupp-wch-link.rules"));
        assert!(err.contains("    sudo udevadm control --reload\n"));
        // the staged files stay for the sudo commands
        let script = runs[0].last().unwrap();
        let first = script.split_whitespace().nth(3).unwrap();
        let directory = Path::new(first).parent().unwrap().to_owned();
        assert!(directory.join("70-openmupp-avr.rules").exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn setup_on_another_system_installs_nothing() {
        let (code, out, _, runs) = setup_with(0);
        assert_eq!(code, 0);
        assert!(out.starts_with("On this system, mupp setup has nothing to install"));
        assert!(runs.is_empty());
    }

    #[test]
    fn cli_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn version_flag_prints_version() {
        let err = Cli::command()
            .try_get_matches_from(["mupp", "--version"])
            .unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::DisplayVersion);
        assert!(err.to_string().contains(openmupp::VERSION));
    }

    #[test]
    fn usb_id_in_hex() {
        assert_eq!(parse_usb_id("1209:0001"), Ok((0x1209, 1)));
        assert_eq!(parse_usb_id("1A86:8010"), Ok((0x1A86, 0x8010)));
    }

    #[test]
    fn bad_usb_id() {
        for text in ["1209", "1209:", "xyz:1", "1:2:3", "10000:1", ""] {
            assert!(parse_usb_id(text).is_err(), "{text}");
        }
        assert_eq!(
            parse_usb_id("10000:1"),
            Err("'10000:1' is out of range".into())
        );
    }

    fn parse(argv: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from([&["mupp"], argv].concat())
    }

    #[test]
    fn active_needs_an_unknown_id() {
        for argv in [
            &["--active", "wch-link", "show"][..],
            &["--id", "0483:a038", "--active", "wch-link", "show"],
        ] {
            assert!(check_options(&parse(argv).unwrap()).is_some(), "{argv:?}");
        }
        let cli = parse(&["--id", "1209:0001", "--active", "wch-link", "show"]).unwrap();
        assert_eq!(check_options(&cli), None);
    }

    #[test]
    fn active_is_not_the_bootloader() {
        assert!(parse(&["--id", "1234:5678", "--active", "bootloader", "show"]).is_err());
    }

    #[test]
    fn options_after_the_command() {
        let cli = parse(&["status", "--serial", "A", "--id", "1234:5678", "--json"]).unwrap();
        assert_eq!(
            (cli.selection.serial.as_deref(), cli.selection.id),
            (Some("A"), Some((0x1234, 0x5678)))
        );
        assert!(matches!(cli.command, Command::Status { json: true }));
    }

    #[test]
    fn command_is_needed() {
        assert!(parse(&[]).is_err());
    }

    /// Runs mupp with the fake devices: (exit code, stdout, stderr).
    fn mupp(devices: &[FakeDevice], argv: &[&str]) -> (u8, String, String) {
        mupp_with(&FakeUsb::new(devices), argv)
    }

    fn mupp_with(usb: &FakeUsb, argv: &[&str]) -> (u8, String, String) {
        mupp_wait(usb, argv, Duration::from_secs(2))
    }

    fn mupp_wait(
        usb: &FakeUsb,
        argv: &[&str],
        enumeration_timeout: Duration,
    ) -> (u8, String, String) {
        let unused = std::env::temp_dir().join("openmupp-mupp-test-no-cache");
        mupp_run(
            usb,
            argv,
            enumeration_timeout,
            &FakeGitHub::standard(),
            &unused,
            NoPorts,
        )
    }

    /// Runs mupp with the fake USB host, the fake release API, the cache directory and the fake serial ports.
    fn mupp_run<U: Usb, S: SerialPorts>(
        usb: &U,
        argv: &[&str],
        enumeration_timeout: Duration,
        github: &dyn Fetch,
        cache: &Path,
        ports: S,
    ) -> (u8, String, String) {
        let cli = parse(argv).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut sleep = |_| {};
        let host = UpdateHost {
            releases: github,
            cache: Some(cache.to_path_buf()),
            ports,
            sleep: &mut sleep,
            tty: false,
            progress: None,
        };
        let code = run(
            usb,
            &cli,
            &mut Output {
                out: &mut out,
                err: &mut err,
                enumeration_timeout,
            },
            host,
        )
        .unwrap();
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    /// No serial ports.
    struct NoPorts;

    impl SerialPorts for NoPorts {
        type Port = FakeBootloaderPort;

        fn ports(&mut self) -> Vec<openmupp::update::an3155::PortInfo> {
            Vec::new()
        }

        fn open(&mut self, _device: &str) -> io::Result<FakeBootloaderPort> {
            Err(io::ErrorKind::NotFound.into())
        }
    }

    #[test]
    fn show_reports_an_unreadable_device() {
        let denied = FakeDevice::new(0x1209, 0x0001).product_error(UsbError::Access);
        let (code, out, err) = mupp(&[denied], &["show"]);
        assert_eq!(code, 1);
        assert_eq!(out, "No dongle found\n");
        assert_eq!(
            err,
            "1209:0001 on bus 1 address 7: cannot read its strings, so it is not checked. Without access on Linux, \
             run 'mupp setup' (udev rules 70-openmupp-*.rules)\n"
        );
    }

    #[test]
    fn show_reports_next_to_a_found_dongle() {
        let denied = FakeDevice::new(0x1209, 0x0001)
            .product_error(UsbError::Access)
            .location(2, 9);
        let (code, out, err) = mupp(&[FakeDevice::new(0x0483, 0xA038), denied], &["show"]);
        assert_eq!(code, 0);
        assert!(
            out.starts_with("versaloon  0483:a038  serial SN1\n"),
            "{out}"
        );
        assert!(err.contains("1209:0001 on bus 2 address 9"), "{err}");
    }

    #[test]
    fn show_of_an_unknown_id() {
        let (code, out, _) = mupp(
            &[FakeDevice::new(0x1234, 0x5678)],
            &["--id", "1234:5678", "show"],
        );
        assert_eq!(code, 0);
        assert_eq!(
            out,
            "unknown  1234:5678  serial SN1\n    no identity (unexpected identity reply )\n"
        );
    }

    #[test]
    fn show_of_the_identity() {
        let device = FakeDevice::new(0x0483, 0xA038).control_reply(IDENTITY_REPLY);
        let (code, out, _) = mupp(&[device], &["show"]);
        assert_eq!(code, 0);
        assert_eq!(
            out,
            "versaloon  0483:a038  serial SN1\n    board stlinkv21, image app-8k, personalities versaloon+cmsis-dap, \
             version v0.13.0\n"
        );
    }

    #[test]
    fn show_of_old_firmware() {
        let device = FakeDevice::new(0x0483, 0xA038)
            .control_error(UsbError::Pipe)
            .serial_error(UsbError::Access);
        let (code, out, _) = mupp(&[device], &["show"]);
        assert_eq!(code, 0);
        assert_eq!(
            out,
            "versaloon  0483:a038  serial None\n    no identity (firmware from before the identity request)\n"
        );
    }

    #[test]
    fn show_sends_no_identity_request_to_the_bootloader() {
        let device = FakeDevice::new(0x0483, 0xDF11);
        let (code, out, _) = mupp(std::slice::from_ref(&device), &["show"]);
        assert_eq!(
            (code, out.as_str()),
            (0, "bootloader  0483:df11  serial SN1\n")
        );
        assert_eq!(device.writes(), Vec::<Vec<u8>>::new());
        assert!(
            device
                .calls()
                .iter()
                .all(|call| !matches!(call, openmupp::usb::fake::Call::ControlIn { .. }))
        );
    }

    #[test]
    fn show_with_a_serial() {
        let devices = [
            FakeDevice::new(0x0483, 0xA038).serial("A"),
            FakeDevice::new(0x0483, 0xA038).serial("B"),
        ];
        let (_, out, _) = mupp(&devices, &["show", "--serial", "B"]);
        assert!(out.starts_with("versaloon  0483:a038  serial B\n"), "{out}");
        assert_eq!(out.lines().count(), 2);
    }

    #[test]
    fn host_error() {
        let usb = FakeUsb::new(&[]).devices_error(UsbError::NoMem);
        assert_eq!(
            mupp_with(&usb, &["show"]),
            (
                1,
                String::new(),
                "Cannot list the USB devices: Insufficient memory\n".into()
            )
        );
        assert_eq!(mupp_with(&usb, &["status"]).0, 1);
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

    fn cmsis_dap() -> FakeDevice {
        FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .replies(dap_replies())
    }

    #[test]
    fn status_of_cmsis_dap_as_json() {
        let (code, out, _) = mupp(
            &[cmsis_dap().control_reply(DAP_IDENTITY_REPLY)],
            &["status", "--json"],
        );
        assert_eq!(code, 0);
        assert_eq!(
            out,
            r#"[
  {
    "personality": "cmsis-dap",
    "usb_id": "1209:0001",
    "serial": "SN1",
    "board": "openmuppv1",
    "image": "app-8k",
    "personalities": [
      "versaloon",
      "cmsis-dap",
      "wch-link"
    ],
    "version": "v0.16.0",
    "adapter": "slot 6, Arm adapter",
    "supply": "3.3V",
    "supply_fault": false,
    "vtref_mv": 3300,
    "bridge": "auto",
    "bridge_stored": "auto",
    "uart": "single",
    "jtag_mode": "auto",
    "jtag_wire": "cJTAG",
    "error": null
  }
]
"#
        );
    }

    #[test]
    fn status_of_cmsis_dap_as_text() {
        let (code, out, _) = mupp(
            &[cmsis_dap().control_reply(DAP_IDENTITY_REPLY)],
            &["status"],
        );
        assert_eq!(code, 0);
        assert_eq!(
            out,
            "Personality:   cmsis-dap
USB ID:        1209:0001
Serial:        SN1
Board:         openmuppv1
Image:         app-8k
Personalities: versaloon+cmsis-dap+wch-link
Version:       v0.16.0
Adapter:       slot 6, Arm adapter
Supply:        3.3V
VTREF:         3300 mV
RISC-V bridge: auto, stored auto
UART:          single
JTAG wire:     auto (cJTAG at the last port start)
"
        );
    }

    #[test]
    fn status_of_versaloon() {
        let device = FakeDevice::new(0x0483, 0xA038).control_reply(IDENTITY_REPLY);
        let (code, out, _) = mupp(std::slice::from_ref(&device), &["status"]);
        assert_eq!(code, 0);
        assert!(out.contains("Board:         stlinkv21\n"));
        assert!(out.contains("Adapter:       -\n"));
        assert!(out.contains("UART:          -\n"));
        assert_eq!(device.writes(), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn status_of_wch_link() {
        let device = FakeDevice::new(0x1A86, 0x8010)
            .product("WCH-Link")
            .control_reply(b"\x01\x00\x02\x04\x01x\x06v0.1.0");
        let (_, out, _) = mupp(std::slice::from_ref(&device), &["status", "--json"]);
        assert!(out.contains("\"personality\": \"wch-link\""));
        assert!(out.contains("\"image\": \"standalone\""));
        assert!(out.contains("\"version\": \"v0.1.0\""));
        assert!(out.contains("\"bridge\": null"));
        assert_eq!(device.writes(), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn status_of_an_unknown_id_takes_the_personality_of_the_identity() {
        let device = cmsis_dap().control_reply(DAP_IDENTITY_REPLY);
        let (_, out, _) = mupp(&[device], &["status", "--id", "1209:0001"]);
        assert!(out.starts_with("Personality:   cmsis-dap\n"));
        assert!(out.contains("UART:          single\n"));
    }

    #[test]
    fn active_names_an_unknown_id() {
        let device = cmsis_dap().control_error(UsbError::Pipe);
        let (_, out, _) = mupp(
            &[device],
            &["--id", "1209:0001", "--active", "cmsis-dap", "status"],
        );
        assert!(out.starts_with("Personality:   cmsis-dap\n"));
        assert!(out.contains("Adapter:       slot 6, Arm adapter\n"));
    }

    #[test]
    fn status_without_a_response_is_an_error() {
        let device = FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .control_reply(DAP_IDENTITY_REPLY);
        let (code, out, _) = mupp(&[device], &["status"]);
        assert_eq!(code, 1);
        assert!(out.contains("Board:         openmuppv1\n"));
        assert!(out.ends_with("Error:         Operation timed out\n"));
    }

    #[test]
    fn status_of_two_dongles() {
        let devices = [
            FakeDevice::new(0x0483, 0xA038).control_reply(IDENTITY_REPLY),
            cmsis_dap().control_reply(DAP_IDENTITY_REPLY),
        ];
        let (_, out, _) = mupp(&devices, &["status"]);
        let views: Vec<&str> = out.split("\n\n").collect();
        assert_eq!(views.len(), 2);
        assert!(views[0].starts_with("Personality:   versaloon\n"));
        assert!(views[1].starts_with("Personality:   cmsis-dap\n"));
    }

    #[test]
    fn status_of_the_bootloader() {
        let device = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP Bootloader");
        let (code, out, _) = mupp(&[device], &["status"]);
        assert_eq!(code, 0);
        assert!(out.starts_with("Personality:   bootloader\nUSB ID:        1209:0001\nSerial:        SN1\nBoard:         -\n"));
    }

    #[test]
    fn setup_check_without_problems() {
        let device = FakeDevice::new(0x0483, 0xA038).control_reply(IDENTITY_REPLY);
        let bootloader = FakeDevice::new(0x0483, 0xDF11);
        let (code, out, _) = mupp(&[device, bootloader], &["setup", "--check"]);
        // On Linux, the test host can lack the rules
        if openmupp::setup::is_linux() {
            assert!(out.starts_with("Probes found: 2\n"), "{out}");
        } else {
            assert_eq!(
                (code, out.as_str()),
                (0, "Probes found: 2\nNo problems found\n")
            );
        }
    }

    #[test]
    fn run_setup_checks_the_given_rule_directories() {
        let usb = FakeUsb::new(&[]);
        let host = FakeHost {
            code: 0,
            runs: Default::default(),
        };
        assert_eq!(
            run_setup(&usb, &host, None, true),
            (0, "Probes found: 0\nNo problems found".to_owned())
        );
        let empty = std::env::temp_dir().join(format!("mupp-run-setup-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let (code, text) = run_setup(&usb, &host, Some(&[&empty]), true);
        std::fs::remove_dir(&empty).unwrap();
        assert_eq!(code, 1);
        assert!(
            text.contains("No udev rules 70-openmupp-avr.rules: run 'mupp setup'"),
            "{text}"
        );
        assert!(host.runs.borrow().is_empty());
    }

    #[test]
    fn setup_check_reports_old_firmware() {
        let device = FakeDevice::new(0x0483, 0xA038).control_error(UsbError::Pipe);
        let (code, out, _) = mupp(&[device], &["setup", "--check"]);
        assert_eq!(code, 1);
        assert!(out.contains(
            "versaloon 0483:a038: the firmware is from before the identity request: update the firmware\n"
        ));
        assert!(!out.contains("No problems found"));
    }

    #[test]
    fn setup_check_flag_is_optional() {
        assert!(matches!(
            parse(&["setup"]).unwrap().command,
            Command::Setup { check: false }
        ));
    }

    #[test]
    fn status_without_a_dongle() {
        assert_eq!(
            mupp(&[], &["status", "--json"]),
            (1, "[]\n".into(), "No dongle found\n".into())
        );
        assert_eq!(
            mupp(&[], &["status"]),
            (1, String::new(), "No dongle found\n".into())
        );
    }

    fn dap(reply: &[u8]) -> FakeDevice {
        FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .reply(reply)
    }

    fn control_out_calls(device: &FakeDevice) -> Vec<(u8, u8, u16)> {
        device
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                openmupp::usb::fake::Call::ControlOut {
                    request_type,
                    request,
                    value,
                    ..
                } => Some((request_type, request, value)),
                _ => None,
            })
            .collect()
    }

    /// A control handler that enumerates the dongle as `target` after the request.
    fn reenumerate(usb: &FakeUsb, device: FakeDevice, target: FakeDevice) -> FakeDevice {
        let handle = usb.handle();
        device.on_control(move |_| {
            handle.set_devices(std::slice::from_ref(&target));
            Ok(Vec::new())
        })
    }

    fn switch(device: FakeDevice, target: &str, timeout: Duration) -> (u8, String, String) {
        mupp_wait(&FakeUsb::new(&[device]), &["switch", target], timeout)
    }

    const NO_WAIT: Duration = Duration::ZERO;

    #[test]
    fn switch_sends_the_ep0_request_and_waits() {
        for (target, code) in [("wch-link", 2), ("swim", 3), ("versaloon", 0)] {
            let device = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP");
            let new = match target {
                "wch-link" => FakeDevice::new(0x1209, 0x0001).product("OpenMUPP WCH-Link"),
                "swim" => FakeDevice::new(0x1209, 0x0002).product("OpenMUPP ST-Link SWIM"),
                _ => FakeDevice::new(0x0483, 0xA038),
            };
            let usb = FakeUsb::new(&[]);
            let device = reenumerate(&usb, device, new);
            usb.handle().set_devices(std::slice::from_ref(&device));
            let (status, out, _) = mupp_with(&usb, &["switch", target]);
            assert_eq!(status, 0, "{target}");
            assert_eq!(
                out,
                format!(
                    "Switching from cmsis-dap to {target} ...\nThe dongle has the {target} personality\n"
                )
            );
            assert_eq!(control_out_calls(&device), [(0x40, 0x0E, code)]);
            assert_eq!(device.writes(), Vec::<Vec<u8>>::new());
        }
    }

    #[test]
    fn switch_to_the_bootloader() {
        let usb = FakeUsb::new(&[]);
        let device = reenumerate(
            &usb,
            FakeDevice::new(0x0483, 0xA038),
            FakeDevice::new(0x0483, 0xDF11).serial("ROM"),
        );
        usb.handle().set_devices(std::slice::from_ref(&device));
        let (status, out, _) = mupp_with(&usb, &["switch", "bootloader"]);
        assert_eq!(status, 0);
        assert!(out.ends_with("The dongle runs the bootloader\n"), "{out}");
        assert_eq!(control_out_calls(&device), [(0x40, 0x0E, 0xB0)]);
    }

    #[test]
    fn switch_to_the_active_personality() {
        let device = FakeDevice::new(0x0483, 0xA038);
        let (status, out, _) = switch(device.clone(), "versaloon", NO_WAIT);
        assert_eq!(
            (status, out.as_str()),
            (0, "The dongle has the versaloon personality already\n")
        );
        assert_eq!(control_out_calls(&device), []);
    }

    #[test]
    fn no_switch_from_the_bootloader() {
        let device = FakeDevice::new(0x0483, 0x5740).product("Bootloader");
        let (status, _, err) = switch(device.clone(), "versaloon", NO_WAIT);
        assert_eq!(status, 1);
        assert!(err.contains("runs the bootloader"), "{err}");
        assert_eq!(control_out_calls(&device), []);
        assert_eq!(switch(device, "bootloader", NO_WAIT).0, 0);
    }

    #[test]
    fn switch_without_a_status_stage_waits() {
        for error in [UsbError::NoDevice, UsbError::Timeout, UsbError::Io] {
            let device = FakeDevice::new(0x0483, 0xA038).control_error(error);
            let (status, _, err) = switch(device, "cmsis-dap", NO_WAIT);
            // The target does not show up in this fake
            assert_eq!(status, 1);
            assert!(
                err.starts_with(&format!(
                    "No status stage ({error}), waiting for the device\n"
                )),
                "{err}"
            );
            assert!(err.contains("did not enumerate as cmsis-dap"), "{err}");
        }
    }

    #[test]
    fn switch_fails_on_other_ep0_errors() {
        for error in [
            UsbError::Access,
            UsbError::NotFound,
            UsbError::Busy,
            UsbError::NotSupported,
        ] {
            let device = dap(&[0x80, 0]).control_error(error);
            let (status, out, err) = switch(device.clone(), "versaloon", NO_WAIT);
            assert_eq!((status, out.as_str()), (1, ""));
            assert!(
                err.starts_with(&format!("Cannot send the request: {error}\n")),
                "{err}"
            );
            assert_eq!(err.contains("70-openmupp"), error == UsbError::Access);
            assert_eq!(device.writes(), Vec::<Vec<u8>>::new());
        }
    }

    #[test]
    fn stall_in_wch_link_and_swim_is_a_refusal() {
        let wch = FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP WCH-Link")
            .control_error(UsbError::Pipe);
        let (status, _, err) = switch(wch.clone(), "versaloon", NO_WAIT);
        assert_eq!(status, 1);
        assert!(
            err.contains("does not have the versaloon personality"),
            "{err}"
        );
        let (_, _, err) = switch(wch.clone(), "bootloader", NO_WAIT);
        assert!(err.contains("no bootloader entry"), "{err}");
        let swim = FakeDevice::new(0x1209, 0x0002)
            .product("OpenMUPP ST-Link SWIM")
            .control_error(UsbError::Pipe);
        let (status, _, err) = switch(swim.clone(), "cmsis-dap", NO_WAIT);
        assert_eq!(status, 1);
        assert!(
            err.contains("refused the switch") && !err.contains("no switch command"),
            "{err}"
        );
        assert_eq!((wch.writes(), swim.writes()), (Vec::new(), Vec::new()));
    }

    #[test]
    fn stall_falls_back_to_the_in_protocol_command() {
        let cases = [
            (
                FakeDevice::new(0x0483, 0xA038),
                vec![0],
                "cmsis-dap",
                vec![0x0E, 1],
            ),
            (
                FakeDevice::new(0x0483, 0xA038),
                vec![0],
                "bootloader",
                vec![0x0F, 0xAA],
            ),
            (
                FakeDevice::new(0x0483, 0xA038),
                vec![0],
                "swim",
                vec![0x0E, 3],
            ),
            (dap(&[]), vec![0x80, 0], "versaloon", vec![0x80, 0]),
            (dap(&[]), vec![0x80, 0], "bootloader", vec![0x80, 0xB0]),
        ];
        for (device, reply, target, request) in cases {
            let device = device.control_error(UsbError::Pipe).reply(&reply);
            let (_, _, err) = switch(device.clone(), target, NO_WAIT);
            assert_eq!(device.writes(), [request], "{target}");
            // The command is accepted, so the tool waits for the target
            assert!(
                err.contains(&format!("did not enumerate as {target}")),
                "{err}"
            );
        }
    }

    #[test]
    fn fallback_refusal_and_silence() {
        let refused = FakeDevice::new(0x0483, 0xA038)
            .control_error(UsbError::Pipe)
            .reply(&[1]);
        let (status, _, err) = switch(refused, "cmsis-dap", NO_WAIT);
        assert_eq!(status, 1);
        assert!(err.contains("the firmware refused the switch"), "{err}");
        assert!(!err.contains("did not enumerate"), "{err}");
        let unknown = dap(&[0xFF]).control_error(UsbError::Pipe);
        let (status, _, err) = switch(unknown, "bootloader", NO_WAIT);
        assert_eq!(status, 1);
        assert!(err.contains("does not know ID_DAP_Vendor0"), "{err}");
        let silent = FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .control_error(UsbError::Pipe);
        let (_, _, err) = switch(silent, "versaloon", NO_WAIT);
        assert!(
            err.starts_with("No reply (Operation timed out), waiting for the device\n"),
            "{err}"
        );
    }

    #[test]
    fn switch_of_an_unknown_id() {
        fn args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
            [&["--id", "1234:5678"][..], extra, &["switch", "cmsis-dap"]].concat()
        }
        let device = FakeDevice::new(0x1234, 0x5678);
        let (status, out, _) = mupp_wait(
            &FakeUsb::new(std::slice::from_ref(&device)),
            &args(&[]),
            NO_WAIT,
        );
        assert!(
            out.starts_with("Switching from unknown to cmsis-dap ...\n"),
            "{out}"
        );
        assert_eq!(status, 1);
        let stalled = FakeDevice::new(0x1234, 0x5678)
            .control_error(UsbError::Pipe)
            .reply(&[0]);
        let (status, _, err) = mupp_with(&FakeUsb::new(std::slice::from_ref(&stalled)), &args(&[]));
        assert_eq!(status, 1);
        assert!(err.contains("select it with --active"), "{err}");
        assert_eq!(stalled.writes(), Vec::<Vec<u8>>::new());
        let (_, _, err) = mupp_wait(
            &FakeUsb::new(std::slice::from_ref(&stalled)),
            &args(&["--active", "versaloon"]),
            NO_WAIT,
        );
        assert_eq!(stalled.writes(), [vec![0x0E, 1]]);
        assert!(err.contains("did not enumerate"), "{err}");
    }

    #[test]
    fn switch_with_an_id_needs_no_product_string() {
        let device = FakeDevice::new(0x1209, 0x0001).product("Some test device");
        let usb = FakeUsb::new(&[]);
        let device = reenumerate(&usb, device, FakeDevice::new(0x0483, 0xA038));
        usb.handle().set_devices(std::slice::from_ref(&device));
        let (status, ..) = mupp_with(&usb, &["--id", "1209:0001", "switch", "versaloon"]);
        assert_eq!(status, 0);
        assert_eq!(control_out_calls(&device), [(0x40, 0x0E, 0)]);
    }

    #[test]
    fn switch_needs_one_dongle() {
        let (status, _, err) = mupp(&[], &["switch", "cmsis-dap"]);
        assert_eq!((status, err.as_str()), (1, "No dongle found\n"));
        let two = [
            FakeDevice::new(0x0483, 0xA038).serial("A"),
            FakeDevice::new(0x0483, 0xA038).serial("B"),
        ];
        let (status, _, err) = mupp(&two, &["switch", "cmsis-dap"]);
        assert_eq!(
            (status, err.as_str()),
            (1, "More than one dongle: select one with --serial\n")
        );
        assert_eq!(control_out_calls(&two[0]), []);
    }

    #[test]
    fn missing_enumeration_reports_the_unreadable_target_and_the_bootloader_hint() {
        let target = FakeDevice::new(0x1209, 0x0001).product_error(UsbError::Access);
        let (status, _, err) = mupp_wait(
            &FakeUsb::new(&[FakeDevice::new(0x0483, 0xA038), target]),
            &["switch", "bootloader"],
            NO_WAIT,
        );
        assert_eq!(status, 1);
        assert!(err.contains("1209:0001 on bus 1 address 7"), "{err}");
        assert!(err.contains("70-openmupp-bootloader.rules"), "{err}");
    }

    fn reset_usb(device: &FakeDevice) -> FakeUsb {
        FakeUsb::new(std::slice::from_ref(device))
    }

    #[test]
    fn reset_sends_the_reset_code_and_waits_for_a_new_address() {
        for device in [
            FakeDevice::new(0x0483, 0xA038),
            dap(&[]),
            FakeDevice::new(0x1209, 0x0001).product("OpenMUPP WCH-Link"),
        ] {
            let usb = reset_usb(&device);
            let moved = FakeDevice::new(0x1209, 0x0001)
                .product("OpenMUPP CMSIS-DAP")
                .location(1, 8);
            let handle = usb.handle();
            let device = device.on_control(move |_| {
                handle.set_devices(std::slice::from_ref(&moved));
                Ok(Vec::new())
            });
            usb.handle().set_devices(std::slice::from_ref(&device));
            let (status, out, _) = mupp_with(&usb, &["reset"]);
            assert_eq!(status, 0);
            assert_eq!(
                out,
                "Resetting the dongle ...\nThe dongle has the cmsis-dap personality\n"
            );
            assert_eq!(control_out_calls(&device), [(0x40, 0x0E, 0xB1)]);
            assert_eq!(device.writes(), Vec::<Vec<u8>>::new());
        }
    }

    #[test]
    fn reset_that_does_not_return_fails() {
        let device = dap(&[]);
        let (status, out, err) = mupp_wait(&reset_usb(&device), &["reset"], NO_WAIT);
        assert_eq!((status, out.as_str()), (1, "Resetting the dongle ...\n"));
        assert!(err.contains("did not enumerate again"), "{err}");
    }

    #[test]
    fn reset_of_old_firmware_and_errors() {
        let (status, _, err) = mupp(&[dap(&[]).control_error(UsbError::Pipe)], &["reset"]);
        assert_eq!(status, 1);
        assert!(err.contains("before the reset code"), "{err}");
        let (status, _, err) = mupp(&[dap(&[]).control_error(UsbError::Access)], &["reset"]);
        assert_eq!(status, 1);
        assert!(err.contains("70-openmupp"), "{err}");
        let (_, _, err) = mupp_wait(
            &reset_usb(&dap(&[]).control_error(UsbError::NoDevice)),
            &["reset"],
            NO_WAIT,
        );
        assert!(err.starts_with("No status stage"), "{err}");
    }

    #[test]
    fn reset_needs_one_dongle_and_no_bootloader() {
        assert_eq!(mupp(&[], &["reset"]).0, 1);
        let two = [dap(&[]).serial("SN1"), dap(&[]).serial("SN2")];
        let (status, _, err) = mupp(&two, &["reset"]);
        assert!(status == 1 && err.contains("--serial"), "{err}");
        assert_eq!(control_out_calls(&two[0]), []);
        let loader = FakeDevice::new(0x0483, 0x5740).product("Bootloader");
        assert_eq!(mupp(std::slice::from_ref(&loader), &["reset"]).0, 1);
        assert_eq!(control_out_calls(&loader), []);
    }

    #[test]
    fn reset_of_an_unknown_id_waits_with_the_id() {
        let device = FakeDevice::new(0x1234, 0x5678);
        let usb = reset_usb(&device);
        let moved = FakeDevice::new(0x1234, 0x5678).location(1, 8);
        let handle = usb.handle();
        let device = device.on_control(move |_| {
            handle.set_devices(std::slice::from_ref(&moved));
            Ok(Vec::new())
        });
        usb.handle().set_devices(std::slice::from_ref(&device));
        let (status, out, _) = mupp_with(&usb, &["--id", "1234:5678", "reset"]);
        assert_eq!(status, 0);
        assert!(
            out.ends_with("The dongle has the unknown personality\n"),
            "{out}"
        );
    }

    #[test]
    fn bridge_modes() {
        for (mode, request, text) in [
            (&["on"][..], 0x01, "The RISC-V bridge is on\n"),
            (&["off"], 0x00, "The RISC-V bridge is off\n"),
            (&["auto"], 0x02, "The RISC-V bridge is auto\n"),
            (&["stored"], 0x03, "The RISC-V bridge is stored\n"),
            (
                &["off", "--store"],
                0x80,
                "The RISC-V bridge is off, stored\n",
            ),
        ] {
            let device = dap(&[0x81, 0]);
            let (status, out, _) =
                mupp(std::slice::from_ref(&device), &[&["bridge"], mode].concat());
            assert_eq!((status, out.as_str()), (0, text));
            assert_eq!(device.writes(), [vec![0x81, request]]);
        }
    }

    #[test]
    fn bridge_store_needs_a_mode() {
        for mode in ["stored", "status"] {
            let cli = parse(&["bridge", mode, "--store"]).unwrap();
            assert_eq!(check_options(&cli), Some("--store needs off, on or auto"));
        }
        let cli = parse(&["jtag-mode", "status", "--store"]).unwrap();
        assert_eq!(
            check_options(&cli),
            Some("--store needs 4-wire, cjtag or auto")
        );
        assert!(check_options(&parse(&["bridge", "on", "--store"]).unwrap()).is_none());
        assert!(parse(&["bridge", "bogus"]).is_err());
    }

    #[test]
    fn bridge_status() {
        let device = dap(&[0x81, 0, 2, 0, 1]);
        let (status, out, _) = mupp(std::slice::from_ref(&device), &["bridge", "status"]);
        assert_eq!(status, 0);
        assert_eq!(
            out,
            "The RISC-V bridge is auto (emulated TAP), stored off\n"
        );
        assert_eq!(device.writes(), [vec![0x81, 4]]);
        let (status, out, _) = mupp(&[dap(&[0x81, 0xFF])], &["bridge", "status"]);
        assert!(status == 1 && out.contains("update it"), "{out}");
        let (status, out, _) = mupp(&[dap(&[0xFF])], &["bridge", "status"]);
        assert!(status == 1 && out.contains("no RISC-V bridge"), "{out}");
        for reply in [&[0x81, 0][..], &[0x81, 0, 3, 0, 0], &[0x80, 0, 0, 0, 0]] {
            assert_eq!(mupp(&[dap(reply)], &["bridge", "status"]).0, 1);
        }
    }

    #[test]
    fn bridge_failures() {
        let (status, _, err) = mupp(&[dap(&[0x81, 0xFF])], &["bridge", "on", "--store"]);
        assert!(status == 1 && err.contains("failed store"), "{err}");
        let (status, _, err) = mupp(&[dap(&[0xFF])], &["bridge", "on"]);
        assert!(
            status == 1 && err.contains("MUPP_CMSIS_DAP_RV_BRIDGE"),
            "{err}"
        );
        let silent = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP");
        let (status, _, err) = mupp(&[silent], &["bridge", "on"]);
        assert!(
            status == 1 && err.contains("No response") && err.contains("not known"),
            "{err}"
        );
    }

    #[test]
    fn dap_commands_need_one_cmsis_dap_dongle() {
        let versaloon = FakeDevice::new(0x0483, 0xA038);
        let (status, _, err) = mupp(std::slice::from_ref(&versaloon), &["bridge", "on"]);
        assert_eq!(
            (status, err.as_str()),
            (1, "No dongle with the CMSIS-DAP personality found\n")
        );
        assert_eq!(versaloon.writes(), Vec::<Vec<u8>>::new());
        let (a, b) = (dap(&[0x81, 0]).serial("A"), dap(&[0x81, 0]).serial("B"));
        let devices = [a.clone(), b.clone()];
        let (status, _, err) = mupp(&devices, &["bridge", "on"]);
        assert_eq!(
            (status, err.as_str()),
            (1, "More than one dongle: select one with --serial\n")
        );
        assert_eq!(mupp(&devices, &["--serial", "B", "bridge", "on"]).0, 0);
        assert_eq!((a.writes().len(), b.writes().len()), (0, 1));
    }

    #[test]
    fn shared_id_needs_active() {
        let device = FakeDevice::new(0x1209, 0x0001)
            .product("Some test device")
            .reply(&[0x81, 0]);
        let (status, _, err) = mupp(
            std::slice::from_ref(&device),
            &["bridge", "on", "--id", "1209:0001"],
        );
        assert!(
            status == 1 && err.contains("select it with --active"),
            "{err}"
        );
        assert_eq!(device.writes(), Vec::<Vec<u8>>::new());
        let argv = ["bridge", "on", "--id", "1209:0001", "--active", "cmsis-dap"];
        assert_eq!(mupp(std::slice::from_ref(&device), &argv).0, 0);
        assert_eq!(device.writes(), [vec![0x81, 1]]);
    }

    #[test]
    fn power_operations() {
        for (operation, request) in [
            ("off", &[0x82, 0][..]),
            ("on", &[0x82, 1]),
            ("3.3V", &[0x82, 1]),
            ("5V", &[0x82, 3, 0x88, 0x13]),
            ("status", &[0x82, 2]),
        ] {
            let device = dap(&[0x82, 0, 0xE4, 0x0C]);
            let (status, out, _) = mupp(std::slice::from_ref(&device), &["power", operation]);
            assert_eq!(status, 0);
            assert_eq!(device.writes(), [request]);
            let switched = format!("The target power is {operation}\n");
            assert_eq!(out.starts_with(&switched), operation != "status", "{out}");
            assert!(out.ends_with("Target voltage: 3300 mV\n"), "{out}");
        }
        // 5 mV is the offset of the ADC
        for operation in ["off", "status"] {
            let (_, out, _) = mupp(&[dap(&[0x82, 0, 5, 0])], &["power", operation]);
            assert!(out.ends_with("Target voltage: 0 mV\n"), "{out}");
        }
    }

    #[test]
    fn power_refused_and_fault() {
        let (status, out, err) = mupp(&[dap(&[0x82, 1, 0xE4, 0x0C])], &["power", "on"]);
        assert_eq!((status, out.as_str()), (1, ""));
        assert!(err.contains("own supply"), "{err}");
        let (status, out, err) = mupp(&[dap(&[0x82, 1, 0xE4, 0x0C, 1])], &["power", "5V"]);
        assert_eq!((status, out.as_str()), (1, ""));
        assert!(err.contains("for 5 V a USB supply"), "{err}");
        // A short circuit trips the switch during the switch-on: the reply carries the fault report
        for (operation, state) in [("on", 0), ("on", 1), ("5V", 0), ("off", 0), ("status", 0)] {
            let (status, out, err) =
                mupp(&[dap(&[0x82, state, 0, 0, 0x80])], &["power", operation]);
            assert_eq!((status, out.as_str()), (1, ""), "{operation}");
            assert!(
                err.contains(
                    "the target supply is off, a fault switched it off (target voltage 0 mV)"
                ),
                "{err}"
            );
        }
    }

    #[test]
    fn dap_command_releases_the_interface() {
        use openmupp::usb::fake::{Call, SWIM_LAYOUT};
        let device = dap(&[0x82, 0, 0xE4, 0x0C]);
        mupp(std::slice::from_ref(&device), &["power", "on"]);
        let calls = device.calls();
        assert!(matches!(calls[0], Call::Claim(0)), "{calls:?}");
        assert!(calls.iter().any(|c| matches!(c, Call::Release(0))));
        assert!(matches!(calls.last(), Some(Call::Close)));
        // Also without a reply
        let silent = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP");
        mupp(std::slice::from_ref(&silent), &["power", "off"]);
        assert!(silent.calls().iter().any(|c| matches!(c, Call::Release(0))));
        // The interface with the bulk endpoints
        let swim = dap(&[0x82, 0, 0, 0]).interfaces(SWIM_LAYOUT);
        mupp(std::slice::from_ref(&swim), &["power", "on"]);
        assert!(swim.calls().iter().any(|c| matches!(c, Call::Claim(1))));
    }

    #[test]
    fn failed_claim_gives_the_udev_hint() {
        let device = dap(&[]).claim_error(UsbError::Access);
        let (status, _, err) = mupp(std::slice::from_ref(&device), &["power", "on"]);
        assert_eq!(status, 1);
        assert!(
            err.contains("Cannot send the request") && err.contains("70-openmupp"),
            "{err}"
        );
        assert_eq!(device.writes(), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn power_without_a_response() {
        let silent = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP");
        let (status, _, err) = mupp(&[silent], &["power", "off"]);
        assert!(
            status == 1 && err.contains("No response") && err.contains("not known"),
            "{err}"
        );
    }

    #[test]
    fn uart_modes() {
        for (mode, code, reply, shown) in [
            ("normal", 0, 0, "normal (two wires)"),
            ("single", 1, 1, "single wire"),
            ("status", 2, 1, "single wire"),
        ] {
            let device = dap(&[0x86, 0, reply]);
            let (status, out, _) = mupp(std::slice::from_ref(&device), &["uart", mode]);
            assert_eq!(status, 0);
            assert_eq!(device.writes(), [vec![0x86, code]]);
            assert_eq!(out, format!("UART mode: {shown}\n"));
        }
        let (status, out, err) = mupp(&[dap(&[0xFF])], &["uart", "single"]);
        assert!(
            status == 1 && out.is_empty() && err.contains("ID_DAP_Vendor6"),
            "{err}"
        );
    }

    #[test]
    fn run_arguments_gives_the_output() {
        let device = dap(&[0x86, 0, 1]).serial("A");
        let usb = FakeUsb::new(std::slice::from_ref(&device));
        assert_eq!(
            run_arguments(&usb, &["--serial", "A", "uart", "status"]),
            (0, "UART mode: single wire".to_owned())
        );
        assert_eq!(device.writes(), [vec![0x86, 0x02]]);
    }

    #[test]
    fn run_arguments_failures() {
        let usb = FakeUsb::new(&[]);
        assert_eq!(
            run_arguments(&usb, &["--serial", "A", "reset"]),
            (1, "No dongle found".to_owned())
        );
        let (code, text) = run_arguments(&usb, &["power", "high"]);
        assert!(code == 2 && text.contains("invalid value 'high'"), "{text}");
        assert_eq!(
            run_arguments(&usb, &["bridge", "status", "--store"]),
            (2, "--store needs off, on or auto".to_owned())
        );
    }

    #[test]
    fn jtag_modes() {
        for (argv, request, reply, shown) in [
            (&["4-wire"][..], 0x00, [0x87, 0, 0, 0], "4-wire"),
            (&["cjtag"], 0x01, [0x87, 0, 1, 1], "cJTAG"),
            (
                &["auto"],
                0x02,
                [0x87, 0, 2, 0xFF],
                "auto (no port start yet)",
            ),
            (&["stored"], 0x03, [0x87, 0, 1, 1], "cJTAG"),
            (
                &["status"],
                0x7F,
                [0x87, 0, 2, 0],
                "auto (4-wire at the last port start)",
            ),
            (
                &["cjtag", "--store"],
                0x81,
                [0x87, 0, 1, 1],
                "cJTAG, stored",
            ),
        ] {
            let device = dap(&reply);
            let (status, out, _) = mupp(
                std::slice::from_ref(&device),
                &[&["jtag-mode"], argv].concat(),
            );
            assert_eq!(status, 0);
            assert_eq!(device.writes(), [vec![0x87, request]]);
            assert_eq!(out, format!("JTAG wire mode: {shown}\n"));
        }
        let (status, out, err) = mupp(
            &[dap(&[0x87, 0xFF, 1, 1])],
            &["jtag-mode", "cjtag", "--store"],
        );
        assert!(
            status == 1 && out.is_empty() && err.contains("failed store"),
            "{err}"
        );
        let (status, out, err) = mupp(&[dap(&[0xFF])], &["jtag-mode", "cjtag"]);
        assert!(
            status == 1 && out.is_empty() && err.contains("ID_DAP_Vendor7"),
            "{err}"
        );
    }

    #[test]
    fn options_before_the_command() {
        let (a, b) = (dap(&[0x81, 0]).serial("A"), dap(&[0x81, 0]).serial("B"));
        let (status, ..) = mupp(&[a.clone(), b], &["--serial", "B", "bridge", "on"]);
        assert_eq!((status, a.writes().len()), (0, 0));
    }

    /// A temporary directory, removed at the end of the test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir()
                .join(format!(
                    "openmupp-mupp-test-{}-{}",
                    std::process::id(),
                    COUNT.fetch_add(1, Ordering::Relaxed)
                ))
                .join(name);
            std::fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    mod update {
        use super::*;
        use flate2::read::GzDecoder;
        use openmupp::releases::fake::{VERSION, entry, file_name};
        use openmupp::update::fake::{SERIAL, State, V1_VERSION, World, identity_reply};
        use serde_json::json;
        use std::io::Read;

        const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../openmupp/tests/data");

        fn v1_data() -> Vec<u8> {
            let mut data = Vec::new();
            GzDecoder::new(
                std::fs::File::open(format!("{DATA}/openmuppv1-cmsis-dap-app-8k.bin.gz")).unwrap(),
            )
            .read_to_end(&mut data)
            .unwrap();
            data
        }

        /// The image in a temporary directory.
        fn write_image(data: &[u8]) -> (TempDir, String) {
            let dir = TempDir::new("images");
            let path = dir.0.join("openmupp-app-8k.bin");
            std::fs::write(&path, data).unwrap();
            let text = path.to_str().unwrap().to_owned();
            (dir, text)
        }

        /// The release VERSION with the openmuppv1 image.
        fn github(draft: bool) -> (FakeGitHub, serde_json::Value) {
            let data = v1_data();
            let image = entry("openmuppv1", &["cmsis-dap"], &data);
            let manifest = json!({"format": 1, "version": VERSION, "images": [image]});
            let files = vec![(file_name(&image), data)];
            (
                FakeGitHub::new(VERSION, Some(manifest), Some(files), draft),
                image,
            )
        }

        fn mupp_update(
            world: &World,
            argv: &[&str],
            github: &dyn Fetch,
            cache: &Path,
        ) -> (u8, String, String) {
            mupp_run(
                world,
                argv,
                Duration::from_millis(50),
                github,
                cache,
                world.ports(),
            )
        }

        fn update_file(world: &World, extra: &[&str]) -> (u8, String, String) {
            let (_dir, path) = write_image(&v1_data());
            let cache = TempDir::new("cache");
            let argv = [&["update", "--file", path.as_str()][..], extra].concat();
            mupp_update(world, &argv, &FakeGitHub::standard(), &cache.0)
        }

        fn refusing_world() -> World {
            let world = World::new("openmuppv1");
            world.dfu.as_ref().unwrap().boot().refuse = true;
            world
        }

        #[test]
        fn update_with_a_file() {
            let world = World::new("openmuppv1");
            let (code, out, err) = update_file(&world, &[]);
            assert_eq!(code, 0, "{err}");
            let total = v1_data().len();
            assert_eq!(
                out,
                format!(
                    "Checking the image ...\nStarting the bootloader ...\nWriting {total} bytes ...\nStarting the firmware ...\nReading the version ...\nThe probe runs firmware {V1_VERSION}\n"
                )
            );
            assert_eq!(world.dfu.as_ref().unwrap().boot().flash[..total], v1_data());
        }

        #[test]
        fn run_with_reports_the_progress() {
            let world = World::new("openmuppv1");
            let (_dir, path) = write_image(&v1_data());
            let mut steps = Vec::new();
            let mut sleep = |_| {};
            let mut progress = |step, done, total| steps.push((step, done, total));
            let host = UpdateHost {
                releases: &FakeGitHub::standard(),
                cache: None,
                ports: world.ports(),
                sleep: &mut sleep,
                tty: false,
                progress: Some(&mut progress),
            };
            let (code, text) = run_arguments_with(
                &world,
                &["--serial", SERIAL, "update", "--file", &path],
                host,
                Duration::from_millis(50),
            );
            assert_eq!(code, 0, "{text}");
            assert!(text.ends_with(&format!("The probe runs firmware {V1_VERSION}")));
            let total = v1_data().len();
            assert_eq!(steps.first(), Some(&(Step::Check, 0, 0)));
            assert!(steps.contains(&(Step::Write, total, total)));
            assert_eq!(steps.last(), Some(&(Step::Version, 0, 0)));
        }

        #[test]
        fn failure_tells_to_run_again() {
            let (code, _out, err) = update_file(&refusing_world(), &[]);
            assert_eq!(code, 1);
            assert!(
                err.contains("The update failed: the DFU write failed"),
                "{err}"
            );
            assert!(
                err.ends_with("The probe stays in the bootloader. Run the same command again\n"),
                "{err}"
            );
        }

        #[test]
        fn bootloader_error_before_the_write() {
            let world = World::new("openmuppv1").in_state(State::Bootloader);
            let (code, _out, err) = update_file(&world, &["--board", "mini"]);
            assert_eq!(code, 1);
            assert!(err.contains("not the bootloader of mini"), "{err}");
            assert!(err.contains("The probe runs the bootloader."), "{err}");
            assert!(!err.contains("Run the same command again"), "{err}");
        }

        fn update_args(argv: &[&str]) -> UpdateArgs {
            match parse(argv).unwrap().command {
                Command::Update(args) => args,
                _ => panic!("not update"),
            }
        }

        fn retry_error(board: &str) -> UpdateError {
            UpdateError {
                message: "the write failed".to_owned(),
                in_bootloader: true,
                retry: true,
                board: Some(board.to_owned()),
                serial: Some(SERIAL.to_owned()),
            }
        }

        #[test]
        fn retry_hint_names_the_stm32f1_board() {
            let path = Path::new("image.bin");
            let hint = |argv: &[&str], board| {
                recovery_hint(&retry_error(board), &update_args(argv), None, path).unwrap()
            };
            assert!(
                hint(&["update", "--file", "image.bin"], "mini")
                    .ends_with("Run the same command again with --board mini")
            );
            assert!(
                hint(
                    &["update", "--file", "image.bin", "--board", "mini"],
                    "mini"
                )
                .ends_with("Run the same command again")
            );
            assert!(
                hint(&["update", "--file", "image.bin"], "openmuppv1")
                    .ends_with("Run the same command again")
            );
        }

        #[test]
        fn recovery_command_has_the_serial_the_board_and_a_quoted_path() {
            let args = update_args(&["update", "latest"]);
            let path = Path::new("/cache dir/openmupp-mini.bin");
            let hint = recovery_hint(&retry_error("mini"), &args, None, path).unwrap();
            let quoted = if cfg!(windows) {
                "\"/cache dir/openmupp-mini.bin\""
            } else {
                "'/cache dir/openmupp-mini.bin'"
            };
            assert_eq!(
                hint,
                format!(
                    "The probe stays in the bootloader. Run: mupp update --file {quoted} --board mini --serial {SERIAL}"
                )
            );
            // --serial on the command line wins
            let hint = recovery_hint(&retry_error("mini"), &args, Some("OTHER"), path).unwrap();
            assert!(hint.ends_with("--board mini --serial OTHER"), "{hint}");
        }

        #[test]
        fn quoting() {
            assert_eq!(quote_word("abc-1.bin"), "abc-1.bin");
            if cfg!(windows) {
                assert_eq!(quote_word(r"C:\A B\x.bin"), r#""C:\A B\x.bin""#);
                assert_eq!(quote_word(r"C:\x.bin"), r"C:\x.bin");
            } else {
                assert_eq!(quote_word("a b"), "'a b'");
                assert_eq!(quote_word("it's"), "'it'\"'\"'s'");
            }
        }

        #[test]
        fn bad_file() {
            let cache = TempDir::new("cache");
            let world = World::new("openmuppv1");
            let (code, _out, err) = mupp_update(
                &world,
                &["update", "--file", "missing.bin"],
                &FakeGitHub::standard(),
                &cache.0,
            );
            assert_eq!(code, 1);
            assert!(err.contains("Cannot read the image"), "{err}");
        }

        #[test]
        fn options() {
            for argv in [
                &["update"][..],
                &["update", "latest", "--file", "x.bin"],
                &["update", "--check", "latest"],
                &["update", "--file", "x.bin", "--version", VERSION],
                &["--id", "1209:0001", "update", "--file", "x.bin"],
                &[
                    "update",
                    "--active",
                    "wch-link",
                    "--id",
                    "1234:5678",
                    "--check",
                ],
            ] {
                assert!(check_options(&parse(argv).unwrap()).is_some(), "{argv:?}");
            }
            assert!(parse(&["update", "earliest"]).is_err());
            assert!(parse(&["update", "--file", "x.bin", "--board", "nano"]).is_err());
            for argv in [
                &["update", "latest"][..],
                &["update", "--check", "--version", VERSION],
                &[
                    "update", "--file", "x.bin", "--board", "mini", "--serial", SERIAL,
                ],
            ] {
                assert_eq!(check_options(&parse(argv).unwrap()), None, "{argv:?}");
            }
        }

        #[test]
        fn update_latest() {
            let (github, image) = github(false);
            let cache = TempDir::new("cache");
            let world = World::new("openmuppv1");
            let (code, out, err) = mupp_update(&world, &["update", "latest"], &github, &cache.0);
            assert_eq!(code, 0, "{err}");
            assert!(
                out.contains(&format!("Downloading {} ...", file_name(&image))),
                "{out}"
            );
            assert!(
                out.contains(&format!("The probe runs firmware {V1_VERSION}")),
                "{out}"
            );
            let data = v1_data();
            assert_eq!(world.dfu.as_ref().unwrap().boot().flash[..data.len()], data);
            assert!(cache.0.join(VERSION).join(file_name(&image)).is_file());
        }

        #[test]
        fn update_of_a_draft_by_version() {
            let (github, _image) = github(true);
            let cache = TempDir::new("cache");
            let world = World::new("openmuppv1");
            let (code, _out, err) = mupp_update(
                &world,
                &["update", "latest", "--version", VERSION],
                &github,
                &cache.0,
            );
            assert_eq!(code, 0, "{err}");
        }

        #[test]
        fn check_changes_nothing() {
            let (github, image) = github(false);
            let cache = TempDir::new("cache");
            let world = World::new("openmuppv1");
            let (code, out, err) = mupp_update(&world, &["update", "--check"], &github, &cache.0);
            assert_eq!(code, 0, "{err}");
            assert_eq!(
                out,
                format!(
                    "Installed: v0.14.0 (board openmuppv1, image app-8k, personalities cmsis-dap, version v0.14.0)\nLatest: {VERSION} ({})\nRun 'mupp update latest' to install it.\n",
                    file_name(&image)
                )
            );
            assert_eq!(world.state(), State::Firmware);
            assert!(!world.bootloader_requested());
            assert!(!cache.0.join(VERSION).exists());
            // A release by its tag
            let (_code, out, _err) = mupp_update(
                &world,
                &["update", "--check", "--version", VERSION],
                &github,
                &cache.0,
            );
            assert!(out.contains(&format!("Release: {VERSION}")), "{out}");
            assert!(
                out.contains(&format!(
                    "Run 'mupp update latest --version {VERSION}' to install it."
                )),
                "{out}"
            );
        }

        #[test]
        fn check_up_to_date() {
            let (github, _image) = github(false);
            let cache = TempDir::new("cache");
            let world = World::new("openmuppv1");
            *world.identity.lock().unwrap() = Some(identity_reply("openmuppv1", VERSION, "app-8k"));
            let (code, out, _err) = mupp_update(&world, &["update", "--check"], &github, &cache.0);
            assert_eq!(code, 0);
            assert!(!out.contains("Run 'mupp update latest'"), "{out}");
        }

        #[test]
        fn no_image_for_the_personalities() {
            let (github, _image) = github(false);
            let cache = TempDir::new("cache");
            let world = World::new("mini");
            let (code, _out, err) = mupp_update(&world, &["update", "latest"], &github, &cache.0);
            assert_eq!(code, 1);
            assert!(
                err.contains(&format!(
                    "Cannot get the release image: the release {VERSION} has no app-8k image for mini"
                )),
                "{err}"
            );
            assert_eq!(world.state(), State::Firmware);
        }

        #[test]
        fn no_network() {
            struct Offline;
            impl Fetch for Offline {
                fn fetch(
                    &self,
                    _url: &str,
                    _accept: &str,
                ) -> Result<Vec<u8>, releases::ReleaseError> {
                    Err(releases::ReleaseError(format!(
                        "cannot connect to GitHub (offline). Download the image from {} and use --file",
                        releases::RELEASES_PAGE
                    )))
                }
            }
            let cache = TempDir::new("cache");
            let (code, _out, err) = mupp_update(
                &World::new("openmuppv1"),
                &["update", "latest"],
                &Offline,
                &cache.0,
            );
            assert_eq!(code, 1);
            assert!(err.contains("use --file"), "{err}");
        }

        #[test]
        fn bootloader_needs_file() {
            let (github, _image) = github(false);
            let cache = TempDir::new("cache");
            let world = World::new("openmuppv1").in_state(State::Bootloader);
            let (code, _out, err) = mupp_update(&world, &["update", "latest"], &github, &cache.0);
            assert_eq!(code, 1);
            assert!(
                err.contains("cannot tell its personalities: give the image with --file"),
                "{err}"
            );
            assert!(err.contains("The probe runs the bootloader."), "{err}");
        }

        #[test]
        fn old_firmware_needs_file() {
            let (github, _image) = github(false);
            let cache = TempDir::new("cache");
            let world = World::new("openmuppv1");
            *world.identity.lock().unwrap() = None;
            let (code, _out, err) = mupp_update(&world, &["update", "--check"], &github, &cache.0);
            assert_eq!(code, 1);
            assert!(err.starts_with("Cannot check the release: "), "{err}");
            assert!(err.contains("from before the identity request"), "{err}");
        }

        #[test]
        fn failure_names_the_downloaded_file() {
            let (github, image) = github(false);
            // A space in the path: the command quotes it
            let cache = TempDir::new("cache dir");
            let path = cache.0.join(VERSION).join(file_name(&image));
            let expected = format!(
                "Run: mupp update --file {} --board openmuppv1 --serial {SERIAL}\n",
                quote_word(path.to_str().unwrap())
            );
            for argv in [
                &["update", "latest"][..],
                &["update", "latest", "--serial", SERIAL],
            ] {
                let (code, _out, err) = mupp_update(&refusing_world(), argv, &github, &cache.0);
                assert_eq!(code, 1);
                assert!(err.contains(&expected), "{err}");
            }
        }
    }

    #[test]
    fn rig_exit_codes() {
        use openmupp::rig::fake::{DUT_PRODUCT, FakePort, FakeRigHost, RIG_PRODUCT};
        use openmupp::rig::protocol::{Endpoint, Frame};
        let timing = rig::Timing {
            ping: Duration::from_millis(1),
            dut_wait: Duration::ZERO,
        };
        let run_rig = |queued: &[Frame], with_dut: bool| {
            let rig = FakePort::new(Some(Endpoint::Rig)).queued(queued);
            let mut host = FakeRigHost::new().port("/dev/ttyACM1", RIG_PRODUCT, &rig);
            if with_dut {
                host = host.port(
                    "/dev/ttyACM0",
                    DUT_PRODUCT,
                    &FakePort::new(Some(Endpoint::Dut)),
                );
            }
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = command_rig(
                &mut host,
                None,
                timing,
                &mut Output {
                    out: &mut out,
                    err: &mut err,
                    enumeration_timeout: Duration::ZERO,
                },
            )
            .unwrap();
            (
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        };
        let result = |value: u8| Frame::new(Endpoint::Host, Endpoint::Rig, 1, 3, &[value]);
        let (code, out, err) = run_rig(&[result(1)], true);
        assert_eq!((code, err.as_str()), (0, ""));
        assert!(out.ends_with("Result: PASS\n"), "{out}");
        let (code, out, _) = run_rig(&[result(0)], true);
        assert_eq!(code, 1);
        assert!(out.ends_with("Result: FAIL\n"), "{out}");
        let (code, out, err) = run_rig(&[], false);
        assert_eq!(code, 2);
        assert!(out.starts_with("Rig: /dev/ttyACM1\n"), "{out}");
        assert!(err.starts_with("no DUT found"), "{err}");
    }

    #[test]
    fn vpp_on() {
        let device = dap(&[0x85, 0, 0xE0, 0x2E, 0xE5, 0x2E, 0xC8, 0x2E]);
        let (status, out, _) = mupp(std::slice::from_ref(&device), &["vpp", "on", "12000"]);
        assert_eq!(status, 0);
        assert_eq!(device.writes(), [vec![0x85, 1, 0xE0, 0x2E]]);
        // The switch-on can take 2 s
        let timeouts: Vec<u32> = device
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                openmupp::usb::fake::Call::Read { timeout_ms, .. } => Some(timeout_ms),
                _ => None,
            })
            .collect();
        assert_eq!(timeouts, [probe::VPP_TIMEOUT_MS]);
        assert_eq!(
            out,
            "VPP: on at 12000 mV\nVPP_SENSE:  12005 mV (boost output)\nVPP_SENSE2: 11976 mV (J4 pin 19)\n"
        );
    }

    #[test]
    fn vpp_off_and_status() {
        for (operation, code) in [("off", 0), ("status", 2)] {
            let device = dap(&[0x85, 0, 0, 0, 0xF8, 0x11, 0, 0]);
            let (status, out, _) = mupp(std::slice::from_ref(&device), &["vpp", operation]);
            assert_eq!(status, 0);
            assert_eq!(device.writes(), [vec![0x85, code]]);
            assert!(out.starts_with("VPP: off\n"), "{out}");
            assert!(out.contains("VPP_SENSE:  4600 mV"), "{out}");
        }
    }

    #[test]
    fn vpp_refused() {
        let (status, out, err) = mupp(
            &[dap(&[0x85, 1, 0, 0, 0, 0, 0, 0])],
            &["vpp", "on", "14000"],
        );
        assert_eq!((status, out.as_str()), (1, ""));
        assert!(err.contains("refused VPP"), "{err}");
    }

    #[test]
    fn vpp_level_only_with_on() {
        let usb = FakeUsb::new(&[]);
        for argv in [
            &["vpp", "on"][..],
            &["vpp", "off", "5000"],
            &["vpp", "status", "5000"],
        ] {
            assert_eq!(
                run_arguments(&usb, argv),
                (
                    2,
                    "give the level in mV with on, and only with on".to_owned()
                ),
                "{argv:?}"
            );
        }
        for level in ["70000", "-1"] {
            assert_eq!(
                run_arguments(&usb, &["vpp", "on", level]),
                (2, "the level is 0 to 65535 mV".to_owned()),
                "{level}"
            );
        }
    }

    #[test]
    fn vpp_setting_operations() {
        for (operation, code, setting) in [("off", 0, 0), ("on", 1, 1), ("status", 2, 1)] {
            let device = dap(&[0x83, 0, setting]);
            let (status, out, _) = mupp(std::slice::from_ref(&device), &["vpp-setting", operation]);
            assert_eq!(status, 0);
            assert_eq!(device.writes(), [vec![0x83, code]]);
            let shown = if setting == 1 { "on" } else { "off" };
            assert_eq!(out, format!("VPP without an adapter: {shown}\n"));
        }
        let (status, out, err) = mupp(&[dap(&[0xFF])], &["vpp-setting", "on"]);
        assert!(
            status == 1 && out.is_empty() && err.contains("ID_DAP_Vendor3"),
            "{err}"
        );
    }

    /// The replies of v0.16: version, ID report, supply and bridge.
    fn adapter_replies(overrides: &[(&[u8], &[u8])]) -> FakeDevice {
        let mut replies: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
        replies.insert(vec![0x00, 0x09], b"\x00\x08v0.13.0\0".to_vec());
        replies.insert(vec![0x84], vec![0x84, 0, 1, 1, 1, 6, 1]);
        replies.insert(vec![0x82, 0x02], vec![0x82, 0, 0xE4, 0x0C, 0]);
        replies.insert(vec![0x81, 0x04], vec![0x81, 0, 2, 2, 0]);
        for (request, reply) in overrides {
            replies.insert(request.to_vec(), reply.to_vec());
        }
        FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .replies(replies)
    }

    #[test]
    fn adapter_prints_version_board_and_adapter() {
        let device = adapter_replies(&[]);
        let (status, out, _) = mupp(std::slice::from_ref(&device), &["adapter"]);
        assert_eq!(status, 0);
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            [
                "Firmware: v0.13.0",
                "Board:    OpenMUPP v1, revision 1",
                "Adapter:  slot 6, Arm adapter",
                "Connect:  allowed",
                "Supply:   off",
                "VTREF:    3300 mV, target supply found (above 1000 mV)",
                "Bridge:   auto (board JTAG port), stored auto",
            ]
        );
        assert_eq!(
            device.writes(),
            [
                vec![0x00, 0x09],
                vec![0x84],
                vec![0x82, 0x02],
                vec![0x81, 0x04]
            ]
        );
    }

    #[test]
    fn adapter_with_old_or_partial_firmware() {
        let device = adapter_replies(&[(&[0x82, 0x02], &[0xFF]), (&[0x81, 0x04], &[0x81, 0xFF])]);
        let (status, out, _) = mupp(&[device], &["adapter"]);
        assert_eq!(status, 0);
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[4].contains("no ID_DAP_Vendor2"), "{out}");
        assert_eq!(
            lines[5],
            "Bridge:   unknown (the firmware cannot read the mode: update it)"
        );
        // The image without the bridge
        let device = adapter_replies(&[(&[0x81, 0x04], &[0xFF])]);
        let (_, out, _) = mupp(&[device], &["adapter"]);
        assert_eq!(
            out.lines().last(),
            Some("Bridge:   none (the image has no RISC-V bridge)")
        );
        // The responses of v0.13.0: no ID report, no supply state, no bridge read
        let device = adapter_replies(&[
            (&[0x82, 0x02], &[0x82, 0, 0xE4, 0x0C]),
            (&[0x81, 0x04], &[0x81, 0xFF]),
            (&[0x84], &[0xFF]),
        ]);
        let (status, out, _) = mupp(&[device], &["adapter"]);
        assert_eq!(status, 0);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "Firmware: v0.13.0");
        assert!(lines[1].contains("no board ID"), "{out}");
        assert_eq!(
            lines[2..],
            [
                "Supply:   unknown (the firmware sends no state: update it)",
                "VTREF:    3300 mV",
                "Bridge:   unknown (the firmware cannot read the mode: update it)"
            ]
        );
    }

    #[test]
    fn adapter_failures() {
        // A short ID reply
        let (status, out, err) = mupp(&[adapter_replies(&[(&[0x84], &[0x84, 0])])], &["adapter"]);
        assert_eq!((status, out.as_str()), (1, ""));
        assert!(err.contains("unexpected response"), "{err}");
        // No reply
        let silent = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP");
        assert_eq!(mupp(&[silent], &["adapter"]).0, 1);
        // A bad info reply
        assert_eq!(mupp(&[dap(&[0x84, 0])], &["adapter"]).0, 1);
    }
}
