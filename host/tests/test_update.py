# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of openmupp.update.update() and "mupp update" with a fake probe, fake bootloaders and real images."""

import contextlib
import errno
import gzip
import io
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

from openmupp import cli, image, releases, update
from openmupp.update import dfu
from test_an3155 import FakeBootloaderPort, port_info
from test_dfu import FakeDfuBootloader
from test_image import DATA
from test_releases import FakeGitHub, VERSION, entry
from test_mupp import FakeDevice, FakeNoBackendError, FakeUsbError, get_string, stall

SERIAL = "0123456789AB"
V1_VERSION = "v0.15.0-201-gc304b75"
MINI_VERSION = "v0.15.0-192-g9bb0762"
IMAGE_CODES = {"standalone": 0, "app-8k": 1}


def identity_reply(board, version, image_type="app-8k"):
    return bytes([1, IMAGE_CODES[image_type], 1, 0x02, len(board)]) + board.encode() + bytes([len(version)]) + version.encode()


def v1_image():
    return image.Image(gzip.decompress((DATA / "openmuppv1-cmsis-dap-app-8k.bin.gz").read_bytes()), None)


def mini_image():
    return image.read_hex(gzip.decompress((DATA / "mini-cmsis-dap-app-8k.hex.gz").read_bytes()).decode())


class FakeProbe(FakeDevice):
    """The firmware (CMSIS-DAP personality) with the identity and the switch request on EP0."""

    def __init__(self, world, identity):
        super().__init__(0x1209, 0x0001, product="OpenMUPP CMSIS-DAP", serial=SERIAL)
        self.world = world
        self.identity = identity

    def ctrl_transfer(self, request_type, request, value, index, data, timeout):
        self.ctrl_transfers.append((request_type, request, value))
        if (request_type, request) == (0xC0, 0x10):
            if self.identity is None:
                raise stall()
            return self.identity
        if (request_type, request, value) == (0x40, 0x0E, 0xB0):
            self.world.state = "bootloader"
            return 0
        raise stall()


class DfuDevice(FakeDfuBootloader):
    iManufacturer, iProduct, iSerialNumber = 1, 2, 3
    bus, address = 1, 9

    def __init__(self, **kwargs):
        super().__init__(**kwargs)
        self.strings = {1: "OpenMUPP", 2: "OpenMUPP Bootloader", 3: SERIAL}


class World:
    """The USB devices and serial ports of one probe: the firmware, then the bootloader, then the new firmware."""

    def __init__(self, board, state="firmware", identity=None, new_version=None, restarts=True, **bootloader):
        self.board = board
        self.state = state
        self.restarts = restarts
        self.firmware = FakeProbe(self, identity if identity is not None else identity_reply(board, "v0.14.0"))
        version = new_version or (V1_VERSION if board == "openmuppv1" else MINI_VERSION)
        self.new_firmware = FakeProbe(self, identity_reply(board, version))
        if board == "openmuppv1":
            self.bootloader = DfuDevice(**bootloader)
        else:
            self.bootloader = FakeDevice(0x0483, 0x5740, product="Bootloader", serial=SERIAL)
            self.port = FakeBootloaderPort(**bootloader)
        self.opened = []
        # The number of opens that fail, as before udev sets the permissions of the port
        self.denied_opens = 0

    def written(self):
        if self.board == "openmuppv1":
            return self.bootloader.start_pending
        return self.port.started

    def devices(self):
        if self.state == "bootloader" and self.written():
            self.state = "new" if self.restarts else "gone"
        return {"firmware": [self.firmware], "bootloader": [self.bootloader], "new": [self.new_firmware], "gone": []}[self.state]

    def usb(self):
        def find(find_all, idVendor, idProduct):
            return [d for d in self.devices() if (d.idVendor, d.idProduct) == (idVendor, idProduct)]

        return types.SimpleNamespace(
            core=types.SimpleNamespace(USBError=FakeUsbError, NoBackendError=FakeNoBackendError, find=find),
            util=types.SimpleNamespace(
                get_string=get_string,
                claim_interface=lambda device, interface: None,
                release_interface=lambda device, interface: None,
                dispose_resources=lambda device: None,
            ),
        )

    def comports(self):
        return [port_info("/dev/ttyACM0", serial_number=SERIAL)] if self.state == "bootloader" and self.board != "openmuppv1" else []

    def open_port(self, path):
        if self.denied_opens > 0:
            self.denied_opens -= 1
            raise PermissionError(errno.EACCES, "Permission denied")
        self.opened.append(path)
        self.port.close = lambda: self.opened.append("closed")
        return self.port


