// SPDX-License-Identifier: GPL-3.0-or-later
//! USB access to the probe: the USB IDs of the personalities and the bootloaders, the device search and the
//! claim of an interface.
//!
//! The functions use the [`Usb`] and [`UsbDevice`] traits. [`LibUsb`] implements them with libusb, and
//! [`fake::FakeUsb`] implements them for the tests. Port of `host/src/openmupp/usb.py`.

mod libusb;

#[cfg(any(test, feature = "fake"))]
pub mod fake;

pub use libusb::{LibUsb, LibUsbDevice};

use std::fmt;
use std::thread;
use std::time::{Duration, Instant};

/// A personality of the firmware, or the bootloader.
///
/// The bootloader is not a personality: its code starts openmupp-bootloader (0483:5740 on the STM32F1, 1209:0001 on
/// the CH32V307) or the ROM DFU of the STM32H5 (0483:df11), and it has no switch command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Personality {
    Versaloon,
    CmsisDap,
    WchLink,
    Swim,
    Bootloader,
}

impl Personality {
    /// All entries in the order of the device search.
    pub const ALL: [Personality; 5] = [
        Personality::Versaloon,
        Personality::CmsisDap,
        Personality::WchLink,
        Personality::Swim,
        Personality::Bootloader,
    ];

    /// The name on the command line and in the output.
    pub fn name(self) -> &'static str {
        match self {
            Personality::Versaloon => "versaloon",
            Personality::CmsisDap => "cmsis-dap",
            Personality::WchLink => "wch-link",
            Personality::Swim => "swim",
            Personality::Bootloader => "bootloader",
        }
    }

    /// The personality with this name.
    pub fn from_name(name: &str) -> Option<Personality> {
        Personality::ALL.into_iter().find(|p| p.name() == name)
    }

    /// The code of the personality in the switch request and in the identity reply.
    pub fn code(self) -> u8 {
        match self {
            Personality::Versaloon => 0,
            Personality::CmsisDap => 1,
            Personality::WchLink => 2,
            Personality::Swim => 3,
            Personality::Bootloader => 0xB0,
        }
    }

    /// The USB IDs (VID, PID) of the personality.
    pub fn ids(self) -> &'static [(u16, u16)] {
        match self {
            Personality::Versaloon => &[(0x0483, 0xA038)],
            // 0403:9b3c: firmware before the pid.codes ID
            Personality::CmsisDap => &[(0x1209, 0x0001), (0x0403, 0x9B3C)],
            Personality::WchLink => &[(0x1209, 0x0001), (0x1A86, 0x8010)],
            // 0483:3748 is the ST-Link/V2 ID (MUPP_SWIM_ST_USB_ID), shared with real probes: the product string tells
            // them apart
            Personality::Swim => &[(0x1209, 0x0002), (0x0483, 0x3748)],
            Personality::Bootloader => &[(0x0483, 0x5740), (0x1209, 0x0001), (0x0483, 0xDF11)],
        }
    }
}

impl fmt::Display for Personality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The name of a device whose personality is not known (`--id` with an unknown or shared ID).
pub const UNKNOWN: &str = "unknown";

/// The name of a found personality: the name, or [`UNKNOWN`].
pub fn personality_name(personality: Option<Personality>) -> &'static str {
    personality.map_or(UNKNOWN, Personality::name)
}

/// The product strings that a device with a known USB ID must have.
///
/// Other devices use these USB IDs too (the pid.codes test ID, the real WCH-LinkE, the ST virtual COM port), and the
/// cmsis-dap and wch-link personalities share the pid.codes test ID, so the product string must also match. Firmware
/// before the OpenMUPP rename has the product "Versaloon WCH-Link". None: any product.
fn product_strings(
    personality: Personality,
    vid: u16,
    pid: u16,
) -> Option<&'static [&'static str]> {
    use Personality::*;
    match (personality, vid, pid) {
        (CmsisDap, 0x1209, 0x0001) => Some(&["OpenMUPP CMSIS-DAP"]),
        (WchLink, 0x1209, 0x0001) => Some(&["OpenMUPP WCH-Link", "Versaloon WCH-Link"]),
        (WchLink, 0x1A86, 0x8010) => Some(&["OpenMUPP WCH-Link", "Versaloon WCH-Link", "WCH-Link"]),
        (Swim, 0x1209, 0x0002) | (Swim, 0x0483, 0x3748) => Some(&["OpenMUPP ST-Link SWIM"]),
        (Bootloader, 0x0483, 0x5740) => Some(&["Bootloader"]),
        (Bootloader, 0x1209, 0x0001) => Some(&["OpenMUPP Bootloader"]),
        _ => None,
    }
}

