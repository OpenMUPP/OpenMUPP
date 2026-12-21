// SPDX-License-Identifier: GPL-3.0-or-later
//! The probe list of the GUI, without egui. Port of `host/src/openmupp/gui/poll.py`.

use openmupp::probe::{Status, read_status};
use openmupp::usb::{Selection, Usb, UsbDevice, find_devices, get_string};

/// The column titles of the probe list. [`row_texts`] gives the texts in the same order.
pub const COLUMNS: [&str; 4] = ["Serial", "Board", "Personality", "Version"];

/// One probe of a poll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub status: Status,
    /// True when this poll read the CMSIS-DAP fields, which claim the interface.
    pub dap_read: bool,
}

/// The [`read_status`] of each probe and a text for the status bar.
///
/// It reads only the identity on EP0, so a debugger that has the interface keeps it. Only the probe with the serial
/// number dap_serial also gets the CMSIS-DAP fields, which claim the interface: the GUI asks for them only on a
/// request of the user.
pub fn poll<U: Usb>(usb: &U, dap_serial: Option<&str>) -> (Vec<Row>, String) {
    let found = match find_devices(usb, &Selection::default()) {
        Ok(found) => found,
        Err(error) => return (Vec::new(), format!("Cannot read the USB devices: {error}")),
    };
    let rows: Vec<Row> = found
        .devices
        .into_iter()
        .map(|(personality, mut device)| {
            let serial_index = device.info().serial_index;
            let dap_read = dap_serial.is_some()
                && get_string(&mut device, serial_index).as_deref() == dap_serial;
            Row {
                status: read_status(personality, &mut device, dap_read),
                dap_read,
            }
        })
        .collect();
    // A failed read shows "-" as old firmware does, so the message tells it
    let mut messages: Vec<String> = rows
        .iter()
        .filter_map(|row| {
            let serial = row.status.serial.as_deref().unwrap_or("None");
            row.status
                .error
                .as_ref()
                .map(|error| format!("{serial}: {error}"))
        })
        .collect();
    if !found.unreadable.is_empty() {
        // On Windows, a probe that another program (for example a debugger) has open is also not readable
        messages.push(format!(
            "{} device(s) in use by another program or without access: on Linux, run 'mupp setup' and plug in the \
             probe again",
            found.unreadable.len()
        ));
    }
    if rows.is_empty() && found.unreadable.is_empty() {
        messages.push("No probe found".to_owned());
    }
    (rows, messages.join("; "))
}

/// The texts of the [`COLUMNS`] for one probe. "-" is a field that the probe does not have.
pub fn row_texts(status: &Status) -> [String; 4] {
    [
        status.serial.as_deref(),
        status.board.as_deref(),
        Some(status.personality.as_str()),
        status.version.as_deref(),
    ]
    .map(|text| {
        text.filter(|text| !text.is_empty())
            .unwrap_or("-")
            .to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_data::{DAP_IDENTITY_REPLY, IDENTITY_REPLY, cmsis_dap};
    use openmupp::usb::UsbError;
    use openmupp::usb::fake::{Call, FakeDevice, FakeUsb};

    fn texts(rows: &[Row]) -> Vec<[String; 4]> {
        rows.iter().map(|row| row_texts(&row.status)).collect()
    }

    fn claims(device: &FakeDevice) -> usize {
        device
            .calls()
            .iter()
            .filter(|call| matches!(call, Call::Claim(_)))
            .count()
    }

    #[test]
    fn rows() {
        let dap = FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .serial("A")
            .control_reply(DAP_IDENTITY_REPLY);
        let versaloon = FakeDevice::new(0x0483, 0xA038)
            .serial("B")
            .control_reply(IDENTITY_REPLY);
        let (rows, message) = poll(&FakeUsb::new(&[dap.clone(), versaloon]), None);
        assert_eq!(message, "");
        assert_eq!(
            texts(&rows),
            [
                ["B", "stlinkv21", "versaloon", "v0.13.0"],
                ["A", "openmuppv1", "cmsis-dap", "v0.16.0"]
            ]
        );
        // The poll does not take the interface from a debugger
        assert!(dap.writes().is_empty());
        assert_eq!(claims(&dap), 0);
    }

    #[test]
    fn bootloader_and_old_firmware() {
        let bootloader = FakeDevice::new(0x0483, 0x5740)
            .product("Bootloader")
            .serial("C");
        let old = FakeDevice::new(0x0483, 0xA038)
            .serial("D")
            .control_error(UsbError::Pipe);
        let (rows, _) = poll(&FakeUsb::new(&[bootloader, old]), None);
        assert_eq!(
            texts(&rows),
            [["D", "-", "versaloon", "-"], ["C", "-", "bootloader", "-"]]
        );
    }

    #[test]
    fn read_error() {
        let broken = FakeDevice::new(0x0483, 0xA038)
            .serial("E")
            .control_reply(&[0]);
        let (rows, message) = poll(&FakeUsb::new(&[broken]), None);
        assert_eq!(texts(&rows), [["E", "-", "versaloon", "-"]]);
        assert!(
            message.starts_with("E: unexpected identity reply"),
            "{message}"
        );
    }

    #[test]
    fn no_probe() {
        assert_eq!(
            poll(&FakeUsb::new(&[]), None),
            (Vec::new(), "No probe found".to_owned())
        );
    }

    #[test]
    fn no_access() {
        let denied = FakeDevice::new(0x1209, 0x0001).product_error(UsbError::Access);
        let (rows, message) = poll(&FakeUsb::new(&[denied]), None);
        assert!(rows.is_empty());
        assert!(message.contains("mupp setup"), "{message}");
    }

    #[test]
    fn no_usb_list() {
        let usb = FakeUsb::new(&[]).devices_error(UsbError::NoMem);
        assert_eq!(
            poll(&usb, None),
            (
                Vec::new(),
                "Cannot read the USB devices: Insufficient memory".to_owned()
            )
        );
    }

    #[test]
    fn only_the_selected_probe_gets_the_dap_fields() {
        let (selected, other) = (cmsis_dap("A"), cmsis_dap("B"));
        let (rows, _) = poll(&FakeUsb::new(&[selected, other.clone()]), Some("A"));
        let supplies: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.status.serial.as_deref(),
                    row.status.supply.as_deref(),
                    row.dap_read,
                )
            })
            .collect();
        assert_eq!(
            supplies,
            [(Some("A"), Some("3.3V"), true), (Some("B"), None, false)]
        );
        assert_eq!(claims(&other), 0);
    }
}