class UpdateTest(unittest.TestCase):
    def update(self, world, firmware, board=None, serial=None):
        self.steps = []
        return update.update(world.usb(), firmware, board, serial, progress=lambda step, done, total: self.steps.append((step, done, total)),
                             timeout_s=0.05, sleep=lambda _s: None, comports=world.comports, open_port=world.open_port)

    def assert_fails(self, world, firmware, text, in_bootloader, board=None):
        with self.assertRaises(update.UpdateError) as raised:
            self.update(world, firmware, board)
        self.assertIn(text, str(raised.exception))
        self.assertEqual(raised.exception.in_bootloader, in_bootloader)

    def test_openmuppv1(self):
        world = World("openmuppv1")
        firmware = v1_image()
        self.assertEqual(self.update(world, firmware), V1_VERSION)
        self.assertEqual(bytes(world.bootloader.flash[:len(firmware.data)]), firmware.data)
        self.assertIn((0x40, 0x0E, 0xB0), world.firmware.ctrl_transfers)
        steps = [step for step, _done, _total in self.steps]
        self.assertEqual(sorted(set(steps), key=steps.index), ["check", "bootloader", "write", "restart", "version"])
        self.assertEqual(self.steps[-3], ("write", len(firmware.data), len(firmware.data)))

    def test_mini(self):
        world = World("mini")
        firmware = mini_image()
        self.assertEqual(self.update(world, firmware), MINI_VERSION)
        self.assertEqual(bytes(world.port.flash[0x2000:0x2000 + len(firmware.data)]), firmware.data)
        self.assertEqual(world.opened, ["/dev/ttyACM0", "closed"])

    def test_waits_for_the_permissions_of_the_port(self):
        world = World("mini")
        world.denied_opens = 3
        self.assertEqual(self.update(world, mini_image()), MINI_VERSION)
        self.assertEqual(world.denied_opens, 0)
        self.assertEqual(world.opened, ["/dev/ttyACM0", "closed"])

    def test_port_without_permissions(self):
        world = World("mini")
        world.denied_opens = float("inf")
        with self.assertRaises(update.UpdateError) as raised:
            self.update(world, mini_image())
        self.assertRegex(str(raised.exception), "^cannot open /dev/ttyACM0 in 0 s: .*Permission denied. On Linux, run 'mupp setup'$")
        self.assertEqual((raised.exception.in_bootloader, raised.exception.retry, raised.exception.board), (True, True, "mini"))
        self.assertEqual(world.opened, [])

    def test_mini_in_the_bootloader_needs_the_board(self):
        self.assert_fails(World("mini", state="bootloader"), mini_image(), "give it with --board", True)
        self.assertEqual(self.update(World("mini", state="bootloader"), mini_image(), board="mini"), MINI_VERSION)

    def test_openmuppv1_in_the_bootloader(self):
        self.assertEqual(self.update(World("openmuppv1", state="bootloader"), v1_image()), V1_VERSION)
        self.assert_fails(World("openmuppv1", state="bootloader"), v1_image(), "not the bootloader of mini", True, board="mini")

    def test_image_of_another_board(self):
        world = World("mini")
        self.assert_fails(world, v1_image(), "the image is not for this probe", False)
        self.assertNotIn((0x40, 0x0E, 0xB0), world.firmware.ctrl_transfers)

    def test_image_of_another_stm32f1_board(self):
        world = World("stlinkv21")
        self.assert_fails(world, mini_image(), "the image is not for stlinkv21", False)
        self.assertNotIn((0x40, 0x0E, 0xB0), world.firmware.ctrl_transfers)

    def test_retry_only_after_the_start_of_the_write(self):
        with self.assertRaises(update.UpdateError) as raised:
            self.update(World("mini", corrupt_reads=True), mini_image())
        self.assertEqual((raised.exception.retry, raised.exception.board), (True, "mini"))
        # In the bootloader, but the same command gives the same error
        with self.assertRaises(update.UpdateError) as raised:
            self.update(World("mini", state="bootloader"), v1_image(), board="mini")
        self.assertEqual((raised.exception.in_bootloader, raised.exception.retry), (True, False))

    def test_standalone_firmware(self):
        world = World("mini", identity=identity_reply("mini", "v0.14.0", "standalone"))
        self.assert_fails(world, mini_image(), "runs the standalone image", False)

    def test_board_differs_from_the_identity(self):
        self.assert_fails(World("mini"), mini_image(), "the probe is a mini, not a stlinkv21", False, board="stlinkv21")

    def test_old_firmware_needs_the_board(self):
        world = World("mini", identity=b"")
        world.firmware.identity = None
        self.assert_fails(world, mini_image(), "from before the identity request", False)
        world = World("mini")
        world.firmware.identity = None
        self.assertEqual(self.update(world, mini_image(), board="mini"), MINI_VERSION)

    def test_write_failure_stays_in_the_bootloader(self):
        world = World("mini", corrupt_reads=True)
        self.assert_fails(world, mini_image(), "the write failed: the read-back", True)
        self.assertEqual(world.state, "bootloader")
        self.assertEqual(world.opened[-1], "closed")

    def test_dfu_refusal(self):
        world = World("openmuppv1")
        world.bootloader.run_work = lambda: setattr(world.bootloader, "state", dfu.STATE_ERROR) or setattr(world.bootloader, "status", dfu.STATUS_VERIFY)
        self.assert_fails(world, v1_image(), "errVERIFY", True)

    def test_firmware_does_not_start(self):
        self.assert_fails(World("openmuppv1", restarts=False), v1_image(), "it did not start", True)

    def test_other_version(self):
        self.assert_fails(World("mini", new_version="v0.14.0"), mini_image(), "reports version v0.14.0, which is not the version of the image", False)

    def test_no_probe(self):
        world = World("mini", state="gone")
        self.assert_fails(world, mini_image(), "no probe found", False)


