# SPDX-License-Identifier: GPL-3.0-or-later
"""The status panel and the actions of the GUI, without Qt, so that the tests need no PySide6.

An action runs the mupp command, so the GUI has the same checks, waits and messages as the command line.
"""

import contextlib
import io

from .. import cli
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


def run_action(usb, serial, arguments):
    """(ok, text): runs mupp --serial <serial> <arguments> and gives its output."""
    output = io.StringIO()
    with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
        try:
            ok = cli.main(["--serial", serial] + arguments, usb) == 0
        except SystemExit:
            ok = False
    return ok, output.getvalue().strip()


def status_lines(status, fault):
    """The lines of the status panel. fault is the latched supply fault: the firmware reports it in one reply only."""
    if status["supply"] is not None:
        status = dict(status, supply_fault=fault)
    return cli.status_text(status)
