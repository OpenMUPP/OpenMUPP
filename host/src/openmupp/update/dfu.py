# SPDX-License-Identifier: GPL-3.0-or-later
"""DFU 1.1 writer for the DFU bootloader of OpenMUPP v1 (1209:0001, "OpenMUPP Bootloader").

The bootloader (dependencies/openmupp-bootloader, src/protocol/DfuProtocol.h)
writes block n of a download at the application start + n * 1024. Each block
has wTransferSize (1024) bytes, only the last block can be shorter. After a
DNLOAD, GETSTATUS reports dfuDNBUSY with bwPollTimeout until the block is in
the flash. The zero-length DNLOAD starts the manifestation: the bootloader
checks the image header and the CRC. A valid image gives dfuIDLE
(bitManifestationTolerant), and after that GETSTATUS the bootloader starts
the application. An image that is not valid gives dfuERROR with errVERIFY,
and the device stays in DFU mode.

dfu-util 0.11 exits with 0 also after errVERIFY (issue #159). download()
raises DfuError for each error state.
"""

import time
from typing import NamedTuple

from openmupp import usb as usbio

# wTransferSize of the bootloader (dfu::transferSize). The bootloader stalls
# a block of another size, so the value must be the same.
TRANSFER_SIZE = 1024
REQUEST_OUT = 0x21  # class, host to device, recipient interface
REQUEST_IN = 0xA1  # class, device to host, recipient interface
INTERFACE = 0
DNLOAD = 1
GETSTATUS = 3
CLRSTATUS = 4
GETSTATE = 5
ABORT = 6
TIMEOUT_MS = 5000
# The bootloader asks for a few ms for each block; a device that stays busy
# for this many GETSTATUS requests does not answer correctly.
MAX_POLLS = 1000

# DFU 1.1, section 6.1.2
STATES = {
    0: "appIDLE", 1: "appDETACH", 2: "dfuIDLE", 3: "dfuDNLOAD-SYNC", 4: "dfuDNBUSY", 5: "dfuDNLOAD-IDLE",
    6: "dfuMANIFEST-SYNC", 7: "dfuMANIFEST", 8: "dfuMANIFEST-WAIT-RESET", 9: "dfuUPLOAD-IDLE", 10: "dfuERROR",
}
STATE_IDLE = 2
STATE_DNBUSY = 4
STATE_DNLOAD_IDLE = 5
STATE_MANIFEST = 7
STATE_MANIFEST_WAIT_RESET = 8
STATE_ERROR = 10
STATUSES = {
    0x00: ("OK", "no error"),
    0x01: ("errTARGET", "the file is not for this device"),
    0x02: ("errFILE", "the file is not valid"),
    0x03: ("errWRITE", "the device cannot write the flash"),
    0x04: ("errERASE", "the flash erase failed"),
    0x05: ("errCHECK_ERASED", "the flash erase check failed"),
    0x06: ("errPROG", "the program function failed"),
    0x07: ("errVERIFY", "the bootloader refused the image: the image header or the CRC is not valid"),
    0x08: ("errADDRESS", "the image is larger than the application area"),
    0x09: ("errNOTDONE", "the download ended too early"),
    0x0A: ("errFIRMWARE", "the device firmware is corrupt"),
    0x0B: ("errVENDOR", "vendor error"),
    0x0C: ("errUSBR", "unexpected USB reset"),
    0x0D: ("errPOR", "unexpected power-on reset"),
    0x0E: ("errUNKNOWN", "unknown error"),
    0x0F: ("errSTALLEDPKT", "the device stalled an unexpected request"),
}
STATUS_VERIFY = 0x07


class DfuError(Exception):
    """A failed download. status and state are the last DFU status and state, or None."""

    def __init__(self, message, status=None, state=None):
        super().__init__(message)
        self.status = status
        self.state = state


class Status(NamedTuple):
    status: int
    poll_ms: int
    state: int


def status_text(status):
    name, text = STATUSES.get(status, ("status 0x%02X" % status, "unknown status"))
    return "%s (%s)" % (text, name)