class CommandUpdateTest(unittest.TestCase):
    def run_cli(self, world, argv):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(argv, usb=world.usb())
        return code, out.getvalue(), err.getvalue()

    def write_image(self, data):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        path = Path(temp.name, "openmupp-app-8k.bin")
        path.write_bytes(data)
        return str(path)

    def test_update(self):
        world = World("openmuppv1")
        code, out, err = self.run_cli(world, ["update", "--file", self.write_image(v1_image().data)])
        self.assertEqual(code, 0, err)
        self.assertIn("Starting the bootloader ...", out)
        self.assertIn("Writing %d bytes ..." % len(v1_image().data), out)
        self.assertIn("The probe runs firmware %s" % V1_VERSION, out)

    def test_progress_callback(self):
        world = World("openmuppv1")
        steps = []
        with contextlib.redirect_stdout(io.StringIO()):
            code = cli.main(["update", "--file", self.write_image(v1_image().data)], usb=world.usb(), progress=lambda *step: steps.append(step))
        self.assertEqual(code, 0)
        self.assertEqual([step for step, _done, _total in steps if step != update.WRITE], [update.CHECK, update.BOOTLOADER_STEP, update.RESTART, update.VERSION])
        total = len(v1_image().data)
        self.assertEqual((steps[2], steps[-3]), ((update.WRITE, 0, total), (update.WRITE, total, total)))

    def test_failure_tells_to_run_again(self):
        world = World("openmuppv1")
        world.bootloader.run_work = lambda: setattr(world.bootloader, "state", dfu.STATE_ERROR) or setattr(world.bootloader, "status", dfu.STATUS_VERIFY)
        code, _out, err = self.run_cli(world, ["update", "--file", self.write_image(v1_image().data)])
        self.assertEqual(code, 1)
        self.assertIn("The update failed: the DFU write failed", err)
        self.assertIn("The probe stays in the bootloader. Run the same command again", err)

    def test_bootloader_error_before_the_write(self):
        world = World("openmuppv1", state="bootloader")
        code, _out, err = self.run_cli(world, ["update", "--file", self.write_image(v1_image().data), "--board", "mini"])
        self.assertEqual(code, 1)
        self.assertIn("not the bootloader of mini", err)
        self.assertIn("The probe runs the bootloader.", err)
        self.assertNotIn("Run the same command again", err)

    def test_retry_hint_names_the_stm32f1_board(self):
        error = update.UpdateError("the write failed", True)
        error.retry, error.board = True, "mini"
        path = self.write_image(mini_image().data)
        with mock.patch.object(update, "update", side_effect=error):
            _code, _out, err = self.run_cli(World("mini"), ["update", "--file", path])
            self.assertIn("Run the same command again with --board mini", err)
            _code, _out, err = self.run_cli(World("mini"), ["update", "--file", path, "--board", "mini"])
            self.assertIn("Run the same command again\n", err)

    def test_bad_file(self):
        code, _out, err = self.run_cli(World("openmuppv1"), ["update", "--file", "missing.bin"])
        self.assertEqual(code, 1)
        self.assertIn("Cannot read the image", err)

    def test_id_is_refused(self):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            cli.main(["--id", "1209:0001", "update", "--file", "x.bin"], usb=World("openmuppv1").usb())


