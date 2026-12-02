# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the mupp-gui window. They skip when PySide6 is not installed."""

import gzip
import os
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

# No display in CI
os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

# unittest.SkipTest, so that also "python -m unittest" without pytest skips the module
try:
    from PySide6.QtWidgets import QApplication
except ImportError as error:
    raise unittest.SkipTest("PySide6 is not available: %s" % error)

from openmupp.gui.window import MainWindow  # noqa: E402
from openmupp.probe import STATUS_FIELDS  # noqa: E402
from test_image import DATA  # noqa: E402
from test_update import SERIAL, V1_VERSION, World, v1_image  # noqa: E402
from openmupp import setup, update  # noqa: E402
from openmupp.update import dfu  # noqa: E402
from test_mupp import DAP_IDENTITY_REPLY, DAP_REPLIES, IDENTITY_REPLY, FakeDevice, FakeUsbError, fake_usb  # noqa: E402

APP = QApplication.instance() or QApplication([])


def status(serial, board="stlinkv21", **fields):
    result = dict.fromkeys(STATUS_FIELDS)
    result.update(serial=serial, board=board, personality="versaloon", version="v0.13.0", dap_read=False)
    result.update(fields)
    return result


def buttons(window):
    return {window.buttons.itemAt(index).widget().text(): window.buttons.itemAt(index).widget() for index in range(window.buttons.count())}


def texts(table):
    return [[table.item(row, column).text() for column in range(table.columnCount())] for row in range(table.rowCount())]


