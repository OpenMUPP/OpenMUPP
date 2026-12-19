// SPDX-License-Identifier: GPL-3.0-or-later
//! A fake USB host and fake dongles for the tests. They need no hardware.
//!
//! A [`FakeDevice`] answers with the strings, replies and errors of its builder methods and records each operation
//! as a [`Call`]. Its clones share the state: keep a clone to read [`FakeDevice::calls`] after the code under test
//! used the device from [`FakeUsb`].

use super::{DeviceInfo, Usb, UsbDevice, UsbError};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Interfaces of a configuration: (interface number, endpoint addresses).
pub type Layout = &'static [(u8, &'static [u8])];

/// Interface 0 has the bulk endpoints of CMSIS-DAP v2 (or Versaloon).
pub const DAP_LAYOUT: Layout = &[(0, &[0x03, 0x82])];
/// MUPP_CMSIS_DAP_SWIM: the ST-Link interface is interface 0, CMSIS-DAP v2 is interface 1 (docs/swim.md).
pub const SWIM_LAYOUT: Layout = &[
    (0, &[0x81, 0x02]),
    (1, &[0x03, 0x82, 0x86]),
    (2, &[0x87]),
    (3, &[0x04, 0x84]),
    (4, &[0x05, 0x85]),
];

/// The string indices of a fake device.
pub const MANUFACTURER_INDEX: u8 = 1;
pub const PRODUCT_INDEX: u8 = 2;
pub const SERIAL_INDEX: u8 = 3;

/// A control transfer. data is empty for a transfer from the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlRequest {
    pub request_type: u8,
    pub request: u8,
    pub value: u16,
    pub index: u16,
    /// wLength of a transfer from the device.
    pub length: u16,
    pub data: Vec<u8>,
}

/// An operation on a fake device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    ControlIn {
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        length: u16,
        timeout_ms: u32,
    },
    ControlOut {
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        data: Vec<u8>,
        timeout_ms: u32,
    },
    Write {
        endpoint: u8,
        data: Vec<u8>,
    },
    Read {
        endpoint: u8,
        size: usize,
        timeout_ms: u32,
    },
    SetConfiguration(u8),
    DetachKernelDriver(u8),
    Claim(u8),
    Release(u8),
    Close,
}

type ControlHandler = Box<dyn FnMut(&ControlRequest) -> Result<Vec<u8>, UsbError> + Send>;
type ReadHandler = Box<dyn FnMut(&[u8]) -> Result<Vec<u8>, UsbError> + Send>;

struct State {
    info: DeviceInfo,
    strings: HashMap<u8, Result<String, UsbError>>,
    control: ControlHandler,
    read: ReadHandler,
    claim_error: Option<UsbError>,
    interfaces: Layout,
    kernel_driver: bool,
    configuration: u8,
    last_write: Vec<u8>,
    calls: Vec<Call>,
}

/// A fake dongle. The defaults: the strings manufacturer "OpenMUPP", product "" and serial "SN1", bus 1 address 7,
/// an empty reply to each control transfer, a timeout on each read, configuration 1 and [`DAP_LAYOUT`]. It is `Send`, so that a test
/// can give it to a worker thread.
#[derive(Clone)]
pub struct FakeDevice(Arc<Mutex<State>>);

impl FakeDevice {
    pub fn new(vendor_id: u16, product_id: u16) -> FakeDevice {
        let strings = HashMap::from([
            (MANUFACTURER_INDEX, Ok("OpenMUPP".to_owned())),
            (PRODUCT_INDEX, Ok(String::new())),
            (SERIAL_INDEX, Ok("SN1".to_owned())),
        ]);
        FakeDevice(Arc::new(Mutex::new(State {
            info: DeviceInfo {
                vendor_id,
                product_id,
                manufacturer_index: MANUFACTURER_INDEX,
                product_index: PRODUCT_INDEX,
                serial_index: SERIAL_INDEX,
                bus: 1,
                address: 7,
            },
            strings,
            control: Box::new(|_| Ok(Vec::new())),
            read: Box::new(|_| Err(UsbError::Timeout)),
            claim_error: None,
            interfaces: DAP_LAYOUT,
            kernel_driver: false,
            configuration: 1,
            last_write: Vec::new(),
            calls: Vec::new(),
        })))
    }

    fn with(self, change: impl FnOnce(&mut State)) -> FakeDevice {
        change(&mut self.state());
        self
    }

