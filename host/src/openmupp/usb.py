# SPDX-License-Identifier: GPL-3.0-or-later
"""USB access to the probe: the USB IDs of the personalities and the bootloaders, the device search, the waits for
a device, and the switch request on EP0.

The functions get the pyusb module as the argument usb, so that the tests can give a fake module.
"""

import contextlib
import errno
import sys
import time
import types

# Personality name -> (code, ((VID, PID), ...)). "bootloader" is not a
# personality: its code starts openmupp-bootloader (0483:5740 on the STM32F1,
# 1209:0001 on the CH32V307) or the ROM DFU of the STM32H5 (0483:df11), and
# it has no switch command.
BOOTLOADER = "bootloader"
PERSONALITIES = {
    "versaloon": (0, ((0x0483, 0xA038),)),
    # 0403:9b3c: firmware before the pid.codes ID
    "cmsis-dap": (1, ((0x1209, 0x0001), (0x0403, 0x9B3C))),
    "wch-link": (2, ((0x1209, 0x0001), (0x1A86, 0x8010))),
    # 0483:3748 is the ST-Link/V2 ID (MUPP_SWIM_ST_USB_ID), shared with real probes: the product string tells them apart
    "swim": (3, ((0x1209, 0x0002), (0x0483, 0x3748))),
    BOOTLOADER: (0xB0, ((0x0483, 0x5740), (0x1209, 0x0001), (0x0483, 0xDF11))),
}

# Other devices use these USB IDs too (the pid.codes test ID, the real
# WCH-LinkE, the ST virtual COM port), and the cmsis-dap and wch-link
# personalities share the pid.codes test ID, so the product string must also
# match. Firmware before the OpenMUPP rename has the product "Versaloon
# WCH-Link". The key is (personality, VID, PID).
PRODUCT_STRINGS = {
    ("cmsis-dap", 0x1209, 0x0001): ("OpenMUPP CMSIS-DAP",),
    ("wch-link", 0x1209, 0x0001): ("OpenMUPP WCH-Link", "Versaloon WCH-Link"),
    ("wch-link", 0x1A86, 0x8010): ("OpenMUPP WCH-Link", "Versaloon WCH-Link", "WCH-Link"),
    ("swim", 0x1209, 0x0002): ("OpenMUPP ST-Link SWIM",),
    ("swim", 0x0483, 0x3748): ("OpenMUPP ST-Link SWIM",),
    (BOOTLOADER, 0x0483, 0x5740): ("Bootloader",),
    (BOOTLOADER, 0x1209, 0x0001): ("OpenMUPP Bootloader",),
}

# The WCH ID build has the product "WCH-Link" of the real WCH-LinkE, because
# probe-rs needs it. The manufacturer string tells the dongle from the real
# probe. The key is (personality, VID, PID, product).
MANUFACTURER_STRINGS = {
    ("wch-link", 0x1A86, 0x8010, "WCH-Link"): "OpenMUPP",
}

# The ROM DFU has its own serial number, not the chip UID of the firmware,
# so the wait for the bootloader skips the serial check for it. Limit: any
# STM32 in ROM DFU mode ends the wait, also another board.
NO_SERIAL_IDS = {(0x0483, 0xDF11)}

SWITCH_REQUEST_TYPE = 0x40  # vendor, host to device, recipient device
SWITCH_REQUEST = 0x0E
IDENTITY_REQUEST_TYPE = 0xC0  # vendor, device to host, recipient device
IDENTITY_REQUEST = 0x10
IDENTITY_LENGTH = 64
# The wValue of the switch request that resets the dongle (boot::resetCode)
RESET_CODE = 0xB1
OUT_ENDPOINT = 0x03
IN_ENDPOINT = 0x82
LIBUSB_ERROR_PIPE = -9
LIBUSB_ERROR_ACCESS = -3
# libusb errors after which the request can have gone out: IO, NO_DEVICE,
# TIMEOUT. The dongle can disconnect before the status stage ends.
IN_PROGRESS_ERRORS = {
    -1: errno.EIO,
    -4: errno.ENODEV,
    -7: errno.ETIMEDOUT,
}
TIMEOUT_MS = 1000
ENUMERATION_TIMEOUT_S = 10.0


UNKNOWN = "unknown"


def personality_of(vid, pid):
    """The personality name of a VID:PID, or None when it is unknown or shared."""
    names = [name for name, (_code, ids) in PERSONALITIES.items() if (vid, pid) in ids]
    return names[0] if len(names) == 1 else None


def is_access_denied(error):
    """True when a USBError is a missing permission (EACCES)."""
    return getattr(error, "errno", None) == errno.EACCES or getattr(error, "backend_error_code", None) == LIBUSB_ERROR_ACCESS


def is_stall(error):
    """True when a USBError is a stall (EPIPE) of the device."""
    return error.errno == errno.EPIPE or getattr(error, "backend_error_code", None) == LIBUSB_ERROR_PIPE


