// SPDX-License-Identifier: GPL-3.0-or-later
//! The status panel and the actions of the GUI, without egui.
//!
//! An action runs the mupp command, so the GUI has the same checks, waits and messages as the command line.

use crate::services::{Progress, Services};
use mupp::quote_word;
use openmupp::probe::{SUPPLY_FAULT_TEXT, Status, has_5v_supply};
use openmupp::usb::{Personality, UNKNOWN, Usb};

/// The mupp arguments of an action.
pub type Arguments = Vec<String>;

fn arguments(words: &[&str]) -> Arguments {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The buttons of one function of the probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub title: &'static str,
    /// What the setting is for, on one line of a column.
    pub text: &'static str,
    /// What the mark of the active button does not show, for example another stored mode.
    pub note: Option<String>,
    /// The note is a supply fault.
    pub fault: bool,
    /// The probe can store the setting: the mupp command has the option [`STORE`], and the window shows a checkbox. The
    /// text tells how the group shows the stored setting.
    pub store_text: Option<&'static str>,
    pub buttons: Vec<Button>,
}

/// The mupp option that also stores the setting.
pub const STORE: &str = "--store";

/// The warning that the user must confirm before a switch to 5 V.
pub const WARNING_5V: &str =
    "5 V can damage a 3.3 V target. Switch to 5 V only when the target accepts 5 V.";

/// A button of a [`Group`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    /// The text on the button. The title of the group gives the subject.
    pub label: String,
    /// The label with its subject, for a screen reader and for the text of the running action: they do not show the
    /// title of the group.
    pub name: String,
    pub tooltip: &'static str,
    /// The mupp arguments. "Clear fault" has none: it changes only the state of the window. The active personality has
    /// none: a click does nothing.
    pub arguments: Option<Arguments>,
    /// The button of the active setting: the window marks it.
    pub active: bool,
    /// The button switches to 5 V: the window first shows [`WARNING_5V`] and asks for a confirmation.
    pub confirm_5v: bool,
}

/// The button that runs mupp with these words.
fn button(label: &str, tooltip: &'static str, words: &[&str]) -> Button {
    Button {
        label: label.to_owned(),
        name: label.to_owned(),
        tooltip,
        arguments: Some(arguments(words)),
        active: false,
        confirm_5v: false,
    }
}

/// The button of a setting in the group with this title.
fn setting(
    title: &str,
    label: &str,
    tooltip: &'static str,
    active: bool,
    words: &[&str],
) -> Button {
    Button {
        name: format!("{title}: {label}"),
        active,
        ..button(label, tooltip, words)
    }
}

/// What a personality is for.
fn personality_text(name: &str) -> &'static str {
    match Personality::from_name(name) {
        Some(Personality::CmsisDap) => "For OpenOCD, pyOCD and probe-rs",
        Some(Personality::WchLink) => "For wlink and minichlink, with a CH32V target",
        Some(Personality::Versaloon) => "For OpenOCD with interface/vsllink.cfg",
        Some(Personality::Swim) => "ST-Link interface for an STM8 target",
        _ => "",
    }
}

