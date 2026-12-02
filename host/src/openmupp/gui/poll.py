# SPDX-License-Identifier: GPL-3.0-or-later
"""The probe list of the GUI, without Qt, so that the tests need no PySide6."""

from ..probe import read_status
from ..usb import find_devices

# (status key, column title) of the probe list
COLUMNS = (("serial", "Serial"), ("board", "Board"), ("personality", "Personality"), ("version", "Version"))
NO_ACCESS = "%d device(s) without access: on Linux, run 'mupp setup' and plug in the probe again"


def poll(usb):
    """(rows, message): the read_status() of each probe and a text for the status bar.

    It reads only the identity on EP0, so a debugger that has the interface keeps it.
    """
    try:
        unreadable = []
        rows = [read_status(usb, name, device, dap=False) for name, device in find_devices(usb, unreadable=unreadable)]
    except (usb.core.USBError, usb.core.NoBackendError) as error:
        return [], "Cannot read the USB devices: %s" % error
    if unreadable:
        return rows, NO_ACCESS % len(unreadable)
    return rows, "" if rows else "No probe found"


def row_texts(status):
    """The texts of the columns for one read_status()."""
    return [status[key] or "-" for key, _title in COLUMNS]
