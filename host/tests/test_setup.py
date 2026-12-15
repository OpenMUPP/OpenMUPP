# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of "mupp setup" and openmupp.setup. They need no pyusb, no hardware and no root."""

import contextlib
import errno
import io
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from openmupp import cli, setup
from test_mupp import IDENTITY_REPLY, FakeDevice, FakeNoBackendError, FakeUsbError, fake_usb, stall


class RuleFilesTest(unittest.TestCase):
    def test_package_has_the_rules(self):
        names = [path.name for path in setup.rule_files()]
        self.assertEqual(names, ["70-openmupp-avr.rules", "70-openmupp-bootloader.rules", "70-openmupp-cmsis-dap.rules", "70-openmupp-swim.rules", "70-openmupp-wch-link.rules"])

    def test_install_commands_quote_the_paths(self):
        commands = setup.install_commands(["/a b/70-x.rules"], "/etc/udev/rules.d")
        self.assertEqual(commands, ["install -m 644 '/a b/70-x.rules' /etc/udev/rules.d", "udevadm control --reload"])


class RulesProblemsTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.etc = Path(temp.name, "etc")
        self.lib = Path(temp.name, "lib")
        self.etc.mkdir()
        self.lib.mkdir()

    def install(self, directory, change=None):
        for source in setup.rule_files():
            data = source.read_bytes()
            (directory / source.name).write_bytes(data + b"# other\n" if source.name == change else data)

    def problems(self):
        return setup.rules_problems((str(self.etc), str(self.lib)))

    def test_no_rules(self):
        problems = self.problems()
        self.assertEqual(len(problems), 5)
        self.assertIn("No udev rules 70-openmupp-avr.rules: run 'mupp setup'", problems)

    def test_installed_rules(self):
        self.install(self.etc)
        self.assertEqual(self.problems(), [])

    def test_rules_of_a_system_package(self):
        self.install(self.lib)
        self.assertEqual(self.problems(), [])

    def test_other_version(self):
        self.install(self.etc, change="70-openmupp-wch-link.rules")
        self.assertEqual(self.problems(), ["%s is not the version of this package: run 'mupp setup'" % (self.etc / "70-openmupp-wch-link.rules")])

    def test_file_in_etc_hides_the_system_file(self):
        self.install(self.lib)
        self.install(self.etc, change="70-openmupp-avr.rules")
        self.assertEqual(len(self.problems()), 1)


class InstallRulesTest(unittest.TestCase):
    def install(self, euid, pkexec, returncode=0):
        run = mock.Mock(return_value=subprocess.CompletedProcess([], returncode))
        stderr = io.StringIO()
        with mock.patch.object(setup.os, "geteuid", return_value=euid, create=True), \
                mock.patch.object(setup.shutil, "which", return_value=pkexec), \
                mock.patch.object(setup.subprocess, "run", run), \
                contextlib.redirect_stderr(stderr):
            result = setup.install_rules(["/p/70-x.rules"], "/etc/udev/rules.d")
        return result, run, stderr.getvalue()

    def test_pkexec(self):
        result, run, _ = self.install(1000, "/usr/bin/pkexec")
        self.assertTrue(result)
        run.assert_called_once_with(["pkexec", "/bin/sh", "-c", "install -m 644 /p/70-x.rules /etc/udev/rules.d && udevadm control --reload"])

    def test_root_needs_no_pkexec(self):
        result, run, _ = self.install(0, None)
        self.assertTrue(result)
        self.assertEqual(run.call_args[0][0][:2], ["/bin/sh", "-c"])

    def test_no_pkexec(self):
        result, run, err = self.install(1000, None)
        self.assertFalse(result)
        run.assert_not_called()
        self.assertIn("pkexec is not available", err)

    def test_cancelled_dialog(self):
        result, _, err = self.install(1000, "/usr/bin/pkexec", 126)
        self.assertFalse(result)
        self.assertIn("The installation failed (exit code 126): the password dialog was cancelled", err)

    def test_not_authorized(self):
        result, _, err = self.install(1000, "/usr/bin/pkexec", 127)
        self.assertFalse(result)
        self.assertIn("(exit code 127): not authorized to install the udev rules", err)

    def test_failure_as_root_has_no_pkexec_reason(self):
        _, _, err = self.install(0, None, 127)
        self.assertIn("The installation failed (exit code 127)\n", err)


