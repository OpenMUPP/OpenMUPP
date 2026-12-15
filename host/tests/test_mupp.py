# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of the mupp command and its modules. They need no pyusb and no hardware.

Run: pytest host
"""

import argparse
import contextlib
import errno
import io
import json
import sys
import types
import unittest
from unittest import mock

from openmupp import cli, probe
from openmupp import usb as usbio


class PersonalityOfTest(unittest.TestCase):
    def test_known_ids(self):
        self.assertEqual(usbio.personality_of(0x0483, 0xA038), "versaloon")
        self.assertEqual(usbio.personality_of(0x1A86, 0x8010), "wch-link")

    def test_legacy_cmsis_dap_id(self):
        self.assertEqual(usbio.personality_of(0x0403, 0x9B3C), "cmsis-dap")

    def test_swim_ids(self):
        self.assertEqual(usbio.personality_of(0x1209, 0x0002), "swim")
        self.assertEqual(usbio.personality_of(0x0483, 0x3748), "swim")
        self.assertEqual(usbio.PERSONALITIES["swim"][0], 3)

    def test_shared_id_is_unknown(self):
        self.assertIsNone(usbio.personality_of(0x1209, 0x0001))

    def test_bootloader_id(self):
        self.assertEqual(usbio.personality_of(0x0483, 0x5740), "bootloader")
        self.assertEqual(usbio.personality_of(0x0483, 0xDF11), "bootloader")

    def test_unknown_id(self):
        self.assertIsNone(usbio.personality_of(0x0483, 0x5741))


class SwitchRequestTest(unittest.TestCase):
    def test_versaloon_sends_switch_personality(self):
        self.assertEqual(probe.switch_request("versaloon", "cmsis-dap"), bytes([0x0E, 0x01]))

    def test_cmsis_dap_sends_vendor0(self):
        self.assertEqual(probe.switch_request("cmsis-dap", "versaloon"), bytes([0x80, 0x00]))

    def test_code_of_wch_link(self):
        self.assertEqual(probe.switch_request("versaloon", "wch-link"), bytes([0x0E, 0x02]))
        self.assertEqual(probe.switch_request("cmsis-dap", "wch-link"), bytes([0x80, 0x02]))

    def test_code_of_swim(self):
        self.assertEqual(probe.switch_request("versaloon", "swim"), bytes([0x0E, 0x03]))
        self.assertEqual(probe.switch_request("cmsis-dap", "swim"), bytes([0x80, 0x03]))

    def test_bootloader_code(self):
        self.assertEqual(probe.switch_request("cmsis-dap", "bootloader"), bytes([0x80, 0xB0]))

    def test_versaloon_sends_fw_update_for_the_bootloader(self):
        self.assertEqual(probe.switch_request("versaloon", "bootloader"), bytes([0x0F, 0xAA]))

    def test_wch_link_has_no_command(self):
        with self.assertRaises(probe.ProbeError):
            probe.switch_request("wch-link", "versaloon")


class CheckReplyTest(unittest.TestCase):
    def test_versaloon_accepted(self):
        probe.check_reply("versaloon", [0x00])

    def test_versaloon_refused(self):
        with self.assertRaisesRegex(probe.ProbeError, "one personality"):
            probe.check_reply("versaloon", [0x01])

    def test_versaloon_wrong_size(self):
        with self.assertRaises(probe.ProbeError):
            probe.check_reply("versaloon", [])

    def test_bootloader_refused(self):
        with self.assertRaisesRegex(probe.ProbeError, "no bootloader entry"):
            probe.check_reply("versaloon", [0x01], "bootloader")
        with self.assertRaisesRegex(probe.ProbeError, "status 255.*no bootloader entry"):
            probe.check_reply("cmsis-dap", [0x80, 0xFF], "bootloader")

    def test_cmsis_dap_accepted(self):
        probe.check_reply("cmsis-dap", [0x80, 0x00])

    def test_cmsis_dap_refused(self):
        with self.assertRaisesRegex(probe.ProbeError, "refused .*status 255.*one personality.*wch-link"):
            probe.check_reply("cmsis-dap", [0x80, 0xFF], "wch-link")

    def test_cmsis_dap_invalid(self):
        with self.assertRaisesRegex(probe.ProbeError, "one personality"):
            probe.check_reply("cmsis-dap", [0xFF])

    def test_cmsis_dap_other_response(self):
        with self.assertRaises(probe.ProbeError):
            probe.check_reply("cmsis-dap", [0x00, 0x00])


class FakeUsbError(Exception):
    def __init__(self, strerror, error_code=None, errno_=None):
        super().__init__(strerror)
        self.backend_error_code = error_code
        self.errno = errno_


class FakeNoBackendError(ValueError):
    pass


def stall():
    return FakeUsbError("Pipe error", -9, errno.EPIPE)


class FakeInterface(list):
    """An interface descriptor of pyusb: a list of endpoints."""

    def __init__(self, number, endpoints):
        super().__init__(types.SimpleNamespace(bEndpointAddress=address) for address in endpoints)
        self.bInterfaceNumber = number


# Interface 0 has the bulk endpoints of CMSIS-DAP v2 (or Versaloon)
DAP_LAYOUT = ((0, (0x03, 0x82)),)
# MUPP_CMSIS_DAP_SWIM: the ST-Link interface is interface 0, CMSIS-DAP v2 is interface 1 (docs/swim.md)
SWIM_LAYOUT = ((0, (0x81, 0x02)), (1, (0x03, 0x82, 0x86)), (2, (0x87,)), (3, (0x04, 0x84)), (4, (0x05, 0x85)))


class FakeDevice:
    """A dongle. ctrl_error and reply select how it answers. interfaces is ((number, endpoints), ...)."""

    def __init__(self, vid, pid, product="", serial="SN1", ctrl_error=None, reply=None, manufacturer="OpenMUPP", claim_error=None, ctrl_reply=b"", interfaces=DAP_LAYOUT):
        self.idVendor = vid
        self.idProduct = pid
        self.iManufacturer = 1
        self.iProduct = 2
        self.iSerialNumber = 3
        self.bus = 1
        self.address = 7
        self.strings = {1: manufacturer, 2: product, 3: serial}
        self.ctrl_error = ctrl_error
        self.ctrl_reply = ctrl_reply
        self.reply = reply
        self.claim_error = claim_error
        self.interfaces = interfaces
        self.interface_calls = []
        self.claimed = []
        self.ctrl_transfers = []
        self.writes = []
        self.read_timeouts = []

    def ctrl_transfer(self, *args):
        self.ctrl_transfers.append(args)
        if self.ctrl_error is not None:
            raise self.ctrl_error
        return self.ctrl_reply

    def get_active_configuration(self):
        return [FakeInterface(number, endpoints) for number, endpoints in self.interfaces]

    def is_kernel_driver_active(self, _interface):
        return False

    def write(self, endpoint, data, _timeout):
        self.writes.append((endpoint, bytes(data)))

    def read(self, _endpoint, _size, timeout):
        self.read_timeouts.append(timeout)
        if self.reply is None:
            raise FakeUsbError("Operation timed out", -7, errno.ETIMEDOUT)
        # A function gives the reply to the last request
        if callable(self.reply):
            return self.reply(self.writes[-1][1])
        return self.reply


def get_string(device, index):
    value = device.strings[index]
    if isinstance(value, Exception):
        raise value
    return value


def fake_claim(device, interface):
    device.interface_calls.append("claim")
    device.claimed.append(interface)
    if device.claim_error is not None:
        raise device.claim_error


def fake_usb(devices):
    """A module like pyusb that finds the given devices."""
    usb = types.SimpleNamespace()

    def find(find_all, idVendor, idProduct):
        return [d for d in devices if (d.idVendor, d.idProduct) == (idVendor, idProduct)]

    usb.core = types.SimpleNamespace(USBError=FakeUsbError, NoBackendError=FakeNoBackendError, find=find)
    usb.util = types.SimpleNamespace(
        get_string=get_string,
        claim_interface=fake_claim,
        release_interface=lambda device, interface: device.interface_calls.append("release"),
        dispose_resources=lambda device: device.interface_calls.append("dispose"),
    )
    return usb


class FindDevicesTest(unittest.TestCase):
    def test_wch_link_needs_the_product_string(self):
        ours = FakeDevice(0x1209, 0x0001, "OpenMUPP WCH-Link")
        dap = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP")
        old = FakeDevice(0x1209, 0x0001, "Versaloon WCH-Link")
        other = FakeDevice(0x1209, 0x0001, "Some test device")
        real = FakeDevice(0x1A86, 0x8010, "WCH-Link", manufacturer="wch.cn")
        ours_wch_id = FakeDevice(0x1A86, 0x8010, "OpenMUPP WCH-Link")
        ours_probe_rs = FakeDevice(0x1A86, 0x8010, "WCH-Link")
        found = usbio.find_devices(fake_usb([ours, dap, old, other, real, ours_wch_id, ours_probe_rs]))
        self.assertEqual(
            found,
            [("cmsis-dap", dap), ("wch-link", ours), ("wch-link", old), ("wch-link", ours_wch_id), ("wch-link", ours_probe_rs)],
        )

    def test_swim_needs_the_product_string(self):
        ours = FakeDevice(0x1209, 0x0002, "OpenMUPP ST-Link SWIM")
        st_link = FakeDevice(0x0483, 0x3748, "STM32 STLink")
        ours_st_id = FakeDevice(0x0483, 0x3748, "OpenMUPP ST-Link SWIM")
        self.assertEqual(usbio.find_devices(fake_usb([ours, st_link, ours_st_id])), [("swim", ours), ("swim", ours_st_id)])

    def test_unreadable_product_string(self):
        for error in (FakeUsbError("Access denied", -3, errno.EACCES), NotImplementedError("not supported"), ValueError()):
            device = FakeDevice(0x1209, 0x0001, error)
            self.assertEqual(usbio.find_devices(fake_usb([device])), [])

    def test_unreadable_serial(self):
        device = FakeDevice(0x0483, 0xA038, serial=NotImplementedError("not supported"))
        self.assertEqual(usbio.find_devices(fake_usb([device])), [("versaloon", device)])
        self.assertEqual(usbio.find_devices(fake_usb([device]), "A"), [])

    def test_bootloader_needs_the_product_string(self):
        ours = FakeDevice(0x0483, 0x5740, "Bootloader")
        other = FakeDevice(0x0483, 0x5740, "STM32 Virtual ComPort")
        self.assertEqual(usbio.find_devices(fake_usb([ours, other])), [("bootloader", ours)])

    def test_dfu_bootloader_shares_the_test_id(self):
        # The DFU bootloader of OpenMUPP v1 has the pid.codes test ID of the firmware
        bootloader = FakeDevice(0x1209, 0x0001, "OpenMUPP Bootloader")
        dap = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP")
        self.assertEqual(usbio.find_devices(fake_usb([bootloader, dap])), [("cmsis-dap", dap), ("bootloader", bootloader)])

    def test_rom_dfu_needs_no_product_string(self):
        dfu = FakeDevice(0x0483, 0xDF11, "DFU in FS Mode", serial="ROM")
        self.assertEqual(usbio.find_devices(fake_usb([dfu])), [("bootloader", dfu)])

    def test_rom_dfu_has_a_strict_serial_check(self):
        # Another STM32 board in ROM DFU mode does not hide the selected dongle
        ours = FakeDevice(0x0483, 0xA038, serial="SN1")
        dfu = FakeDevice(0x0483, 0xDF11, serial="ROM")
        self.assertEqual(usbio.find_devices(fake_usb([ours, dfu]), "SN1"), [("versaloon", ours)])
        self.assertEqual(usbio.find_devices(fake_usb([ours, dfu]), "SN1", usbio.NO_SERIAL_IDS), [("versaloon", ours), ("bootloader", dfu)])

    def test_unreadable_product_string_is_listed(self):
        denied = FakeDevice(0x1209, 0x0001, FakeUsbError("Access denied", -3, errno.EACCES))
        other = FakeDevice(0x1209, 0x0001, "Some test device")
        unreadable = []
        self.assertEqual(usbio.find_devices(fake_usb([denied, other]), unreadable=unreadable), [])
        self.assertEqual(unreadable, [denied])

    def test_usb_id_needs_no_product_string(self):
        other = FakeDevice(0x1209, 0x0001, "Some test device")
        denied = FakeDevice(0x1209, 0x0001, FakeUsbError("Access denied", -3, errno.EACCES))
        unreadable = []
        found = usbio.find_devices(fake_usb([other, denied]), usb_id=(0x1209, 0x0001), unreadable=unreadable)
        self.assertEqual(found, [("unknown", other), ("unknown", denied)])
        self.assertEqual(unreadable, [])

    def test_usb_id_selects_only_this_id(self):
        a = FakeDevice(0x0483, 0xA038)
        custom = FakeDevice(0x1234, 0x5678)
        self.assertEqual(usbio.find_devices(fake_usb([a, custom]), usb_id=(0x1234, 0x5678)), [("unknown", custom)])

    def test_serial(self):
        a = FakeDevice(0x0483, 0xA038, serial="A")
        b = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="B")
        self.assertEqual(usbio.find_devices(fake_usb([a, b]), "B"), [("cmsis-dap", b)])


class ImportUsbTest(unittest.TestCase):
    def modules(self, with_libusb_package):
        core = types.ModuleType("usb.core")
        core.USBError = FakeUsbError
        core.NoBackendError = FakeNoBackendError
        core.find = lambda **kwargs: "pyusb"
        util = types.ModuleType("usb.util")
        package = types.ModuleType("usb")
        package.core, package.util = core, util
        modules = {"usb": package, "usb.core": core, "usb.util": util, "libusb_package": None}
        if with_libusb_package:
            modules["libusb_package"] = types.SimpleNamespace(find=lambda **kwargs: "libusb-package")
        return modules

    def test_find_uses_libusb_package(self):
        with mock.patch.dict(sys.modules, self.modules(True)):
            usb = usbio.import_usb()
        self.assertEqual(usb.core.find(find_all=True), "libusb-package")
        self.assertIs(usb.core.USBError, FakeUsbError)
        self.assertIs(usb.core.NoBackendError, FakeNoBackendError)

    def test_without_libusb_package(self):
        with mock.patch.dict(sys.modules, self.modules(False)):
            usb = usbio.import_usb()
        self.assertEqual(usb.core.find(find_all=True), "pyusb")


class ParseUsbIdTest(unittest.TestCase):
    def test_hex(self):
        self.assertEqual(cli.parse_usb_id("1209:0001"), (0x1209, 1))
        self.assertEqual(cli.parse_usb_id("1A86:8010"), (0x1A86, 0x8010))

    def test_bad_text(self):
        for text in ("1209", "1209:", "xyz:1", "1:2:3", "10000:1"):
            with self.assertRaises(argparse.ArgumentTypeError):
                cli.parse_usb_id(text)


class CommandShowTest(unittest.TestCase):
    def show(self, devices, usb_id=None):
        args = argparse.Namespace(serial=None, id=usb_id, active=None)
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.command_show(fake_usb(devices), args)
        return result, stdout.getvalue(), stderr.getvalue()

    def test_unreadable_device_is_reported(self):
        denied = FakeDevice(0x1209, 0x0001, FakeUsbError("Access denied", -3, errno.EACCES))
        result, out, err = self.show([denied])
        self.assertEqual(result, 1)
        self.assertIn("No dongle found", out)
        self.assertIn("1209:0001 on bus 1 address 7", err)

    def test_report_next_to_a_found_dongle(self):
        denied = FakeDevice(0x1209, 0x0001, FakeUsbError("Access denied", -3, errno.EACCES))
        result, out, err = self.show([FakeDevice(0x0483, 0xA038), denied])
        self.assertEqual(result, 0)
        self.assertIn("versaloon  0483:a038", out)
        self.assertIn("1209:0001 on bus 1 address 7", err)

    def test_unknown_id(self):
        result, out, _ = self.show([FakeDevice(0x1234, 0x5678)], (0x1234, 0x5678))
        self.assertEqual(result, 0)
        self.assertIn("unknown  1234:5678", out)


    def test_identity(self):
        device = FakeDevice(0x0483, 0xA038, ctrl_reply=IDENTITY_REPLY)
        result, out, _ = self.show([device])
        self.assertEqual(result, 0)
        self.assertEqual(device.ctrl_transfers, [(0xC0, 0x10, 0, 0, 64, usbio.TIMEOUT_MS)])
        self.assertIn("board stlinkv21, image app-8k, personalities versaloon+cmsis-dap, version v0.13.0", out)

    def test_identity_stall_of_old_firmware(self):
        result, out, _ = self.show([FakeDevice(0x0483, 0xA038, ctrl_error=stall())])
        self.assertEqual(result, 0)
        self.assertIn("no identity (firmware from before the identity request)", out)

    def test_no_identity_request_to_the_bootloader(self):
        device = FakeDevice(0x0483, 0xDF11)
        result, _, _ = self.show([device])
        self.assertEqual(result, 0)
        self.assertEqual(device.ctrl_transfers, [])


# Format 1: app-8k, active CMSIS-DAP, Versaloon and CMSIS-DAP in the image
IDENTITY_REPLY = bytes([1, 1, 1, 0x03, 9]) + b"stlinkv21" + bytes([7]) + b"v0.13.0"


class ParseIdentityTest(unittest.TestCase):
    def test_fields(self):
        self.assertEqual(
            probe.parse_identity(IDENTITY_REPLY),
            {"format": 1, "image": "app-8k", "active": "cmsis-dap", "personalities": ["versaloon", "cmsis-dap"], "board": "stlinkv21", "version": "v0.13.0"},
        )

    def test_later_format_with_more_fields(self):
        identity = probe.parse_identity(bytes([2]) + IDENTITY_REPLY[1:] + b"\x05\x06")
        self.assertEqual((identity["format"], identity["board"], identity["version"]), (2, "stlinkv21", "v0.13.0"))

    def test_unknown_codes(self):
        identity = probe.parse_identity(bytes([1, 9, 5, 0x24, 1]) + b"x" + bytes([0]))
        self.assertEqual(identity["image"], "image type 9")
        self.assertEqual(identity["active"], "code 5")
        self.assertEqual(identity["personalities"], ["wch-link", "code 5"])

    def test_bad_replies(self):
        for reply in (b"", bytes([0, 1, 1, 3, 0, 0]), IDENTITY_REPLY[:-1], IDENTITY_REPLY[:13]):
            with self.assertRaises(probe.ProbeError):
                probe.parse_identity(reply)


class MainTest(unittest.TestCase):
    def test_active_needs_an_unknown_id(self):
        for argv in (["--active", "wch-link", "show"], ["--id", "0483:a038", "--active", "wch-link", "show"]):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                cli.main(argv)


class WaitForTest(unittest.TestCase):
    def test_bootloader_wait_skips_the_serial_of_the_rom_dfu(self):
        dfu = FakeDevice(0x0483, 0xDF11, serial="ROM")
        self.assertTrue(usbio.wait_for(fake_usb([dfu]), "bootloader", "SN1", 1.0))

    def test_other_waits_check_the_serial(self):
        device = FakeDevice(0x0483, 0xA038, serial="ROM")
        self.assertFalse(usbio.wait_for(fake_usb([device]), "versaloon", "SN1", 0.0))


class CommandSwitchTest(unittest.TestCase):
    def setUp(self):
        self.waited = []
        self.wait_result = True
        original = cli.wait_for

        def wait_for(_usb, target, serial, _timeout_s):
            self.waited.append((target, serial))
            return self.wait_result

        cli.wait_for = wait_for
        self.addCleanup(setattr, cli, "wait_for", original)

    def switch(self, device, target, usb_id=None, active=None):
        args = argparse.Namespace(serial=None, personality=target, id=usb_id, active=active)
        stderr = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(stderr):
            result = cli.command_switch(fake_usb([device]), args)
        self.stderr = stderr.getvalue()
        return result

    def test_ep0_request(self):
        device = FakeDevice(0x0483, 0xA038)
        self.assertEqual(self.switch(device, "wch-link"), 0)
        self.assertEqual(device.ctrl_transfers, [(0x40, 0x0E, 2, 0, None, usbio.TIMEOUT_MS)])
        self.assertEqual(device.writes, [])
        self.assertEqual(self.waited, [("wch-link", "SN1")])

    def test_ep0_request_from_wch_link(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP WCH-Link")
        self.assertEqual(self.switch(device, "cmsis-dap"), 0)
        self.assertEqual(device.ctrl_transfers, [(0x40, 0x0E, 1, 0, None, usbio.TIMEOUT_MS)])
        self.assertEqual(self.waited, [("cmsis-dap", "SN1")])

    def test_ep0_no_status_stage_waits(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_error=FakeUsbError("No such device", -4, errno.ENODEV))
        self.assertEqual(self.switch(device, "versaloon"), 0)
        self.assertEqual(device.writes, [])
        self.assertEqual(self.waited, [("versaloon", "SN1")])

    def test_ep0_timeout_and_io_error_wait(self):
        for error in (FakeUsbError("Operation timed out", -7, errno.ETIMEDOUT), FakeUsbError("Input/Output Error", -1, errno.EIO)):
            self.waited = []
            device = FakeDevice(0x0483, 0xA038, ctrl_error=error)
            self.assertEqual(self.switch(device, "cmsis-dap"), 0)
            self.assertEqual(device.writes, [])
            self.assertEqual(self.waited, [("cmsis-dap", "SN1")])

    def test_ep0_other_errors_fail(self):
        errors = (
            FakeUsbError("Access denied", -3, errno.EACCES),
            FakeUsbError("Entity not found", -5, errno.ENOENT),
            FakeUsbError("Resource busy", -6, errno.EBUSY),
            NotImplementedError("Operation not supported"),
        )
        for error in errors:
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_error=error, reply=[0x80, 0x00])
            self.assertEqual(self.switch(device, "versaloon"), 1)
            self.assertEqual(device.writes, [])
            self.assertEqual(self.waited, [])

    def test_stall_in_wch_link_is_a_refusal(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP WCH-Link", ctrl_error=stall())
        self.assertEqual(self.switch(device, "versaloon"), 1)
        self.assertEqual(device.writes, [])
        self.assertEqual(self.waited, [])
        self.assertIn("does not have the versaloon personality", self.stderr)
        self.assertEqual(self.switch(device, "bootloader"), 1)
        self.assertIn("no bootloader entry", self.stderr)

    def test_stall_in_swim_is_a_refusal(self):
        device = FakeDevice(0x1209, 0x0002, "OpenMUPP ST-Link SWIM", ctrl_error=stall())
        self.assertEqual(self.switch(device, "cmsis-dap"), 1)
        self.assertEqual(device.writes, [])
        self.assertEqual(self.waited, [])
        self.assertIn("refused the switch", self.stderr)
        self.assertNotIn("no switch command", self.stderr)

    def test_bootloader_not_found_gives_the_udev_hint(self):
        self.wait_result = False
        self.assertEqual(self.switch(FakeDevice(0x0483, 0xA038), "bootloader"), 1)
        self.assertIn("70-openmupp-bootloader.rules", self.stderr)

    def test_fallback_versaloon(self):
        device = FakeDevice(0x0483, 0xA038, ctrl_error=stall(), reply=[0x00])
        self.assertEqual(self.switch(device, "cmsis-dap"), 0)
        self.assertEqual(device.writes, [(usbio.OUT_ENDPOINT, bytes([0x0E, 0x01]))])
        self.assertEqual(self.waited, [("cmsis-dap", "SN1")])

    def test_fallback_cmsis_dap(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_error=stall(), reply=[0x80, 0x00])
        self.assertEqual(self.switch(device, "versaloon"), 0)
        self.assertEqual(device.writes, [(usbio.OUT_ENDPOINT, bytes([0x80, 0x00]))])

    def test_fallback_backend_error_code_only(self):
        device = FakeDevice(0x0483, 0xA038, ctrl_error=FakeUsbError("Pipe error", -9), reply=[0x00])
        self.assertEqual(self.switch(device, "cmsis-dap"), 0)
        self.assertEqual(len(device.writes), 1)

    def test_fallback_refused(self):
        device = FakeDevice(0x0483, 0xA038, ctrl_error=stall(), reply=[0x01])
        self.assertEqual(self.switch(device, "cmsis-dap"), 1)
        self.assertEqual(self.waited, [])

    def test_fallback_no_reply_waits(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_error=stall(), reply=None)
        self.assertEqual(self.switch(device, "versaloon"), 0)
        self.assertEqual(self.waited, [("versaloon", "SN1")])

    def test_bootloader_ep0_request(self):
        for vid, pid, product in ((0x0483, 0xA038, ""), (0x1209, 0x0001, "OpenMUPP CMSIS-DAP"), (0x1209, 0x0001, "OpenMUPP WCH-Link")):
            self.waited = []
            device = FakeDevice(vid, pid, product)
            self.assertEqual(self.switch(device, "bootloader"), 0)
            self.assertEqual(device.ctrl_transfers, [(0x40, 0x0E, 0xB0, 0, None, usbio.TIMEOUT_MS)])
            self.assertEqual(device.writes, [])
            self.assertEqual(self.waited, [("bootloader", "SN1")])

    def test_bootloader_fallback_versaloon_sends_fw_update(self):
        device = FakeDevice(0x0483, 0xA038, ctrl_error=stall(), reply=[0x00])
        self.assertEqual(self.switch(device, "bootloader"), 0)
        self.assertEqual(device.writes, [(usbio.OUT_ENDPOINT, bytes([0x0F, 0xAA]))])
        self.assertEqual(self.waited, [("bootloader", "SN1")])

    def test_bootloader_fallback_cmsis_dap_refused(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_error=stall(), reply=[0xFF])
        self.assertEqual(self.switch(device, "bootloader"), 1)
        self.assertEqual(device.writes, [(usbio.OUT_ENDPOINT, bytes([0x80, 0xB0]))])
        self.assertEqual(self.waited, [])

    def test_no_switch_from_the_bootloader(self):
        device = FakeDevice(0x0483, 0x5740, "Bootloader")
        self.assertEqual(self.switch(device, "versaloon"), 1)
        self.assertEqual(device.ctrl_transfers, [])
        self.assertEqual(self.switch(device, "bootloader"), 0)

    def test_unreadable_device_is_reported(self):
        device = FakeDevice(0x1209, 0x0001, FakeUsbError("Access denied", -3, errno.EACCES))
        self.assertEqual(self.switch(device, "bootloader"), 1)
        self.assertIn("1209:0001 on bus 1 address 7", self.stderr)
        self.assertIn("70-openmupp", self.stderr)
        self.assertIn("No dongle found", self.stderr)

    def test_usb_id_switches_without_the_product_string(self):
        device = FakeDevice(0x1209, 0x0001, "Some test device")
        self.assertEqual(self.switch(device, "versaloon", usb_id=(0x1209, 0x0001)), 0)
        self.assertEqual(device.ctrl_transfers, [(0x40, 0x0E, 0, 0, None, usbio.TIMEOUT_MS)])

    def test_usb_id_without_access_gives_the_udev_hint(self):
        denied = FakeUsbError("Access denied", -3, errno.EACCES)
        device = FakeDevice(0x1209, 0x0001, denied, serial=denied, ctrl_error=denied)
        self.assertEqual(self.switch(device, "versaloon", usb_id=(0x1209, 0x0001)), 1)
        self.assertIn("70-openmupp", self.stderr)

    def test_usb_id_and_serial_report_the_unreadable_serial(self):
        denied = FakeUsbError("Access denied", -3, errno.EACCES)
        device = FakeDevice(0x1209, 0x0001, denied, serial=denied)
        args = argparse.Namespace(serial="SN1", id=(0x1209, 0x0001), active=None)
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            self.assertEqual(cli.command_show(fake_usb([device]), args), 1)
        self.assertIn("1209:0001 on bus 1 address 7", stderr.getvalue())
        self.assertIn("No dongle found", stdout.getvalue())

    def test_no_enumeration_reports_the_unreadable_target(self):
        self.wait_result = False
        denied = FakeUsbError("Access denied", -3, errno.EACCES)
        target = FakeDevice(0x1209, 0x0001, denied)
        usb = fake_usb([FakeDevice(0x0483, 0xA038), target])
        args = argparse.Namespace(serial=None, personality="wch-link", id=None, active=None)
        stderr = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(stderr):
            cli.command_switch(usb, args)
        self.assertIn("1209:0001 on bus 1 address 7", stderr.getvalue())

    def test_unknown_id_uses_the_ep0_request(self):
        device = FakeDevice(0x1234, 0x5678)
        self.assertEqual(self.switch(device, "cmsis-dap", usb_id=(0x1234, 0x5678)), 0)
        self.assertEqual(device.writes, [])

    def test_unknown_id_stall_needs_active(self):
        device = FakeDevice(0x1234, 0x5678, ctrl_error=stall(), reply=[0x00])
        self.assertEqual(self.switch(device, "cmsis-dap", usb_id=(0x1234, 0x5678)), 1)
        self.assertIn("--active", self.stderr)
        self.assertEqual(device.writes, [])

    def test_unknown_id_with_active(self):
        device = FakeDevice(0x1234, 0x5678, ctrl_error=stall(), reply=[0x00])
        self.assertEqual(self.switch(device, "cmsis-dap", usb_id=(0x1234, 0x5678), active="versaloon"), 0)
        self.assertEqual(device.writes, [(usbio.OUT_ENDPOINT, bytes([0x0E, 0x01]))])

    def test_no_enumeration(self):
        self.wait_result = False
        self.assertEqual(self.switch(FakeDevice(0x0483, 0xA038), "cmsis-dap"), 1)

    def test_active_personality(self):
        device = FakeDevice(0x0483, 0xA038)
        self.assertEqual(self.switch(device, "versaloon"), 0)
        self.assertEqual(device.ctrl_transfers, [])


class WaitForResetTest(unittest.TestCase):
    def test_waits_for_a_new_address(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP")
        self.assertIsNone(usbio.wait_for_reset(fake_usb([device]), "SN1", None, (1, 7), 0.0))
        device.address = 8
        self.assertEqual(usbio.wait_for_reset(fake_usb([device]), "SN1", None, (1, 7), 1.0), "cmsis-dap")

    def test_checks_the_serial(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="SN2")
        device.address = 8
        self.assertIsNone(usbio.wait_for_reset(fake_usb([device]), "SN1", None, (1, 7), 0.0))


class CommandResetTest(unittest.TestCase):
    def setUp(self):
        self.waited = []
        self.wait_result = "cmsis-dap"
        original = cli.wait_for_reset

        def wait_for_reset(_usb, serial, usb_id, location, _timeout_s):
            self.waited.append((serial, usb_id, location))
            return self.wait_result

        cli.wait_for_reset = wait_for_reset
        self.addCleanup(setattr, cli, "wait_for_reset", original)

    def reset(self, devices, usb_id=None):
        args = argparse.Namespace(serial=None, id=usb_id, active=None)
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.command_reset(fake_usb(devices), args)
        self.stdout, self.stderr = stdout.getvalue(), stderr.getvalue()
        return result

    def test_sends_the_reset_code_and_waits(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP")
        self.assertEqual(self.reset([device]), 0)
        self.assertEqual(device.ctrl_transfers, [(0x40, 0x0E, 0xB1, 0, None, usbio.TIMEOUT_MS)])
        self.assertEqual(device.writes, [])
        self.assertEqual(self.waited, [("SN1", None, (1, 7))])
        self.assertIn("cmsis-dap personality", self.stdout)

    def test_works_in_each_personality(self):
        for vid, pid, product in ((0x0483, 0xA038, ""), (0x1209, 0x0001, "OpenMUPP WCH-Link")):
            device = FakeDevice(vid, pid, product)
            self.assertEqual(self.reset([device]), 0)
            self.assertEqual(device.ctrl_transfers, [(0x40, 0x0E, 0xB1, 0, None, usbio.TIMEOUT_MS)])

    def test_stall_is_old_firmware(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_error=stall())
        self.assertEqual(self.reset([device]), 1)
        self.assertIn("before the reset code", self.stderr)
        self.assertEqual(self.waited, [])

    def test_no_status_stage_waits(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_error=FakeUsbError("No such device", -4, errno.ENODEV))
        self.assertEqual(self.reset([device]), 0)
        self.assertEqual(len(self.waited), 1)

    def test_other_error_fails(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_error=FakeUsbError("Access denied", -3, errno.EACCES))
        self.assertEqual(self.reset([device]), 1)
        self.assertIn("udev", self.stderr)
        self.assertEqual(self.waited, [])

    def test_no_return_fails(self):
        self.wait_result = None
        self.assertEqual(self.reset([FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP")]), 1)
        self.assertIn("did not enumerate again", self.stderr)

    def test_needs_one_dongle(self):
        self.assertEqual(self.reset([]), 1)
        two = [FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial=s) for s in ("SN1", "SN2")]
        self.assertEqual(self.reset(two), 1)
        self.assertIn("--serial", self.stderr)
        self.assertEqual(two[0].ctrl_transfers + two[1].ctrl_transfers, [])

    def test_no_reset_of_the_bootloader(self):
        device = FakeDevice(0x0483, 0x5740, "Bootloader")
        self.assertEqual(self.reset([device]), 1)
        self.assertEqual(device.ctrl_transfers, [])

    def test_unknown_id_waits_with_the_id(self):
        device = FakeDevice(0x1234, 0x5678)
        self.assertEqual(self.reset([device], usb_id=(0x1234, 0x5678)), 0)
        self.assertEqual(self.waited, [("SN1", (0x1234, 0x5678), (1, 7))])


class BridgeRequestTest(unittest.TestCase):
    def test_modes(self):
        self.assertEqual(probe.bridge_request("on"), bytes([0x81, 0x01]))
        self.assertEqual(probe.bridge_request("off"), bytes([0x81, 0x00]))
        self.assertEqual(probe.bridge_request("auto"), bytes([0x81, 0x02]))
        self.assertEqual(probe.bridge_request("stored"), bytes([0x81, 0x03]))

    def test_store(self):
        self.assertEqual(probe.bridge_request("off", store=True), bytes([0x81, 0x80]))
        self.assertEqual(probe.bridge_request("on", store=True), bytes([0x81, 0x81]))
        self.assertEqual(probe.bridge_request("auto", store=True), bytes([0x81, 0x82]))


class BridgeCheckReplyTest(unittest.TestCase):
    def test_done(self):
        probe.check_bridge_reply([0x81, 0x00])

    def test_no_bridge(self):
        with self.assertRaisesRegex(probe.ProbeError, "no RISC-V bridge"):
            probe.check_bridge_reply([0xFF])

    def test_refused(self):
        with self.assertRaisesRegex(probe.ProbeError, "status 255"):
            probe.check_bridge_reply([0x81, 0xFF])

    def test_other_response(self):
        for reply in ([], [0x80, 0x00], [0x81]):
            with self.assertRaises(probe.ProbeError):
                probe.check_bridge_reply(reply)


class BridgeCommandTest(unittest.TestCase):
    def run_main(self, argv, devices):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.main(["bridge", *argv], fake_usb(devices))
        return result, stdout.getvalue(), stderr.getvalue()

    def test_on(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0x00])
        result, out, _ = self.run_main(["on"], [device])
        self.assertEqual(result, 0)
        self.assertEqual(device.writes, [(0x03, bytes([0x81, 0x01]))])
        self.assertIn("is on", out)

    def test_off(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0x00])
        self.assertEqual(self.run_main(["off"], [device])[0], 0)
        self.assertEqual(device.writes, [(0x03, bytes([0x81, 0x00]))])

    def test_auto(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0x00])
        result, out, _ = self.run_main(["auto"], [device])
        self.assertEqual(result, 0)
        self.assertEqual(device.writes, [(0x03, bytes([0x81, 0x02]))])
        self.assertIn("is auto", out)

    def test_store_option(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0x00])
        result, out, _ = self.run_main(["off", "--store"], [device])
        self.assertEqual(result, 0)
        self.assertEqual(device.writes, [(0x03, bytes([0x81, 0x80]))])
        self.assertIn("is off, stored", out)

    def test_store_of_stored(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0x00])
        with self.assertRaises(SystemExit):
            self.run_main(["stored", "--store"], [device])
        self.assertEqual(device.writes, [])

    def test_store_of_status(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0x00])
        with self.assertRaises(SystemExit):
            self.run_main(["status", "--store"], [device])
        self.assertEqual(device.writes, [])

    def test_status(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0x00, 0x02, 0x00, 0x01])
        result, out, _ = self.run_main(["status"], [device])
        self.assertEqual(result, 0)
        self.assertEqual(device.writes, [(0x03, bytes([0x81, 0x04]))])
        self.assertEqual(out, "The RISC-V bridge is auto (emulated TAP), stored off\n")

    def test_status_of_old_firmware(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0xFF])
        result, out, _ = self.run_main(["status"], [device])
        self.assertEqual(result, 1)
        self.assertIn("update it", out)

    def test_status_without_bridge(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0xFF])
        result, out, _ = self.run_main(["status"], [device])
        self.assertEqual(result, 1)
        self.assertIn("no RISC-V bridge", out)

    def test_status_bad_reply(self):
        for reply in ([0x81, 0x00], [0x81, 0x00, 0x03, 0x00, 0x00], [0x80, 0x00, 0x00, 0x00, 0x00]):
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=reply)
            self.assertEqual(self.run_main(["status"], [device])[0], 1)

    def test_failed_store(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x81, 0xFF])
        result, _, err = self.run_main(["on", "--store"], [device])
        self.assertEqual(result, 1)
        self.assertIn("failed store", err)

    def test_image_without_bridge(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0xFF])
        result, _, err = self.run_main(["on"], [device])
        self.assertEqual(result, 1)
        self.assertIn("MUPP_CMSIS_DAP_RV_BRIDGE", err)

    def test_no_response(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=None)
        result, _, err = self.run_main(["on"], [device])
        self.assertEqual(result, 1)
        self.assertIn("No response", err)
        self.assertIn("not known", err)

    def test_only_cmsis_dap(self):
        versaloon = FakeDevice(0x0483, 0xA038)
        result, _, err = self.run_main(["on"], [versaloon])
        self.assertEqual(result, 1)
        self.assertIn("No dongle", err)
        self.assertEqual(versaloon.writes, [])

    def test_more_than_one(self):
        a = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="A", reply=[0x81, 0x00])
        b = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="B", reply=[0x81, 0x00])
        self.assertEqual(self.run_main(["on"], [a, b])[0], 1)
        self.assertEqual(self.run_main(["on", "--serial", "B"], [a, b])[0], 0)
        self.assertEqual(a.writes, [])
        self.assertEqual(len(b.writes), 1)


    def test_serial_before_the_command(self):
        a = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="A", reply=[0x81, 0x00])
        b = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="B", reply=[0x81, 0x00])
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            self.assertEqual(cli.main(["--serial", "B", "bridge", "on"], fake_usb([a, b])), 0)
        self.assertEqual(a.writes, [])

    def test_id_needs_active_for_a_shared_id(self):
        device = FakeDevice(0x1209, 0x0001, "Some test device", reply=[0x81, 0x00])
        result, _, err = self.run_main(["on", "--id", "1209:0001"], [device])
        self.assertEqual(result, 1)
        self.assertIn("select it with --active", err)
        self.assertEqual(device.writes, [])
        self.assertEqual(self.run_main(["on", "--id", "1209:0001", "--active", "cmsis-dap"], [device])[0], 0)
        self.assertEqual(device.writes, [(0x03, bytes([0x81, 0x01]))])


class PowerCheckReplyTest(unittest.TestCase):
    def test_done(self):
        probe.check_power_reply([0x82, 0x00, 0xE4, 0x0C])

    def test_old_firmware(self):
        with self.assertRaisesRegex(probe.ProbeError, "v0.13.0"):
            probe.check_power_reply([0xFF])

    def test_refused_shows_the_voltage(self):
        with self.assertRaisesRegex(probe.ProbeError, "refused the switch-on.* 3300 mV"):
            probe.check_power_reply([0x82, 0x01, 0xE4, 0x0C])

    def test_no_switch(self):
        with self.assertRaisesRegex(probe.ProbeError, "no power switch"):
            probe.check_power_reply([0x82, 0xFF, 0x00, 0x00])

    def test_other_response(self):
        for reply in ([], [0x81, 0x00, 0x00, 0x00], [0x82, 0x00], [0x82, 0x02, 0x00, 0x00]):
            with self.assertRaises(probe.ProbeError):
                probe.check_power_reply(reply)


class VppCheckReplyTest(unittest.TestCase):
    def test_done(self):
        probe.check_vpp_reply([0x85, 0x00, 0xE0, 0x2E, 0xE5, 0x2E, 0xC8, 0x2E])

    def test_old_firmware(self):
        with self.assertRaisesRegex(probe.ProbeError, "ID_DAP_Vendor5"):
            probe.check_vpp_reply([0xFF])

    def test_errors_show_the_senses(self):
        for status, text in ((1, "refused"), (2, "did not show the level"), (3, "short")):
            with self.assertRaisesRegex(probe.ProbeError, text + ".*VPP_SENSE 4600 mV, VPP_SENSE2 0 mV"):
                probe.check_vpp_reply([0x85, status, 0x00, 0x00, 0xF8, 0x11, 0x00, 0x00])

    def test_other_response(self):
        for reply in ([], [0x84] + [0] * 7, [0x85, 0x00, 0x00], [0x85, 0x04] + [0] * 6):
            with self.assertRaises(probe.ProbeError):
                probe.check_vpp_reply(reply)


class VppCommandTest(unittest.TestCase):
    def run_main(self, argv, devices):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.main(["vpp", *argv], fake_usb(devices))
        return result, stdout.getvalue(), stderr.getvalue()

    def test_on(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x85, 0x00, 0xE0, 0x2E, 0xE5, 0x2E, 0xC8, 0x2E])
        result, out, _ = self.run_main(["on", "12000"], [device])
        self.assertEqual(result, 0)
        self.assertEqual(device.writes, [(0x03, bytes([0x85, 0x01, 0xE0, 0x2E]))])
        # The switch-on can take 2 s
        self.assertEqual(device.read_timeouts, [probe.VPP_TIMEOUT_MS])
        self.assertIn("VPP: on at 12000 mV", out)
        self.assertIn("VPP_SENSE:  12005 mV", out)
        self.assertIn("VPP_SENSE2: 11976 mV", out)

    def test_off_and_status(self):
        for operation, code in (("off", 0), ("status", 2)):
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x85, 0x00, 0, 0, 0xF8, 0x11, 0, 0])
            result, out, _ = self.run_main([operation], [device])
            self.assertEqual(result, 0)
            self.assertEqual(device.writes, [(0x03, bytes([0x85, code]))])
            self.assertIn("VPP: off", out)
            self.assertIn("VPP_SENSE:  4600 mV", out)

    def test_refused(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x85, 0x01, 0, 0, 0, 0, 0, 0])
        result, out, err = self.run_main(["on", "14000"], [device])
        self.assertEqual(result, 1)
        self.assertEqual(out, "")
        self.assertIn("refused VPP", err)

    def test_level_only_with_on(self):
        for argv in (["on"], ["off", "5000"], ["status", "5000"], ["on", "70000"]):
            with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                cli.main(["vpp", *argv], fake_usb([]))


class PowerCommandTest(unittest.TestCase):
    def run_main(self, argv, devices):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.main(["power", *argv], fake_usb(devices))
        return result, stdout.getvalue(), stderr.getvalue()

    def test_operations(self):
        for operation, code in (("off", 0), ("on", 1), ("status", 2)):
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x82, 0x00, 0xE4, 0x0C])
            result, out, _ = self.run_main([operation], [device])
            self.assertEqual(result, 0)
            self.assertEqual(device.writes, [(0x03, bytes([0x82, code]))])
            self.assertIn("Target voltage: 3300 mV", out)

    def test_status_does_not_claim_a_switch(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x82, 0x00, 0x00, 0x00])
        self.assertNotIn("target power is", self.run_main(["status"], [device])[1])

    def test_refused(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x82, 0x01, 0xE4, 0x0C])
        result, out, err = self.run_main(["on"], [device])
        self.assertEqual(result, 1)
        self.assertEqual(out, "")
        self.assertIn("own supply", err)

    def test_fault_in_the_reply_of_on_and_off(self):
        # A short circuit trips the switch during the switch-on: the reply of "on" carries the fault report
        for operation, status in (("on", 0x00), ("on", 0x01), ("off", 0x00)):
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x82, status, 0x00, 0x00, 0x80])
            result, out, err = self.run_main([operation], [device])
            self.assertEqual(result, 1)
            self.assertEqual(out, "")
            self.assertIn("the target supply is off, a fault switched it off (target voltage 0 mV)", err)

    def test_interface_is_released_after_a_command(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x82, 0x00, 0xE4, 0x0C])
        self.run_main(["on"], [device])
        self.assertEqual(device.interface_calls, ["claim", "release", "dispose"])

    def test_interface_is_released_without_a_reply(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=None)
        self.run_main(["on"], [device])
        self.assertEqual(device.interface_calls, ["claim", "release", "dispose"])

    def test_claims_the_cmsis_dap_v2_interface(self):
        for interfaces, number in ((DAP_LAYOUT, 0), (SWIM_LAYOUT, 1), (((0, (0x81,)),), 0)):
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x82, 0x00, 0xE4, 0x0C], interfaces=interfaces)
            self.run_main(["on"], [device])
            self.assertEqual(device.claimed, [number])

    def test_failed_claim_gives_the_udev_hint(self):
        denied = FakeUsbError("Access denied", -3, errno.EACCES)
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", claim_error=denied)
        result, _, err = self.run_main(["on"], [device])
        self.assertEqual(result, 1)
        self.assertEqual(device.writes, [])
        self.assertEqual(device.interface_calls, ["claim", "release", "dispose"])
        self.assertIn("Cannot send", err)
        self.assertIn("70-openmupp", err)

    def test_only_cmsis_dap(self):
        versaloon = FakeDevice(0x0483, 0xA038)
        self.assertEqual(self.run_main(["on"], [versaloon])[0], 1)
        self.assertEqual(versaloon.writes, [])

    def test_no_response(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=None)
        result, _, err = self.run_main(["off"], [device])
        self.assertEqual(result, 1)
        self.assertIn("No response", err)
        self.assertIn("not known", err)


class UartCheckReplyTest(unittest.TestCase):
    def test_done(self):
        probe.check_uart_reply([0x86, 0x00, 0x01])

    def test_no_command(self):
        with self.assertRaisesRegex(probe.ProbeError, "UART_TX_DIR"):
            probe.check_uart_reply([0xFF])

    def test_other_response(self):
        for reply in ([], [0x84, 0x00, 0x00], [0x86, 0x00], [0x86, 0xFF, 0x00], [0x86, 0x00, 0x02]):
            with self.assertRaises(probe.ProbeError):
                probe.check_uart_reply(reply)


class UartCommandTest(unittest.TestCase):
    def run_main(self, argv, devices):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.main(["uart", *argv], fake_usb(devices))
        return result, stdout.getvalue(), stderr.getvalue()

    def test_modes(self):
        for mode, code, shown in (("normal", 0, "normal (two wires)"), ("single", 1, "single wire"), ("status", 2, "single wire")):
            reply = [0x86, 0x00, 0 if mode == "normal" else 1]
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=reply)
            result, out, _ = self.run_main([mode], [device])
            self.assertEqual(result, 0)
            self.assertEqual(device.writes, [(0x03, bytes([0x86, code]))])
            self.assertEqual(out, "UART mode: %s\n" % shown)

    def test_board_without_the_command(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0xFF])
        result, out, err = self.run_main(["single"], [device])
        self.assertEqual(result, 1)
        self.assertEqual(out, "")
        self.assertIn("ID_DAP_Vendor6", err)


class JtagModeRequestTest(unittest.TestCase):
    def test_modes(self):
        self.assertEqual(probe.jtag_mode_request("4-wire"), bytes([0x87, 0x00]))
        self.assertEqual(probe.jtag_mode_request("cjtag"), bytes([0x87, 0x01]))
        self.assertEqual(probe.jtag_mode_request("auto"), bytes([0x87, 0x02]))
        self.assertEqual(probe.jtag_mode_request("stored"), bytes([0x87, 0x03]))
        self.assertEqual(probe.jtag_mode_request("status"), bytes([0x87, 0x7F]))

    def test_store(self):
        self.assertEqual(probe.jtag_mode_request("4-wire", store=True), bytes([0x87, 0x80]))
        self.assertEqual(probe.jtag_mode_request("cjtag", store=True), bytes([0x87, 0x81]))
        self.assertEqual(probe.jtag_mode_request("auto", store=True), bytes([0x87, 0x82]))


class JtagModeCheckReplyTest(unittest.TestCase):
    def test_done(self):
        probe.check_jtag_mode_reply([0x87, 0x00, 0x01, 0x01])
        probe.check_jtag_mode_reply([0x87, 0x00, 0x02, 0xFF])

    def test_no_command(self):
        with self.assertRaisesRegex(probe.ProbeError, "ID_DAP_Vendor7"):
            probe.check_jtag_mode_reply([0xFF])

    def test_refused_shows_the_mode(self):
        with self.assertRaisesRegex(probe.ProbeError, "status 255.*now cJTAG"):
            probe.check_jtag_mode_reply([0x87, 0xFF, 0x01, 0x01])

    def test_other_response(self):
        for reply in ([], [0x86, 0x00, 0x00, 0x00], [0x87, 0x00, 0x00], [0x87, 0x00, 0x03, 0x00], [0x87, 0x00, 0x02, 0x02]):
            with self.assertRaises(probe.ProbeError):
                probe.check_jtag_mode_reply(reply)


class JtagModeCommandTest(unittest.TestCase):
    def run_main(self, argv, devices):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.main(["jtag-mode", *argv], fake_usb(devices))
        return result, stdout.getvalue(), stderr.getvalue()

    def test_modes(self):
        for argv, request, reply, shown in (
            (["4-wire"], 0x00, [0x87, 0x00, 0x00, 0x00], "4-wire"),
            (["cjtag"], 0x01, [0x87, 0x00, 0x01, 0x01], "cJTAG"),
            (["auto"], 0x02, [0x87, 0x00, 0x02, 0xFF], "auto (no port start yet)"),
            (["stored"], 0x03, [0x87, 0x00, 0x01, 0x01], "cJTAG"),
            (["status"], 0x7F, [0x87, 0x00, 0x02, 0x00], "auto (4-wire at the last port start)"),
            (["cjtag", "--store"], 0x81, [0x87, 0x00, 0x01, 0x01], "cJTAG, stored"),
        ):
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=reply)
            result, out, _ = self.run_main(argv, [device])
            self.assertEqual(result, 0)
            self.assertEqual(device.writes, [(0x03, bytes([0x87, request]))])
            self.assertEqual(out, "JTAG wire mode: %s\n" % shown)

    def test_store_needs_a_mode(self):
        for mode in ("stored", "status"):
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x87, 0x00, 0x00, 0x00])
            with self.assertRaises(SystemExit):
                self.run_main([mode, "--store"], [device])
            self.assertEqual(device.writes, [])

    def test_failed_store(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x87, 0xFF, 0x01, 0x01])
        result, out, err = self.run_main(["cjtag", "--store"], [device])
        self.assertEqual(result, 1)
        self.assertEqual(out, "")
        self.assertIn("failed store", err)

    def test_board_without_the_command(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0xFF])
        result, out, err = self.run_main(["cjtag"], [device])
        self.assertEqual(result, 1)
        self.assertEqual(out, "")
        self.assertIn("ID_DAP_Vendor7", err)


class VppSettingCheckReplyTest(unittest.TestCase):
    def test_done(self):
        probe.check_vpp_setting_reply([0x83, 0x00, 0x01])

    def test_no_command(self):
        with self.assertRaisesRegex(probe.ProbeError, "ID_DAP_Vendor3"):
            probe.check_vpp_setting_reply([0xFF])

    def test_failed_store(self):
        with self.assertRaisesRegex(probe.ProbeError, "store"):
            probe.check_vpp_setting_reply([0x83, 0xFF, 0x00])

    def test_other_response(self):
        for reply in ([], [0x84, 0x00, 0x00], [0x83, 0x00], [0x83, 0x00, 0x02]):
            with self.assertRaises(probe.ProbeError):
                probe.check_vpp_setting_reply(reply)


class VppSettingCommandTest(unittest.TestCase):
    def run_main(self, argv, devices):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.main(["vpp-setting", *argv], fake_usb(devices))
        return result, stdout.getvalue(), stderr.getvalue()

    def test_operations(self):
        for operation, code, setting in (("off", 0, 0), ("on", 1, 1), ("status", 2, 1)):
            device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0x83, 0x00, setting])
            result, out, _ = self.run_main([operation], [device])
            self.assertEqual(result, 0)
            self.assertEqual(device.writes, [(0x03, bytes([0x83, code]))])
            self.assertEqual(out, "VPP without an adapter: %s\n" % ("on" if setting else "off"))

    def test_image_without_the_command(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=[0xFF])
        result, out, err = self.run_main(["on"], [device])
        self.assertEqual(result, 1)
        self.assertEqual(out, "")
        self.assertIn("ID_DAP_Vendor3", err)


class IdReportLinesTest(unittest.TestCase):
    def test_known_board_and_adapter(self):
        lines = probe.id_report_lines(bytes([0x84, 0, 1, 1, 1, 8, 1]))
        self.assertEqual(lines, ["Board:    OpenMUPP v1, revision 1", "Adapter:  slot 8, pin-header adapter", "Connect:  allowed"])

    def test_no_adapter(self):
        lines = probe.id_report_lines(bytes([0x84, 0, 1, 1, 0, 0, 1]))
        self.assertEqual(lines[1], "Adapter:  no adapter")

    def test_free_slot(self):
        lines = probe.id_report_lines(bytes([0x84, 0, 1, 1, 3, 7, 1]))
        self.assertEqual(lines[1], "Adapter:  slot 7, unknown (free slot)")
        # A two-digit ID of the 15-slot table
        lines = probe.id_report_lines(bytes([0x84, 0, 1, 1, 3, 12, 1]))
        self.assertEqual(lines[1], "Adapter:  slot 12, unknown (free slot)")

    def test_adapter_fault_refuses(self):
        lines = probe.id_report_lines(bytes([0x84, 0, 1, 1, 2, 0, 0]))
        self.assertEqual(lines[1:], ["Adapter:  fault: pin shorted to GND", "Connect:  refused: adapter fault"])

    def test_board_revision_2_has_the_tx_pull_up(self):
        lines = probe.id_report_lines(bytes([0x84, 0, 1, 2, 1, 8, 1]))
        self.assertEqual(lines, ["Board:    OpenMUPP v1, revision 2 (pull-up on UART TX)", "Adapter:  slot 8, pin-header adapter", "Connect:  allowed"])

    def test_unknown_board_revision_refuses(self):
        lines = probe.id_report_lines(bytes([0x84, 0, 1, 3, 1, 6, 0]))
        self.assertEqual(lines[0], "Board:    unknown revision (slot 3, unknown)")
        self.assertEqual(lines[2], "Connect:  refused: unknown board revision")

    def test_adapter_fault_on_an_unknown_board_gives_the_adapter_fault(self):
        lines = probe.id_report_lines(bytes([0x84, 0, 1, 3, 2, 0, 0]))
        self.assertEqual(lines[2], "Connect:  refused: adapter fault")

    def test_board_fault_names_the_adc(self):
        lines = probe.id_report_lines(bytes([0x84, 0, 2, 0, 1, 8, 0]))
        self.assertEqual(lines[0], "Board:    unknown revision (fault: pin shorted to GND, or the ADC failed)")

    def test_failed_adc(self):
        lines = probe.id_report_lines(bytes([0x84, 0xFF, 1, 1, 0, 0, 0]))
        self.assertEqual(lines[1:], ["Adapter:  the ADC failed", "Connect:  refused: the ADC failed"])

    def test_no_id_report(self):
        lines = probe.id_report_lines(bytes([0xFF]))
        self.assertEqual(len(lines), 1)
        self.assertIn("no board ID", lines[0])


class PowerReportLinesTest(unittest.TestCase):
    @staticmethod
    def lines(millivolts, state):
        return probe.power_report_lines(bytes([0x82, 0]) + millivolts.to_bytes(2, "little") + bytes([state]))

    def test_target_with_own_supply(self):
        self.assertEqual(self.lines(3300, 0), ["Supply:   off", "VTREF:    3300 mV, target supply found (above 1000 mV)"])

    def test_threshold_is_no_target_supply(self):
        self.assertEqual(self.lines(1000, 0)[1], "VTREF:    1000 mV, no target supply (1000 mV or less)")
        self.assertEqual(self.lines(1001, 0)[1], "VTREF:    1001 mV, target supply found (above 1000 mV)")

    def test_probe_supply(self):
        self.assertEqual(self.lines(3290, 1), ["Supply:   on at 3.3 V", "VTREF:    3290 mV, from the probe supply"])
        self.assertEqual(self.lines(4950, 2)[0], "Supply:   on at 5 V")

    def test_fault(self):
        self.assertEqual(self.lines(0, 0x80)[0], "Supply:   off, a fault switched it off")

    def test_zero_is_no_result(self):
        self.assertEqual(self.lines(0, 0)[1], "VTREF:    0 mV (no sense, or the measurement failed)")

    def test_firmware_without_state(self):
        lines = probe.power_report_lines(bytes([0x82, 0, 0xE4, 0x0C]))
        self.assertEqual(lines, ["Supply:   unknown (the firmware sends no state: update it)", "VTREF:    3300 mV"])

    def test_no_command(self):
        lines = probe.power_report_lines([0xFF])
        self.assertEqual(len(lines), 1)
        self.assertIn("no ID_DAP_Vendor2", lines[0])

    def test_check(self):
        probe.check_power_status_reply([0xFF])
        probe.check_power_status_reply([0x82, 0, 0, 0, 0])
        probe.check_power_status_reply([0x82, 0, 0, 0])
        for reply in ([0x82, 0, 0], [0x82, 0xFF, 0, 0, 0], [0x81, 0, 0, 0, 0]):
            with self.assertRaises(probe.ProbeError):
                probe.check_power_status_reply(reply)


class CommandAdapterTest(unittest.TestCase):
    @staticmethod
    def replies(request):
        if request == bytes([0x00, 0x09]):
            return bytes([0x00, 8]) + b"v0.13.0\0"
        if request == bytes([0x84]):
            return bytes([0x84, 0, 1, 1, 1, 6, 1])
        if request == bytes([0x82, 0x02]):
            return bytes([0x82, 0, 0xE4, 0x0C, 0])
        if request == bytes([0x81, 0x04]):
            return bytes([0x81, 0, 2, 2, 0])
        return bytes([0xFF])

    def run_adapter(self, device):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            code = cli.main(["adapter"], usb=fake_usb([device]))
        return code, out.getvalue()

    def test_prints_version_board_and_adapter(self):
        device = FakeDevice(0x1209, 0x0001, product="OpenMUPP CMSIS-DAP", reply=self.replies)
        code, out = self.run_adapter(device)
        self.assertEqual(code, 0)
        self.assertEqual(
            out.splitlines(),
            [
                "Firmware: v0.13.0",
                "Board:    OpenMUPP v1, revision 1",
                "Adapter:  slot 6, Arm adapter",
                "Connect:  allowed",
                "Supply:   off",
                "VTREF:    3300 mV, target supply found (above 1000 mV)",
                "Bridge:   auto (board JTAG port), stored auto",
            ],
        )
        self.assertEqual([data for _, data in device.writes], [bytes([0x00, 0x09]), bytes([0x84]), bytes([0x82, 0x02]), bytes([0x81, 0x04])])

    def test_firmware_without_power_and_bridge(self):
        def replies(request):
            if request == bytes([0x81, 0x04]):
                return bytes([0x81, 0xFF])
            return bytes([0xFF]) if request == bytes([0x82, 0x02]) else self.replies(request)

        device = FakeDevice(0x1209, 0x0001, product="OpenMUPP CMSIS-DAP", reply=replies)
        code, out = self.run_adapter(device)
        self.assertEqual(code, 0)
        lines = out.splitlines()
        self.assertIn("no ID_DAP_Vendor2", lines[4])
        self.assertEqual(lines[5], "Bridge:   unknown (the firmware cannot read the mode: update it)")

    def test_image_without_bridge(self):
        def replies(request):
            return bytes([0xFF]) if request == bytes([0x81, 0x04]) else self.replies(request)

        device = FakeDevice(0x1209, 0x0001, product="OpenMUPP CMSIS-DAP", reply=replies)
        code, out = self.run_adapter(device)
        self.assertEqual(code, 0)
        self.assertEqual(out.splitlines()[-1], "Bridge:   none (the image has no RISC-V bridge)")

    def test_old_firmware_prints_the_version(self):
        # The responses of v0.13.0: no ID report, no supply state, no bridge read
        def replies(request):
            if request == bytes([0x82, 0x02]):
                return bytes([0x82, 0, 0xE4, 0x0C])
            if request == bytes([0x81, 0x04]):
                return bytes([0x81, 0xFF])
            return bytes([0xFF]) if request == bytes([0x84]) else self.replies(request)

        device = FakeDevice(0x1209, 0x0001, product="OpenMUPP CMSIS-DAP", reply=replies)
        code, out = self.run_adapter(device)
        self.assertEqual(code, 0)
        lines = out.splitlines()
        self.assertEqual(lines[0], "Firmware: v0.13.0")
        self.assertIn("no board ID", lines[1])
        self.assertEqual(lines[2:], ["Supply:   unknown (the firmware sends no state: update it)", "VTREF:    3300 mV", "Bridge:   unknown (the firmware cannot read the mode: update it)"])

    def test_short_id_reply_fails(self):
        def replies(request):
            return bytes([0x84, 0]) if request == bytes([0x84]) else self.replies(request)

        device = FakeDevice(0x1209, 0x0001, product="OpenMUPP CMSIS-DAP", reply=replies)
        code, _ = self.run_adapter(device)
        self.assertEqual(code, 1)

    def test_no_reply_fails(self):
        device = FakeDevice(0x1209, 0x0001, product="OpenMUPP CMSIS-DAP")
        code, _ = self.run_adapter(device)
        self.assertEqual(code, 1)

    def test_bad_info_reply_fails(self):
        device = FakeDevice(0x1209, 0x0001, product="OpenMUPP CMSIS-DAP", reply=bytes([0x84, 0]))
        code, _ = self.run_adapter(device)
        self.assertEqual(code, 1)


# Format 1 from OpenMUPP v1: app-8k, active CMSIS-DAP, all three personalities in the image
DAP_IDENTITY_REPLY = bytes([1, 1, 1, 0x07, 10]) + b"openmuppv1" + bytes([7]) + b"v0.16.0"

DAP_REPLIES = {
    bytes([0x00, 0x09]): bytes([0x00, 8]) + b"v0.12.0\0",
    bytes([0x84]): bytes([0x84, 0, 1, 2, 1, 6, 1]),
    bytes([0x82, 0x02]): bytes([0x82, 0, 0xE4, 0x0C, 1]),
    bytes([0x81, 0x04]): bytes([0x81, 0, 2, 2, 1]),
    bytes([0x86, 0x02]): bytes([0x86, 0, 1]),
}

# Firmware without the commands: ID_DAP_Invalid, and [0x81][0xFF] for the bridge read
OLD_DAP_REPLIES = dict.fromkeys(DAP_REPLIES, bytes([0xFF]))
OLD_DAP_REPLIES[bytes([0x00, 0x09])] = DAP_REPLIES[bytes([0x00, 0x09])]
OLD_DAP_REPLIES[bytes([0x81, 0x04])] = bytes([0x81, 0xFF])


class CommandStatusTest(unittest.TestCase):
    def status(self, devices, *argv):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.main(["status", *argv], fake_usb(devices))
        return result, stdout.getvalue(), stderr.getvalue()

    def json_status(self, devices, *argv):
        result, out, _ = self.status(devices, "--json", *argv)
        return result, json.loads(out)

    def cmsis_dap(self, replies=DAP_REPLIES, **kwargs):
        return FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", reply=lambda request: replies[request], **kwargs)

    def test_cmsis_dap(self):
        result, states = self.json_status([self.cmsis_dap(ctrl_reply=DAP_IDENTITY_REPLY)])
        self.assertEqual(result, 0)
        self.assertEqual(states, [{
            "personality": "cmsis-dap", "usb_id": "1209:0001", "serial": "SN1", "board": "openmuppv1", "image": "app-8k",
            "personalities": ["versaloon", "cmsis-dap", "wch-link"], "version": "v0.16.0", "adapter": "slot 6, Arm adapter",
            "supply": "3.3V", "supply_fault": False, "vtref_mv": 3300, "bridge": "auto", "uart": "single", "error": None,
        }])

    def test_cmsis_dap_text(self):
        device = self.cmsis_dap(ctrl_reply=DAP_IDENTITY_REPLY)
        result, out, _ = self.status([device])
        self.assertEqual(result, 0)
        self.assertIn("Personality:   cmsis-dap\n", out)
        self.assertIn("Personalities: versaloon+cmsis-dap+wch-link\n", out)
        self.assertIn("Supply:        3.3V\n", out)
        self.assertIn("VTREF:         3300 mV\n", out)
        self.assertNotIn("Error", out)
        self.assertEqual(device.interface_calls, ["claim", "release", "dispose"])

    def test_identity_only(self):
        device = self.cmsis_dap(ctrl_reply=DAP_IDENTITY_REPLY)
        status = probe.read_status(fake_usb([device]), "cmsis-dap", device, dap=False)
        self.assertEqual((status["board"], status["version"], status["adapter"], status["error"]), ("openmuppv1", "v0.16.0", None, None))
        self.assertEqual((device.writes, device.interface_calls), ([], ["dispose"]))

    def test_old_cmsis_dap_firmware(self):
        result, states = self.json_status([self.cmsis_dap(OLD_DAP_REPLIES, ctrl_error=stall())])
        self.assertEqual(result, 0)
        self.assertEqual(states[0]["version"], "v0.12.0")
        for key in ("board", "image", "personalities", "adapter", "supply", "supply_fault", "vtref_mv", "bridge", "uart", "error"):
            self.assertIsNone(states[0][key], key)

    def test_firmware_without_the_supply_state(self):
        replies = dict(DAP_REPLIES)
        replies[bytes([0x82, 0x02])] = bytes([0x82, 0, 0xE4, 0x0C])
        _, states = self.json_status([self.cmsis_dap(replies, ctrl_reply=DAP_IDENTITY_REPLY)])
        self.assertEqual((states[0]["supply"], states[0]["supply_fault"], states[0]["vtref_mv"]), (None, None, 3300))

    def test_supply_fault(self):
        replies = dict(DAP_REPLIES)
        replies[bytes([0x82, 0x02])] = bytes([0x82, 0, 0, 0, 0x80])
        device = self.cmsis_dap(replies, ctrl_reply=DAP_IDENTITY_REPLY)
        _, states = self.json_status([device])
        self.assertEqual((states[0]["supply"], states[0]["supply_fault"]), ("off", True))
        out = self.status([self.cmsis_dap(replies, ctrl_reply=DAP_IDENTITY_REPLY)])[1]
        self.assertIn("Supply:        off, a fault switched it off\n", out)

    def test_versaloon(self):
        device = FakeDevice(0x0483, 0xA038, ctrl_reply=IDENTITY_REPLY)
        result, out, _ = self.status([device])
        self.assertEqual(result, 0)
        self.assertIn("Board:         stlinkv21\n", out)
        self.assertIn("Adapter:       -\n", out)
        self.assertIn("UART:          -", out)
        self.assertEqual(device.writes, [])

    def test_wch_link(self):
        device = FakeDevice(0x1A86, 0x8010, "WCH-Link", ctrl_reply=bytes([1, 0, 2, 0x04, 1]) + b"x" + bytes([6]) + b"v0.1.0")
        _, states = self.json_status([device])
        self.assertEqual((states[0]["personality"], states[0]["image"], states[0]["version"], states[0]["bridge"]), ("wch-link", "standalone", "v0.1.0", None))
        self.assertEqual(device.writes, [])

    def test_bootloader(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP Bootloader")
        result, states = self.json_status([device])
        self.assertEqual(result, 0)
        self.assertEqual((states[0]["personality"], states[0]["usb_id"], states[0]["version"]), ("bootloader", "1209:0001", None))
        self.assertEqual(device.ctrl_transfers, [])

    def test_unknown_id_takes_the_personality_of_the_identity(self):
        device = self.cmsis_dap(ctrl_reply=DAP_IDENTITY_REPLY)
        _, states = self.json_status([device], "--id", "1209:0001")
        self.assertEqual((states[0]["personality"], states[0]["uart"]), ("cmsis-dap", "single"))

    def test_active_names_an_unknown_id(self):
        device = self.cmsis_dap(ctrl_error=stall())
        _, states = self.json_status([device], "--id", "1209:0001", "--active", "cmsis-dap")
        self.assertEqual((states[0]["personality"], states[0]["adapter"]), ("cmsis-dap", "slot 6, Arm adapter"))

    def test_no_response_is_an_error(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", ctrl_reply=DAP_IDENTITY_REPLY)
        result, out, _ = self.status([device])
        self.assertEqual(result, 1)
        self.assertIn("Board:         openmuppv1\n", out)
        self.assertIn("Error:         Operation timed out", out)
        self.assertEqual(device.interface_calls, ["claim", "release", "dispose"])

    def test_two_dongles(self):
        _, states = self.json_status([FakeDevice(0x0483, 0xA038, ctrl_reply=IDENTITY_REPLY), self.cmsis_dap(ctrl_reply=DAP_IDENTITY_REPLY)])
        self.assertEqual([status["personality"] for status in states], ["versaloon", "cmsis-dap"])

    def test_no_dongle(self):
        result, out, err = self.status([], "--json")
        self.assertEqual((result, json.loads(out)), (1, []))
        self.assertIn("No dongle found", err)
        self.assertEqual(self.status([])[1], "")

if __name__ == "__main__":
    unittest.main()