/// The manufacturer string that a device with this ID and product string must have, or None.
///
/// The WCH ID build has the product "WCH-Link" of the real WCH-LinkE, because probe-rs needs it. The manufacturer
/// string tells the dongle from the real probe.
fn manufacturer_string(
    personality: Personality,
    vid: u16,
    pid: u16,
    product: &str,
) -> Option<&'static str> {
    match (personality, vid, pid, product) {
        (Personality::WchLink, 0x1A86, 0x8010, "WCH-Link") => Some("OpenMUPP"),
        _ => None,
    }
}

/// The USB IDs whose serial number is not the chip UID.
///
/// The ROM DFU has its own serial number, not the chip UID of the firmware, so the wait for the bootloader skips the
/// serial check for it. Limit: any STM32 in ROM DFU mode ends the wait, also another board.
pub const NO_SERIAL_IDS: &[(u16, u16)] = &[(0x0483, 0xDF11)];

/// Vendor, host to device, recipient device.
pub const SWITCH_REQUEST_TYPE: u8 = 0x40;
pub const SWITCH_REQUEST: u8 = 0x0E;
/// Vendor, device to host, recipient device.
pub const IDENTITY_REQUEST_TYPE: u8 = 0xC0;
pub const IDENTITY_REQUEST: u8 = 0x10;
pub const IDENTITY_LENGTH: u16 = 64;
/// The wValue of the switch request that resets the dongle (boot::resetCode).
pub const RESET_CODE: u16 = 0xB1;
pub const OUT_ENDPOINT: u8 = 0x03;
pub const IN_ENDPOINT: u8 = 0x82;
pub const TIMEOUT_MS: u32 = 1000;
pub const ENUMERATION_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(200);

/// An error of a USB operation. The variants are the errors of libusb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsbError {
    Io,
    InvalidParam,
    Access,
    NoDevice,
    NotFound,
    Busy,
    Timeout,
    Overflow,
    /// A stall of the device.
    Pipe,
    Interrupted,
    NoMem,
    NotSupported,
    Other,
}

impl UsbError {
    /// True when the request can have gone out after this error. The dongle can disconnect before the status stage
    /// ends.
    pub fn can_be_in_progress(self) -> bool {
        matches!(self, UsbError::Io | UsbError::NoDevice | UsbError::Timeout)
    }
}

impl fmt::Display for UsbError {
    /// The texts of the libusb backend of pyusb, so that the output matches the Python tool.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UsbError::Io => "Input/Output Error",
            UsbError::InvalidParam => "Invalid parameter",
            UsbError::Access => "Access denied (insufficient permissions)",
            UsbError::NoDevice => "No such device (it may have been disconnected)",
            UsbError::NotFound => "Entity not found",
            UsbError::Busy => "Resource busy",
            UsbError::Timeout => "Operation timed out",
            UsbError::Overflow => "Overflow",
            UsbError::Pipe => "Pipe error",
            UsbError::Interrupted => "System call interrupted (perhaps due to signal)",
            UsbError::NoMem => "Insufficient memory",
            UsbError::NotSupported => "Operation not supported or unimplemented on this platform",
            UsbError::Other => "Unknown error",
        })
    }
}

impl std::error::Error for UsbError {}

/// The USB host: it lists the devices.
pub trait Usb {
    type Device: UsbDevice;

    /// All USB devices, in the order of the host.
    fn devices(&self) -> Result<Vec<Self::Device>, UsbError>;
}

