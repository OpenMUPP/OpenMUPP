// SPDX-License-Identifier: GPL-3.0-or-later
//! `mupp`: command line tool for OpenMUPP probes. Port of `host/src/openmupp/cli.py`.

use clap::builder::PossibleValuesParser;
use clap::{Args, CommandFactory, Parser, Subcommand};
use openmupp::probe::{
    self, Error, ProbeError, read_identity, read_status, status_json, status_text,
};
use openmupp::setup::{self, InstallHost, SystemHost};
use openmupp::usb::{
    self, ENUMERATION_TIMEOUT, Ep0Result, Found, IN_ENDPOINT, LibUsb, OUT_ENDPOINT, Personality,
    RESET_CODE, Selection, TIMEOUT_MS, Usb, UsbDevice, UsbError, find_devices, get_string,
    personality_name, personality_of, send_ep0_request, wait_for, wait_for_reset,
    with_claimed_interface,
};
use std::io::{self, Write};
use std::path::Path;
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
mode of the RISC-V bridge and the wire mode of the UART. A field that the personality or the firmware does not have \
shows \"-\". Only the CMSIS-DAP personality has the adapter, the supply, VTREF, the bridge and the UART. For firmware \
without the identity request, the version comes from DAP_Info. A dongle in the bootloader shows only the USB fields. \
--json writes the same fields as a JSON list, with null for \"-\" and VTREF in mV (vtref_mv). The command takes the \
fault report of the target supply: the fault shows one time.

A device with a known ID, but with strings that the tool cannot read, is reported with its bus and address. On Linux \
this is a missing udev rule, and --id does not help: the tool cannot open the device either.";

/// The personalities that --active accepts: all but the bootloader, sorted.
const ACTIVE_NAMES: [&str; 4] = ["cmsis-dap", "swim", "versaloon", "wch-link"];
/// The targets of "switch": all personalities, sorted.
const SWITCH_NAMES: [&str; 5] = ["bootloader", "cmsis-dap", "swim", "versaloon", "wch-link"];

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
    /// show the state of each dongle: personality, board, image, version, adapter, supply, VTREF, bridge and UART mode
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
    /// switch the 3.3 V target supply or read the target voltage (CMSIS-DAP personality)
    Power {
        #[arg(value_parser = PossibleValuesParser::new(probe::table_names(probe::POWER_OPS)))]
        operation: String,
    },
    /// set or show the wire mode of the UART (CMSIS-DAP personality)
    Uart {
        #[arg(value_parser = PossibleValuesParser::new(probe::table_names(probe::UART_OPS)))]
        mode: String,
    },
    /// reset the dongle
    Reset,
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

fn command_setup<U: Usb>(
    usb: &U,
    host: &dyn InstallHost,
    check: bool,
    output: &mut Output,
) -> io::Result<u8> {
    if check {
        let dirs: Vec<&Path> = setup::RULES_SEARCH_DIRS.iter().map(Path::new).collect();
        let result = setup::check(usb, setup::is_linux().then_some(&dirs[..]));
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
    let Some(mut device) = find_cmsis_dap(usb, args, output)? else {
        return Ok(None);
    };
    let result = with_claimed_interface(&mut device, None, |device| {
        device.write(OUT_ENDPOINT, request, TIMEOUT_MS)?;
        let reply = device.read(IN_ENDPOINT, 64, TIMEOUT_MS).map_err(|error| {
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
    let request = [probe::DAP_VENDOR2, code];
    let Some(reply) = run_dap_command(usb, args, &request, probe::check_power_reply, output)?
    else {
        return Ok(1);
    };
    if operation != "status" {
        writeln!(output.out, "The target power is {operation}")?;
    }
    writeln!(
        output.out,
        "Target voltage: {} mV",
        probe::power_millivolts(&reply)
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
        Command::Bridge { mode, store: true } if matches!(mode.as_str(), "stored" | "status") => {
            Some("--store needs off, on or auto")
        }
        Command::JtagMode { mode, store: true } if matches!(mode.as_str(), "stored" | "status") => {
            Some("--store needs 4-wire, cjtag or auto")
        }
        _ => None,
    }
}

/// Runs a parsed command line. Returns the exit code.
fn run<U: Usb>(usb: &U, cli: &Cli, output: &mut Output) -> io::Result<u8> {
    match &cli.command {
        Command::Show => command_show(usb, &cli.selection, output),
        Command::Status { json } => command_status(usb, &cli.selection, *json, output),
        Command::Setup { check } => command_setup(usb, &SystemHost, *check, output),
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
        Command::Reset => command_reset(usb, &cli.selection, output),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(message) = check_options(&cli) {
        Cli::command()
            .error(clap::error::ErrorKind::ArgumentConflict, message)
            .exit();
    }
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    match run(
        &LibUsb::new(),
        &cli,
        &mut Output {
            out: &mut out,
            err: &mut err,
            enumeration_timeout: ENUMERATION_TIMEOUT,
        },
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
            false,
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
        let cli = parse(argv).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(
            usb,
            &cli,
            &mut Output {
                out: &mut out,
                err: &mut err,
                enumeration_timeout,
            },
        )
        .unwrap();
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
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
    "uart": "single",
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
Bridge:        auto
UART:          single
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
        for (operation, code) in [("off", 0), ("on", 1), ("status", 2)] {
            let device = dap(&[0x82, 0, 0xE4, 0x0C]);
            let (status, out, _) = mupp(std::slice::from_ref(&device), &["power", operation]);
            assert_eq!(status, 0);
            assert_eq!(device.writes(), [vec![0x82, code]]);
            let switched = format!("The target power is {operation}\n");
            assert_eq!(out.starts_with(&switched), operation != "status", "{out}");
            assert!(out.ends_with("Target voltage: 3300 mV\n"), "{out}");
        }
    }

    #[test]
    fn power_refused_and_fault() {
        let (status, out, err) = mupp(&[dap(&[0x82, 1, 0xE4, 0x0C])], &["power", "on"]);
        assert_eq!((status, out.as_str()), (1, ""));
        assert!(err.contains("own supply"), "{err}");
        // A short circuit trips the switch during the switch-on: the reply carries the fault report
        for (operation, state) in [("on", 0), ("on", 1), ("off", 0), ("status", 0)] {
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
}
