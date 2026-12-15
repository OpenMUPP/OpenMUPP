# SPDX-License-Identifier: GPL-3.0-or-later
"""Host control of the probe: the USB personality of a multi image
(MUPP_PERSONALITIES), the bootloader, the RISC-V bridge, the target power,
VPP and its setting "VPP without an adapter", the wire mode of the UART,
the JTAG wire mode (cJTAG), and the firmware version, the board revision and
the adapter.

"switch" switches the personality or starts the bootloader:
openmupp-bootloader on the STM32F1 boards, the ROM USB DFU on the STM32H5
boards. The script finds the dongle by its VID:PID and sends the switch request on
EP0, the control endpoint (bmRequestType 0x40, bRequest 0x0E, wValue code,
wIndex 0, wLength 0). Each personality of a multi image accepts it.

Firmware from before the EP0 request stalls it. Then the script sends the
switch command of the active personality on the command interface:

    Versaloon personality (0483:a038):  SWITCH_PERSONALITY [0x0E][code]
                                        reply [status], 0 = accepted
    CMSIS-DAP personality (1209:0001):  ID_DAP_Vendor0 [0x80][code]
                                        response [0x80][status], 0 = accepted

The WCH-Link personality (1209:0001 or 1a86:8010) and the swim personality
have no switch command, so a stall there means that the firmware refused the
switch.

The personality code is 0 for Versaloon, 1 for CMSIS-DAP, 2 for
WCH-Link and 3 for swim. After the request, the dongle resets and
enumerates as the target device. The script then waits for the target
device. See docs/usb-device.md, "Multi image".

"switch bootloader" sends the bootloader code 0xB0 instead of a personality
code. Each personality of an app-8k image or of an STM32H5 image accepts it,
also in an image with one personality. After a stall, the Versaloon
personality gets VERSALOON_FW_UPDATE [0x0F][0xAA], which older firmware also
knows. The script then waits for openmupp-bootloader (0483:5740, product
"Bootloader" on the STM32F1 boards; 1209:0001, product "OpenMUPP
Bootloader", the DFU bootloader of OpenMUPP v1) or for the ROM DFU of the
STM32H5 (0483:df11). See
docs/firmware-update.md, "Bootloader code".

"bridge" sets the mode of the RISC-V bridge of the CMSIS-DAP personality. An
image with MUPP_CMSIS_DAP_RV_BRIDGE (the default) has the bridge. The script
sends the vendor command ID_DAP_Vendor1 on the command interface:

    [0x81][0] off, [0x81][1] on, [0x81][2] auto, [0x81][3] the stored mode
    -> response [0x81][status], 0 = done

With --store, bit 7 of the mode is set ([0x81][0x82] for auto). The firmware
then also stores the mode in its settings page: it is the mode at power-up
and after a USB reset.

"bridge status" only reads the modes ([0x81][4]):

    -> response [0x81][0][mode][stored mode][port], port 1 = emulated TAP

Firmware from before the read replies [0x81][0xFF].

An image without the bridge replies ID_DAP_Invalid (0xFF). Auto is the stored
mode until a --store: the probe finds the target at each DAP_Connect to JTAG,
so probe-rs needs no command. Use "on" or "off" to force the port. Without
--store, the mode stays until a USB reset, a power cycle or the next command.
OpenOCD sends the command itself (cmsis-dap cmd 0x81 0x01). See
docs/cmsis-dap.md, "Bridge switch".

"jtag-mode" sets the JTAG wire mode of the CMSIS-DAP personality: 4-wire
JTAG, cJTAG (IEEE 1149.7 OScan1, on TCK and TMS/SWDIO only) or auto. The
script sends the vendor command ID_DAP_Vendor7 on the command interface:

    [0x87][0] 4-wire, [0x87][1] cJTAG, [0x87][2] auto,
    [0x87][3] the stored mode, [0x87][0x7F] only read
    -> response [0x87][status][mode][wire], 0 = done

With --store, bit 7 of the mode is set ([0x87][0x81] for cJTAG). The firmware
then also stores the mode in its settings page: it is the mode at power-up
and after a USB reset, also in the Versaloon personality. A connected JTAG
port restarts in the new mode. wire is the wire of the port: in auto, the
result of the last port start (0xFF before it). Auto reads IDCODE in 4-wire,
then in cJTAG, at each port start. Only OpenMUPP v1 has the command. See
docs/cmsis-dap.md, "cJTAG".

"power" switches the 3.3 V supply of the target and reads the target voltage.
The script sends the vendor command ID_DAP_Vendor2 of the CMSIS-DAP personality
on the command interface:

    [0x82][0] off, [0x82][1] on, [0x82][2] only read the voltage
    -> response [0x82][status][mV u16], 0 = done, 1 = refused,
       0xFF = the board has no power switch

The firmware refuses "on" when the target has its own supply, or when the
rail has a short circuit or an overload. After "off", the rail can stay above
1.0 V for some time and "on" is refused too: wait until "status" shows less.
The supply stays on after the script ends. See docs/cmsis-dap.md,
"Target power".

"vpp" sets VPP on J4 pin 19 of OpenMUPP v1 for the hardware test, switches
it off, or reads the VPP senses. The script sends the vendor command
ID_DAP_Vendor5 of the CMSIS-DAP personality on the command interface:

    [0x85][0] off, [0x85][1][mV u16] on at mV, [0x85][2] only read
    -> response [0x85][status][level mV u16][sense mV u16][sense2 mV u16],
       0 = done, 1 = refused, 2 = no level in 2 s, 3 = short on pin 19

The firmware accepts 5500 mV to 14700 mV. It refuses VPP when the adapter
does not allow it: only adapter ID 13 (12.5 V at most), ID 15 (13.5 V at most),
and no adapter with the setting "VPP without an adapter" on. VPP stays on
after the script ends, until "vpp off", a USB reset or a suspend of the
dongle.
See docs/cmsis-dap.md, "VPP control".

"vpp-setting" stores the setting "VPP without an adapter" on or off, or reads
it. When it is on, "vpp" works with no adapter on J4 (pin 16 open), up to
14700 mV. It never allows VPP for an adapter fault or an unknown adapter. The
script sends ID_DAP_Vendor3 on the command interface:

    [0x83][0] store off, [0x83][1] store on, [0x83][2] only read
    -> response [0x83][status][setting], 0 = done, 0xFF = failed store

The setting stays after a reset and a power cycle. Only a board with an
adapter ID (OpenMUPP v1), with an image that has the RISC-V bridge, has the
command. See docs/cmsis-dap.md, "VPP without an adapter".

"reset" resets the dongle: the switch request on EP0 with the reset code
0xB1. Each personality of each image accepts it. The dongle starts again
with its stored personality and bridge mode, and with the target supply and
VPP off. Firmware from before the reset code stalls it: then unplug the
dongle. The script waits until the dongle enumerates again, at a new USB
address. While the key of the dongle is down, the reset waits. See docs/usb-device.md, "Switch request on EP0".

"adapter" shows the firmware version (DAP_Info 0x09), the board revision
(board ID) and the target adapter on J4 (adapter ID) of the CMSIS-DAP
personality. It sends ID_DAP_Vendor4 on the command interface:

    [0x84] -> response [0x84][status][board kind][board slot]
              [adapter kind][adapter slot][allowed]
    kind: 0 open, 1 slot, 2 fault (short), 3 free slot

The firmware reads the adapter ID for this command, but the command is not a
connect. "Connect" shows if a connect would start a protocol now. Only a
board with an adapter ID (OpenMUPP v1) has the command. See
docs/cmsis-dap.md, "Board ID and adapter ID".

"adapter" also shows the target supply, the target voltage (VTREF) and the
mode of the RISC-V bridge. It reads them with [0x82][2] (as "power status")
and [0x81][4] (as "bridge status"). With the supply off, a target voltage above
1000 mV is a target with its own supply: the threshold of the firmware for
an external supply. 0 mV gives no result: the board has no sense, or the
measurement failed. Firmware v0.13.0 sends no supply state. A board or an image without the command gives a line
that tells this. The read takes the fault report of the supply: the next
read does not show the fault again.

"show" lists the dongles. For each dongle that is not in a bootloader, it
also sends the identity request on EP0 (bmRequestType 0xC0, bRequest 0x10,
wValue 0, wIndex 0, wLength 64) and shows the reply: the board, the image
type, the personalities of the image and the firmware version. Firmware from
before the request stalls it. See docs/usb-device.md, "Identity request on
EP0".

"status" shows one view per dongle: the personality, the USB ID, the serial
number, the board, the image type, the personalities of the image, the
firmware version, the adapter, the target supply, the target voltage (VTREF),
the mode of the RISC-V bridge and the wire mode of the UART. A field that the
personality or the firmware does not have shows "-". The board, the image
type and the version come from the identity request. Only the CMSIS-DAP
personality has the adapter, the supply, VTREF, the bridge and the UART: the
command reads them as "adapter", "bridge status" and "uart status" do. For
firmware without the identity request, the version comes from DAP_Info. A
dongle in the bootloader shows only the USB fields. --json writes the same
fields as a JSON list, with null for "-" and VTREF in mV (vtref_mv). The
supply is "off", "3.3V" or "5V", and supply_fault is true when a fault
switched it off. Like "adapter", the command takes the fault report of the
target supply: the fault shows one time.

"setup" installs the udev rules of the package (70-openmupp-*.rules) in
/etc/udev/rules.d and reloads udev, on Linux only. It uses pkexec, or runs
the commands directly as root. Without pkexec, or when it fails, the command
prints the commands for sudo. Then plug in the probe again.
"setup --check" reports the problems of the host on each system: no libusb,
missing or other udev rules (Linux), and firmware from before the identity
request. A device with a probe USB ID whose strings the tool cannot read
gives only a note: it can be a probe without access, or another device with
the same ID (0483:5740, 1209:0001).

"uart" sets the wire mode of the UART of the CMSIS-DAP personality. It sends
ID_DAP_Vendor6 on the command interface:

    [0x86][0] normal (two wires), [0x86][1] single wire, [0x86][2] only read
    -> response [0x86][status][mode], 0 = done

Single-wire mode uses only J4 pin 13 (TX). The line needs a pull-up to
VTREF: board revision 2 has it, on revision 1 the target or the adapter
must have it (15 kOhm or less). The mode stays after the script ends, until a reset of the probe or the next command.
Only a board with UART_TX_DIR (OpenMUPP v1) has the command. See
docs/uart-bridge.md, "Single-wire mode".

"rig" is the host program of the factory test rig. It finds the rig and the
DUT by a Ping on their serial ports, writes the DUT test image with wchisp
(--image), relays the frames between the rig and the DUT, and shows the log
lines and the result of the rig. It has no test logic. The exit code is 0 for
PASS, 1 for FAIL and 2 for an error. See docs/rig-protocol.md.

Usage:
    mupp show
    mupp status
    mupp status --json
    mupp setup
    mupp setup --check
    mupp switch cmsis-dap
    mupp switch wch-link
    mupp switch versaloon --serial 0123456789AB
    mupp switch bootloader
    mupp --id 1209:0001 show
    mupp --id 1234:5678 --active wch-link switch versaloon
    mupp bridge on
    mupp bridge auto --serial 0123456789AB
    mupp bridge off --store
    mupp bridge status
    mupp jtag-mode cjtag
    mupp jtag-mode 4-wire --store
    mupp jtag-mode status
    mupp power on
    mupp power off --serial 0123456789AB
    mupp power status
    mupp adapter
    mupp uart single
    mupp uart status
    mupp vpp on 12000
    mupp vpp off
    mupp vpp status
    mupp vpp-setting on
    mupp vpp-setting status
    mupp reset --serial 0123456789AB
    mupp rig --image openmupp-dut.bin

"update --file <image>" writes an app-8k image (.bin or .hex) to the probe:
it reads the identity, checks the image header, the CRC and the size limit
of the board (openmupp.image), starts the bootloader, writes the image (DFU
on OpenMUPP v1, AN3155 on the STM32F1 boards), waits for the firmware with
the same serial number and compares its version with the image. A probe
that runs the bootloader of an STM32F1 board needs --board, because that
bootloader cannot tell the board. After a failure, the probe stays in the
bootloader: run the same command again. See docs/firmware-update.md,
"Update with mupp".

    mupp update --file openmupp-mini-dual-app-8k-Release-v0.16.0.bin
    mupp update --file openmupp-app-8k.hex --board mini --serial 0123456789AB

"update latest" reads manifest.json of the latest GitHub Release (or of the
release --version vX.Y.Z), selects the image for the board, the image type
and the personalities of the probe, downloads it to the cache directory,
checks its SHA-256 and writes it as "update --file" does. "update --check"
shows the installed and the latest version and changes nothing. Without
network access, download the image and use --file. GITHUB_TOKEN gives access
to a draft release. See docs/firmware-update.md, "Update from the releases".

    mupp update latest
    mupp update --check

A device with a known ID, but with strings that the tool cannot read, is
reported with its bus and address. On Linux this is a missing udev rule, and
--id does not help: the tool cannot open the device either.
--id VID:PID selects the dongle by this ID, without the product string check,
for a dongle with an ID or a product string that the tool does not know.
An ID that the tool does not know, or that two personalities share (1209:0001),
has an unknown personality: --active names
it. Without it, the EP0 request still works, but not the fallback command,
and "bridge", "jtag-mode", "power", "uart", "adapter", "vpp" and "vpp-setting" do not find the dongle.
The wait after a switch looks for the standard IDs of the target.

Needs pyusb and libusb. The package libusb-package has libusb for Windows.
The command interface is the interface with the bulk OUT endpoint 0x03:
interface 0, or interface 1 in an image with the ST-Link interface
(MUPP_CMSIS_DAP_SWIM) or with MUPP_AVR_USB_ID=medbg. On Windows, it needs the
WinUSB driver.
The unit tests in host/tests need no pyusb and no hardware.
"""