/// The USB descriptor fields of a device and its location. A device needs no access for these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer_index: u8,
    pub product_index: u8,
    pub serial_index: u8,
    pub bus: u8,
    pub address: u8,
}

/// A USB device. The first operation that needs access opens it, [`UsbDevice::close`] closes it.
pub trait UsbDevice {
    fn info(&self) -> DeviceInfo;

    /// The string descriptor with this index, in the first language of the device.
    fn read_string(&mut self, index: u8) -> Result<String, UsbError>;

    /// A control transfer from the device. Returns the data of the data stage, up to length bytes.
    fn control_in(
        &mut self,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        length: u16,
        timeout_ms: u32,
    ) -> Result<Vec<u8>, UsbError>;

    /// A control transfer to the device. Returns the number of bytes sent.
    fn control_out(
        &mut self,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
        timeout_ms: u32,
    ) -> Result<usize, UsbError>;

    /// Writes data to a bulk or interrupt OUT endpoint. Returns the number of bytes sent.
    fn write(&mut self, endpoint: u8, data: &[u8], timeout_ms: u32) -> Result<usize, UsbError>;

    /// Reads up to size bytes from a bulk or interrupt IN endpoint.
    fn read(&mut self, endpoint: u8, size: usize, timeout_ms: u32) -> Result<Vec<u8>, UsbError>;

    /// The value of the active configuration. 0: the device is not configured.
    fn active_configuration(&mut self) -> Result<u8, UsbError>;

    /// Sets the active configuration.
    fn set_configuration(&mut self, configuration: u8) -> Result<(), UsbError>;

    /// The number of the interface with this endpoint address in the active configuration, or None.
    fn interface_of(&mut self, endpoint: u8) -> Result<Option<u8>, UsbError>;

    /// True when a kernel driver has the interface.
    fn kernel_driver_active(&mut self, interface: u8) -> Result<bool, UsbError>;

    fn detach_kernel_driver(&mut self, interface: u8) -> Result<(), UsbError>;

    fn claim_interface(&mut self, interface: u8) -> Result<(), UsbError>;

    fn release_interface(&mut self, interface: u8) -> Result<(), UsbError>;

    /// Closes the device and frees its resources. The next operation opens it again.
    fn close(&mut self);
}

/// The personality of a VID:PID, or None when it is unknown or shared.
pub fn personality_of(vid: u16, pid: u16) -> Option<Personality> {
    let mut found = Personality::ALL
        .into_iter()
        .filter(|p| p.ids().contains(&(vid, pid)));
    match (found.next(), found.next()) {
        (Some(personality), None) => Some(personality),
        _ => None,
    }
}

/// A string descriptor of the device, or None when the host cannot read it. Index 0 is no string.
pub fn get_string<D: UsbDevice>(device: &mut D, index: u8) -> Option<String> {
    if index == 0 {
        return None;
    }
    device.read_string(index).ok()
}

/// The options of [`find_devices`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Selection<'a> {
    /// Only the devices with this serial number.
    pub serial: Option<&'a str>,
    /// The devices with these IDs match each serial number.
    pub any_serial_ids: &'a [(u16, u16)],
    /// Only the devices with this ID (VID, PID), without the product string check. The personality is None for an ID
    /// that is unknown or shared.
    pub usb_id: Option<(u16, u16)>,
}

/// The result of [`find_devices`].
pub struct Found<D> {
    /// (personality, device) for each dongle. None is an unknown personality (only with [`Selection::usb_id`]).
    pub devices: Vec<(Option<Personality>, D)>,
    /// Each device with a known ID whose product string or serial number the host cannot read: it can be a dongle
    /// without access.
    pub unreadable: Vec<DeviceInfo>,
}

