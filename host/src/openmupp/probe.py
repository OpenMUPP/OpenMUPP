# SPDX-License-Identifier: GPL-3.0-or-later
"""The protocol of the probe: the switch commands, the CMSIS-DAP vendor commands, the identity reply, and the text
of their replies. docs/usb-device.md and docs/cmsis-dap.md describe the commands.
"""

import sys

from .usb import (
    BOOTLOADER,
    IDENTITY_LENGTH,
    IDENTITY_REQUEST,
    IDENTITY_REQUEST_TYPE,
    IN_ENDPOINT,
    OUT_ENDPOINT,
    PERSONALITIES,
    TIMEOUT_MS,
    UNKNOWN,
    claimed_interface,
    get_string,
    is_stall,
)

# The image types of the identity reply (usb::ImageType)
IMAGE_TYPES = {0: "standalone", 1: "app-8k", 2: "app-10k", 3: "app-32k"}
SWITCH_PERSONALITY = 0x0E
FW_UPDATE = 0x0F
FW_UPDATE_KEY = 0xAA
DAP_VENDOR0 = 0x80
DAP_VENDOR1 = 0x81
DAP_VENDOR2 = 0x82
DAP_VENDOR3 = 0x83
DAP_VENDOR4 = 0x84
DAP_VENDOR5 = 0x85
DAP_VENDOR6 = 0x86
DAP_VENDOR7 = 0x87
DAP_INFO = 0x00
DAP_INFO_FIRMWARE_VERSION = 0x09
DAP_INVALID = 0xFF
# The modes of ID_DAP_Vendor1. "status" only reads the modes.
BRIDGE_MODES = {"off": 0, "on": 1, "auto": 2, "stored": 3, "status": 4}
BRIDGE_MODE_NAMES = {0: "off", 1: "on", 2: "auto"}
# This bit of the mode also stores the mode
BRIDGE_STORE_FLAG = 0x80
# The operations of ID_DAP_Vendor2
POWER_OPS = {"off": 0, "on": 1, "status": 2}
POWER_REFUSED = 1
POWER_NOT_SUPPORTED = 0xFF
# The supply in bits 0-1 of the state byte, and the fault bit
SUPPLY_STATES = {0: "off", 1: "on at 3.3 V", 2: "on at 5 V"}
POWER_STATE_FAULT = 0x80
# The text of a supply fault in each view. mupp-gui finds a fault in the output of "mupp power" by this text.
SUPPLY_FAULT_TEXT = ", a fault switched it off"
# The short names of the supply states for "status"
SUPPLY_NAMES = {0: "off", 1: "3.3V", 2: "5V"}
# TargetPower::externalSupplyMillivolts (src/protocol/TargetPower.h): keep both equal
TARGET_SUPPLY_MV = 1000
# The operations of ID_DAP_Vendor6, and the names of its modes
UART_OPS = {"normal": 0, "single": 1, "status": 2}
UART_MODES = {0: "normal (two wires)", 1: "single wire"}
# The short names of the UART modes for "status"
UART_MODE_NAMES = {0: "normal", 1: "single"}
# The modes of ID_DAP_Vendor7. "status" only reads the mode.
JTAG_MODES = {"4-wire": 0, "cjtag": 1, "auto": 2, "stored": 3, "status": 0x7F}
JTAG_MODE_NAMES = {0: "4-wire", 1: "cJTAG", 2: "auto"}
# This bit of the mode also stores the mode
JTAG_MODE_STORE_FLAG = 0x80
# The wire byte of auto before the first port start
JTAG_WIRE_UNKNOWN = 0xFF
# The values of the wire byte: 4-wire, cJTAG and not known
JTAG_WIRES = (0, 1, JTAG_WIRE_UNKNOWN)
# The operations of ID_DAP_Vendor3
VPP_SETTING_OPS = {"off": 0, "on": 1, "status": 2}
# The operations and the status codes of ID_DAP_Vendor5
VPP_OPS = {"off": 0, "on": 1, "status": 2}
VPP_REFUSED, VPP_NO_LEVEL, VPP_TARGET_FAULT = 1, 2, 3
# A switch-on of VPP waits up to 2 s for the level
VPP_TIMEOUT_MS = 3000
# The kind codes of ID_DAP_Vendor4
ID_OPEN, ID_SLOT, ID_FAULT, ID_FREE_SLOT = 0, 1, 2, 3
# The board revisions that the firmware knows, by board ID slot
BOARD_REVISIONS = {1: "OpenMUPP v1, revision 1", 2: "OpenMUPP v1, revision 2 (pull-up on UART TX)"}
# The adapters by adapter ID slot (README of the openmupp-v1 repository)
ADAPTERS = {
    1: "AVR adapter, variant A (JTAG, ISP, debugWIRE)",
    3: "AVR adapter, variant B (PDI)",
    5: "AVR adapter, variant C (TPI, aWire)",
    6: "Arm adapter",
    8: "pin-header adapter",
    13: "AVR high-voltage adapter",
    15: "PIC high-voltage adapter",
}