import argparse
import functools
import json
import sys

from .probe import (
    BRIDGE_MODES,
    DAP_INFO,
    DAP_INFO_FIRMWARE_VERSION,
    DAP_VENDOR2,
    DAP_VENDOR3,
    DAP_VENDOR4,
    DAP_VENDOR6,
    JTAG_MODES,
    POWER_OPS,
    UART_MODES,
    UART_OPS,
    VPP_OPS,
    VPP_SETTING_OPS,
    VPP_TIMEOUT_MS,
    STATUS_FIELDS,
    SUPPLY_FAULT_TEXT,
    ProbeError,
    bridge_request,
    bridge_status_text,
    check_bridge_reply,
    check_bridge_status_reply,
    check_id_reply,
    check_info_reply,
    check_jtag_mode_reply,
    check_power_reply,
    check_power_status_reply,
    check_uart_reply,
    check_vpp_reply,
    check_vpp_setting_reply,
    id_report_lines,
    identity_text,
    info_text,
    jtag_mode_request,
    jtag_mode_text,
    power_millivolts,
    power_report_lines,
    read_identity,
    read_status,
    refusal,
    send_command,
    vpp_fields,
    vpp_request,
)
from . import image, releases, setup
from . import update as updater
from .usb import (
    BOOTLOADER,
    ENUMERATION_TIMEOUT_S,
    IN_ENDPOINT,
    OUT_ENDPOINT,
    PERSONALITIES,
    RESET_CODE,
    TIMEOUT_MS,
    UNKNOWN,
    claimed_interface,
    find_devices,
    get_string,
    import_usb,
    is_access_denied,
    personality_of,
    send_ep0_request,
    wait_for,
    wait_for_reset,
)