/// Finds the dongles of the selection in the devices of the host.
pub fn find_devices<U: Usb>(usb: &U, selection: &Selection) -> Result<Found<U::Device>, UsbError> {
    let candidates: Vec<(Option<Personality>, u16, u16)> = match selection.usb_id {
        None => Personality::ALL
            .into_iter()
            .flat_map(|p| p.ids().iter().map(move |&(vid, pid)| (Some(p), vid, pid)))
            .collect(),
        Some((vid, pid)) => vec![(personality_of(vid, pid), vid, pid)],
    };
    let mut devices: Vec<Option<U::Device>> = usb.devices()?.into_iter().map(Some).collect();
    let mut found = Found {
        devices: Vec::new(),
        unreadable: Vec::new(),
    };
    // The positions of the unreadable devices, so that each device is listed one time
    let mut unreadable = Vec::new();
    for (personality, vid, pid) in candidates {
        for (position, slot) in devices.iter_mut().enumerate() {
            let Some(device) = slot.as_mut() else {
                continue;
            };
            let info = device.info();
            if (info.vendor_id, info.product_id) != (vid, pid) {
                continue;
            }
            let products = personality.and_then(|p| product_strings(p, vid, pid));
            if let (Some(products), None) = (products, selection.usb_id) {
                let product = get_string(device, info.product_index);
                if product.is_none() && !unreadable.contains(&position) {
                    unreadable.push(position);
                    found.unreadable.push(info);
                }
                let Some(product) = product.filter(|product| products.contains(&product.as_str()))
                else {
                    continue;
                };
                let manufacturer =
                    personality.and_then(|p| manufacturer_string(p, vid, pid, &product));
                if let Some(manufacturer) = manufacturer
                    && get_string(device, info.manufacturer_index).as_deref() != Some(manufacturer)
                {
                    continue;
                }
            }
            if let Some(serial) = selection.serial
                && !selection.any_serial_ids.contains(&(vid, pid))
            {
                let found_serial = get_string(device, info.serial_index);
                if found_serial.as_deref() != Some(serial) {
                    if found_serial.is_none() && !unreadable.contains(&position) {
                        unreadable.push(position);
                        found.unreadable.push(info);
                    }
                    continue;
                }
            }
            found
                .devices
                .push((personality, slot.take().expect("the slot has a device")));
        }
    }
    Ok(found)
}

/// Waits until a dongle with this personality and serial number shows up. False after the timeout.
///
/// A failed device list counts as no dongle yet: the host can list the devices again after the next poll.
pub fn wait_for<U: Usb>(
    usb: &U,
    target: Personality,
    serial: Option<&str>,
    timeout: Duration,
) -> bool {
    let any_serial_ids = if target == Personality::Bootloader {
        NO_SERIAL_IDS
    } else {
        &[]
    };
    let selection = Selection {
        serial,
        any_serial_ids,
        usb_id: None,
    };
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(found) = find_devices(usb, &selection)
            && found.devices.iter().any(|(p, _)| *p == Some(target))
        {
            return true;
        }
        thread::sleep(POLL_INTERVAL);
    }
    false
}

/// The personality of the dongle with this serial number at a USB address other than location (bus, address), or
/// None after the timeout. The personality is None for an unknown ID, so the result is a nested option.
pub fn wait_for_reset<U: Usb>(
    usb: &U,
    serial: Option<&str>,
    usb_id: Option<(u16, u16)>,
    location: (u8, u8),
    timeout: Duration,
) -> Option<Option<Personality>> {
    let selection = Selection {
        serial,
        any_serial_ids: &[],
        usb_id,
    };
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(found) = find_devices(usb, &selection) {
            for (personality, device) in found.devices {
                let info = device.info();
                if (info.bus, info.address) != location {
                    return Some(personality);
                }
            }
        }
        thread::sleep(POLL_INTERVAL);
    }
    None
}

/// The result of [`send_ep0_request`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ep0Result {
    /// The firmware accepted the request.
    Accepted,
    /// The request can have gone out, but the status stage failed: the switch can be in progress.
    InProgress(UsbError),
    /// The firmware stalled the request: it refused it, or it is from before the request.
    Stalled,
}