class ProbeError(Exception):
    pass


def switch_request(active, target):
    """The in-protocol command that switches from the active personality to target."""
    code = PERSONALITIES[target][0]
    if active == "versaloon":
        if target == BOOTLOADER:
            return bytes([FW_UPDATE, FW_UPDATE_KEY])
        return bytes([SWITCH_PERSONALITY, code])
    if active == "cmsis-dap":
        return bytes([DAP_VENDOR0, code])
    raise ProbeError("the %s personality has no switch command" % active)


def refusal(target):
    """The reason why the firmware refuses a switch to target."""
    if target == BOOTLOADER:
        return "the image has no bootloader entry (only the app-8k image and the STM32H5 images have one)"
    return "the image has one personality, or it does not have the %s personality" % target


def check_reply(active, reply, target=None):
    """Raises ProbeError when the reply does not accept the switch."""
    reply = bytes(reply)
    if active == "versaloon":
        if len(reply) != 1:
            raise ProbeError("unexpected reply %s" % reply.hex())
        if reply[0] != 0:
            raise ProbeError("the firmware refused the switch: %s" % refusal(target))
        return
    if reply[:1] == bytes([DAP_INVALID]):
        # Only an image with one personality and no bootloader entry
        raise ProbeError("the firmware does not know ID_DAP_Vendor0: the image has one personality and no bootloader entry")
    if len(reply) < 2 or reply[0] != DAP_VENDOR0:
        raise ProbeError("unexpected response %s" % reply.hex())
    if reply[1] != 0:
        raise ProbeError("the firmware refused the switch (status %d): %s" % (reply[1], refusal(target)))


def bridge_request(mode, store=False):
    return bytes([DAP_VENDOR1, BRIDGE_MODES[mode] | (BRIDGE_STORE_FLAG if store else 0)])


def check_bridge_reply(reply):
    """Raises ProbeError when the response does not confirm the bridge mode."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        raise ProbeError("the firmware does not know ID_DAP_Vendor1: the image has no RISC-V bridge (MUPP_CMSIS_DAP_RV_BRIDGE)")
    if len(reply) < 2 or reply[0] != DAP_VENDOR1:
        raise ProbeError("unexpected response %s" % reply.hex())
    if reply[1] != 0:
        raise ProbeError(
            "the firmware refused the mode (status %d): a mode that it does not know, or a failed store. A firmware without the stored mode refuses --store" % reply[1]
        )


def check_bridge_status_reply(reply):
    """Raises ProbeError when the response is not a bridge read ([0x81][4]).

    ID_DAP_Invalid (no bridge) and [0x81][0xFF] (firmware without the read)
    pass: bridge_status_text() tells them.
    """
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]) or reply[:2] == bytes([DAP_VENDOR1, DAP_INVALID]):
        return
    if len(reply) < 5 or reply[0] != DAP_VENDOR1 or reply[1] != 0 or reply[2] not in BRIDGE_MODE_NAMES or reply[3] not in BRIDGE_MODE_NAMES:
        raise ProbeError("unexpected response %s" % reply.hex())


def bridge_status_text(reply):
    """The bridge mode of a response to [0x81][4]."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        return "none (the image has no RISC-V bridge)"
    if reply[1] != 0:
        return "unknown (the firmware cannot read the mode: update it)"
    port = "emulated TAP" if reply[4] else "board JTAG port"
    return "%s (%s), stored %s" % (BRIDGE_MODE_NAMES[reply[2]], port, BRIDGE_MODE_NAMES[reply[3]])


