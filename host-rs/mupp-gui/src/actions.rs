// SPDX-License-Identifier: GPL-3.0-or-later
//! The status panel and the actions of the GUI, without egui.
//!
//! An action runs the mupp command, so the GUI has the same checks, waits and messages as the command line.

use crate::services::{Progress, Services};
use mupp::quote_word;
use openmupp::probe::{
    SUPPLY_FAULT_TEXT, Status, bridge_text, has_5v_supply, jtag_text, status_text,
};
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
    /// What the setting does.
    pub text: &'static str,
    /// The current value of the setting. None: the group has no setting.
    pub value: Option<String>,
    /// The probe can store the setting: the mupp command has the option [`STORE`], and the window shows a checkbox.
    pub can_store: bool,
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
    /// The mupp arguments. "Clear fault" has none: it changes only the state of the window.
    pub arguments: Option<Arguments>,
    /// The button of the active setting: the window marks it.
    pub active: bool,
    /// The button switches to 5 V: the window first shows [`WARNING_5V`] and asks for a confirmation.
    pub confirm_5v: bool,
}

/// The button that runs mupp with these words.
fn button(label: String, words: &[&str]) -> Button {
    Button {
        name: label.clone(),
        label,
        arguments: Some(arguments(words)),
        active: false,
        confirm_5v: false,
    }
}

/// The button of a setting in the group with this title.
fn setting(title: &str, label: &str, active: bool, words: &[&str]) -> Button {
    Button {
        name: format!("{title}: {label}"),
        active,
        ..button(label.to_owned(), words)
    }
}

