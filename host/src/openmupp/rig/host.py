# SPDX-License-Identifier: GPL-3.0-or-later
"""The host program of the factory test rig. It has no test logic. It finds the rig and the DUT, writes the DUT
test image with wchisp, relays the frames between the rig and the DUT, and shows the log and the result of the
rig to the operator. See docs/rig-protocol.md.

The serial ports and the wchisp call are arguments of run(), so the tests use fakes."""

import shutil
import subprocess
import sys
import time

from . import protocol
from .protocol import Code, Decoder, Endpoint, Frame, Status

# Role -> (USB ID, product string)
DEVICES = {Endpoint.RIG: ((0x1209, 0x0003), "OpenMUPP test rig"),
           Endpoint.DUT: ((0x1209, 0x0001), "OpenMUPP DUT test image")}
PING_TIMEOUT_S = 0.3
# The time that the DUT needs to enumerate after wchisp has written the image
DUT_WAIT_S = 20.0
WCHISP_TIMEOUT_S = 120.0


class RigError(Exception):
    pass


class Link:
    """The frames of one serial port. port has in_waiting, read(size) and write(data), like serial.Serial."""

    def __init__(self, port, path):
        self.port = port
        self.path = path
        self._decoder = Decoder()
        self._frames = []

    def send(self, frame):
        try:
            self.port.write(protocol.encode(frame))
        except OSError as error:
            raise RigError("cannot write to %s: %s" % (self.path, error))

    def poll(self):
        """The next frame that is already there, or None. Waits only for the timeout of the port."""
        if not self._frames:
            try:
                self._frames = self._decoder.feed(self.port.read(self.port.in_waiting or 1))
            except OSError as error:
                raise RigError("cannot read from %s: %s" % (self.path, error))
        return self._frames.pop(0) if self._frames else None

    def close(self):
        self.port.close()


class Sequence:
    def __init__(self):
        self._value = 0

    def next(self):
        self._value = (self._value + 1) & 0xFF
        return self._value


def ping(link, sequence, timeout_s, clock=time.monotonic):
    """The role of the endpoint on the link, or None when it does not reply with a Ping reply."""
    number = sequence.next()
    link.send(Frame(Endpoint.RIG, Endpoint.HOST, number, Code.PING))
    deadline = clock() + timeout_s
    while clock() < deadline:
        frame = link.poll()
        if (frame and frame.destination == Endpoint.HOST and frame.sequence == number and frame.code == Code.PING | protocol.REPLY_FLAG
                and len(frame.payload) == 3 and frame.payload[0] == Status.OK and frame.payload[1] == protocol.VERSION
                and frame.payload[2] in (Endpoint.RIG, Endpoint.DUT)):
            return Endpoint(frame.payload[2])
    return None


def candidates(comports, wanted):
    """The serial ports that can have a role in wanted: its USB ID and its product string. A port with another
    product string, for example the UART of a probe, gets no Ping. Not each OS gives the product string: a port
    without one gets a Ping."""
    return [p for p in comports() if any((p.vid, p.pid) == DEVICES[role][0] and p.product in (None, DEVICES[role][1]) for role in wanted)]


def discover(comports, open_port, sequence, wanted, skip=(), timeout_s=PING_TIMEOUT_S):
    """Pings the candidate ports. Returns {role: Link} for the roles in wanted. Closes the other ports.
    Raises RigError when a role has more than one port."""
    found = {}
    for info in candidates(comports, wanted):
        if info.device in skip:
            continue
        try:
            link = Link(open_port(info.device), info.device)
        except OSError as error:
            raise RigError("cannot open %s: %s" % (info.device, error))
        role = ping(link, sequence, timeout_s)
        if role in wanted and role not in found:
            found[role] = link
            continue
        link.close()
        if role in found:
            raise RigError("more than one %s serial port: %s and %s" % (role.name.lower(), found[role].path, info.device))
    return found


def run_wchisp(image):
    """Writes the image to the ROM bootloader of the CH32V307 with the external command wchisp."""
    if shutil.which("wchisp") is None:
        raise RigError("wchisp is not installed or not in PATH: it writes the DUT test image")
    try:
        result = subprocess.run(["wchisp", "flash", image], capture_output=True, text=True, timeout=WCHISP_TIMEOUT_S)
    except subprocess.TimeoutExpired:
        raise RigError("wchisp did not finish in %.0f s" % WCHISP_TIMEOUT_S)
    if result.returncode != 0:
        raise RigError("wchisp failed: %s" % (result.stderr.strip() or result.stdout.strip() or "exit code %d" % result.returncode))