def check_power_reply(reply):
    """Raises ProbeError when the response does not confirm the power operation."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        raise ProbeError("the firmware does not know ID_DAP_Vendor2: update it to v0.13.0 or later")
    if len(reply) < 4 or reply[0] != DAP_VENDOR2:
        raise ProbeError("unexpected response %s" % reply.hex())
    millivolts = power_millivolts(reply)
    # The firmware sends the one-shot fault report in the reply of each operation, also on and off
    if len(reply) >= 5 and reply[4] & POWER_STATE_FAULT:
        raise ProbeError("the target supply is %s (target voltage %d mV): a short circuit or an overload" % (supply_text(reply), millivolts))
    if reply[1] == POWER_REFUSED:
        raise ProbeError(
            "the firmware refused the switch-on, the target voltage is %d mV. "
            "Causes: the target has its own supply (above 1.0 V before the switch-on), "
            "the rail did not discharge yet, a short circuit, an overload or a failed measurement" % millivolts
        )
    if reply[1] == POWER_NOT_SUPPORTED:
        raise ProbeError("the firmware refused the operation: the board has no power switch")
    if reply[1] != 0:
        raise ProbeError("unexpected response %s" % reply.hex())


def power_millivolts(reply):
    """The target voltage of an ID_DAP_Vendor2 response. 0 without a Vref sense."""
    return int.from_bytes(bytes(reply)[2:4], "little")


def check_power_status_reply(reply):
    """Raises ProbeError when the response is not a power read. ID_DAP_Invalid passes."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        return
    # v0.13.0 sends no state byte
    if len(reply) < 4 or reply[0] != DAP_VENDOR2 or reply[1] != 0:
        raise ProbeError("unexpected response %s" % reply.hex())


def power_report_lines(reply):
    """The supply and VTREF lines of the "adapter" command for a response to [0x82][2]."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        return ["Supply:   unknown (the firmware has no ID_DAP_Vendor2)"]
    millivolts = power_millivolts(reply)
    text = supply_text(reply)
    supply = None if text is None else reply[4] & 0x03
    if supply is None:
        text = "unknown (the firmware sends no state: update it)"
        target = "%d mV" % millivolts
    elif supply != 0:
        target = "%d mV, from the probe supply" % millivolts
    elif millivolts == 0:
        # TargetPower::millivolts() gives 0 without a sense or after a failed measurement
        target = "0 mV (no sense, or the measurement failed)"
    elif millivolts > TARGET_SUPPLY_MV:
        target = "%d mV, target supply found (above %d mV)" % (millivolts, TARGET_SUPPLY_MV)
    else:
        target = "%d mV, no target supply (%d mV or less)" % (millivolts, TARGET_SUPPLY_MV)
    return ["Supply:   " + text, "VTREF:    " + target]


def supply_text(reply):
    """The state of the target supply in a response to [0x82][2], or None when the firmware sends no state."""
    reply = bytes(reply)
    if len(reply) < 5:
        return None
    supply = reply[4] & 0x03
    text = SUPPLY_STATES.get(supply, "unknown state %d" % supply)
    if reply[4] & POWER_STATE_FAULT:
        text += SUPPLY_FAULT_TEXT
    return text


def check_uart_reply(reply):
    """Raises ProbeError when the response does not confirm the UART wire mode."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        raise ProbeError("the firmware does not know ID_DAP_Vendor6: the board has no UART_TX_DIR, or the firmware is too old")
    if len(reply) < 3 or reply[0] != DAP_VENDOR6 or reply[1] != 0 or reply[2] not in UART_MODES:
        raise ProbeError("unexpected response %s" % reply.hex())


def jtag_mode_request(mode, store=False):
    return bytes([DAP_VENDOR7, JTAG_MODES[mode] | (JTAG_MODE_STORE_FLAG if store else 0)])