/// Sends the switch request on EP0 with this code in wValue. An error means that the request did not go out.
pub fn send_ep0_request<D: UsbDevice>(device: &mut D, code: u16) -> Result<Ep0Result, UsbError> {
    match device.control_out(
        SWITCH_REQUEST_TYPE,
        SWITCH_REQUEST,
        code,
        0,
        &[],
        TIMEOUT_MS,
    ) {
        Ok(_) => Ok(Ep0Result::Accepted),
        Err(UsbError::Pipe) => Ok(Ep0Result::Stalled),
        Err(error) if error.can_be_in_progress() => Ok(Ep0Result::InProgress(error)),
        Err(error) => Err(error),
    }
}

/// Runs body with an interface claimed and releases it after body.
///
/// None is the interface with [`OUT_ENDPOINT`]: CMSIS-DAP v2 is interface 1 when the ST-Link interface
/// (MUPP_CMSIS_DAP_SWIM) or the HID interface (MUPP_AVR_USB_ID=medbg) is interface 0. Without [`OUT_ENDPOINT`], it is
/// interface 0. The function detaches a kernel driver and ignores the errors of the detach and of the release.
pub fn with_claimed_interface<D, T, E>(
    device: &mut D,
    interface: Option<u8>,
    body: impl FnOnce(&mut D) -> Result<T, E>,
) -> Result<T, E>
where
    D: UsbDevice,
    E: From<UsbError>,
{
    let interface = match interface {
        Some(interface) => interface,
        None => device.interface_of(OUT_ENDPOINT)?.unwrap_or(0),
    };
    if let Ok(true) = device.kernel_driver_active(interface) {
        let _ = device.detach_kernel_driver(interface);
    }
    device.claim_interface(interface)?;
    let result = body(device);
    let _ = device.release_interface(interface);
    result
}

#[cfg(test)]
mod tests {
    use super::fake::{FakeDevice, FakeUsb};
    use super::*;

    fn find(
        devices: &[FakeDevice],
        selection: Selection,
    ) -> Vec<(Option<Personality>, FakeDevice)> {
        find_devices(&FakeUsb::new(devices), &selection)
            .unwrap()
            .devices
    }

    /// The (personality, position) pairs of the found devices.
    fn found(devices: &[FakeDevice], selection: Selection) -> Vec<(Option<Personality>, usize)> {
        find(devices, selection)
            .into_iter()
            .map(|(personality, device)| {
                (
                    personality,
                    devices.iter().position(|d| d.same(&device)).unwrap(),
                )
            })
            .collect()
    }

    use Personality::*;

    #[test]
    fn known_ids() {
        assert_eq!(personality_of(0x0483, 0xA038), Some(Versaloon));
        assert_eq!(personality_of(0x1A86, 0x8010), Some(WchLink));
    }

    #[test]
    fn legacy_cmsis_dap_id() {
        assert_eq!(personality_of(0x0403, 0x9B3C), Some(CmsisDap));
    }

    #[test]
    fn swim_ids() {
        assert_eq!(personality_of(0x1209, 0x0002), Some(Swim));
        assert_eq!(personality_of(0x0483, 0x3748), Some(Swim));
    }

    #[test]
    fn shared_id_is_unknown() {
        assert_eq!(personality_of(0x1209, 0x0001), None);
    }

    #[test]
    fn bootloader_id() {
        assert_eq!(personality_of(0x0483, 0x5740), Some(Bootloader));
        assert_eq!(personality_of(0x0483, 0xDF11), Some(Bootloader));
    }

    #[test]
    fn unknown_id() {
        assert_eq!(personality_of(0x1234, 0x5678), None);
    }

    #[test]
    fn names_and_codes() {
        for personality in Personality::ALL {
            assert_eq!(
                Personality::from_name(personality.name()),
                Some(personality)
            );
        }
        assert_eq!(Personality::from_name("unknown"), None);
        assert_eq!(
            (WchLink.code(), Swim.code(), Bootloader.code()),
            (2, 3, 0xB0)
        );
    }