/// The groups of the functions that the active personality and the firmware of the probe have. fault is the latched
/// supply fault.
pub fn groups(status: &Status, fault: bool) -> Vec<Group> {
    if !can_read_release(status) {
        return Vec::new();
    }
    let active = status.personality.as_str();
    let mut result = Vec::new();
    let names = status.personalities.as_deref().unwrap_or_default();
    // One personality gives no choice, and the probe list shows it
    if names.len() > 1 {
        let title = "Personality";
        result.push(Group {
            title,
            text: "Sets which tools can use the probe",
            note: None,
            fault: false,
            store_text: None,
            buttons: names
                .iter()
                .map(|name| {
                    let words = ["switch", name];
                    let mut button =
                        setting(title, name, personality_text(name), name == active, &words);
                    if button.active {
                        button.arguments = None;
                    }
                    button
                })
                .collect(),
        });
    }
    if active != Personality::CmsisDap.name() {
        return result;
    }
    // A field is None when the firmware does not have the command
    if let Some(supply) = &status.supply {
        let title = "Target power";
        let has_5v = has_5v_supply(status.board.as_deref());
        // The operations have the names of the supply states
        let mut buttons: Vec<_> = [
            ("3.3 V", "3.3V", "The probe supplies the target with 3.3 V"),
            ("5 V", "5V", "The probe supplies the target with 5 V"),
            ("Off", "off", "The probe does not supply the target"),
        ]
        .into_iter()
        .filter(|(_, operation, _)| has_5v || *operation != "5V")
        .map(|(label, operation, tooltip)| Button {
            confirm_5v: operation == "5V",
            ..setting(
                title,
                label,
                tooltip,
                supply == operation,
                &["power", operation],
            )
        })
        .collect();
        let known = buttons.iter().any(|button| button.active);
        if fault {
            buttons.push(Button {
                arguments: None,
                ..button(
                    "Clear fault",
                    "Removes the note about the fault. It does not switch the supply.",
                    &[],
                )
            });
        }
        result.push(Group {
            title,
            text: "Supplies the target from the probe",
            note: match (known, fault) {
                (true, false) => None,
                (true, true) => Some(FAULT_NOTE.to_owned()),
                (false, false) => Some(supply.clone()),
                (false, true) => Some(format!("{supply}{SUPPLY_FAULT_TEXT}")),
            },
            fault,
            store_text: None,
            buttons,
        });
    }
    if let Some(uart) = &status.uart {
        let title = "UART";
        result.push(Group {
            title,
            text: "Serial port wires to the target",
            note: None,
            fault: false,
            store_text: None,
            buttons: [
                ("Normal", "normal", "Two wires: TX and RX"),
                ("Single wire", "single", "Sends and receives on the TX pin"),
            ]
            .map(|(label, mode, tooltip)| {
                setting(title, label, tooltip, uart == mode, &["uart", mode])
            })
            .into(),
        });
    }
    if let Some(bridge) = &status.bridge {
        let title = "RISC-V bridge";
        let modes = [
            ("Off", "off", "JTAG goes to the JTAG pins"),
            (
                "On",
                "on",
                "JTAG always goes to the bridge: OpenOCD and probe-rs can debug a CH32V target",
            ),
            (
                "Auto",
                "auto",
                "The probe finds the target at the first JTAG command after each connect",
            ),
        ];
        let stored = status.bridge_stored.as_ref().filter(|s| *s != bridge);
        result.push(Group {
            title,
            text: "CH32V debug through CMSIS-DAP",
            note: stored
                .and_then(|stored| modes.iter().find(|(_, mode, _)| stored == mode))
                .map(|(label, ..)| format!("Stored: {label}")),
            fault: false,
            store_text: Some("The group shows the stored mode when another mode is active."),
            buttons: modes
                .map(|(label, mode, tooltip)| {
                    setting(title, label, tooltip, bridge == mode, &["bridge", mode])
                })
                .into(),
        });
    }
    if let Some(jtag) = &status.jtag_mode {
        let title = "JTAG wire";
        result.push(Group {
            title,
            text: "Must match the JTAG of the target",
            note: status
                .jtag_wire
                .as_ref()
                .map(|wire| format!("{wire} at the last port start")),
            fault: false,
            store_text: Some("The firmware does not tell the stored mode."),
            // (label, name of the mode in the status, mode of the command, tooltip)
            buttons: [
                ("4-wire", "4-wire", "4-wire", "TCK, TMS, TDI and TDO"),
                ("cJTAG", "cJTAG", "cjtag", "2-pin JTAG on TCK and TMS"),
                (
                    "Auto",
                    "auto",
                    "auto",
                    "The probe finds the wire at the first JTAG command after each connect",
                ),
            ]
            .map(|(label, name, mode, tooltip)| {
                setting(title, label, tooltip, jtag == name, &["jtag-mode", mode])
            })
            .into(),
        });
    }
    result
}

/// The note of the group "Target power" after a supply fault.
const FAULT_NOTE: &str = "A fault switched it off";

/// The button that restarts the probe. None: the bootloader has no such command.
pub fn reset_button(status: &Status) -> Option<Button> {
    can_read_release(status).then(|| {
        button(
            "Reset probe",
            "Restarts the probe. Its USB connection stops for a moment.",
            &["reset"],
        )
    })
}