def parse_usb_id(text):
    """(VID, PID) of a "VID:PID" text in hexadecimal."""
    try:
        vid, pid = (int(part, 16) for part in text.split(":"))
    except ValueError:
        raise argparse.ArgumentTypeError("%r is not a VID:PID in hexadecimal, for example 1209:0001" % text)
    if not (0 <= vid <= 0xFFFF and 0 <= pid <= 0xFFFF):
        raise argparse.ArgumentTypeError("%r is out of range" % text)
    return vid, pid


def report_unreadable(unreadable):
    """Tells about the devices with a known ID whose strings the host cannot read."""
    for device in unreadable:
        print(
            "%04x:%04x on bus %s address %s: cannot read its strings, so it is not checked. "
            "Without access on Linux, run 'mupp setup' (udev rules 70-openmupp-*.rules)"
            % (device.idVendor, device.idProduct, device.bus, device.address),
            file=sys.stderr,
        )


def find_selected(usb, args):
    """The dongles for the command line. Reports the devices without access."""
    unreadable = []
    devices = find_devices(usb, args.serial, usb_id=args.id, unreadable=unreadable)
    report_unreadable(unreadable)
    return devices


def report_send_error(error):
    print("Cannot send the request: %s" % error, file=sys.stderr)
    if is_access_denied(error):
        print("No access to the device: on Linux, run 'mupp setup' (udev rules 70-openmupp-*.rules)", file=sys.stderr)