    // A panic in a handler (for example in replies) must not hide the state from the next assertions
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn string(self, index: u8, value: Result<String, UsbError>) -> FakeDevice {
        self.with(|state| {
            state.strings.insert(index, value);
        })
    }

    pub fn manufacturer(self, text: &str) -> FakeDevice {
        self.string(MANUFACTURER_INDEX, Ok(text.to_owned()))
    }

    pub fn product(self, text: &str) -> FakeDevice {
        self.string(PRODUCT_INDEX, Ok(text.to_owned()))
    }

    /// The host cannot read the product string, for example without access.
    pub fn product_error(self, error: UsbError) -> FakeDevice {
        self.string(PRODUCT_INDEX, Err(error))
    }

    pub fn serial(self, text: &str) -> FakeDevice {
        self.string(SERIAL_INDEX, Ok(text.to_owned()))
    }

    pub fn serial_error(self, error: UsbError) -> FakeDevice {
        self.string(SERIAL_INDEX, Err(error))
    }

    pub fn location(self, bus: u8, address: u8) -> FakeDevice {
        self.with(|state| (state.info.bus, state.info.address) = (bus, address))
    }

    /// The reply to each control transfer from the device.
    pub fn control_reply(self, reply: &[u8]) -> FakeDevice {
        let reply = reply.to_vec();
        self.on_control(move |_| Ok(reply.clone()))
    }

    /// The error of each control transfer.
    pub fn control_error(self, error: UsbError) -> FakeDevice {
        self.on_control(move |_| Err(error))
    }

    /// The handler of the control transfers. It gives the data of a transfer from the device.
    /// It can use a clone of this device, for example to change the state.
    pub fn on_control(
        self,
        handler: impl FnMut(&ControlRequest) -> Result<Vec<u8>, UsbError> + Send + 'static,
    ) -> FakeDevice {
        self.with(|state| state.control = Box::new(handler))
    }

    /// The reply to each read.
    pub fn reply(self, reply: &[u8]) -> FakeDevice {
        let reply = reply.to_vec();
        self.on_read(move |_| Ok(reply.clone()))
    }

    /// The reply to each request (the data of the last write). A request without a reply panics.
    pub fn replies(self, replies: HashMap<Vec<u8>, Vec<u8>>) -> FakeDevice {
        self.on_read(move |request| match replies.get(request) {
            Some(reply) => Ok(reply.clone()),
            None => panic!("no fake reply to the request {request:02x?}"),
        })
    }

    /// The handler of the reads. It gets the data of the last write.
    /// It can use a clone of this device.
    pub fn on_read(
        self,
        handler: impl FnMut(&[u8]) -> Result<Vec<u8>, UsbError> + Send + 'static,
    ) -> FakeDevice {
        self.with(|state| state.read = Box::new(handler))
    }

    pub fn claim_error(self, error: UsbError) -> FakeDevice {
        self.with(|state| state.claim_error = Some(error))
    }

    pub fn interfaces(self, layout: Layout) -> FakeDevice {
        self.with(|state| state.interfaces = layout)
    }

    /// A kernel driver has each interface until a detach.
    pub fn kernel_driver(self) -> FakeDevice {
        self.with(|state| state.kernel_driver = true)
    }

    /// The device is not configured (configuration 0) until a set-configuration.
    pub fn unconfigured(self) -> FakeDevice {
        self.with(|state| state.configuration = 0)
    }

    /// The active configuration. 0: not configured.
    pub fn configuration(&self) -> u8 {
        self.state().configuration
    }

    /// The operations on the device until now.
    pub fn calls(&self) -> Vec<Call> {
        self.state().calls.clone()
    }

    /// The data of the writes until now.
    pub fn writes(&self) -> Vec<Vec<u8>> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Write { data, .. } => Some(data),
                _ => None,
            })
            .collect()
    }

    /// True when other is a clone of this device.
    pub fn same(&self, other: &FakeDevice) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    // The handler runs without the lock, so that it can use a clone of its own device
    fn call_control(&self, control: &ControlRequest) -> Result<Vec<u8>, UsbError> {
        let mut handler =
            std::mem::replace(&mut self.state().control, Box::new(|_| Ok(Vec::new())));
        let reply = handler(control);
        self.state().control = handler;
        reply
    }

    fn record(&self, call: Call) {
        self.state().calls.push(call);
    }
}

impl UsbDevice for FakeDevice {
    fn info(&self) -> DeviceInfo {
        self.state().info
    }