def check_jtag_mode_reply(reply):
    """Raises ProbeError when the response does not confirm the JTAG wire mode."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        raise ProbeError("the firmware does not know ID_DAP_Vendor7: only OpenMUPP v1 has cJTAG, or the firmware is too old")
    if len(reply) < 4 or reply[0] != DAP_VENDOR7 or reply[2] not in JTAG_MODE_NAMES or reply[3] not in JTAG_WIRES:
        raise ProbeError("unexpected response %s" % reply.hex())
    if reply[1] != 0:
        raise ProbeError(
            "the firmware refused the mode (status %d): a mode that it does not know, a failed store, "
            "or the other CMSIS-DAP interface uses the target pins. The mode is now %s" % (reply[1], jtag_mode_text(reply))
        )


def jtag_mode_text(reply):
    """The JTAG wire mode of an ID_DAP_Vendor7 response."""
    reply = bytes(reply)
    text = JTAG_MODE_NAMES[reply[2]]
    if reply[2] == JTAG_MODES["auto"]:
        wire = "no port start yet" if reply[3] == JTAG_WIRE_UNKNOWN else JTAG_MODE_NAMES[reply[3]] + " at the last port start"
        text += " (%s)" % wire
    return text


def check_vpp_setting_reply(reply):
    """Raises ProbeError when the response does not confirm the setting "VPP without an adapter"."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        raise ProbeError("the firmware does not know ID_DAP_Vendor3: the board has no adapter ID, the image has no RISC-V bridge, or the firmware is too old")
    if len(reply) >= 2 and reply[0] == DAP_VENDOR3 and reply[1] == DAP_INVALID:
        raise ProbeError("the firmware could not store the setting")
    if len(reply) < 3 or reply[0] != DAP_VENDOR3 or reply[1] != 0 or reply[2] not in (0, 1):
        raise ProbeError("unexpected response %s" % reply.hex())


def vpp_request(operation, millivolts=None):
    if operation == "on":
        return bytes([DAP_VENDOR5, VPP_OPS["on"]]) + millivolts.to_bytes(2, "little")
    return bytes([DAP_VENDOR5, VPP_OPS[operation]])


def vpp_fields(reply):
    """The level, VPP_SENSE and VPP_SENSE2 in mV of an ID_DAP_Vendor5 response."""
    reply = bytes(reply)
    return tuple(int.from_bytes(reply[i:i + 2], "little") for i in (2, 4, 6))