def find_cmsis_dap(usb, args):
    """The one selected dongle with the CMSIS-DAP personality, or None after a message."""
    found = find_selected(usb, args)
    devices = [device for name, device in found if name == "cmsis-dap" or (name == UNKNOWN and args.active == "cmsis-dap")]
    if not devices:
        if args.active is None and any(name == UNKNOWN for name, _ in found):
            print("The personality of this ID is unknown: select it with --active", file=sys.stderr)
            return None
        print("No dongle with the CMSIS-DAP personality found", file=sys.stderr)
        return None
    if len(devices) > 1:
        print("More than one dongle: select one with --serial", file=sys.stderr)
        return None
    return devices[0]


def run_dap_command(usb, args, request, check, timeout_ms=TIMEOUT_MS):
    """Sends a CMSIS-DAP vendor command to the selected dongle.

    Returns the response after check(response) accepts it, or None after a
    message.
    """
    device = find_cmsis_dap(usb, args)
    if device is None:
        return None
    try:
        with claimed_interface(usb, device):
            device.write(OUT_ENDPOINT, request, TIMEOUT_MS)
            try:
                reply = device.read(IN_ENDPOINT, 64, timeout_ms)
            except usb.core.USBError as error:
                raise ProbeError("No response (%s): the command can have run, so the state is not known" % error)
        check(reply)
        return reply
    except ProbeError as error:
        print(error, file=sys.stderr)
        return None
    except (usb.core.USBError, NotImplementedError) as error:
        report_send_error(error)
        return None
    finally:
        usb.util.dispose_resources(device)