/// The fields of the status that neither the probe list nor a group shows: (name, value). "-" is a field that the
/// probe does not have.
pub fn details(status: &Status) -> Vec<(&'static str, String)> {
    let mut result = vec![
        ("USB ID", Some(status.usb_id.clone())),
        ("Image", status.image.clone()),
    ];
    if status.personality == Personality::CmsisDap.name() {
        result.extend([
            ("Adapter", status.adapter.clone()),
            ("VTREF", status.vtref_mv.map(|mv| format!("{mv} mV"))),
        ]);
    }
    result
        .into_iter()
        .map(|(name, value)| (name, value.unwrap_or_else(|| "-".to_owned())))
        .collect()
}

/// The mupp arguments that update the probe from the image at path, or from the latest release without a path.
///
/// board is the board from an earlier identity of the probe. The STM32F1 bootloader cannot tell its board, so the
/// arguments give it when the probe runs the bootloader.
pub fn update_arguments(in_bootloader: bool, board: Option<&str>, path: Option<&str>) -> Arguments {
    let mut result = match path {
        Some(path) => arguments(&["update", "--file", path]),
        None => arguments(&["update", "latest"]),
    };
    if let (true, Some(board)) = (in_bootloader, board) {
        result.extend(arguments(&["--board", board]));
    }
    result
}

/// True when the probe runs firmware that can tell its board and personalities. "update latest" and "update --check" need
/// them, and the bootloader has no actions.
pub fn can_read_release(status: &Status) -> bool {
    let active = status.personality.as_str();
    active != Personality::Bootloader.name() && active != UNKNOWN
}