class MainWindowTest(unittest.TestCase):
    def setUp(self):
        self.devices = []
        self.window = MainWindow(fake_usb(self.devices))
        # close() stops the worker thread
        self.window.show()

    def tearDown(self):
        self.window.close()

    def wait_for(self, condition, timeout_s=5.0):
        deadline = time.monotonic() + timeout_s
        while not condition() and time.monotonic() < deadline:
            APP.processEvents()
            time.sleep(0.01)
        self.assertTrue(condition())

    def test_plug_and_unplug(self):
        # The worker thread polls the fake USB devices, the window shows each change
        self.wait_for(lambda: self.window.statusBar().currentMessage() == "No probe found")
        self.devices.append(FakeDevice(0x0483, 0xA038, serial="A", ctrl_reply=IDENTITY_REPLY))
        self.wait_for(lambda: texts(self.window.table) == [["A", "stlinkv21", "versaloon", "v0.13.0"]])
        self.devices.clear()
        self.wait_for(lambda: self.window.table.rowCount() == 0)

    def test_selection_follows_the_probe(self):
        self.window.show_probes([status("A"), status("B")], "")
        self.window.table.selectRow(1)
        self.window.show_probes([status("B"), status("C")], "")
        self.assertEqual(self.window.selected_serial(), "B")
        self.window.show_probes([status("C")], "")
        self.assertIsNone(self.window.selected_serial())

    def test_missing_field(self):
        self.window.show_probes([status("A", board=None)], "")
        self.assertEqual(texts(self.window.table), [["A", "-", "versaloon", "v0.13.0"]])

    def test_status_panel_and_action(self):
        replies = dict(DAP_REPLIES)
        replies[bytes([0x86, 0x00])] = bytes([0x86, 0, 0])
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="A", ctrl_reply=DAP_IDENTITY_REPLY, reply=lambda request: replies[request])
        self.devices.append(device)
        self.wait_for(lambda: self.window.table.rowCount() == 1)
        self.window.table.selectRow(0)
        self.wait_for(lambda: "Supply:        3.3V" in self.window.status.text())
        self.assertIn("UART normal", buttons(self.window))
        buttons(self.window)["UART normal"].click()
        self.wait_for(lambda: self.window.result.text() == "UART mode: normal (two wires)")
        self.assertIn((0x03, bytes([0x86, 0x00])), device.writes)
        self.assertTrue(all(button.isEnabled() for button in buttons(self.window).values()))

    def test_supply_fault_stays_until_cleared(self):
        fields = {"personality": "cmsis-dap", "supply": "off", "vtref_mv": 0}
        self.window.show_probes([status("A", **fields)], "")
        self.window.table.selectRow(0)
        self.window.show_probes([status("A", supply_fault=True, **fields)], "")
        self.window.show_probes([status("A", supply_fault=False, **fields)], "")
        self.assertIn("off, a fault switched it off", self.window.status.text())
        buttons(self.window)["Clear fault"].click()
        self.assertNotIn("fault", self.window.status.text())
        self.assertNotIn("Clear fault", buttons(self.window))

    def test_bootloader_has_no_buttons(self):
        self.window.show_probes([status("A", personality="bootloader", board=None, version=None)], "")
        self.window.table.selectRow(0)
        self.window.show_probes([status("A", personality="bootloader", board=None, version=None)], "")
        self.assertEqual(buttons(self.window), {})

    def test_clear_fault_right_after_the_fault_poll(self):
        fields = {"personality": "cmsis-dap", "supply": "off", "vtref_mv": 0}
        self.window.show_probes([status("A", **fields)], "")
        self.window.table.selectRow(0)
        self.window.show_probes([status("A", supply_fault=True, **fields)], "")
        buttons(self.window)["Clear fault"].click()
        self.assertNotIn("fault", self.window.status.text())
        self.assertNotIn("Clear fault", buttons(self.window))

    def test_power_on_into_a_short_keeps_the_fault(self):
        # The supply switch trips during the switch-on: the reply of "on" takes the fault report, the poll does not see it
        replies = dict(DAP_REPLIES)
        replies[bytes([0x82, 0x02])] = bytes([0x82, 0, 0, 0, 0])
        replies[bytes([0x82, 0x01])] = bytes([0x82, 0, 0, 0, 0x80])
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="A", ctrl_reply=DAP_IDENTITY_REPLY, reply=lambda request: replies[request])
        self.devices.append(device)
        self.wait_for(lambda: self.window.table.rowCount() == 1)
        self.window.table.selectRow(0)
        self.wait_for(lambda: "Power on" in buttons(self.window))
        buttons(self.window)["Power on"].click()
        self.wait_for(lambda: self.window.result.text().startswith("Failed: "))
        self.assertIn("a fault switched it off", self.window.result.text())
        # The polls after the action read no fault, the panel keeps it
        identities = len(device.ctrl_transfers)
        self.wait_for(lambda: len(device.ctrl_transfers) >= identities + 2)
        self.wait_for(lambda: "Supply:        off, a fault switched it off" in self.window.status.text())
        self.assertIn("Clear fault", buttons(self.window))

    def select_cmsis_dap(self):
        device = FakeDevice(0x1209, 0x0001, "OpenMUPP CMSIS-DAP", serial="A", ctrl_reply=DAP_IDENTITY_REPLY, reply=lambda request: DAP_REPLIES[request])
        self.devices.append(device)
        self.wait_for(lambda: self.window.table.rowCount() == 1)
        self.window.table.selectRow(0)
        self.wait_for(lambda: "Supply:        3.3V" in self.window.status.text())
        return device

    def test_timer_polls_do_not_claim(self):
        # A claim each second can make the start of a debugger fail
        device = self.select_cmsis_dap()
        claims, identities = device.interface_calls.count("claim"), len(device.ctrl_transfers)
        self.wait_for(lambda: len(device.ctrl_transfers) >= identities + 2)
        self.assertEqual(device.interface_calls.count("claim"), claims)
        self.assertIn("Supply:        3.3V", self.window.status.text())
        self.assertIn("read at", self.window.status.text())

    def test_refresh_reads_again(self):
        device = self.select_cmsis_dap()
        claims = device.interface_calls.count("claim")
        self.window.refresh_button.click()
        self.wait_for(lambda: device.interface_calls.count("claim") == claims + 1)

    def test_failed_claim_keeps_the_old_values(self):
        device = self.select_cmsis_dap()
        device.claim_error = FakeUsbError("Resource busy", -6)
        self.window.refresh_button.click()
        self.wait_for(lambda: "The last read failed" in self.window.status.text())
        self.assertIn("Resource busy", self.window.status.text())
        self.assertIn("Supply:        3.3V", self.window.status.text())
        self.assertIn("Power on", buttons(self.window))
        # No retry until the next request
        claims, identities = device.interface_calls.count("claim"), len(device.ctrl_transfers)
        self.wait_for(lambda: len(device.ctrl_transfers) >= identities + 2)
        self.assertEqual(device.interface_calls.count("claim"), claims)

    def start_world(self, world, name="openmupp-app-8k.bin", data=None):
        """A window on the USB devices of world, with the probe selected. ask_file() gives an image with data."""
        self.window.close()
        self.window = MainWindow(world.usb())
        self.window.show()
        self.wait_for(lambda: self.window.table.rowCount() == 1)
        self.window.table.selectRow(0)
        self.wait_for(lambda: self.window.file_button.isEnabled())
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        path = Path(directory.name, name)
        path.write_bytes(v1_image().data if data is None else data)
        self.window.ask_file = lambda: str(path)
        steps = []
        self.window.worker.progress.connect(lambda *step: steps.append(step))
        return steps

    def test_update_from_file(self):
        steps = self.start_world(World("openmuppv1"))
        self.window.file_button.click()
        # The other actions wait for the end of the update
        self.assertFalse(self.window.table.isEnabled())
        self.assertFalse(any(button.isEnabled() for button in (self.window.refresh_button, self.window.file_button, self.window.latest_button)))
        self.wait_for(lambda: "The probe runs firmware %s" % V1_VERSION in self.window.result.text(), 15.0)
        total = len(v1_image().data)
        self.wait_for(lambda: (update.WRITE, total, total) in steps)
        self.assertEqual(steps[0][0], update.CHECK)
        self.assertTrue(self.window.update_bar.isHidden())
        self.assertTrue(self.window.table.isEnabled())
        self.wait_for(lambda: texts(self.window.table)[0][3] == V1_VERSION)

    def test_failed_update_shows_the_recovery_command(self):
        world = World("openmuppv1")
        world.bootloader.run_work = lambda: setattr(world.bootloader, "state", dfu.STATE_ERROR) or setattr(world.bootloader, "status", dfu.STATUS_VERIFY)
        self.start_world(world)
        self.window.file_button.click()
        self.wait_for(lambda: self.window.result.text().startswith("Failed: "), 15.0)
        text = self.window.result.text()
        self.assertIn("The probe stays in the bootloader. Run the same command again", text)
        self.assertIn("To complete the update in a terminal: mupp --serial %s update --file " % SERIAL, text)
        self.assertTrue(text.endswith(" --board openmuppv1"), text)
        # The probe in the bootloader cannot tell its personalities: only the update from a file stays
        self.wait_for(lambda: texts(self.window.table)[0][2] == "bootloader")
        self.assertTrue(self.window.file_button.isEnabled())
        self.assertFalse(self.window.latest_button.isEnabled())
        self.assertEqual(self.window.boards[SERIAL], "openmuppv1")

    def test_failed_stm32f1_update_gives_the_board(self):
        # The STM32F1 bootloader cannot tell its board: the recovery command must give it
        hex_text = gzip.decompress((DATA / "mini-cmsis-dap-app-8k.hex.gz").read_bytes())
        self.start_world(World("mini"), "openmupp-app-8k.hex", hex_text)
        with mock.patch.object(update, "_write_an3155", side_effect=update.UpdateError("the write failed", True)):
            self.window.file_button.click()
            self.wait_for(lambda: self.window.result.text().startswith("Failed: "), 15.0)
        text = self.window.result.text()
        self.assertIn("Run the same command again with --board mini", text)
        self.assertIn("To complete the update in a terminal: mupp --serial %s update --file " % SERIAL, text)
        self.assertTrue(text.endswith(".hex --board mini"), text)

    def test_close_waits_for_the_update(self):
        release = threading.Event()

        def slow_write(*_args):
            release.wait(10)
            raise update.UpdateError("stopped by the test", True)

        self.start_world(World("openmuppv1"))
        with mock.patch.object(update, "_write_dfu", side_effect=slow_write), mock.patch("openmupp.gui.window.QMessageBox.information") as message:
            self.window.file_button.click()
            self.wait_for(lambda: self.window.update_bar.maximum() > 0 or "Writing" in self.window.result.text())
            self.window.close()
            self.assertTrue(self.window.isVisible())
            self.assertIn("update is running", message.call_args[0][2])
            release.set()
            self.wait_for(lambda: self.window.result.text().startswith("Failed: "), 15.0)

    def setup_window(self, linux):
        """A new window with the setup panel of Linux or of another system."""
        with mock.patch.object(setup, "is_linux", return_value=linux):
            self.window.close()
            self.window = MainWindow(fake_usb(self.devices))
            self.window.show()
        return {button.text(): button for button in self.window.setup_buttons}

    def test_other_systems_have_no_install(self):
        self.assertEqual(list(self.setup_window(False)), ["Check setup"])

    def test_setup_shows_a_missing_rule_and_installs_it(self):
        setup_buttons = self.setup_window(True)
        problems = [["No udev rules 70-openmupp-test.rules: run 'mupp setup'"]]
        with mock.patch.object(setup, "is_linux", return_value=True), \
                mock.patch.object(setup, "rules_problems", side_effect=lambda: problems[-1]), \
                mock.patch.object(setup, "install_rules", side_effect=lambda: problems.append([]) or True) as install:
            setup_buttons["Check setup"].click()
            self.wait_for(lambda: "No udev rules 70-openmupp-test.rules" in self.window.setup_text.text())
            setup_buttons["Install udev rules"].click()
            self.wait_for(lambda: "No problems found" in self.window.setup_text.text())
        install.assert_called_once_with()
        self.assertIn("The udev rules are installed", self.window.result.text())
        self.assertTrue(all(button.isEnabled() for button in setup_buttons.values()))

    def failed_pkexec(self, run):
        """Patches of a user with pkexec, whose pkexec run gives run()."""
        return (mock.patch.object(setup.os, "geteuid", return_value=1000, create=True),
                mock.patch.object(setup.shutil, "which", return_value="/usr/bin/pkexec"),
                mock.patch.object(setup.subprocess, "run", side_effect=run))

    def test_cancelled_install(self):
        setup_buttons = self.setup_window(True)
        problems = ["No udev rules 70-openmupp-test.rules: run 'mupp setup'"]
        euid, which, run = self.failed_pkexec(lambda argv: subprocess.CompletedProcess(argv, 126))
        with mock.patch.object(setup, "is_linux", return_value=True), mock.patch.object(setup, "rules_problems", return_value=problems), \
                euid, which, run:
            setup_buttons["Install udev rules"].click()
            self.wait_for(lambda: "No udev rules 70-openmupp-test.rules" in self.window.setup_text.text())
            self.wait_for(lambda: self.window.result.text().startswith("Failed: "))
        text = self.window.result.text()
        self.assertIn("the password dialog was cancelled", text)
        self.assertIn("sudo install -m 644", text)

    def test_close_waits_for_the_password_dialog(self):
        setup_buttons = self.setup_window(True)
        answer = threading.Event()

        def dialog(argv):
            answer.wait(10)
            return subprocess.CompletedProcess(argv, 126)

        euid, which, run = self.failed_pkexec(dialog)
        with mock.patch.object(setup, "is_linux", return_value=True), euid, which, run, \
                mock.patch("openmupp.gui.window.QMessageBox.information") as message:
            setup_buttons["Install udev rules"].click()
            self.window.close()
            self.assertTrue(self.window.isVisible())
            self.assertIn("password dialog", message.call_args[0][2])
            answer.set()
            self.wait_for(lambda: self.window.result.text().startswith("Failed: "))