def command_show(usb, args):
    devices = find_selected(usb, args)
    if not devices:
        print("No dongle found")
        return 1
    for name, device in devices:
        serial = get_string(usb, device, device.iSerialNumber)
        print("%s  %04x:%04x  serial %s" % (name, device.idVendor, device.idProduct, serial))
        if name != BOOTLOADER:
            print("    " + read_identity(usb, device))
    return 0


# The labels of the status view
STATUS_LABELS = {
    "personality": "Personality",
    "usb_id": "USB ID",
    "serial": "Serial",
    "board": "Board",
    "image": "Image",
    "personalities": "Personalities",
    "version": "Version",
    "adapter": "Adapter",
    "supply": "Supply",
    "vtref_mv": "VTREF",
    "bridge": "Bridge",
    "uart": "UART",
    "error": "Error",
}


def status_text(status):
    """The lines of the status view of one dongle."""
    lines = []
    for key in STATUS_FIELDS:
        value = status[key]
        if key == "supply_fault" or (key == "error" and value is None):
            continue
        if key == "supply" and status["supply_fault"]:
            value += SUPPLY_FAULT_TEXT
        if key == "personalities" and value is not None:
            value = "+".join(value)
        if key == "vtref_mv" and value is not None:
            value = "%d mV" % value
        lines.append("%-14s %s" % (STATUS_LABELS[key] + ":", "-" if value is None else value))
    return lines


def command_status(usb, args):
    devices = find_selected(usb, args)
    states = [read_status(usb, args.active if name == UNKNOWN and args.active else name, device) for name, device in devices]
    if args.json:
        print(json.dumps(states, indent=2))
    elif states:
        print("\n\n".join("\n".join(status_text(status)) for status in states))
    if not devices:
        print("No dongle found", file=sys.stderr)
        return 1
    return 1 if any(status["error"] for status in states) else 0


def command_setup(usb, args):
    if args.check:
        problems, notes, count = setup.check(usb)
        print("Probes found: %d" % count)
        for problem in problems:
            print(problem)
        for note in notes:
            print("Note: " + note)
        if problems:
            return 1
        print("No problems found")
        return 0
    if not setup.is_linux():
        print("On this system, mupp setup has nothing to install. Run mupp setup --check to find problems")
        return 0
    if setup.install_rules():
        print("The udev rules are installed in %s. Plug in the probe again" % setup.RULES_DIR)
        return 0
    print("Run these commands to install the udev rules, then plug in the probe again:", file=sys.stderr)
    for command in setup.install_commands(setup.rule_files()):
        print("    sudo " + command, file=sys.stderr)
    return 1


def command_switch(usb, args):
    devices = find_selected(usb, args)
    if not devices:
        print("No dongle found", file=sys.stderr)
        return 1
    if len(devices) > 1:
        print("More than one dongle: select one with --serial", file=sys.stderr)
        return 1
    active, device = devices[0]
    if active == UNKNOWN and args.active is not None:
        active = args.active
    if active == args.personality:
        print("The dongle has the %s personality already" % active)
        return 0
    if active == BOOTLOADER:
        print("The dongle runs the bootloader: reset it to start the firmware", file=sys.stderr)
        return 1
    serial = get_string(usb, device, device.iSerialNumber)
    try:
        if not send_ep0_request(usb, device, PERSONALITIES[args.personality][0]):
            if active in ("wch-link", "swim"):
                print("The firmware refused the switch: %s" % refusal(args.personality), file=sys.stderr)
                return 1
            if active == UNKNOWN:
                print("The request stalled and the personality of this ID is unknown: select it with --active", file=sys.stderr)
                return 1
            # A stall: the firmware refused the switch, or it is from before
            # the EP0 request. The in-protocol command tells which one.
            send_command(usb, device, active, args.personality)
    except ProbeError as error:
        print(error, file=sys.stderr)
        return 1
    except (usb.core.USBError, NotImplementedError) as error:
        report_send_error(error)
        return 1
    finally:
        usb.util.dispose_resources(device)
    print("Switching from %s to %s ..." % (active, args.personality))
    if not wait_for(usb, args.personality, serial, ENUMERATION_TIMEOUT_S):
        print("The dongle did not enumerate as %s" % args.personality, file=sys.stderr)
        unreadable = []
        find_devices(usb, serial, unreadable=unreadable)
        report_unreadable(unreadable)
        if args.personality == BOOTLOADER:
            # The tool reads the product string and the serial number, which needs access to the device
            print("If the bootloader runs, check the access to 0483:5740 or 1209:0001: on Linux, run 'mupp setup' (udev rules 70-openmupp-bootloader.rules)", file=sys.stderr)
        return 1
    if args.personality == BOOTLOADER:
        print("The dongle runs the bootloader")
    else:
        print("The dongle has the %s personality" % args.personality)
    return 0


