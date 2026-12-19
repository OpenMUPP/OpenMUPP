// SPDX-License-Identifier: GPL-3.0-or-later
//! The USB host through libusb (the `rusb` crate).

use super::{DeviceInfo, Usb, UsbDevice, UsbError};
use rusb::{Context, DeviceHandle, TransferType, UsbContext};
use std::time::Duration;

impl From<rusb::Error> for UsbError {
    fn from(error: rusb::Error) -> UsbError {
        match error {
            rusb::Error::Io => UsbError::Io,
            rusb::Error::InvalidParam => UsbError::InvalidParam,
            rusb::Error::Access => UsbError::Access,
            rusb::Error::NoDevice => UsbError::NoDevice,
            rusb::Error::NotFound => UsbError::NotFound,
            rusb::Error::Busy => UsbError::Busy,
            rusb::Error::Timeout => UsbError::Timeout,
            rusb::Error::Overflow => UsbError::Overflow,
            rusb::Error::Pipe => UsbError::Pipe,
            rusb::Error::Interrupted => UsbError::Interrupted,
            rusb::Error::NoMem => UsbError::NoMem,
            rusb::Error::NotSupported => UsbError::NotSupported,
            rusb::Error::BadDescriptor | rusb::Error::Other => UsbError::Other,
        }
    }
}

fn timeout(timeout_ms: u32) -> Duration {
    Duration::from_millis(timeout_ms.into())
}

/// The USB host of the system. It keeps one libusb context for all device lists, as pyusb keeps one backend.
pub struct LibUsb(Result<Context, UsbError>);

impl LibUsb {
    /// An init error of libusb shows on each [`Usb::devices`] call, so that the commands report it as before.
    pub fn new() -> LibUsb {
        // rusb::GlobalContext panics when libusb cannot start, for example without /dev/bus/usb
        LibUsb(Context::new().map_err(UsbError::from))
    }
}

impl Default for LibUsb {
    fn default() -> LibUsb {
        LibUsb::new()
    }
}

impl Usb for LibUsb {
    type Device = LibUsbDevice;

    fn devices(&self) -> Result<Vec<LibUsbDevice>, UsbError> {
        let devices = self.0.as_ref().map_err(|error| *error)?.devices()?;
        // A device without a readable device descriptor cannot be a dongle
        Ok(devices
            .iter()
            .filter_map(|device| {
                let descriptor = device.device_descriptor().ok()?;
                let info = DeviceInfo {
                    vendor_id: descriptor.vendor_id(),
                    product_id: descriptor.product_id(),
                    manufacturer_index: descriptor.manufacturer_string_index().unwrap_or(0),
                    product_index: descriptor.product_string_index().unwrap_or(0),
                    serial_index: descriptor.serial_number_string_index().unwrap_or(0),
                    bus: device.bus_number(),
                    address: device.address(),
                };
                Some(LibUsbDevice {
                    device,
                    info,
                    handle: None,
                    language: None,
                })
            })
            .collect())
    }
}

/// A device of the system. It opens on the first operation that needs access.
pub struct LibUsbDevice {
    device: rusb::Device<Context>,
    info: DeviceInfo,
    handle: Option<DeviceHandle<Context>>,
    /// The first language of the string descriptors, read once for each open.
    language: Option<rusb::Language>,
}

impl LibUsbDevice {
    fn handle(&mut self) -> Result<&mut DeviceHandle<Context>, UsbError> {
        if self.handle.is_none() {
            self.handle = Some(self.device.open()?);
        }
        Ok(self.handle.as_mut().expect("the device is open"))
    }

    /// The transfer type of an endpoint in the active configuration. Bulk when the endpoint is not found.
    fn transfer_type(&self, endpoint: u8) -> TransferType {
        let Ok(config) = self.device.active_config_descriptor() else {
            return TransferType::Bulk;
        };
        config
            .interfaces()
            .flat_map(|interface| interface.descriptors())
            .flat_map(|setting| setting.endpoint_descriptors().collect::<Vec<_>>())
            .find(|e| e.address() == endpoint)
            .map_or(TransferType::Bulk, |e| e.transfer_type())
    }
}

