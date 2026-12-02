# SPDX-License-Identifier: GPL-3.0-or-later
"""The probe list of the GUI, without Qt, so that the tests need no PySide6."""

from ..probe import read_status
from ..usb import find_devices, get_string

# (status key, column title) of the probe list
COLUMNS = (("serial", "Serial"), ("board", "Board"), ("personality", "Personality"), ("version", "Version"))
# On Windows, a probe that another program (for example a debugger) has open is also not readable
NO_ACCESS = "%d device(s) in use by another program or without access: on Linux, run 'mupp setup' and plug in the probe again"


def poll(usb, dap_serial=None):
    """(rows, message): the read_status() of each probe and a text for the status bar.

    It reads only the identity on EP0, so a debugger that has the interface keeps it. Only the probe with the
    serial number dap_serial also gets the CMSIS-DAP fields, which claim the interface: the GUI asks for them
    only on a request of the user. That row has "dap_read" True.
    """
    try:
        unreadable = []
        rows = []
        for name, device in find_devices(usb, unreadable=unreadable):
            dap = dap_serial is not None and get_string(usb, device, device.iSerialNumber) == dap_serial
            rows.append(dict(read_status(usb, name, device, dap=dap), dap_read=dap))
    except (usb.core.USBError, usb.core.NoBackendError) as error:
        return [], "Cannot read the USB devices: %s" % error
    # A failed read shows "-" as old firmware does, so the message tells it
    messages = ["%s: %s" % (row["serial"], row["error"]) for row in rows if row["error"]]
    if unreadable:
        messages.append(NO_ACCESS % len(unreadable))
    if not rows and not unreadable:
        messages.append("No probe found")
    return rows, "; ".join(messages)


def row_texts(status):
    """The texts of the columns for one read_status()."""
    return [status[key] or "-" for key, _title in COLUMNS]