def state_name(state):
    return STATES.get(state, "state %d" % state)


def get_status(device):
    reply = bytes(device.ctrl_transfer(REQUEST_IN, GETSTATUS, 0, INTERFACE, 6, TIMEOUT_MS))
    if len(reply) != 6:
        raise DfuError("GETSTATUS gave %d bytes, not 6" % len(reply))
    return Status(reply[0], int.from_bytes(reply[1:4], "little"), reply[4])


def _get_state(device):
    reply = bytes(device.ctrl_transfer(REQUEST_IN, GETSTATE, 0, INTERFACE, 1, TIMEOUT_MS))
    if len(reply) != 1:
        raise DfuError("GETSTATE gave %d bytes, not 1" % len(reply))
    return reply[0]


def _fail(status, what):
    return DfuError("%s: %s, state %s" % (what, status_text(status.status), state_name(status.state)), status.status, status.state)


def _wait(device, done_states, what, sleep):
    """GETSTATUS until the state is in done_states. The bootloader does the flash work between the requests."""
    for _ in range(MAX_POLLS):
        status = get_status(device)
        if status.state == STATE_ERROR or status.status != 0:
            raise _fail(status, what)
        if status.state in done_states:
            return status
        if status.state not in (STATE_DNBUSY, STATE_MANIFEST):
            raise _fail(status, what + ": unexpected state")
        sleep(status.poll_ms / 1000)
    raise DfuError("%s: the device is still busy after %d status requests" % (what, MAX_POLLS))


def _start_in_idle(device):
    # GETSTATE, not GETSTATUS: GETSTATUS in dfuIDLE after a valid
    # manifestation starts the application.
    state = _get_state(device)
    if state == STATE_ERROR:
        device.ctrl_transfer(REQUEST_OUT, CLRSTATUS, 0, INTERFACE, None, TIMEOUT_MS)
    elif state != STATE_IDLE:
        device.ctrl_transfer(REQUEST_OUT, ABORT, 0, INTERFACE, None, TIMEOUT_MS)
    state = _get_state(device)
    if state != STATE_IDLE:
        raise DfuError("the device is in %s, not in dfuIDLE" % state_name(state), state=state)


def _configure(usb, device):
    # The bootloader answers DFU requests only in configuration 1. The
    # operating system sets it on most hosts.
    try:
        device.get_active_configuration()
    except usb.core.USBError:
        device.set_configuration()


def _download_block(usb, device, block, data, what):
    try:
        device.ctrl_transfer(REQUEST_OUT, DNLOAD, block, INTERFACE, data, TIMEOUT_MS)
    except usb.core.USBError as error:
        if not usbio.is_stall(error):
            raise
        # A stalled DNLOAD puts the device into dfuERROR: the status tells why
        raise _fail(get_status(device), what) from None


def download(usb, device, data, progress=None, sleep=time.sleep):
    """Writes the image data to the application area and checks the manifestation.

    usb is the pyusb module (or a fake), device the DFU bootloader. progress
    gets (bytes written, total bytes) after each block. On success, the
    bootloader starts the application. Raises DfuError when the device reports
    an error, and usb.core.USBError for a USB failure. After an error, the
    probe stays in the bootloader and a new download can start.
    """
    data = bytes(data)
    if not data:
        raise DfuError("the image is empty")
    _configure(usb, device)
    with usbio.claimed_interface(usb, device, interface=0):
        _start_in_idle(device)
        offsets = range(0, len(data), TRANSFER_SIZE)
        for block, offset in enumerate(offsets):
            chunk = data[offset:offset + TRANSFER_SIZE]
            what = "block %d (offset 0x%X)" % (block, offset)
            _download_block(usb, device, block, chunk, what)
            _wait(device, (STATE_DNLOAD_IDLE,), what, sleep)
            if progress is not None:
                progress(offset + len(chunk), len(data))
        _download_block(usb, device, len(offsets), None, "the end of the download")
        _wait(device, (STATE_IDLE, STATE_MANIFEST_WAIT_RESET), "the check of the image", sleep)
