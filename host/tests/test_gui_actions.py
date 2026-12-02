# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the status panel and the actions of mupp-gui without Qt."""

import unittest

from openmupp.gui import actions, poll
from test_mupp import DAP_IDENTITY_REPLY, DAP_REPLIES, IDENTITY_REPLY, FakeDevice, fake_usb


def cmsis_dap(serial="A"):
    return FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial=serial, ctrl_reply=DAP_IDENTITY_REPLY, reply=lambda request: DAP_REPLIES[request])


def labels(status):
    return [label for label, _arguments in actions.actions(status)]


class PollSelectedTest(unittest.TestCase):
    def test_only_the_selected_probe_gets_the_dap_fields(self):
        selected, other = cmsis_dap("A"), cmsis_dap("B")
        rows, _ = poll.poll(fake_usb([selected, other]), "A")
        self.assertEqual([(row["serial"], row["supply"]) for row in rows], [("A", "3.3V"), ("B", None)])
        self.assertNotIn("claim", other.interface_calls)


class ActionsTest(unittest.TestCase):
    def test_cmsis_dap(self):
        rows, _ = poll.poll(fake_usb([cmsis_dap()]), "A")
        self.assertEqual(labels(rows[0]), [
            "Switch to versaloon", "Switch to wch-link", "Power on", "Power off", "Bridge off", "Bridge on", "Bridge auto",
            "UART normal", "UART single", "Reset",
        ])

    def test_versaloon_has_no_dap_actions(self):
        rows, _ = poll.poll(fake_usb([FakeDevice(0x0483, 0xA038, serial="A", ctrl_reply=IDENTITY_REPLY)]), "A")
        self.assertEqual(labels(rows[0]), ["Switch to cmsis-dap", "Reset"])

    def test_firmware_without_the_commands(self):
        rows, _ = poll.poll(fake_usb([cmsis_dap()]), None)
        self.assertEqual(labels(rows[0]), ["Switch to versaloon", "Switch to wch-link", "Reset"])

    def test_bootloader_has_no_actions(self):
        rows, _ = poll.poll(fake_usb([FakeDevice(0x0483, 0x5740, "Bootloader", serial="A")]), "A")
        self.assertEqual(labels(rows[0]), [])

    def test_run_action(self):
        device = cmsis_dap()
        ok, text = actions.run_action(fake_usb([device]), "A", ["uart", "status"])
        self.assertTrue(ok)
        self.assertEqual(text, "UART mode: single wire")
        self.assertEqual(device.writes[-1][1], bytes([0x86, 0x02]))

    def test_run_action_failure(self):
        ok, text = actions.run_action(fake_usb([]), "A", ["reset"])
        self.assertEqual((ok, text), (False, "No dongle found"))


class StatusLinesTest(unittest.TestCase):
    def test_latched_fault(self):
        rows, _ = poll.poll(fake_usb([cmsis_dap()]), "A")
        self.assertIn("Supply:        3.3V", actions.status_lines(rows[0], False))
        self.assertIn("Supply:        3.3V, a fault switched it off", actions.status_lines(rows[0], True))

    def test_fault_without_a_supply_field(self):
        rows, _ = poll.poll(fake_usb([FakeDevice(0x0483, 0xA038, serial="A", ctrl_reply=IDENTITY_REPLY)]), "A")
        self.assertIn("Supply:        -", actions.status_lines(rows[0], True))
