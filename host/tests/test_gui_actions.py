# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the status panel and the actions of mupp-gui without Qt."""

import tempfile
import unittest
from pathlib import Path
from unittest import mock

from openmupp import setup
from openmupp.gui import actions, poll
from test_update import SERIAL, World, v1_image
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


class UpdateTest(unittest.TestCase):
    def test_arguments(self):
        firmware = {"personality": "cmsis-dap"}
        bootloader = {"personality": "bootloader"}
        self.assertEqual(actions.update_arguments(firmware, "mini"), ["update", "latest"])
        self.assertEqual(actions.update_arguments(firmware, "mini", "a.bin"), ["update", "--file", "a.bin"])
        self.assertEqual(actions.update_arguments(bootloader, "mini", "a.bin"), ["update", "--file", "a.bin", "--board", "mini"])
        self.assertEqual(actions.update_arguments(bootloader, None, "a.bin"), ["update", "--file", "a.bin"])
        self.assertFalse(actions.can_read_release(bootloader))
        self.assertTrue(actions.can_read_release(firmware))

    def test_command_text_quotes_a_path_with_spaces(self):
        self.assertEqual(actions.command_text("A", ["update", "--file", "my image.bin"]), 'mupp --serial A update --file "my image.bin"')

    def test_update_from_file_reports_progress(self):
        world = World("openmuppv1")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory, "openmupp-app-8k.bin")
            path.write_bytes(v1_image().data)
            steps = []
            ok, text = actions.run_action(world.usb(), SERIAL, ["update", "--file", str(path)], lambda *step: steps.append(step))
        self.assertTrue(ok, text)
        self.assertIn("The probe runs firmware", text)
        self.assertEqual(steps[0][0], "check")
        self.assertEqual(steps[-1][0], "version")

    def test_recovery_command(self):
        self.assertEqual(actions.recovery_command("A", ["update", "--file", "a.bin"], "mini"), "mupp --serial A update --file a.bin --board mini")
        self.assertEqual(actions.recovery_command("A", ["update", "--file", "a.bin"], None), "mupp --serial A update --file a.bin")
        self.assertIsNone(actions.recovery_command("A", ["update", "latest"], "mini"))


class SetupTest(unittest.TestCase):
    def test_install_only_on_linux(self):
        with mock.patch.object(setup, "is_linux", return_value=True):
            self.assertEqual(actions.setup_actions(), [("Check setup", ["setup", "--check"]), ("Install udev rules", ["setup"])])
        with mock.patch.object(setup, "is_linux", return_value=False):
            self.assertEqual(actions.setup_actions(), [("Check setup", ["setup", "--check"])])

    def test_check_without_a_probe_selection(self):
        with mock.patch.object(setup, "is_linux", return_value=False):
            ok, text = actions.run_action(fake_usb([cmsis_dap()]), None, actions.SETUP_CHECK)
        self.assertTrue(ok, text)
        self.assertEqual(text, "Probes found: 1\nNo problems found")

    def test_missing_rules(self):
        problems = ["No udev rules 70-openmupp-test.rules: run 'mupp setup'"]
        with mock.patch.object(setup, "is_linux", return_value=True), mock.patch.object(setup, "rules_problems", return_value=problems):
            ok, text = actions.run_action(fake_usb([]), None, actions.SETUP_CHECK)
        self.assertFalse(ok)
        self.assertIn("No udev rules 70-openmupp-test.rules", text)

    def test_install(self):
        with mock.patch.object(setup, "is_linux", return_value=True), mock.patch.object(setup, "install_rules", return_value=True) as install:
            ok, text = actions.run_action(fake_usb([]), None, ["setup"])
        self.assertTrue(ok)
        install.assert_called_once_with()
        self.assertIn("The udev rules are installed", text)