def command_reset(usb, args):
    devices = find_selected(usb, args)
    if not devices:
        print("No dongle found", file=sys.stderr)
        return 1
    if len(devices) > 1:
        print("More than one dongle: select one with --serial", file=sys.stderr)
        return 1
    active, device = devices[0]
    if active == BOOTLOADER:
        print("The dongle runs the bootloader, which has no reset request", file=sys.stderr)
        return 1
    serial = get_string(usb, device, device.iSerialNumber)
    location = (device.bus, device.address)
    try:
        if not send_ep0_request(usb, device, RESET_CODE):
            print("The firmware refused the reset: it is from before the reset code. Unplug the dongle to reset it", file=sys.stderr)
            return 1
    except (usb.core.USBError, NotImplementedError) as error:
        report_send_error(error)
        return 1
    finally:
        usb.util.dispose_resources(device)
    print("Resetting the dongle ...")
    name = wait_for_reset(usb, serial, args.id, location, ENUMERATION_TIMEOUT_S)
    if name is None:
        print("The dongle did not enumerate again. If the key of the dongle is down, release it: the reset waits for the release", file=sys.stderr)
        return 1
    print("The dongle has the %s personality" % name)
    return 0


def command_bridge(usb, args):
    if args.mode == "status":
        reply = run_dap_command(usb, args, bridge_request("status"), check_bridge_status_reply)
        if reply is None:
            return 1
        text = bridge_status_text(reply)
        print("The RISC-V bridge is " + text)
        return 0 if bytes(reply)[1:2] == b"\0" else 1
    if run_dap_command(usb, args, bridge_request(args.mode, args.store), check_bridge_reply) is None:
        return 1
    print("The RISC-V bridge is %s%s" % (args.mode, ", stored" if args.store else ""))
    return 0


def command_jtag_mode(usb, args):
    reply = run_dap_command(usb, args, jtag_mode_request(args.mode, args.store), check_jtag_mode_reply)
    if reply is None:
        return 1
    print("JTAG wire mode: %s%s" % (jtag_mode_text(reply), ", stored" if args.store else ""))
    return 0


def command_power(usb, args):
    reply = run_dap_command(usb, args, bytes([DAP_VENDOR2, POWER_OPS[args.operation]]), check_power_reply)
    if reply is None:
        return 1
    if args.operation != "status":
        print("The target power is %s" % args.operation)
    print("Target voltage: %d mV" % power_millivolts(reply))
    return 0


def command_uart(usb, args):
    reply = run_dap_command(usb, args, bytes([DAP_VENDOR6, UART_OPS[args.mode]]), check_uart_reply)
    if reply is None:
        return 1
    print("UART mode: %s" % UART_MODES[bytes(reply)[2]])
    return 0


def command_adapter(usb, args):
    version = run_dap_command(usb, args, bytes([DAP_INFO, DAP_INFO_FIRMWARE_VERSION]), check_info_reply)
    if version is None:
        return 1
    ids = run_dap_command(usb, args, bytes([DAP_VENDOR4]), check_id_reply)
    if ids is None:
        return 1
    power = run_dap_command(usb, args, bytes([DAP_VENDOR2, POWER_OPS["status"]]), check_power_status_reply)
    if power is None:
        return 1
    bridge = run_dap_command(usb, args, bridge_request("status"), check_bridge_status_reply)
    if bridge is None:
        return 1
    print("Firmware: " + (info_text(version) or "unknown"))
    for line in id_report_lines(ids) + power_report_lines(power):
        print(line)
    print("Bridge:   " + bridge_status_text(bridge))
    return 0


def command_vpp(usb, args):
    reply = run_dap_command(usb, args, vpp_request(args.operation, args.millivolts), check_vpp_reply, VPP_TIMEOUT_MS)
    if reply is None:
        return 1
    level, sense, sense2 = vpp_fields(reply)
    print("VPP: on at %d mV" % level if level else "VPP: off")
    print("VPP_SENSE:  %d mV (boost output)" % sense)
    print("VPP_SENSE2: %d mV (J4 pin 19)" % sense2)
    return 0


def command_vpp_setting(usb, args):
    reply = run_dap_command(usb, args, bytes([DAP_VENDOR3, VPP_SETTING_OPS[args.operation]]), check_vpp_setting_reply)
    if reply is None:
        return 1
    print("VPP without an adapter: %s" % ("on" if bytes(reply)[2] else "off"))
    return 0


UPDATE_STEPS = {
    updater.CHECK: "Checking the image",
    updater.BOOTLOADER_STEP: "Starting the bootloader",
    updater.RESTART: "Starting the firmware",
    updater.VERSION: "Reading the version",
}