/// The mupp command line that does the same as [`run_action`], for a terminal.
pub fn command_text(serial: &str, arguments: &[String]) -> String {
    let words = ["--serial", serial]
        .into_iter()
        .chain(arguments.iter().map(String::as_str));
    std::iter::once("mupp".to_owned())
        .chain(words.map(quote_word))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The terminal command that completes a failed "update --file" on the probe in the bootloader, or None.
///
/// The STM32F1 bootloader cannot tell its board, so the command gives --board when board is known. For "update
/// latest", the message of mupp names the downloaded file and the serial number: None.
pub fn recovery_command(serial: &str, arguments: &[String], board: Option<&str>) -> Option<String> {
    let [update, file, path, ..] = arguments else {
        return None;
    };
    if update != "update" || file != "--file" {
        return None;
    }
    Some(command_text(
        serial,
        &update_arguments(true, board, Some(path)),
    ))
}

/// (ok, text): runs `mupp setup --check` (check true) or `mupp setup` with the setup host of the services. It selects
/// no probe.
pub fn run_setup<U: Usb, S: Services>(usb: &U, services: &mut S, check: bool) -> (bool, String) {
    let (code, text) =
        services.with_setup(|host, rules_dirs| mupp::run_setup(usb, host, rules_dirs, check));
    (code == 0, text)
}

/// (ok, text): runs `mupp --serial <serial> <arguments>` and gives its output. serial None selects no probe.
/// progress gets the steps of an update.
pub fn run_action<U: Usb, S: Services>(
    usb: &U,
    services: &mut S,
    serial: Option<&str>,
    arguments: &[String],
    progress: Progress<'_>,
) -> (bool, String) {
    let mut words: Vec<&str> = serial.map_or_else(Vec::new, |serial| vec!["--serial", serial]);
    words.extend(arguments.iter().map(String::as_str));
    let timeout = services.timeout();
    let (code, text) = services.with_host(progress, |host| {
        mupp::run_arguments_with(usb, &words, host, timeout)
    });
    (code == 0, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeServices;
    use crate::poll::poll;
    use crate::test_data::{IDENTITY_REPLY, TempDir, cmsis_dap, image_file, v1_image};
    use openmupp::update::Step;
    use openmupp::update::fake::{SERIAL, World};
    use openmupp::usb::fake::{FakeDevice, FakeUsb};

    fn run<U: Usb>(usb: &U, serial: Option<&str>, words: &[&str]) -> (bool, String) {
        run_action(
            usb,
            &mut FakeServices::new(),
            serial,
            &arguments(words),
            &mut |_, _, _| {},
        )
    }

    fn labels(device: FakeDevice, dap_serial: Option<&str>) -> Vec<String> {
        let (rows, _) = poll(&FakeUsb::new(&[device]), dap_serial);
        groups(&rows[0].status, false)
            .into_iter()
            .flat_map(|group| group.buttons)
            .map(|button| button.name)
            .collect()
    }

    fn versaloon() -> FakeDevice {
        FakeDevice::new(0x0483, 0xA038)
            .serial("A")
            .control_reply(IDENTITY_REPLY)
    }

    #[test]
    fn cmsis_dap_actions() {
        assert_eq!(
            labels(cmsis_dap("A"), Some("A")),
            [
                "Personality: versaloon",
                "Personality: cmsis-dap",
                "Personality: wch-link",
                "Target power: 3.3 V",
                "Target power: 5 V",
                "Target power: Off",
                "UART: Normal",
                "UART: Single wire",
                "RISC-V bridge: Off",
                "RISC-V bridge: On",
                "RISC-V bridge: Auto",
                "JTAG wire: 4-wire",
                "JTAG wire: cJTAG",
                "JTAG wire: Auto"
            ]
        );
        let (rows, _) = poll(&FakeUsb::new(&[cmsis_dap("A")]), Some("A"));
        let all = groups(&rows[0].status, false);
        // The title of the group gives the subject, so the buttons of a setting do not repeat it
        for group in &all {
            for button in &group.buttons {
                assert_eq!(button.name, format!("{}: {}", group.title, button.label));
            }
        }
        let first = |group: usize| all[group].buttons[0].arguments.clone().unwrap();
        assert_eq!(first(0), ["switch", "versaloon"]);
        assert_eq!(first(1), ["power", "3.3V"]);
    }

    fn power_buttons(board: Option<&str>, supply: &str) -> Vec<Button> {
        let status = Status {
            personality: "cmsis-dap".to_owned(),
            board: board.map(str::to_owned),
            supply: Some(supply.to_owned()),
            ..Status::default()
        };
        groups(&status, false).swap_remove(0).buttons
    }

    #[test]
    fn power_marks_the_active_setting() {
        for (supply, active) in [
            ("3.3V", &["3.3 V"][..]),
            ("5V", &["5 V"]),
            ("off", &["Off"]),
            ("state 3", &[]),
        ] {
            let labels: Vec<_> = power_buttons(Some("openmuppv1"), supply)
                .into_iter()
                .filter(|button| button.active)
                .map(|button| button.label)
                .collect();
            assert_eq!(labels, active, "{supply}");
        }
    }

    #[test]
    fn bridge_marks_the_active_mode_not_the_stored_one() {
        for mode in ["off", "on", "auto"] {
            let status = Status {
                personality: "cmsis-dap".to_owned(),
                bridge: Some(mode.to_owned()),
                bridge_stored: Some("auto".to_owned()),
                ..Status::default()
            };
            let group = groups(&status, false).swap_remove(0);
            // The mark shows the active mode: only another stored mode needs a text
            let note = (mode != "auto").then(|| "Stored: Auto".to_owned());
            assert_eq!(group.note, note);
            let active: Vec<_> = group.buttons.iter().filter(|b| b.active).collect();
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].arguments, Some(arguments(&["bridge", mode])));
        }
    }

    #[test]
    fn uart_marks_the_active_mode() {
        for (mode, label) in [("normal", "Normal"), ("single", "Single wire")] {
            let status = Status {
                personality: "cmsis-dap".to_owned(),
                uart: Some(mode.to_owned()),
                ..Status::default()
            };
            let group = groups(&status, false).swap_remove(0);
            assert_eq!(group.note, None);
            let active: Vec<_> = group.buttons.iter().filter(|b| b.active).collect();
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].label, label);
            assert_eq!(active[0].arguments, Some(arguments(&["uart", mode])));
        }
    }

    #[test]
    fn jtag_marks_the_active_mode() {
        for (mode, wire, note, argument) in [
            ("4-wire", None, None, "4-wire"),
            ("cJTAG", None, None, "cjtag"),
            ("auto", None, None, "auto"),
            (
                "auto",
                Some("cJTAG"),
                Some("cJTAG at the last port start"),
                "auto",
            ),
        ] {
            let status = Status {
                personality: "cmsis-dap".to_owned(),
                jtag_mode: Some(mode.to_owned()),
                jtag_wire: wire.map(str::to_owned),
                ..Status::default()
            };
            let group = groups(&status, false).swap_remove(0);
            assert_eq!(group.note.as_deref(), note);
            let active: Vec<_> = group.buttons.iter().filter(|b| b.active).collect();
            assert_eq!(active.len(), 1);
            assert_eq!(
                active[0].arguments,
                Some(arguments(&["jtag-mode", argument]))
            );
        }
    }

    #[test]
    fn only_a_board_with_a_5v_supply_offers_5v() {
        for board in [Some("stlinkv21"), None] {
            let labels: Vec<_> = power_buttons(board, "off")
                .into_iter()
                .map(|button| button.label)
                .collect();
            assert_eq!(labels, ["3.3 V", "Off"], "{board:?}");
        }
        let confirm: Vec<_> = power_buttons(Some("openmuppv1"), "off")
            .into_iter()
            .map(|button| (button.arguments.unwrap()[1].clone(), button.confirm_5v))
            .collect();
        assert_eq!(
            confirm,
            [("3.3V", false), ("5V", true), ("off", false)]
                .map(|(operation, confirm)| (operation.to_owned(), confirm))
        );
    }

    #[test]
    fn notes_tell_only_what_the_mark_does_not_show() {
        let notes = |supply: &str, fault: bool| {
            let mut status = poll(&FakeUsb::new(&[cmsis_dap("A")]), Some("A")).0[0]
                .status
                .clone();
            status.supply = Some(supply.to_owned());
            groups(&status, fault)
                .into_iter()
                .filter_map(|group| Some((group.title, group.fault, group.note?)))
                .collect::<Vec<_>>()
        };
        assert_eq!(notes("3.3V", false), []);
        let note = |fault: bool, text: &str| [("Target power", fault, text.to_owned())];
        assert_eq!(notes("off", true), note(true, "A fault switched it off"));
        // No button has the mark
        assert_eq!(notes("state 3", false), note(false, "state 3"));
        assert_eq!(
            notes("state 3", true),
            note(true, "state 3, a fault switched it off")
        );
    }

    #[test]
    fn fault_adds_nothing_to_another_personality() {
        let (rows, _) = poll(&FakeUsb::new(&[versaloon()]), Some("A"));
        let status = &rows[0].status;
        assert_eq!(groups(status, true), groups(status, false));
    }

    #[test]
    fn active_personality_has_the_mark_and_no_action() {
        let (rows, _) = poll(&FakeUsb::new(&[cmsis_dap("A")]), Some("A"));
        for button in groups(&rows[0].status, false).swap_remove(0).buttons {
            assert_eq!(button.active, button.label == "cmsis-dap");
            assert_eq!(button.arguments.is_none(), button.active);
            assert!(!button.tooltip.is_empty());
        }
        // One personality gives no choice
        let status = Status {
            personalities: Some(vec!["cmsis-dap".to_owned()]),
            ..rows[0].status.clone()
        };
        assert_eq!(groups(&status, false)[0].title, "Target power");
    }

    #[test]
    fn details_have_only_the_other_fields() {
        let details = |device: FakeDevice, dap: Option<&str>| {
            let (rows, _) = poll(&FakeUsb::new(&[device]), dap);
            super::details(&rows[0].status)
                .into_iter()
                .map(|(name, value)| format!("{name}: {value}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            details(cmsis_dap("A"), Some("A")),
            [
                "USB ID: 1209:0001",
                "Image: app-8k",
                "Adapter: slot 6, Arm adapter",
                "VTREF: 3300 mV"
            ]
        );
        assert_eq!(
            details(cmsis_dap("A"), None)[2..],
            ["Adapter: -", "VTREF: -"]
        );
        assert_eq!(
            details(versaloon(), Some("A")),
            ["USB ID: 0483:a038", "Image: app-8k"]
        );
    }

    #[test]
    fn versaloon_has_no_dap_actions() {
        assert_eq!(
            labels(versaloon(), Some("A")),
            ["Personality: versaloon", "Personality: cmsis-dap"]
        );
    }

    #[test]
    fn firmware_without_the_commands() {
        assert_eq!(
            labels(cmsis_dap("A"), None),
            [
                "Personality: versaloon",
                "Personality: cmsis-dap",
                "Personality: wch-link"
            ]
        );
    }

    #[test]
    fn bootloader_has_no_actions() {
        let bootloader = FakeDevice::new(0x0483, 0x5740)
            .product("Bootloader")
            .serial("A");
        let (rows, _) = poll(&FakeUsb::new(&[bootloader]), Some("A"));
        assert_eq!(groups(&rows[0].status, false), []);
        assert_eq!(reset_button(&rows[0].status), None);
    }

    #[test]
    fn run_an_action() {
        let device = cmsis_dap("A");
        let usb = FakeUsb::new(std::slice::from_ref(&device));
        assert_eq!(
            run(&usb, Some("A"), &["uart", "status"]),
            (true, "UART mode: single wire".to_owned())
        );
        assert_eq!(device.writes().last().unwrap(), &[0x86, 0x02]);
    }

    #[test]
    fn failed_action() {
        assert_eq!(
            run(&FakeUsb::new(&[]), Some("A"), &["reset"]),
            (false, "No dongle found".to_owned())
        );
    }

    #[test]
    fn update_arguments_give_the_board_to_the_bootloader() {
        assert_eq!(
            update_arguments(false, Some("mini"), None),
            ["update", "latest"]
        );
        assert_eq!(
            update_arguments(false, Some("mini"), Some("a.bin")),
            ["update", "--file", "a.bin"]
        );
        assert_eq!(
            update_arguments(true, Some("mini"), Some("a.bin")),
            ["update", "--file", "a.bin", "--board", "mini"]
        );
        assert_eq!(
            update_arguments(true, None, Some("a.bin")),
            ["update", "--file", "a.bin"]
        );
    }

    #[test]
    fn release_needs_the_firmware() {
        let status = |personality: &str| Status {
            personality: personality.to_owned(),
            ..Status::default()
        };
        assert!(can_read_release(&status("cmsis-dap")));
        assert!(!can_read_release(&status("bootloader")));
        assert!(!can_read_release(&status(UNKNOWN)));
    }

    #[test]
    fn command_text_quotes_a_path_with_spaces() {
        let quoted = if cfg!(windows) {
            "\"my image.bin\""
        } else {
            "'my image.bin'"
        };
        assert_eq!(
            command_text("A", &arguments(&["update", "--file", "my image.bin"])),
            format!("mupp --serial A update --file {quoted}")
        );
    }

    #[test]
    fn recovery_command_of_an_update_from_a_file() {
        let file = arguments(&["update", "--file", "a.bin"]);
        assert_eq!(
            recovery_command("A", &file, Some("mini")).as_deref(),
            Some("mupp --serial A update --file a.bin --board mini")
        );
        assert_eq!(
            recovery_command("A", &file, None).as_deref(),
            Some("mupp --serial A update --file a.bin")
        );
        assert_eq!(
            recovery_command("A", &arguments(&["update", "latest"]), Some("mini")),
            None
        );
    }

    #[test]
    fn update_from_a_file_reports_the_progress() {
        let world = World::new("openmuppv1");
        let (_dir, path) = image_file(&v1_image());
        let mut steps = Vec::new();
        let (ok, text) = run_action(
            &world,
            &mut FakeServices::with_ports(world.ports()),
            Some(SERIAL),
            &arguments(&["update", "--file", &path]),
            &mut |step, _, _| steps.push(step),
        );
        assert!(ok, "{text}");
        assert!(text.contains("The probe runs firmware"), "{text}");
        assert_eq!(steps.first(), Some(&Step::Check));
        assert_eq!(steps.last(), Some(&Step::Version));
    }

    #[test]
    fn check_without_a_probe_selection() {
        let usb = FakeUsb::new(&[cmsis_dap("A")]);
        assert_eq!(
            run_setup(&usb, &mut FakeServices::new(), true),
            (true, "Probes found: 1\nNo problems found".to_owned())
        );
    }

    #[test]
    fn missing_rules() {
        let rules = TempDir::new("rules");
        let mut services = FakeServices::new();
        services.install.rules_dir = Some(rules.0.clone());
        let (ok, text) = run_setup(&FakeUsb::new(&[]), &mut services, true);
        assert!(!ok);
        assert!(
            text.contains("No udev rules 70-openmupp-avr.rules: run 'mupp setup'"),
            "{text}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn install() {
        let rules = TempDir::new("rules");
        let mut services = FakeServices::new();
        services.install.rules_dir = Some(rules.0.clone());
        let (ok, text) = run_setup(&FakeUsb::new(&[]), &mut services, false);
        assert!(ok, "{text}");
        assert!(text.contains("The udev rules are installed"), "{text}");
        assert_eq!(
            run_setup(&FakeUsb::new(&[]), &mut services, true),
            (true, "Probes found: 0\nNo problems found".to_owned())
        );
    }
}
