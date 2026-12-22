# SPDX-License-Identifier: GPL-3.0-or-later
"""The firmware update procedure of "mupp update" (docs/firmware-update.md, "Update with mupp").

update() reads the identity of the probe, checks the image for its board,
starts the bootloader, writes the image with the writer of the board (DFU on
OpenMUPP v1, AN3155 on the STM32F1 boards), waits for the firmware with the
same serial number, and compares the version of the firmware with the image.

A failure after the start of the bootloader leaves the probe in the
bootloader. The same update again, with the board (the bootloader of the
STM32F1 boards cannot tell it), then completes it.
"""

import errno
import time

from openmupp import image
from openmupp.probe import ProbeError, request_identity, send_command
from openmupp.update import an3155, dfu
from openmupp.usb import BOOTLOADER, ENUMERATION_TIMEOUT_S, PERSONALITIES, find_devices, get_string, send_ep0_request

DFU_ID = (0x1209, 0x0001)
AN3155_ID = an3155.USB_ID
# The steps for the progress callback, in this order
CHECK = "check"
BOOTLOADER_STEP = "bootloader"
WRITE = "write"
RESTART = "restart"
VERSION = "version"


class UpdateError(Exception):
    """A failed update.

    in_bootloader: the probe is (or can be) in the bootloader now. retry: the
    failure came in or after the write, so the same update again can complete
    it; board is then the board of the probe.
    """

    def __init__(self, message, in_bootloader=False):
        super().__init__(message)
        self.in_bootloader = in_bootloader
        self.retry = False
        self.board = None


def _usb_id(device):
    return device.idVendor, device.idProduct


def _board_of_bootloader(device, board):
    """The board of a probe that runs the bootloader: from the USB ID, or from --board."""
    if _usb_id(device) == DFU_ID:
        if board not in (None, "openmuppv1"):
            raise UpdateError("the probe runs the DFU bootloader of OpenMUPP v1, not the bootloader of %s" % board, True)
        return "openmuppv1"
    if _usb_id(device) != AN3155_ID:
        raise UpdateError("the probe runs a bootloader that mupp cannot write (%04x:%04x). Use dfu-util" % _usb_id(device), True)
    if board is None:
        raise UpdateError("the probe runs the bootloader, which cannot tell its board: give it with --board (%s)" % ", ".join(
            name for name, target in image.TARGETS.items() if target.arch == "cortex-m3"), True)
    if image.TARGETS.get(board, image.TARGETS["openmuppv1"]).arch != "cortex-m3":
        raise UpdateError("the probe runs the serial bootloader of the STM32F1 boards, not the bootloader of %s" % board, True)
    return board


def _board_of_firmware(usb, device, board):
    """The board from the identity request, checked against --board."""
    try:
        identity = request_identity(usb, device)
    except (usb.core.USBError, ProbeError) as error:
        raise UpdateError("cannot read the identity of the probe: %s" % error)
    if identity is None:
        if board is None:
            raise UpdateError("the firmware is from before the identity request, so mupp cannot read the board: give it with --board")
        return board
    if identity["image"] != image.APP_8K:
        raise UpdateError("the probe runs the %s image, which has no bootloader for mupp. Write the app-8k image with a debug probe, or as docs/firmware-update.md tells" % identity["image"])
    if board is not None and board != identity["board"]:
        raise UpdateError("the probe is a %s, not a %s" % (identity["board"], board))
    return identity["board"]


def _start_bootloader(usb, active, device):
    try:
        if not send_ep0_request(usb, device, PERSONALITIES[BOOTLOADER][0]):
            # Firmware from before the EP0 request: the command on the command interface
            send_command(usb, device, active, BOOTLOADER)
    except ProbeError as error:
        raise UpdateError("the firmware refused the start of the bootloader: %s" % error)
    except (usb.core.USBError, NotImplementedError) as error:
        raise UpdateError("cannot send the bootloader request: %s" % error)
    finally:
        usb.util.dispose_resources(device)


def _wait(find, what, timeout_s, sleep):
    deadline = time.monotonic() + timeout_s
    while True:
        found = find()
        if found is not None:
            return found
        if time.monotonic() >= deadline:
            raise UpdateError("%s did not show in %.0f s" % (what, timeout_s), True)
        sleep(0.2)


def _one(found):
    return found[0] if len(found) == 1 else None


def _write_dfu(usb, serial, data, progress, timeout_s, sleep):
    device = _wait(lambda: _one([d for name, d in find_devices(usb, serial) if name == BOOTLOADER and _usb_id(d) == DFU_ID]),
                   "the DFU bootloader", timeout_s, sleep)
    try:
        dfu.download(usb, device, data, progress=progress, sleep=sleep)
    except dfu.DfuError as error:
        raise UpdateError("the DFU write failed: %s" % error, True)
    except (usb.core.USBError, NotImplementedError) as error:
        raise UpdateError("the DFU write failed: %s" % error, True)
    finally:
        usb.util.dispose_resources(device)