    #[test]
    fn wch_link_needs_the_product_string() {
        let devices = [
            FakeDevice::new(0x1209, 0x0001).product("OpenMUPP WCH-Link"),
            FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP"),
            FakeDevice::new(0x1209, 0x0001).product("Versaloon WCH-Link"),
            FakeDevice::new(0x1209, 0x0001).product("Some test device"),
            FakeDevice::new(0x1A86, 0x8010)
                .product("WCH-Link")
                .manufacturer("wch.cn"),
            FakeDevice::new(0x1A86, 0x8010).product("OpenMUPP WCH-Link"),
            FakeDevice::new(0x1A86, 0x8010).product("WCH-Link"),
        ];
        assert_eq!(
            found(&devices, Selection::default()),
            [
                (Some(CmsisDap), 1),
                (Some(WchLink), 0),
                (Some(WchLink), 2),
                (Some(WchLink), 5),
                (Some(WchLink), 6)
            ]
        );
    }

    #[test]
    fn swim_needs_the_product_string() {
        let devices = [
            FakeDevice::new(0x1209, 0x0002).product("OpenMUPP ST-Link SWIM"),
            FakeDevice::new(0x0483, 0x3748).product("STM32 STLink"),
            FakeDevice::new(0x0483, 0x3748).product("OpenMUPP ST-Link SWIM"),
        ];
        assert_eq!(
            found(&devices, Selection::default()),
            [(Some(Swim), 0), (Some(Swim), 2)]
        );
    }

    #[test]
    fn unreadable_product_string() {
        for error in [UsbError::Access, UsbError::NotSupported, UsbError::Other] {
            let devices = [FakeDevice::new(0x1209, 0x0001).product_error(error)];
            assert!(found(&devices, Selection::default()).is_empty());
        }
    }

