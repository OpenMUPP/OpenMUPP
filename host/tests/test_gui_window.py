# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the mupp-gui window. They skip when PySide6 is not installed."""

import os
import time
import unittest

# No display in CI
os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

# unittest.SkipTest, so that also "python -m unittest" without pytest skips the module
try:
    from PySide6.QtWidgets import QApplication
except ImportError as error:
    raise unittest.SkipTest("PySide6 is not available: %s" % error)

from openmupp.gui.window import MainWindow  # noqa: E402
from openmupp.probe import STATUS_FIELDS  # noqa: E402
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