/// The groups of the functions that the active personality and the firmware of the probe have. fault is the latched
/// supply fault.
pub fn groups(status: &Status, fault: bool) -> Vec<Group> {
    let active = status.personality.as_str();
    if active == Personality::Bootloader.name() || active == UNKNOWN {
        return Vec::new();
    }
    let mut result = Vec::new();
    let others: Vec<_> = status
        .personalities
        .iter()
        .flatten()
        .filter(|name| *name != active)
        .map(|name| button(format!("Switch to {name}"), &["switch", name]))
        .collect();
    if !others.is_empty() {
        result.push(Group {
            title: "Personality",
            text: "Selects the USB protocol of the probe, and thus the tools that can use it.",
            can_store: false,
            value: Some(active.to_owned()),
            buttons: others,
        });
    }
    if active == Personality::CmsisDap.name() {
        // A field is None when the firmware does not have the command
        if let Some(supply) = &status.supply {
            let has_5v = has_5v_supply(status.board.as_deref());
            // The operations have the names of the supply states
            let mut buttons: Vec<_> = [("3.3 V", "3.3V"), ("5 V", "5V"), ("Off", "off")]
                .into_iter()
                .filter(|(_, operation)| has_5v || *operation != "5V")
                .map(|(label, operation)| Button {
                    confirm_5v: operation == "5V",
                    ..setting(
                        "Target power",
                        label,
                        supply == operation,
                        &["power", operation],
                    )
                })
                .collect();
            if fault {
                buttons.push(Button {
                    arguments: None,
                    ..button("Clear fault".to_owned(), &[])
                });
            }
            result.push(Group {
                title: "Target power",
                text: if has_5v {
                    "Supplies the target with 3.3 V or 5 V from the probe."
                } else {
                    "Supplies the target with 3.3 V from the probe."
                },
                can_store: false,
                value: Some(format!(
                    "{supply}{}",
                    if fault { SUPPLY_FAULT_TEXT } else { "" }
                )),
                buttons,
            });
        }
        if let Some(bridge) = &status.bridge {
            result.push(Group {
                title: "RISC-V bridge",
                text: "Lets OpenOCD and probe-rs debug a CH32V target through CMSIS-DAP.\n\
                    Off: JTAG goes to the JTAG pins.\n\
                    On: JTAG always goes to the bridge, for a CH32V target.\n\
                    Auto: the probe finds the target at the first JTAG command after each connect.",
                can_store: true,
                value: bridge_text(status),
                buttons: [("Off", "off"), ("On", "on"), ("Auto", "auto")]
                    .map(|(label, mode)| {
                        setting("RISC-V bridge", label, bridge == mode, &["bridge", mode])
                    })
                    .into(),
            });
        }
        if let Some(uart) = &status.uart {
            let modes = [("Normal", "normal"), ("Single wire", "single")];
            let active = modes.iter().find(|(_, mode)| uart == mode);
            result.push(Group {
                title: "UART",
                text: "Normal uses two wires, TX and RX. Single wire sends and receives on the TX pin.",
                can_store: false,
                value: Some(active.map_or(uart.as_str(), |(label, _)| label).to_owned()),
                buttons: modes
                    .map(|(label, mode)| setting("UART", label, uart == mode, &["uart", mode]))
                    .into(),
            });
        }
        if let Some(jtag) = &status.jtag_mode {
            result.push(Group {
                title: "JTAG wire",
                text: "Selects the wires of JTAG to the target.\n\
                    4-wire: TCK, TMS, TDI and TDO.\n\
                    cJTAG: 2-pin JTAG on TCK and TMS.\n\
                    Auto: the probe finds the wire at the first JTAG command after each connect.\n\
                    The firmware does not tell the stored mode, so it is not shown here.",
                can_store: true,
                value: jtag_text(status),
                // (label, name of the mode in the status, mode of the command)
                buttons: [
                    ("4-wire", "4-wire", "4-wire"),
                    ("cJTAG", "cJTAG", "cjtag"),
                    ("Auto", "auto", "auto"),
                ]
                .map(|(label, name, mode)| {
                    setting("JTAG wire", label, jtag == name, &["jtag-mode", mode])
                })
                .into(),
            });
        }
    }
    result.push(Group {
        title: "Reset",
        text: "Restarts the probe. Its USB connection stops for a moment.",
        can_store: false,
        value: None,
        buttons: vec![button("Reset probe".to_owned(), &["reset"])],
    });
    result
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

/// True when the probe can tell its board and personalities, which "update latest" and "update --check" need.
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

/// The lines of the status panel. fault is the latched supply fault: the firmware reports it in one reply only.
pub fn status_lines(status: &Status, fault: bool) -> Vec<String> {
    if status.supply.is_none() {
        return status_text(status);
    }
    status_text(&Status {
        supply_fault: Some(fault),
        ..status.clone()
    })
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
                "Switch to versaloon",
                "Switch to wch-link",
                "Target power: 3.3 V",
                "Target power: 5 V",
                "Target power: Off",
                "RISC-V bridge: Off",
                "RISC-V bridge: On",
                "RISC-V bridge: Auto",
                "UART: Normal",
                "UART: Single wire",
                "JTAG wire: 4-wire",
                "JTAG wire: cJTAG",
                "JTAG wire: Auto",
                "Reset probe"
            ]
        );
        let (rows, _) = poll(&FakeUsb::new(&[cmsis_dap("A")]), Some("A"));
        let all = groups(&rows[0].status, false);
        // The title of the group gives the subject, so the buttons of a setting do not repeat it
        for group in &all[1..5] {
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
            assert_eq!(group.value, Some(format!("{mode}, stored auto")));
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
            assert_eq!(group.value.as_deref(), Some(label));
            let active: Vec<_> = group.buttons.iter().filter(|b| b.active).collect();
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].label, label);
            assert_eq!(active[0].arguments, Some(arguments(&["uart", mode])));
        }
    }

    #[test]
    fn jtag_marks_the_active_mode() {
        for (mode, wire, value, argument) in [
            ("4-wire", None, "4-wire", "4-wire"),
            ("cJTAG", None, "cJTAG", "cjtag"),
            (
                "auto",
                Some("cJTAG"),
                "auto (cJTAG at the last port start)",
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
            assert_eq!(group.value.as_deref(), Some(value));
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
    fn groups_show_the_current_values() {
        let values = |device: FakeDevice, fault: bool| -> Vec<(&str, Option<String>)> {
            let (rows, _) = poll(&FakeUsb::new(&[device]), Some("A"));
            groups(&rows[0].status, fault)
                .into_iter()
                .map(|group| (group.title, group.value))
                .collect()
        };
        let value = |text: &str| Some(text.to_owned());
        assert_eq!(
            values(cmsis_dap("A"), false),
            [
                ("Personality", value("cmsis-dap")),
                ("Target power", value("3.3V")),
                ("RISC-V bridge", value("auto, stored auto")),
                ("UART", value("Single wire")),
                ("JTAG wire", value("4-wire")),
                ("Reset", None),
            ]
        );
        assert_eq!(
            values(cmsis_dap("A"), true)[1].1,
            value("3.3V, a fault switched it off")
        );
        // The supply fault of the CMSIS-DAP personality adds no group to another personality
        assert_eq!(
            values(versaloon(), true),
            [("Personality", value("versaloon")), ("Reset", None)]
        );
    }

    #[test]
    fn versaloon_has_no_dap_actions() {
        assert_eq!(
            labels(versaloon(), Some("A")),
            ["Switch to cmsis-dap", "Reset probe"]
        );
    }

    #[test]
    fn firmware_without_the_commands() {
        assert_eq!(
            labels(cmsis_dap("A"), None),
            ["Switch to versaloon", "Switch to wch-link", "Reset probe"]
        );
    }

    #[test]
    fn bootloader_has_no_actions() {
        let bootloader = FakeDevice::new(0x0483, 0x5740)
            .product("Bootloader")
            .serial("A");
        assert!(labels(bootloader, Some("A")).is_empty());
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

    #[test]
    fn latched_fault() {
        let (rows, _) = poll(&FakeUsb::new(&[cmsis_dap("A")]), Some("A"));
        assert!(status_lines(&rows[0].status, false).contains(&"Supply:        3.3V".to_owned()));
        assert!(
            status_lines(&rows[0].status, true)
                .contains(&"Supply:        3.3V, a fault switched it off".to_owned())
        );
    }

    #[test]
    fn fault_without_a_supply_field() {
        let (rows, _) = poll(&FakeUsb::new(&[versaloon()]), Some("A"));
        assert!(status_lines(&rows[0].status, true).contains(&"Supply:        -".to_owned()));
    }
}