def release_image(usb, args):
    """The path of the release image for the probe, None after --check.

    Raises updater.UpdateError and releases.ReleaseError.
    """
    identity = updater.read_probe(usb, args.serial)
    found = releases.release(args.version)
    manifest = releases.manifest(found)
    entry = releases.select(manifest, identity["board"], identity["image"], identity["personalities"])
    if args.check:
        print("Installed: %s (%s)" % (identity["version"], identity_text(identity)))
        print("%s: %s (%s)" % ("Release" if args.version else "Latest", manifest["version"], entry["file"]))
        if identity["version"] != manifest["version"]:
            print("Run 'mupp update latest%s' to install it." % (" --version " + args.version if args.version else ""))
        return None
    print("Downloading %s ..." % entry["file"])
    return releases.download(found, entry)


def command_update(usb, args, report=None):
    """report(step, done, total) gets each progress step of the update, for the GUI."""
    path = args.file
    if path is None:
        try:
            path = release_image(usb, args)
        except (updater.UpdateError, releases.ReleaseError) as error:
            print("Cannot %s: %s" % ("check the release" if args.check else "get the release image", error), file=sys.stderr)
            if getattr(error, "in_bootloader", False):
                print("The probe runs the bootloader.", file=sys.stderr)
            return 1
        if path is None:
            return 0
    try:
        firmware = image.load(path)
    except (OSError, image.ImageError) as error:
        print("Cannot read the image: %s" % error, file=sys.stderr)
        return 1
    tty = sys.stdout.isatty()
    # True while the percentage line has no newline
    open_line = [False]

    def progress(step, done, total):
        if report is not None:
            report(step, done, total)
        if step != updater.WRITE:
            print(UPDATE_STEPS[step] + " ...")
        elif done == 0:
            print("Writing %d bytes ..." % total)
        elif tty:
            open_line[0] = done != total
            print("\r%3d %%" % (100 * done // total), end="" if open_line[0] else "\n", flush=True)

    try:
        version = updater.update(usb, firmware, args.board, args.serial, progress)
    except updater.UpdateError as error:
        if open_line[0]:
            print()
        print("The update failed: %s" % error, file=sys.stderr)
        if error.retry and args.file is None:
            # The bootloader cannot tell the personalities: write the downloaded image
            # With --serial, the hint keeps it: other probes can be connected (mupp-gui always gives it)
            serial = " --serial %s" % args.serial if args.serial else ""
            print("The probe stays in the bootloader. Run 'mupp update --file %s --board %s%s'" % (path, error.board, serial), file=sys.stderr)
        elif error.retry:
            # The STM32F1 bootloader cannot tell the board
            board = " --board %s" % error.board if args.board is None and image.TARGETS[error.board].arch == "cortex-m3" else ""
            print("The probe stays in the bootloader. Run the same command again%s" % (" with" + board if board else ""), file=sys.stderr)
        elif error.in_bootloader:
            print("The probe runs the bootloader.", file=sys.stderr)
        return 1
    print("The probe runs firmware %s" % version)
    return 0


def add_selection_options(parser, default):
    parser.add_argument("--serial", default=default, help="the serial number of the dongle (the chip UID)")
    parser.add_argument("--id", default=default, type=parse_usb_id, metavar="VID:PID", help="select the dongle by this USB ID (hexadecimal), without the product string check")
    parser.add_argument("--active", default=default, choices=sorted(set(PERSONALITIES) - {BOOTLOADER}), help="the personality of a dongle with an unknown --id")


def main(argv=None, usb=None, progress=None):
    """Runs the mupp command line argv. progress(step, done, total) gets the progress of "update" (see update.update())."""
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    add_selection_options(parser, None)
    commands = parser.add_subparsers(dest="command", required=True)
    show = commands.add_parser("show", help="list the dongles with their personality, board, image type and firmware version")
    status = commands.add_parser("status", help="show the state of each dongle: personality, board, image, version, adapter, supply, VTREF, bridge and UART mode")
    status.add_argument("--json", action="store_true", help="write the fields as JSON")
    setup_parser = commands.add_parser("setup", help="install the udev rules (Linux), or check the host with --check")
    setup_parser.add_argument("--check", action="store_true", help="report the problems of the host: libusb, udev rules, old firmware, and devices without access")
    switch = commands.add_parser("switch", help="switch to a personality")
    switch.add_argument("personality", choices=sorted(PERSONALITIES))
    bridge = commands.add_parser("bridge", help="set or show the mode of the RISC-V bridge (CMSIS-DAP personality)")
    bridge.add_argument("mode", choices=tuple(BRIDGE_MODES))
    bridge.add_argument("--store", action="store_true", help="also store the mode: the mode at power-up and after a USB reset")
    jtag_mode = commands.add_parser("jtag-mode", help="set or show the JTAG wire mode: 4-wire, cJTAG or auto (CMSIS-DAP personality, OpenMUPP v1)")
    jtag_mode.add_argument("mode", choices=tuple(JTAG_MODES))
    jtag_mode.add_argument("--store", action="store_true", help="also store the mode: the mode at power-up and after a USB reset")
    power = commands.add_parser("power", help="switch the 3.3 V target supply or read the target voltage (CMSIS-DAP personality)")
    power.add_argument("operation", choices=tuple(POWER_OPS))
    uart = commands.add_parser("uart", help="set or show the wire mode of the UART (CMSIS-DAP personality)")
    uart.add_argument("mode", choices=tuple(UART_OPS))
    adapter = commands.add_parser("adapter", help="show the firmware version, the board revision, the adapter, the target supply and voltage, and the bridge mode (CMSIS-DAP personality)")
    vpp = commands.add_parser("vpp", help="set VPP on J4 pin 19, switch it off or read the VPP senses, for the hardware test (OpenMUPP v1)")
    vpp.add_argument("operation", choices=tuple(VPP_OPS))
    vpp.add_argument("millivolts", nargs="?", type=int, help="the VPP level for on, 5500 to 14700")
    vpp_setting = commands.add_parser("vpp-setting", help='store or show the setting "VPP without an adapter" (OpenMUPP v1)')
    vpp_setting.add_argument("operation", choices=tuple(VPP_SETTING_OPS))
    reset = commands.add_parser("reset", help="reset the dongle")
    rig = commands.add_parser("rig", help="run the factory test rig: write the DUT test image, relay the rig to the DUT and show the result (OpenMUPP v1)")
    rig.add_argument("--image", help="the DUT test image (.bin or .hex): write it to the DUT with wchisp before the test. Without it, the DUT runs the image already.")
    update = commands.add_parser("update", help="write an app-8k firmware image through the bootloader and check the new firmware")
    update.add_argument("source", nargs="?", choices=["latest"], help="latest: the image of the latest GitHub Release for the board and the personalities of the probe")
    update.add_argument("--file", help="the image, .bin or .hex")
    update.add_argument("--check", action="store_true", help="show the installed and the latest version, and change nothing")
    update.add_argument("--version", help="with latest or --check: the release with this tag (vX.Y.Z), not the latest release")
    update.add_argument("--board", choices=sorted(image.TARGETS), help="the board, for a probe that runs the bootloader of an STM32F1 board or firmware without the identity request")
    update.add_argument("--serial", default=argparse.SUPPRESS, help="the serial number of the dongle (the chip UID)")
    # The options also work after the command. SUPPRESS keeps a value from
    # before the command.
    for subparser in (show, status, switch, bridge, jtag_mode, power, uart, adapter, vpp, vpp_setting, reset):
        add_selection_options(subparser, argparse.SUPPRESS)
    args = parser.parse_args(argv)
    if args.active is not None and (args.id is None or personality_of(*args.id) is not None):
        parser.error("--active needs --id with an ID that is unknown or shared")
    if args.command == "update" and (args.id is not None or args.active is not None):
        parser.error("update finds the probe by its standard IDs: use --serial, not --id or --active")
    if args.command == "update" and (args.source is not None) + (args.file is not None) + args.check != 1:
        parser.error("update needs one of latest, --file and --check")
    if args.command == "update" and args.version is not None and args.file is not None:
        parser.error("--version selects a release: use it with latest or --check, not with --file")
    if args.command == "bridge" and args.store and args.mode in ("stored", "status"):
        parser.error("--store needs off, on or auto")
    if args.command == "jtag-mode" and args.store and args.mode in ("stored", "status"):
        parser.error("--store needs 4-wire, cjtag or auto")
    if args.command == "vpp" and (args.operation == "on") != (args.millivolts is not None):
        parser.error("give the level in mV with on, and only with on")
    if args.command == "vpp" and args.millivolts is not None and not 0 <= args.millivolts <= 0xFFFF:
        parser.error("the level is 0 to 65535 mV")
    if args.command == "rig":
        # The rig uses serial ports, not libusb
        from .rig import host as rig_host
        return rig_host.command_rig(args)
    if usb is None:
        usb = import_usb()
    return {"show": command_show, "status": command_status, "setup": command_setup, "switch": command_switch, "bridge": command_bridge, "jtag-mode": command_jtag_mode, "power": command_power, "uart": command_uart, "adapter": command_adapter, "vpp": command_vpp, "vpp-setting": command_vpp_setting, "reset": command_reset, "update": functools.partial(command_update, report=progress)}[args.command](usb, args)
