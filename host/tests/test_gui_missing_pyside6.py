# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the notification of mupp-gui when PySide6 is missing, without Qt."""

import unittest
from unittest import mock

from openmupp import gui


class NotifyTest(unittest.TestCase):
    def notify(self, tty, which):
        stderr = mock.Mock(isatty=mock.Mock(return_value=tty))
        with mock.patch.object(gui.sys, "stderr", stderr), mock.patch.object(gui.shutil, "which", return_value=which), mock.patch.object(gui.subprocess, "run") as run:
            gui.notify_missing_pyside6()
        return run

    def test_menu_start(self):
        run = self.notify(tty=False, which="/usr/bin/notify-send")
        run.assert_called_once()
        self.assertEqual(run.call_args.args[0][:2], ["/usr/bin/notify-send", "OpenMUPP"])

    def test_terminal(self):
        self.notify(tty=True, which="/usr/bin/notify-send").assert_not_called()

    def test_no_notify_send(self):
        self.notify(tty=False, which=None).assert_not_called()

    def test_notify_send_fails(self):
        with mock.patch.object(gui.sys, "stderr", None), mock.patch.object(gui.shutil, "which", return_value="/usr/bin/notify-send"), mock.patch.object(gui.subprocess, "run", side_effect=OSError):
            gui.notify_missing_pyside6()


if __name__ == "__main__":
    unittest.main()