def check_vpp_reply(reply):
    """Raises ProbeError when the response does not confirm the VPP operation."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        raise ProbeError("the firmware does not know ID_DAP_Vendor5: the board has no VPP, or the firmware is too old")
    if len(reply) < 8 or reply[0] != DAP_VENDOR5:
        raise ProbeError("unexpected response %s" % reply.hex())
    _, sense, sense2 = vpp_fields(reply)
    senses = " VPP_SENSE %d mV, VPP_SENSE2 %d mV" % (sense, sense2)
    if reply[1] == VPP_REFUSED:
        raise ProbeError(
            "the firmware refused VPP: the level is out of range (5500 mV to 14700 mV) or above the limit of the adapter, "
            "the adapter does not allow VPP (see the adapter command), or another interface owns the target pins."
            + senses
        )
    if reply[1] == VPP_NO_LEVEL:
        raise ProbeError("VPP_SENSE did not show the level in 2 s, or the ADC failed: VPP is off." + senses)
    if reply[1] == VPP_TARGET_FAULT:
        raise ProbeError("VPP_SENSE2 shows a short or an overload on J4 pin 19: VPP is off." + senses)
    if reply[1] != 0:
        raise ProbeError("unexpected response %s" % reply.hex())


def parse_identity(reply):
    """The fields of an identity reply as a dict. Raises ProbeError for a bad reply.

    The fields after the version string come from a later format version:
    the function ignores them.
    """
    reply = bytes(reply)
    if len(reply) < 5 or reply[0] < 1:
        raise ProbeError("unexpected identity reply %s" % reply.hex())
    texts = []
    offset = 4
    for _ in range(2):
        if offset >= len(reply) or offset + 1 + reply[offset] > len(reply):
            raise ProbeError("unexpected identity reply %s" % reply.hex())
        texts.append(reply[offset + 1:offset + 1 + reply[offset]].decode("ascii", "replace"))
        offset += 1 + reply[offset]
    names = {code: name for name, (code, _ids) in PERSONALITIES.items() if name != BOOTLOADER}
    return {
        "format": reply[0],
        "image": IMAGE_TYPES.get(reply[1], "image type %d" % reply[1]),
        "active": names.get(reply[2], "code %d" % reply[2]),
        "personalities": [names.get(code, "code %d" % code) for code in range(8) if reply[3] & (1 << code)],
        "board": texts[0],
        "version": texts[1],
    }


def identity_text(identity):
    """One line with the fields of parse_identity()."""
    return "board %s, image %s, personalities %s, version %s" % (
        identity["board"], identity["image"], "+".join(identity["personalities"]), identity["version"])


def request_identity(usb, device):
    """parse_identity() of the identity request on EP0, or None for firmware from before the request.

    Raises ProbeError for a bad reply and usb.core.USBError when the request fails.
    """
    try:
        reply = device.ctrl_transfer(IDENTITY_REQUEST_TYPE, IDENTITY_REQUEST, 0, 0, IDENTITY_LENGTH, TIMEOUT_MS)
    except usb.core.USBError as error:
        if is_stall(error):
            return None
        raise
    return parse_identity(reply)


def read_identity(usb, device):
    """The text of the identity request on EP0 for the show command."""
    try:
        identity = request_identity(usb, device)
    except (usb.core.USBError, ProbeError) as error:
        return "no identity (%s)" % error
    if identity is None:
        return "no identity (firmware from before the identity request)"
    return identity_text(identity)


def check_info_reply(reply):
    """Raises ProbeError when the response is not a DAP_Info response."""
    reply = bytes(reply)
    if len(reply) < 2 or reply[0] != DAP_INFO or len(reply) < 2 + reply[1]:
        raise ProbeError("unexpected response %s" % reply.hex())


def info_text(reply):
    """The text of a DAP_Info response, empty when the firmware has none."""
    reply = bytes(reply)
    return reply[2:2 + reply[1]].rstrip(b"\0").decode("ascii", "replace")


def check_id_reply(reply):
    """Raises ProbeError when the response is not an ID_DAP_Vendor4 response.

    ID_DAP_Invalid passes: the firmware or the board has no ID report.
    """
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        return
    if len(reply) < 7 or reply[0] != DAP_VENDOR4:
        raise ProbeError("unexpected response %s" % reply.hex())


def describe_id(kind, slot, names, open_text, fault_text="fault: pin shorted to GND"):
    """The text of an ID reading: kind and slot of ID_DAP_Vendor4."""
    if kind == ID_OPEN:
        return open_text
    if kind == ID_FAULT:
        return fault_text
    if kind == ID_FREE_SLOT:
        return "slot %d, unknown (free slot)" % slot
    if kind == ID_SLOT:
        return "slot %d, %s" % (slot, names[slot]) if slot in names else "slot %d, unknown" % slot
    return "unexpected kind %d" % kind


def adapter_text(reply):
    """The adapter in an ID_DAP_Vendor4 response."""
    reply = bytes(reply)
    if reply[1] != 0:
        return "the ADC failed"
    return describe_id(reply[4], reply[5], ADAPTERS, "no adapter")


def id_report_lines(reply):
    """The lines of the "adapter" command for an ID_DAP_Vendor4 response."""
    reply = bytes(reply)
    if reply[:1] == bytes([DAP_INVALID]):
        return ["Board:    no board ID and adapter ID (the board or the firmware has no ID_DAP_Vendor4)"]
    status, board_kind, board_slot, adapter_kind, adapter_slot, allowed = reply[1:7]
    if board_kind == ID_SLOT and board_slot in BOARD_REVISIONS:
        board = BOARD_REVISIONS[board_slot]
    else:
        # The firmware also gives a fault when the ADC failed at start-up
        board = "unknown revision (%s)" % describe_id(board_kind, board_slot, {}, "no board ID resistor", "fault: pin shorted to GND, or the ADC failed")
    adapter = adapter_text(reply)
    if allowed:
        connect = "allowed"
    elif status != 0:
        connect = "refused: the ADC failed"
    elif adapter_kind == ID_FAULT:
        connect = "refused: adapter fault"
    else:
        # The firmware refuses only an ADC failure, an adapter fault or a board revision that it does not know
        connect = "refused: unknown board revision"
    return ["Board:    " + board, "Adapter:  " + adapter, "Connect:  " + connect]


def send_command(usb, device, active, target):
    """Sends the in-protocol switch command on the interface with OUT_ENDPOINT.

    Raises ProbeError when the firmware refuses the switch, and
    usb.core.USBError when the command does not go out.
    """
    request = switch_request(active, target)
    with claimed_interface(usb, device):
        device.write(OUT_ENDPOINT, request, TIMEOUT_MS)
        try:
            check_reply(active, device.read(IN_ENDPOINT, 64, TIMEOUT_MS), target)
        except usb.core.USBError as error:
            # The command went out, so the switch can be in progress: wait
            # for the target device.
            print("No reply (%s), waiting for the device" % error, file=sys.stderr)


# The fields of read_status(), in the order of the status view
STATUS_FIELDS = ("personality", "usb_id", "serial", "board", "image", "personalities", "version", "adapter", "supply", "supply_fault", "vtref_mv", "bridge", "uart", "error")


def dap_transfer(device, request):
    """Sends a CMSIS-DAP command on the claimed interface and returns the response."""
    device.write(OUT_ENDPOINT, request, TIMEOUT_MS)
    return bytes(device.read(IN_ENDPOINT, 64, TIMEOUT_MS))


def read_dap_status(device, status):
    """Adds the fields of the CMSIS-DAP vendor commands to status. A command that the firmware does not know leaves its field None."""
    if status["version"] is None:
        reply = dap_transfer(device, bytes([DAP_INFO, DAP_INFO_FIRMWARE_VERSION]))
        check_info_reply(reply)
        status["version"] = info_text(reply) or None
    reply = dap_transfer(device, bytes([DAP_VENDOR4]))
    check_id_reply(reply)
    if reply[0] != DAP_INVALID:
        status["adapter"] = adapter_text(reply)
    reply = dap_transfer(device, bytes([DAP_VENDOR2, POWER_OPS["status"]]))
    check_power_status_reply(reply)
    if reply[0] != DAP_INVALID:
        # v0.13.0 sends no state byte
        if len(reply) >= 5:
            state = reply[4] & 0x03
            status["supply"] = SUPPLY_NAMES.get(state, "state %d" % state)
            status["supply_fault"] = bool(reply[4] & POWER_STATE_FAULT)
        status["vtref_mv"] = power_millivolts(reply)
    reply = dap_transfer(device, bridge_request("status"))
    check_bridge_status_reply(reply)
    # [0x81][0xFF]: firmware without the read
    if reply[0] != DAP_INVALID and reply[1] == 0:
        status["bridge"] = BRIDGE_MODE_NAMES[reply[2]]
    reply = dap_transfer(device, bytes([DAP_VENDOR6, UART_OPS["status"]]))
    if reply[0] != DAP_INVALID:
        check_uart_reply(reply)
        status["uart"] = UART_MODE_NAMES[reply[2]]


def read_status(usb, name, device, dap=True):
    """The state of a probe as a dict with the keys STATUS_FIELDS.

    name is the personality of find_devices(). A field that the personality or the firmware does not have is None.
    dap=False reads only the identity on EP0 and does not claim the interface, so a debugger can keep the probe.
    "error" is the reason when a request failed, else None. The power read takes the fault report of the supply,
    as the "adapter" command does.
    """
    status = dict.fromkeys(STATUS_FIELDS)
    status.update(personality=name, usb_id="%04x:%04x" % (device.idVendor, device.idProduct), serial=get_string(usb, device, device.iSerialNumber))
    if name == BOOTLOADER:
        return status
    try:
        identity = request_identity(usb, device)
        if identity is not None:
            if name == UNKNOWN:
                status["personality"] = identity["active"]
            status.update((key, identity[key]) for key in ("board", "image", "personalities", "version"))
        if dap and status["personality"] == "cmsis-dap":
            with claimed_interface(usb, device):
                read_dap_status(device, status)
    except (ProbeError, usb.core.USBError, NotImplementedError) as error:
        status["error"] = str(error)
    finally:
        usb.util.dispose_resources(device)
    return status