    #[test]
    fn unreadable_serial() {
        let devices = [FakeDevice::new(0x0483, 0xA038).serial_error(UsbError::NotSupported)];
        assert_eq!(
            found(&devices, Selection::default()),
            [(Some(Versaloon), 0)]
        );
        assert!(
            found(
                &devices,
                Selection {
                    serial: Some("A"),
                    ..Default::default()
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn bootloader_needs_the_product_string() {
        let devices = [
            FakeDevice::new(0x0483, 0x5740).product("Bootloader"),
            FakeDevice::new(0x0483, 0x5740).product("STM32 Virtual ComPort"),
        ];
        assert_eq!(
            found(&devices, Selection::default()),
            [(Some(Bootloader), 0)]
        );
    }

    #[test]
    fn dfu_bootloader_shares_the_test_id() {
        // The DFU bootloader of OpenMUPP v1 has the pid.codes test ID of the firmware
        let devices = [
            FakeDevice::new(0x1209, 0x0001).product("OpenMUPP Bootloader"),
            FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP"),
        ];
        assert_eq!(
            found(&devices, Selection::default()),
            [(Some(CmsisDap), 1), (Some(Bootloader), 0)]
        );
    }

    #[test]
    fn rom_dfu_needs_no_product_string() {
        let devices = [FakeDevice::new(0x0483, 0xDF11)
            .product("DFU in FS Mode")
            .serial("ROM")];
        assert_eq!(
            found(&devices, Selection::default()),
            [(Some(Bootloader), 0)]
        );
    }

    #[test]
    fn rom_dfu_has_a_strict_serial_check() {
        // Another STM32 board in ROM DFU mode does not hide the selected dongle
        let devices = [
            FakeDevice::new(0x0483, 0xA038).serial("SN1"),
            FakeDevice::new(0x0483, 0xDF11).serial("ROM"),
        ];
        let strict = Selection {
            serial: Some("SN1"),
            ..Default::default()
        };
        assert_eq!(found(&devices, strict), [(Some(Versaloon), 0)]);
        let any = Selection {
            any_serial_ids: NO_SERIAL_IDS,
            ..strict
        };
        assert_eq!(
            found(&devices, any),
            [(Some(Versaloon), 0), (Some(Bootloader), 1)]
        );
    }

    #[test]
    fn unreadable_product_string_is_listed() {
        let denied = FakeDevice::new(0x1209, 0x0001).product_error(UsbError::Access);
        let devices = [
            denied.clone(),
            FakeDevice::new(0x1209, 0x0001).product("Some test device"),
        ];
        let result = find_devices(&FakeUsb::new(&devices), &Selection::default()).unwrap();
        assert!(result.devices.is_empty());
        // Listed one time, also when more than one candidate reads the product string
        assert_eq!(result.unreadable, [denied.info()]);
    }

    #[test]
    fn usb_id_needs_no_product_string() {
        let devices = [
            FakeDevice::new(0x1209, 0x0001).product("Some test device"),
            FakeDevice::new(0x1209, 0x0001).product_error(UsbError::Access),
        ];
        let selection = Selection {
            usb_id: Some((0x1209, 0x0001)),
            ..Default::default()
        };
        assert_eq!(found(&devices, selection), [(None, 0), (None, 1)]);
        let result = find_devices(&FakeUsb::new(&devices), &selection).unwrap();
        assert!(result.unreadable.is_empty());
    }

    #[test]
    fn usb_id_selects_only_this_id() {
        let devices = [
            FakeDevice::new(0x0483, 0xA038),
            FakeDevice::new(0x1234, 0x5678),
        ];
        let selection = Selection {
            usb_id: Some((0x1234, 0x5678)),
            ..Default::default()
        };
        assert_eq!(found(&devices, selection), [(None, 1)]);
    }

    #[test]
    fn serial() {
        let devices = [
            FakeDevice::new(0x0483, 0xA038).serial("A"),
            FakeDevice::new(0x1209, 0x0001)
                .product("OpenMUPP CMSIS-DAP")
                .serial("B"),
        ];
        assert_eq!(
            found(
                &devices,
                Selection {
                    serial: Some("B"),
                    ..Default::default()
                }
            ),
            [(Some(CmsisDap), 1)]
        );
    }

    #[test]
    fn host_error() {
        let usb = FakeUsb::new(&[]).devices_error(UsbError::NoMem);
        assert_eq!(
            find_devices(&usb, &Selection::default()).err(),
            Some(UsbError::NoMem)
        );
    }

    #[test]
    fn claimed_interface_uses_the_interface_of_the_out_endpoint() {
        use super::fake::{Call, SWIM_LAYOUT};
        let mut device = FakeDevice::new(0x1209, 0x0001).interfaces(SWIM_LAYOUT);
        let result: Result<u8, UsbError> = with_claimed_interface(&mut device, None, |_| Ok(5));
        assert_eq!(result, Ok(5));
        assert_eq!(device.calls(), [Call::Claim(1), Call::Release(1)]);
    }

    #[test]
    fn claimed_interface_releases_after_an_error() {
        use super::fake::Call;
        let mut device = FakeDevice::new(0x1209, 0x0001)
            .interfaces(&[(2, &[0x81])])
            .kernel_driver();
        let result: Result<(), UsbError> =
            with_claimed_interface(&mut device, None, |_| Err(UsbError::Timeout));
        assert_eq!(result, Err(UsbError::Timeout));
        assert_eq!(
            device.calls(),
            [
                Call::DetachKernelDriver(0),
                Call::Claim(0),
                Call::Release(0)
            ]
        );
    }

    #[test]
    fn claim_error() {
        use super::fake::Call;
        let mut device = FakeDevice::new(0x1209, 0x0001).claim_error(UsbError::Busy);
        let result: Result<(), UsbError> = with_claimed_interface(&mut device, None, |_| Ok(()));
        assert_eq!(result, Err(UsbError::Busy));
        assert_eq!(device.calls(), [Call::Claim(0)]);
    }

    /// The GUI tests poll the fake devices from a worker thread, so the fakes must stay `Send`.
    #[test]
    fn fakes_in_a_thread() {
        let device = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP");
        let usb = FakeUsb::new(std::slice::from_ref(&device));
        let found = std::thread::spawn(move || find_devices(&usb, &Selection::default()).unwrap())
            .join()
            .unwrap();
        assert_eq!(found.devices.len(), 1);
        assert!(found.devices[0].1.same(&device));
    }

    /// A handler can read and change its own device, as the DFU fakes do.
    #[test]
    fn handler_uses_its_device() {
        use super::fake::Call;
        let device = FakeDevice::new(0x1209, 0x0001);
        let (control, read) = (device.clone(), device.clone());
        let mut device = device
            .on_control(move |_| Ok(vec![control.calls().len() as u8]))
            .on_read(move |_| Ok(vec![read.writes().len() as u8]));
        assert_eq!(device.control_in(0xC0, 1, 0, 0, 1, 100), Ok(vec![1]));
        device.write(0x03, &[0], 100).unwrap();
        assert_eq!(device.read(0x82, 1, 100), Ok(vec![1]));
        assert_eq!(device.calls().len(), 3);
        assert!(matches!(device.calls()[0], Call::ControlIn { .. }));
    }

    #[test]
    fn bootloader_wait_skips_the_serial_of_the_rom_dfu() {
        let dfu = FakeDevice::new(0x0483, 0xDF11).serial("ROM");
        let usb = FakeUsb::new(&[dfu]);
        assert!(wait_for(
            &usb,
            Bootloader,
            Some("SN1"),
            Duration::from_secs(1)
        ));
    }

    #[test]
    fn other_waits_check_the_serial() {
        let device = FakeDevice::new(0x0483, 0xA038).serial("ROM");
        let usb = FakeUsb::new(&[device]);
        assert!(!wait_for(
            &usb,
            Versaloon,
            Some("SN1"),
            Duration::from_millis(300)
        ));
        // The wait without time does not look at all
        let device = FakeDevice::new(0x0483, 0xA038);
        let usb = FakeUsb::new(&[device]);
        assert!(!wait_for(&usb, Versaloon, Some("SN1"), Duration::ZERO));
        assert!(wait_for(
            &usb,
            Versaloon,
            Some("SN1"),
            Duration::from_secs(1)
        ));
    }

    #[test]
    fn reset_wait_needs_a_new_address() {
        let device = FakeDevice::new(0x1209, 0x0001).product("OpenMUPP CMSIS-DAP");
        let usb = FakeUsb::new(std::slice::from_ref(&device));
        let wait = |timeout| wait_for_reset(&usb, Some("SN1"), None, (1, 7), timeout);
        assert_eq!(wait(Duration::ZERO), None);
        assert_eq!(wait(Duration::from_millis(300)), None);
        let moved = device.clone().location(1, 8);
        let usb = FakeUsb::new(&[moved]);
        let found = wait_for_reset(&usb, Some("SN1"), None, (1, 7), Duration::from_secs(1));
        assert_eq!(found, Some(Some(CmsisDap)));
    }

    #[test]
    fn reset_wait_checks_the_serial() {
        let device = FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .serial("SN2")
            .location(1, 8);
        let usb = FakeUsb::new(&[device]);
        assert_eq!(
            wait_for_reset(&usb, Some("SN1"), None, (1, 7), Duration::from_millis(300)),
            None
        );
    }

    #[test]
    fn ep0_request_results() {
        let results = [
            (None, Ok(Ep0Result::Accepted)),
            (Some(UsbError::Pipe), Ok(Ep0Result::Stalled)),
            (
                Some(UsbError::NoDevice),
                Ok(Ep0Result::InProgress(UsbError::NoDevice)),
            ),
            (
                Some(UsbError::Timeout),
                Ok(Ep0Result::InProgress(UsbError::Timeout)),
            ),
            (Some(UsbError::Io), Ok(Ep0Result::InProgress(UsbError::Io))),
            (Some(UsbError::Access), Err(UsbError::Access)),
            (Some(UsbError::Busy), Err(UsbError::Busy)),
        ];
        for (error, expected) in results {
            let mut device = FakeDevice::new(0x0483, 0xA038);
            if let Some(error) = error {
                device = device.control_error(error);
            }
            assert_eq!(send_ep0_request(&mut device, 2), expected, "{error:?}");
        }
    }
}