impl UsbDevice for LibUsbDevice {
    fn info(&self) -> DeviceInfo {
        self.info
    }

    fn read_string(&mut self, index: u8) -> Result<String, UsbError> {
        let cached = self.language;
        let handle = self.handle()?;
        let language = match cached {
            Some(language) => language,
            None => *handle
                .read_languages(timeout(super::TIMEOUT_MS))?
                .first()
                .ok_or(UsbError::Other)?,
        };
        self.language = Some(language);
        Ok(self
            .handle()?
            .read_string_descriptor(language, index, timeout(super::TIMEOUT_MS))?)
    }

    fn control_in(
        &mut self,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        length: u16,
        timeout_ms: u32,
    ) -> Result<Vec<u8>, UsbError> {
        let mut buffer = vec![0; length.into()];
        let size = self.handle()?.read_control(
            request_type,
            request,
            value,
            index,
            &mut buffer,
            timeout(timeout_ms),
        )?;
        buffer.truncate(size);
        Ok(buffer)
    }

    fn control_out(
        &mut self,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
        timeout_ms: u32,
    ) -> Result<usize, UsbError> {
        Ok(self.handle()?.write_control(
            request_type,
            request,
            value,
            index,
            data,
            timeout(timeout_ms),
        )?)
    }

    fn write(&mut self, endpoint: u8, data: &[u8], timeout_ms: u32) -> Result<usize, UsbError> {
        let interrupt = self.transfer_type(endpoint) == TransferType::Interrupt;
        let handle = self.handle()?;
        Ok(if interrupt {
            handle.write_interrupt(endpoint, data, timeout(timeout_ms))?
        } else {
            handle.write_bulk(endpoint, data, timeout(timeout_ms))?
        })
    }

    fn read(&mut self, endpoint: u8, size: usize, timeout_ms: u32) -> Result<Vec<u8>, UsbError> {
        let interrupt = self.transfer_type(endpoint) == TransferType::Interrupt;
        let handle = self.handle()?;
        let mut buffer = vec![0; size];
        let size = if interrupt {
            handle.read_interrupt(endpoint, &mut buffer, timeout(timeout_ms))?
        } else {
            handle.read_bulk(endpoint, &mut buffer, timeout(timeout_ms))?
        };
        buffer.truncate(size);
        Ok(buffer)
    }

    fn active_configuration(&mut self) -> Result<u8, UsbError> {
        Ok(self.handle()?.active_configuration()?)
    }

    fn set_configuration(&mut self, configuration: u8) -> Result<(), UsbError> {
        Ok(self.handle()?.set_active_configuration(configuration)?)
    }

    fn interface_of(&mut self, endpoint: u8) -> Result<Option<u8>, UsbError> {
        let config = self.device.active_config_descriptor()?;
        Ok(config
            .interfaces()
            .flat_map(|interface| interface.descriptors())
            .find(|setting| {
                setting
                    .endpoint_descriptors()
                    .any(|e| e.address() == endpoint)
            })
            .map(|setting| setting.interface_number()))
    }

    fn kernel_driver_active(&mut self, interface: u8) -> Result<bool, UsbError> {
        Ok(self.handle()?.kernel_driver_active(interface)?)
    }

    fn detach_kernel_driver(&mut self, interface: u8) -> Result<(), UsbError> {
        Ok(self.handle()?.detach_kernel_driver(interface)?)
    }

    fn claim_interface(&mut self, interface: u8) -> Result<(), UsbError> {
        Ok(self.handle()?.claim_interface(interface)?)
    }

    fn release_interface(&mut self, interface: u8) -> Result<(), UsbError> {
        Ok(self.handle()?.release_interface(interface)?)
    }

    fn close(&mut self) {
        self.handle = None;
        self.language = None;
    }
}
