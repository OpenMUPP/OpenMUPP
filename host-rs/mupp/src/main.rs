// SPDX-License-Identifier: GPL-3.0-or-later
//! `mupp`: command line tool for OpenMUPP probes. Port of `host/src/openmupp/cli.py`.

use clap::{Args, CommandFactory, Parser, Subcommand};
use openmupp::probe::{read_identity, read_status, status_json, status_text};
use openmupp::setup::{self, InstallHost, SystemHost};
use openmupp::usb::{
    Found, LibUsb, Personality, Selection, Usb, UsbDevice, UsbError, find_devices, get_string,
    personality_name, personality_of,
};
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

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
    for info in &found.unreadable {
        writeln!(
            output.err,
            "{:04x}:{:04x} on bus {} address {}: cannot read its strings, so it is not checked. Without access on \
             Linux, run 'mupp setup' (udev rules 70-openmupp-*.rules)",
            info.vendor_id, info.product_id, info.bus, info.address
        )?;
    }
    Ok(Some(found))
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
    None
}

/// Runs a parsed command line. Returns the exit code.
fn run<U: Usb>(usb: &U, cli: &Cli, output: &mut Output) -> io::Result<u8> {
    match cli.command {
        Command::Show => command_show(usb, &cli.selection, output),
        Command::Status { json } => command_status(usb, &cli.selection, json, output),
        Command::Setup { check } => command_setup(usb, &SystemHost, check, output),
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
        let cli = parse(argv).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(
            usb,
            &cli,
            &mut Output {
                out: &mut out,
                err: &mut err,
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
}
