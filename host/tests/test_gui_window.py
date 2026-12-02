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
from test_mupp import IDENTITY_REPLY, FakeDevice, fake_usb  # noqa: E402

APP = QApplication.instance() or QApplication([])


def status(serial, board="stlinkv21"):
    return {"serial": serial, "board": board, "personality": "versaloon", "version": "v0.13.0"}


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