class CommandSetupTest(unittest.TestCase):
    def setup(self, platform, installed=True, argv=(), devices=()):
        stdout, stderr = io.StringIO(), io.StringIO()
        with mock.patch.object(setup.sys, "platform", platform), \
                mock.patch.object(setup, "install_rules", return_value=installed) as install, \
                contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            result = cli.main(["setup", *argv], fake_usb(list(devices)))
        return result, stdout.getvalue(), stderr.getvalue(), install

    def test_installed(self):
        result, out, _, install = self.setup("linux")
        self.assertEqual(result, 0)
        install.assert_called_once_with()
        self.assertIn("Plug in the probe again", out)

    def test_failed_installation_prints_the_sudo_commands(self):
        result, _, err, _ = self.setup("linux", installed=False)
        self.assertEqual(result, 1)
        self.assertIn("    sudo install -m 644 ", err)
        self.assertIn("70-openmupp-cmsis-dap.rules", err)
        self.assertIn("    sudo udevadm control --reload", err)

    def test_other_system(self):
        result, out, _, install = self.setup("win32")
        self.assertEqual(result, 0)
        install.assert_not_called()
        self.assertIn("nothing to install", out)


class CheckTest(unittest.TestCase):
    def check(self, devices, platform="win32", usb=None):
        stdout = io.StringIO()
        with mock.patch.object(setup.sys, "platform", platform), contextlib.redirect_stdout(stdout):
            result = cli.main(["setup", "--check"], usb or fake_usb(devices))
        return result, stdout.getvalue()

    def test_no_problems(self):
        device = FakeDevice(0x0483, 0xA038, ctrl_reply=IDENTITY_REPLY)
        result, out = self.check([device, FakeDevice(0x0483, 0x5740, "Bootloader")])
        self.assertEqual(result, 0)
        self.assertEqual(out, "Probes found: 2\nNo problems found\n")
        self.assertEqual(device.interface_calls, ["dispose"])

    def test_old_firmware(self):
        result, out = self.check([FakeDevice(0x0483, 0xA038, ctrl_error=stall())])
        self.assertEqual(result, 1)
        self.assertIn("versaloon 0483:a038: the firmware is from before the identity request: update the firmware", out)

    def test_identity_error(self):
        result, out = self.check([FakeDevice(0x0483, 0xA038, ctrl_error=FakeUsbError("Access denied", -3, errno.EACCES))])
        self.assertEqual(result, 1)
        self.assertIn("versaloon 0483:a038: no identity (Access denied)", out)

    def denied(self):
        return FakeDevice(0x1209, 0x0001, FakeUsbError("Access denied", -3, errno.EACCES))

    def test_unreadable_device_without_rules(self):
        # The exit code comes from the rules, not from the device
        with mock.patch.object(setup, "rules_problems", return_value=["No udev rules x"]):
            result, out = self.check([self.denied()], platform="linux")
        self.assertEqual(result, 1)
        self.assertIn("No udev rules x\nNote: cannot read the strings of 1209:0001 on bus 1 address 7: a probe without access, or another device with this ID\n", out)

    def test_unreadable_device_with_rules_is_a_note(self):
        # Another device with a shared ID: the rules cannot give access to it
        with mock.patch.object(setup, "rules_problems", return_value=[]):
            result, out = self.check([self.denied()], platform="linux")
        self.assertEqual(result, 0)
        self.assertIn("Note: cannot read the strings of 1209:0001 on bus 1 address 7: a probe without access, or another device with this ID. If it is a probe, plug it in again\n", out)
        self.assertIn("No problems found", out)

    def test_stm32_virtual_com_port_on_windows_is_a_note(self):
        # A change to WinUSB would break the COM port of such a device: no driver hint
        device = FakeDevice(0x0483, 0x5740, FakeUsbError("Not supported", -12))
        result, out = self.check([device])
        self.assertEqual(result, 0)
        self.assertIn("Note: cannot read the strings of 0483:5740 on bus 1 address 7: a probe without access, or another device with this ID\n", out)
        self.assertNotIn("WinUSB", out)

    def test_no_libusb(self):
        def find(**_kwargs):
            raise FakeNoBackendError("No backend available")

        usb = fake_usb([])
        usb.core.find = find
        result, out = self.check([], usb=usb)
        self.assertEqual(result, 1)
        self.assertIn("No libusb (No backend available)", out)

    def test_rules_only_on_linux(self):
        with mock.patch.object(setup, "rules_problems", return_value=["No udev rules x"]) as rules:
            self.assertEqual(self.check([])[0], 0)
            rules.assert_not_called()
            result, out = self.check([], platform="linux")
        self.assertEqual(result, 1)
        self.assertIn("No udev rules x", out)


if __name__ == "__main__":
    unittest.main()