def printable(payload):
    """The text of a log or prompt payload, without control characters (the terminal of the operator)."""
    text = bytes(payload).decode("utf-8", errors="replace")
    return "".join(c if c.isprintable() else "?" for c in text)


def ask_operator(text, ask, out):
    while True:
        answer = ask("%s [y/n] " % text).strip().lower()
        if answer in ("y", "yes"):
            return 1
        if answer in ("n", "no"):
            return 0
        out("Answer y or n")


def handle_host_frame(frame, rig, ask, out):
    """Executes a command with the destination host and replies to the rig. Returns True, False for a PASS or
    FAIL result, and None for each other command."""
    status, data, result = Status.OK, b"", None
    if frame.is_reply:
        return None  # The host program sends no request to the rig after the discovery
    if frame.code == Code.PING:
        data = bytes([protocol.VERSION, Endpoint.HOST])
    elif frame.code == Code.LOG:
        out("rig: " + printable(frame.payload))
    elif frame.code == Code.PROMPT:
        data = bytes([ask_operator(printable(frame.payload), ask, out)])
    elif frame.code == Code.RESULT:
        if len(frame.payload) != 1:
            status = Status.BAD_LENGTH
        elif frame.payload[0] > 1:
            status = Status.BAD_ARGUMENT
        else:
            result = bool(frame.payload[0])
    else:
        status = Status.UNKNOWN_CODE
    # The length of a Log or Prompt payload has no limit but the frame size, so a reply always fits
    rig.send(protocol.make_reply(frame, Endpoint.HOST, status, data))
    return result


def relay(rig, dut, ask, out):
    """Relays frames by their destination until the rig sends a result. Returns True for PASS, False for FAIL."""
    while True:
        frame = rig.poll()
        if frame:
            if frame.destination == Endpoint.DUT:
                dut.send(frame)
            elif frame.destination == Endpoint.HOST:
                result = handle_host_frame(frame, rig, ask, out)
                if result is not None:
                    return result
        frame = dut.poll()
        if frame and frame.destination == Endpoint.RIG:
            rig.send(frame)


def run(comports, open_port, image=None, flash=run_wchisp, ask=input, out=print, clock=time.monotonic, sleep=time.sleep,
        ping_timeout_s=PING_TIMEOUT_S, dut_wait_s=DUT_WAIT_S):
    """Finds the rig, writes the image (when given), finds the DUT and relays until the result.
    Returns True for PASS, False for FAIL. Raises RigError."""
    sequence = Sequence()
    links = {}
    try:
        links.update(discover(comports, open_port, sequence, (Endpoint.RIG,), timeout_s=ping_timeout_s))
        if Endpoint.RIG not in links:
            raise RigError("no rig found (serial port %04x:%04x, product \"%s\")" % (DEVICES[Endpoint.RIG][0] + (DEVICES[Endpoint.RIG][1],)))
        out("Rig: %s" % links[Endpoint.RIG].path)
        if image is not None:
            out("Writing %s to the DUT with wchisp ..." % image)
            flash(image)
        deadline = clock() + (dut_wait_s if image is not None else 0)
        while True:
            links.update(discover(comports, open_port, sequence, (Endpoint.DUT,), skip=[links[Endpoint.RIG].path], timeout_s=ping_timeout_s))
            if Endpoint.DUT in links:
                break
            if clock() >= deadline:
                raise RigError("no DUT found (serial port %04x:%04x, product \"%s\")" % (DEVICES[Endpoint.DUT][0] + (DEVICES[Endpoint.DUT][1],)))
            sleep(0.5)
        out("DUT: %s" % links[Endpoint.DUT].path)
        out("Push the USR key of the rig to start the test")
        result = relay(links[Endpoint.RIG], links[Endpoint.DUT], ask, out)
        out("Result: %s" % ("PASS" if result else "FAIL"))
        return result
    finally:
        for link in links.values():
            link.close()


def open_serial(path):
    import serial
    return serial.Serial(path, timeout=0.01)


def command_rig(args):
    """The command mupp rig. Returns the exit code: 0 PASS, 1 FAIL, 2 error."""
    from serial.tools import list_ports
    try:
        return 0 if run(list_ports.comports, open_serial, image=args.image) else 1
    except RigError as error:
        print(error, file=sys.stderr)
        return 2