class CommandUpdateLatestTest(unittest.TestCase):
    """update latest and update --check with a fake GitHub API."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        patcher = mock.patch.object(releases, "cache_dir", return_value=temp.name)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.cache = temp.name
        data = v1_image().data
        self.entry = entry("openmuppv1", ["cmsis-dap"], data)
        self.github = FakeGitHub(files={self.entry["file"]: data},
                                 manifest={"format": 1, "version": VERSION, "images": [self.entry]})

    def run_cli(self, world, argv):
        out, err = io.StringIO(), io.StringIO()
        with self.github.patch(), contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(argv, usb=world.usb())
        return code, out.getvalue(), err.getvalue()

    def test_update_latest(self):
        world = World("openmuppv1")
        code, out, err = self.run_cli(world, ["update", "latest"])
        self.assertEqual(code, 0, err)
        self.assertIn("Downloading %s ..." % self.entry["file"], out)
        self.assertIn("The probe runs firmware %s" % V1_VERSION, out)
        self.assertEqual(bytes(world.bootloader.flash[:len(v1_image().data)]), v1_image().data)
        self.assertTrue(Path(self.cache, VERSION, self.entry["file"]).is_file())

    def test_update_of_a_draft_by_version(self):
        self.github = FakeGitHub(draft=True, files={self.entry["file"]: v1_image().data},
                                 manifest={"format": 1, "version": VERSION, "images": [self.entry]})
        code, _out, err = self.run_cli(World("openmuppv1"), ["update", "latest", "--version", VERSION])
        self.assertEqual(code, 0, err)

    def test_check_changes_nothing(self):
        world = World("openmuppv1")
        code, out, err = self.run_cli(world, ["update", "--check"])
        self.assertEqual(code, 0, err)
        self.assertIn("Installed: v0.14.0 (board openmuppv1, image app-8k, personalities cmsis-dap", out)
        self.assertIn("Latest: %s (%s)" % (VERSION, self.entry["file"]), out)
        self.assertIn("Run 'mupp update latest' to install it.", out)
        self.assertEqual(world.state, "firmware")
        self.assertNotIn((0x40, 0x0E, 0xB0), world.firmware.ctrl_transfers)
        self.assertFalse(Path(self.cache, VERSION).exists())

    def test_check_up_to_date(self):
        code, out, _err = self.run_cli(World("openmuppv1", identity=identity_reply("openmuppv1", VERSION)), ["update", "--check"])
        self.assertEqual(code, 0)
        self.assertNotIn("Run 'mupp update latest'", out)

    def test_no_image_for_the_personalities(self):
        world = World("mini")
        code, _out, err = self.run_cli(world, ["update", "latest"])
        self.assertEqual(code, 1)
        self.assertIn("Cannot get the release image: the release %s has no app-8k image for mini" % VERSION, err)
        self.assertEqual(world.state, "firmware")

    def test_no_network(self):
        error = releases.ReleaseError("cannot connect to GitHub (offline). Download the image from %s and use --file" % releases.RELEASES_PAGE)
        with mock.patch.object(releases, "release", side_effect=error):
            code, _out, err = self.run_cli(World("openmuppv1"), ["update", "latest"])
        self.assertEqual(code, 1)
        self.assertIn("use --file", err)

    def test_bootloader_needs_file(self):
        code, _out, err = self.run_cli(World("openmuppv1", state="bootloader"), ["update", "latest"])
        self.assertEqual(code, 1)
        self.assertIn("cannot tell its personalities: give the image with --file", err)
        self.assertIn("The probe runs the bootloader.", err)

    def test_old_firmware_needs_file(self):
        world = World("openmuppv1")
        world.firmware.identity = None
        code, _out, err = self.run_cli(world, ["update", "--check"])
        self.assertEqual(code, 1)
        self.assertIn("from before the identity request", err)

    def test_failure_names_the_downloaded_file(self):
        world = World("openmuppv1")
        world.bootloader.run_work = lambda: setattr(world.bootloader, "state", dfu.STATE_ERROR) or setattr(world.bootloader, "status", dfu.STATUS_VERIFY)
        code, _out, err = self.run_cli(world, ["update", "latest"])
        self.assertEqual(code, 1)
        self.assertIn("Run 'mupp update --file %s --board openmuppv1'" % Path(self.cache, VERSION, self.entry["file"]), err)
        world = World("openmuppv1")
        world.bootloader.run_work = lambda: setattr(world.bootloader, "state", dfu.STATE_ERROR) or setattr(world.bootloader, "status", dfu.STATUS_VERIFY)
        code, _out, err = self.run_cli(world, ["update", "latest", "--serial", SERIAL])
        self.assertEqual(code, 1)
        self.assertIn("Run 'mupp update --file %s --board openmuppv1 --serial %s'" % (Path(self.cache, VERSION, self.entry["file"]), SERIAL), err)

    def test_options(self):
        for argv in (["update"], ["update", "latest", "--file", "x.bin"], ["update", "--check", "latest"],
                     ["update", "--file", "x.bin", "--version", VERSION]):
            with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                cli.main(argv, usb=World("openmuppv1").usb())


if __name__ == "__main__":
    unittest.main()
