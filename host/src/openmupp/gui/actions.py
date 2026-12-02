# SPDX-License-Identifier: GPL-3.0-or-later
"""The status panel and the actions of the GUI, without Qt, so that the tests need no PySide6.

An action runs the mupp command, so the GUI has the same checks, waits and messages as the command line.
"""

import contextlib
import io
import subprocess

from .. import cli, setup
from ..usb import BOOTLOADER, UNKNOWN


def actions(status):
    """(label, mupp arguments) of each action that the active personality and the firmware of the probe have."""
    active = status["personality"]
    if active in (None, BOOTLOADER, UNKNOWN):
        return []
    result = [("Switch to %s" % name, ["switch", name]) for name in status["personalities"] or () if name != active]
    if active == "cmsis-dap":
        # A field is None when the firmware does not have the command
        if status["supply"] is not None:
            result += [("Power on", ["power", "on"]), ("Power off", ["power", "off"])]
        if status["bridge"] is not None:
            result += [("Bridge %s" % mode, ["bridge", mode]) for mode in ("off", "on", "auto")]
        if status["uart"] is not None:
            result += [("UART %s" % mode, ["uart", mode]) for mode in ("normal", "single")]
    result.append(("Reset", ["reset"]))
    return result


def update_arguments(status, board, path=None):
    """The mupp arguments that update the probe from the image at path, or from the latest release without a path.

    board is the board from an earlier identity of the probe. The STM32F1 bootloader cannot tell its board, so
    the arguments give it when the probe runs the bootloader.
    """
    arguments = ["update", "--file", path] if path else ["update", "latest"]
    if status["personality"] == BOOTLOADER and board is not None:
        arguments += ["--board", board]
    return arguments


def can_read_release(status):
    """True when the probe can tell its board and personalities, which "update latest" and "update --check" need."""
    return status["personality"] not in (None, BOOTLOADER, UNKNOWN)


def command_text(serial, arguments):
    """The mupp command line that does the same as run_action(), for a terminal."""
    return "mupp " + subprocess.list2cmdline(["--serial", serial] + arguments)


def recovery_command(serial, arguments, board):
    """The terminal command that completes a failed "update --file" on the probe in the bootloader, or None.

    The STM32F1 bootloader cannot tell its board, so the command gives --board when board is known. For
    "update latest", the message of mupp names the downloaded file and the serial number: None.
    """
    if arguments[:2] != ["update", "--file"]:
        return None
    return command_text(serial, update_arguments({"personality": BOOTLOADER}, board, arguments[2]))


SETUP_CHECK = ["setup", "--check"]


def setup_actions():
    """(label, mupp arguments) of the setup panel. Only Linux has udev rules to install."""
    result = [("Check setup", SETUP_CHECK)]
    if setup.is_linux():
        result.append(("Install udev rules", ["setup"]))
    return result


def run_action(usb, serial, arguments, progress=None):
    """(ok, text): runs mupp --serial <serial> <arguments> and gives its output. serial None selects no probe.

    progress(step, done, total) gets the progress of an update.
    """
    output = io.StringIO()
    with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
        try:
            ok = cli.main(([] if serial is None else ["--serial", serial]) + arguments, usb, progress) == 0
        except SystemExit:
            ok = False
    return ok, output.getvalue().strip()


def status_lines(status, fault):
    """The lines of the status panel. fault is the latched supply fault: the firmware reports it in one reply only."""
    if status["supply"] is not None:
        status = dict(status, supply_fault=fault)
    return cli.status_text(status)