def _open_serial(path):
    import serial
    return serial.Serial(path, timeout=an3155.TIMEOUT_S)


def _write_an3155(serial, data, progress, timeout_s, sleep, comports, open_port):
    open_error = None

    def find_and_open():
        nonlocal open_error
        open_error = None
        try:
            path = an3155.find_port(serial, comports)
        except an3155.An3155Error:
            return None
        try:
            return open_port(path)
        except OSError as error:
            # The port shows before udev sets its owner and mode, so the open can fail at first
            hint = ". On Linux, run 'mupp setup'" if error.errno == errno.EACCES else ""
            open_error = "cannot open %s in %.0f s: %s%s" % (path, timeout_s, error, hint)
            return None

    try:
        port = _wait(find_and_open, "the serial port of the bootloader", timeout_s, sleep)
    except UpdateError as error:
        raise UpdateError(open_error or str(error), True)
    try:
        an3155.download(port, data, progress=progress, sleep=sleep)
    except (an3155.An3155Error, OSError) as error:
        raise UpdateError("the write failed: %s" % error, True)
    finally:
        port.close()


def _find_probe(usb, serial):
    found = find_devices(usb, serial)
    if not found:
        raise UpdateError("no probe found" + (" with the serial number %s" % serial if serial else ""))
    if len(found) > 1:
        raise UpdateError("more than one probe: select one with --serial")
    return found[0]


def read_probe(usb, serial=None):
    """The identity of the one probe (with this serial number), for the selection of a release image. Raises UpdateError."""
    active, device = _find_probe(usb, serial)
    if active == BOOTLOADER:
        raise UpdateError("the probe runs the bootloader, which cannot tell its personalities: give the image with --file", True)
    try:
        identity = request_identity(usb, device)
    except (usb.core.USBError, ProbeError) as error:
        raise UpdateError("cannot read the identity of the probe: %s" % error)
    finally:
        usb.util.dispose_resources(device)
    if identity is None:
        raise UpdateError("the firmware is from before the identity request, so mupp cannot select the image: give it with --file")
    return identity


def update(usb, firmware, board=None, serial=None, progress=None, timeout_s=ENUMERATION_TIMEOUT_S, sleep=time.sleep,
           comports=None, open_port=_open_serial):
    """Writes the image.Image firmware to the one probe (with this serial number) and checks the result.

    progress(step, done, total) gets each step (CHECK, BOOTLOADER_STEP, WRITE,
    RESTART, VERSION) with done and total 0, and the bytes of WRITE. Returns
    the version of the new firmware. Raises UpdateError. comports and
    open_port select the serial ports (pyserial by default).
    """
    def report(step, done=0, total=0):
        if progress is not None:
            progress(step, done, total)

    active, device = _find_probe(usb, serial)
    serial = get_string(usb, device, device.iSerialNumber)
    if not serial:
        raise UpdateError("cannot read the serial number of the probe: on Linux, run 'mupp setup'", active == BOOTLOADER)

    report(CHECK)
    if active == BOOTLOADER:
        board = _board_of_bootloader(device, board)
    else:
        board = _board_of_firmware(usb, device, board)
    try:
        header = image.check(firmware, board)
    except image.ImageError as error:
        raise UpdateError("the image is not for this probe: %s" % error, active == BOOTLOADER)
    data = firmware.data[:header.length]

    if active != BOOTLOADER:
        report(BOOTLOADER_STEP)
        _start_bootloader(usb, active, device)

    def write_progress(done, total):
        report(WRITE, done, total)

    try:
        report(WRITE, 0, len(data))
        # The writer of the board: the DFU bootloader of the CH32V307, the AN3155 bootloader of the STM32F1
        if image.TARGETS[board].arch == "riscv":
            _write_dfu(usb, serial, data, write_progress, timeout_s, sleep)
        else:
            _write_an3155(serial, data, write_progress, timeout_s, sleep, comports, open_port)

        report(RESTART)
        active, device = _wait(lambda: _one([(n, d) for n, d in find_devices(usb, serial) if n != BOOTLOADER]),
                               "the firmware (the image is written, but it did not start)", timeout_s, sleep)
    except UpdateError as error:
        error.retry, error.board = error.in_bootloader, board
        raise
    report(VERSION)
    try:
        identity = request_identity(usb, device)
    except (usb.core.USBError, ProbeError) as error:
        raise UpdateError("the firmware runs (%s), but its identity is not readable: %s" % (active, error))
    finally:
        usb.util.dispose_resources(device)
    if identity is None:
        raise UpdateError("the firmware runs (%s), but it has no identity request: is it an old image?" % active)
    if identity["version"].encode("ascii", "replace") not in data:
        raise UpdateError("the firmware reports version %s, which is not the version of the image" % identity["version"])
    return identity["version"]