def can_be_in_progress(error):
    """True when the request can have gone out after this USBError."""
    code = getattr(error, "backend_error_code", None)
    return code in IN_PROGRESS_ERRORS or error.errno in IN_PROGRESS_ERRORS.values()


def import_usb():
    """The pyusb module, with the libusb of libusb-package when it is installed."""
    try:
        import usb.core
        import usb.util
    except ImportError:
        sys.exit("pyusb is missing: install the pyusb package")
    try:
        import libusb_package
    except ImportError:
        return usb
    # libusb-package has the libusb DLL for Windows. Without its own library, it uses the libusb of the system.
    return types.SimpleNamespace(core=types.SimpleNamespace(USBError=usb.core.USBError, NoBackendError=usb.core.NoBackendError, find=libusb_package.find), util=usb.util)


def get_string(usb, device, index):
    """A string descriptor of the device, or None when the host cannot read it."""
    try:
        return usb.util.get_string(device, index)
    except (usb.core.USBError, ValueError, NotImplementedError):
        return None


def find_devices(usb, serial=None, any_serial_ids=(), usb_id=None, unreadable=None):
    """(personality, device) for each dongle, optionally with one serial number.

    The devices with an ID in any_serial_ids match each serial number.
    usb_id = (VID, PID) selects the devices with this ID, without the product
    string check; the personality is "unknown" for an ID that is not known.
    The list unreadable gets each device whose product string the host cannot
    read: it can be a dongle without access.
    """
    if usb_id is None:
        candidates = [(name, vid, pid) for name, (_code, ids) in PERSONALITIES.items() for vid, pid in ids]
    else:
        candidates = [(personality_of(*usb_id) or UNKNOWN, *usb_id)]
    result = []
    for name, vid, pid in candidates:
        for device in usb.core.find(find_all=True, idVendor=vid, idProduct=pid):
            products = PRODUCT_STRINGS.get((name, vid, pid))
            if products is not None and usb_id is None:
                found = get_string(usb, device, device.iProduct)
                if found is None and unreadable is not None and device not in unreadable:
                    unreadable.append(device)
                if found not in products:
                    continue
                manufacturer = MANUFACTURER_STRINGS.get((name, vid, pid, found))
                if manufacturer is not None and get_string(usb, device, device.iManufacturer) != manufacturer:
                    continue
            if serial is not None and (vid, pid) not in any_serial_ids:
                found = get_string(usb, device, device.iSerialNumber)
                if found != serial:
                    if found is None and unreadable is not None and device not in unreadable:
                        unreadable.append(device)
                    continue
            result.append((name, device))
    return result


def wait_for(usb, target, serial, timeout_s):
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        any_serial_ids = NO_SERIAL_IDS if target == BOOTLOADER else ()
        if any(name == target for name, _ in find_devices(usb, serial, any_serial_ids)):
            return True
        time.sleep(0.2)
    return False


def wait_for_reset(usb, serial, usb_id, location, timeout_s):
    """The name of the dongle with this serial number at a USB address other than location, or None after the timeout."""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        for name, device in find_devices(usb, serial, usb_id=usb_id):
            if (device.bus, device.address) != location:
                return name
        time.sleep(0.2)
    return None


def send_ep0_request(usb, device, code):
    """Sends the switch request on EP0 with this code in wValue.

    Returns True when the firmware accepted it, or when the result is not
    known and the switch can be in progress. Returns False on a stall.
    Raises usb.core.USBError when the request did not go out.
    """
    try:
        device.ctrl_transfer(SWITCH_REQUEST_TYPE, SWITCH_REQUEST, code, 0, None, TIMEOUT_MS)
    except usb.core.USBError as error:
        if is_stall(error):
            return False
        if not can_be_in_progress(error):
            raise
        # The request can have gone out, so the switch can be in progress:
        # wait for the target device.
        print("No status stage (%s), waiting for the device" % error, file=sys.stderr)
    return True


def interface_of(device, endpoint):
    """The number of the interface with this endpoint address in the active configuration, or None."""
    for interface in device.get_active_configuration():
        if any(e.bEndpointAddress == endpoint for e in interface):
            return interface.bInterfaceNumber
    return None


@contextlib.contextmanager
def claimed_interface(usb, device, interface=None):
    """Claims an interface for the commands in the with block.

    The default is the interface with OUT_ENDPOINT: CMSIS-DAP v2 is interface 1 when the ST-Link interface
    (MUPP_CMSIS_DAP_SWIM) or the HID interface (MUPP_AVR_USB_ID=medbg) is interface 0. Without OUT_ENDPOINT,
    it is interface 0.
    """
    if interface is None:
        interface = interface_of(device, OUT_ENDPOINT)
        if interface is None:
            interface = 0
    try:
        if device.is_kernel_driver_active(interface):
            device.detach_kernel_driver(interface)
    except (NotImplementedError, usb.core.USBError):
        pass
    try:
        usb.util.claim_interface(device, interface)
        yield
    finally:
        try:
            usb.util.release_interface(device, interface)
        except usb.core.USBError:
            pass
