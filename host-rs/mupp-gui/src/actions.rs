// SPDX-License-Identifier: GPL-3.0-or-later
//! The status panel and the actions of the GUI, without egui. Port of `host/src/openmupp/gui/actions.py`.
//!
//! An action runs the mupp command, so the GUI has the same checks, waits and messages as the command line.

use openmupp::probe::{Status, status_text};
use openmupp::usb::{Personality, UNKNOWN, Usb};

/// The mupp arguments of an action.
pub type Arguments = Vec<String>;

fn arguments(words: &[&str]) -> Arguments {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// (label, mupp arguments) of each action that the active personality and the firmware of the probe have.
pub fn actions(status: &Status) -> Vec<(String, Arguments)> {
    let active = status.personality.as_str();
    if active == Personality::Bootloader.name() || active == UNKNOWN {
        return Vec::new();
    }
    let mut result: Vec<(String, Arguments)> = status
        .personalities
        .iter()
        .flatten()
        .filter(|name| *name != active)
        .map(|name| (format!("Switch to {name}"), arguments(&["switch", name])))
        .collect();
    if active == Personality::CmsisDap.name() {
        // A field is None when the firmware does not have the command
        if status.supply.is_some() {
            for operation in ["on", "off"] {
                result.push((
                    format!("Power {operation}"),
                    arguments(&["power", operation]),
                ));
            }
        }
        if status.bridge.is_some() {
            for mode in ["off", "on", "auto"] {
                result.push((format!("Bridge {mode}"), arguments(&["bridge", mode])));
            }
        }
        if status.uart.is_some() {
            for mode in ["normal", "single"] {
                result.push((format!("UART {mode}"), arguments(&["uart", mode])));
            }
        }
    }
    result.push(("Reset".to_owned(), arguments(&["reset"])));
    result
}

/// (ok, text): runs `mupp --serial <serial> <arguments>` and gives its output. serial None selects no probe.
pub fn run_action<U: Usb>(usb: &U, serial: Option<&str>, arguments: &[String]) -> (bool, String) {
    let mut words: Vec<&str> = serial.map_or_else(Vec::new, |serial| vec!["--serial", serial]);
    words.extend(arguments.iter().map(String::as_str));
    let (code, text) = mupp::run_arguments(usb, &words);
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
    use crate::poll::poll;
    use crate::test_data::{IDENTITY_REPLY, cmsis_dap};
    use openmupp::usb::fake::{FakeDevice, FakeUsb};

    fn labels(device: FakeDevice, dap_serial: Option<&str>) -> Vec<String> {
        let (rows, _) = poll(&FakeUsb::new(&[device]), dap_serial);
        actions(&rows[0].status)
            .into_iter()
            .map(|(label, _)| label)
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
                "Power on",
                "Power off",
                "Bridge off",
                "Bridge on",
                "Bridge auto",
                "UART normal",
                "UART single",
                "Reset"
            ]
        );
        let (rows, _) = poll(&FakeUsb::new(&[cmsis_dap("A")]), Some("A"));
        let all = actions(&rows[0].status);
        assert_eq!(all[0].1, ["switch", "versaloon"]);
        assert_eq!(all[2].1, ["power", "on"]);
    }

    #[test]
    fn versaloon_has_no_dap_actions() {
        assert_eq!(
            labels(versaloon(), Some("A")),
            ["Switch to cmsis-dap", "Reset"]
        );
    }

    #[test]
    fn firmware_without_the_commands() {
        assert_eq!(
            labels(cmsis_dap("A"), None),
            ["Switch to versaloon", "Switch to wch-link", "Reset"]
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
            run_action(&usb, Some("A"), &arguments(&["uart", "status"])),
            (true, "UART mode: single wire".to_owned())
        );
        assert_eq!(device.writes().last().unwrap(), &[0x86, 0x02]);
    }

    #[test]
    fn failed_action() {
        assert_eq!(
            run_action(&FakeUsb::new(&[]), Some("A"), &arguments(&["reset"])),
            (false, "No dongle found".to_owned())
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