    fn read_string(&mut self, index: u8) -> Result<String, UsbError> {
        self.state()
            .strings
            .get(&index)
            .cloned()
            .unwrap_or(Err(UsbError::Pipe))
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
        self.record(Call::ControlIn {
            request_type,
            request,
            value,
            index,
            length,
            timeout_ms,
        });
        let control = ControlRequest {
            request_type,
            request,
            value,
            index,
            length,
            data: Vec::new(),
        };
        let mut reply = self.call_control(&control)?;
        reply.truncate(length.into());
        Ok(reply)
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
        self.record(Call::ControlOut {
            request_type,
            request,
            value,
            index,
            data: data.to_vec(),
            timeout_ms,
        });
        let control = ControlRequest {
            request_type,
            request,
            value,
            index,
            length: 0,
            data: data.to_vec(),
        };
        self.call_control(&control)?;
        Ok(data.len())
    }

    fn write(&mut self, endpoint: u8, data: &[u8], _timeout_ms: u32) -> Result<usize, UsbError> {
        self.record(Call::Write {
            endpoint,
            data: data.to_vec(),
        });
        self.state().last_write = data.to_vec();
        Ok(data.len())
    }

    fn read(&mut self, endpoint: u8, size: usize, timeout_ms: u32) -> Result<Vec<u8>, UsbError> {
        self.record(Call::Read {
            endpoint,
            size,
            timeout_ms,
        });
        let request = self.state().last_write.clone();
        let mut handler = std::mem::replace(&mut self.state().read, Box::new(|_| Ok(Vec::new())));
        let reply = handler(&request);
        self.state().read = handler;
        let mut reply = reply?;
        reply.truncate(size);
        Ok(reply)
    }

    fn active_configuration(&mut self) -> Result<u8, UsbError> {
        Ok(self.state().configuration)
    }

    fn set_configuration(&mut self, configuration: u8) -> Result<(), UsbError> {
        self.record(Call::SetConfiguration(configuration));
        self.state().configuration = configuration;
        Ok(())
    }

    fn interface_of(&mut self, endpoint: u8) -> Result<Option<u8>, UsbError> {
        let state = self.state();
        Ok(state
            .interfaces
            .iter()
            .find(|(_, endpoints)| endpoints.contains(&endpoint))
            .map(|&(number, _)| number))
    }

    fn kernel_driver_active(&mut self, _interface: u8) -> Result<bool, UsbError> {
        Ok(self.state().kernel_driver)
    }

    fn detach_kernel_driver(&mut self, interface: u8) -> Result<(), UsbError> {
        self.record(Call::DetachKernelDriver(interface));
        self.state().kernel_driver = false;
        Ok(())
    }

    fn claim_interface(&mut self, interface: u8) -> Result<(), UsbError> {
        self.record(Call::Claim(interface));
        self.state().claim_error.map_or(Ok(()), Err)
    }

    fn release_interface(&mut self, interface: u8) -> Result<(), UsbError> {
        self.record(Call::Release(interface));
        Ok(())
    }

    fn close(&mut self) {
        self.record(Call::Close);
    }
}

/// A fake USB host with the given devices.
pub struct FakeUsb {
    devices: Arc<Mutex<Vec<FakeDevice>>>,
    error: Option<UsbError>,
}

/// A handle to the device list of a [`FakeUsb`]. A device handler can own a clone of it and change the list, for
/// example to enumerate the dongle again after a switch.
#[derive(Clone)]
pub struct FakeUsbHandle(Arc<Mutex<Vec<FakeDevice>>>);

impl FakeUsbHandle {
    /// The host lists these devices from now on.
    pub fn set_devices(&self, devices: &[FakeDevice]) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = devices.to_vec();
    }
}

impl FakeUsb {
    /// The host shares the state of the devices with the given clones.
    pub fn new(devices: &[FakeDevice]) -> FakeUsb {
        FakeUsb {
            devices: Arc::new(Mutex::new(devices.to_vec())),
            error: None,
        }
    }

    /// The host cannot list the devices.
    pub fn devices_error(self, error: UsbError) -> FakeUsb {
        FakeUsb {
            error: Some(error),
            ..self
        }
    }

    pub fn handle(&self) -> FakeUsbHandle {
        FakeUsbHandle(Arc::clone(&self.devices))
    }
}

impl Usb for FakeUsb {
    type Device = FakeDevice;

    fn devices(&self) -> Result<Vec<FakeDevice>, UsbError> {
        match self.error {
            Some(error) => Err(error),
            None => Ok(self
                .devices
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()),
        }
    }
}
