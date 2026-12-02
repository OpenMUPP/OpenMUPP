# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the probe list of mupp-gui without Qt."""

import errno
import unittest

from openmupp.gui import poll
from test_mupp import DAP_IDENTITY_REPLY, IDENTITY_REPLY, FakeDevice, FakeNoBackendError, FakeUsbError, fake_usb, stall


class PollTest(unittest.TestCase):
    def test_rows(self):
        dap = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="A", ctrl_reply=DAP_IDENTITY_REPLY)
        versaloon = FakeDevice(0x0483, 0xA038, serial="B", ctrl_reply=IDENTITY_REPLY)
        rows, message = poll.poll(fake_usb([dap, versaloon]))
        self.assertEqual(message, "")
        self.assertEqual([poll.row_texts(row) for row in rows], [["B", "stlinkv21", "versaloon", "v0.13.0"], ["A", "openmuppv1", "cmsis-dap", "v0.16.0"]])
        # The poll does not take the interface from a debugger
        self.assertEqual(dap.writes, [])
        self.assertNotIn("claim", dap.interface_calls)

    def test_bootloader_and_old_firmware(self):
        bootloader = FakeDevice(0x0483, 0x5740, "Bootloader", serial="C")
        old = FakeDevice(0x0483, 0xA038, serial="D", ctrl_error=stall())
        rows, _ = poll.poll(fake_usb([bootloader, old]))
        self.assertEqual([poll.row_texts(row) for row in rows], [["D", "-", "versaloon", "-"], ["C", "-", "bootloader", "-"]])

    def test_read_error(self):
        broken = FakeDevice(0x0483, 0xA038, serial="E", ctrl_reply=bytes([0]))
        rows, message = poll.poll(fake_usb([broken]))
        self.assertEqual(poll.row_texts(rows[0]), ["E", "-", "versaloon", "-"])
        self.assertTrue(message.startswith("E: unexpected identity reply"), message)

    def test_no_probe(self):
        self.assertEqual(poll.poll(fake_usb([])), ([], "No probe found"))

    def test_no_access(self):
        denied = FakeDevice(0x1209, 0x0001, FakeUsbError("Access denied", -3, errno.EACCES))
        rows, message = poll.poll(fake_usb([denied]))
        self.assertEqual(rows, [])
        self.assertIn("mupp setup", message)

    def test_no_backend(self):
        usb = fake_usb([])

        def find(**_kwargs):
            raise FakeNoBackendError("No backend available")

        usb.core.find = find
        self.assertEqual(poll.poll(usb), ([], "Cannot read the USB devices: No backend available"))
