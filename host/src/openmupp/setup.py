# SPDX-License-Identifier: GPL-3.0-or-later
"""Host setup: the udev rules of Linux, and the check of the host for the probe ("mupp setup --check").

The udev rules are package data in openmupp/data. "mupp setup" copies them to /etc/udev/rules.d and reloads udev.
"""

import os
import shlex
import shutil
import subprocess
import sys
from pathlib import Path

from .probe import ProbeError, request_identity
from .usb import BOOTLOADER, find_devices

DATA_DIR = Path(__file__).resolve().parent / "data"
RULES_DIR = "/etc/udev/rules.d"
# udev reads a file in /etc before a file with the same name in the system directories
RULES_SEARCH_DIRS = (RULES_DIR, "/run/udev/rules.d", "/usr/lib/udev/rules.d", "/lib/udev/rules.d")
SETUP_HINT = "run 'mupp setup'"


def is_linux():
    return sys.platform.startswith("linux")


def rule_files():
    """The udev rule files of the package."""
    return sorted(DATA_DIR.glob("70-openmupp-*.rules"))


def install_commands(sources, rules_dir=RULES_DIR):
    """The shell commands that install the rule files and reload udev."""
    return [
        "install -m 644 %s %s" % (" ".join(shlex.quote(str(source)) for source in sources), shlex.quote(rules_dir)),
        "udevadm control --reload",
    ]


def install_rules(sources=None, rules_dir=RULES_DIR):
    """Installs the udev rules as root: directly for root, else with pkexec.

    Returns True after the installation. Returns False when it did not run or failed: then the caller prints the
    commands for sudo.
    """
    script = " && ".join(install_commands(rule_files() if sources is None else sources, rules_dir))
    # os.geteuid() is missing on Windows
    if getattr(os, "geteuid", lambda: -1)() == 0:
        argv = ["/bin/sh", "-c", script]
    elif shutil.which("pkexec"):
        argv = ["pkexec", "/bin/sh", "-c", script]
    else:
        print("pkexec is not available", file=sys.stderr)
        return False
    result = subprocess.run(argv)
    if result.returncode != 0:
        # pkexec gives 126 when the user cancels the dialog, and 127 when the user is not authorized
        print("The installation failed (exit code %d)" % result.returncode, file=sys.stderr)
        return False
    return True


def rules_problems(search_dirs=RULES_SEARCH_DIRS):
    """A text for each rule file of the package that udev does not have, or has in an other version."""
    problems = []
    for source in rule_files():
        installed = next((Path(directory) / source.name for directory in search_dirs if (Path(directory) / source.name).is_file()), None)
        if installed is None:
            problems.append("No udev rules %s: %s" % (source.name, SETUP_HINT))
        elif installed.read_bytes() != source.read_bytes():
            problems.append("%s is not the version of this package: %s" % (installed, SETUP_HINT))
    return problems


def check(usb):
    """The result of "mupp setup --check": (problems, notes, number of probes found), with lists of texts.

    A device with a known ID whose strings the host cannot read is a problem only when the udev rules are also
    missing or other: other devices share the IDs (0483:5740, 1209:0001), and the rules match only the probe.
    """
    problems = rules_problems() if is_linux() else []
    notes = []
    unreadable = []
    try:
        devices = find_devices(usb, unreadable=unreadable)
    except getattr(usb.core, "NoBackendError", ValueError) as error:
        problems.append("No libusb (%s): install libusb 1.0, or reinstall openmupp with libusb-package" % error)
        return problems, notes, 0
    if is_linux():
        hint = "if it is a probe, plug it in again" if not problems else SETUP_HINT
    else:
        hint = "if it is a probe, check that no other program uses it, and on Windows that it uses the WinUSB driver"
    for device in unreadable:
        text = (
            "%04x:%04x on bus %s address %s: cannot read its strings: a probe without access, or another device with this ID. %s"
            % (device.idVendor, device.idProduct, device.bus, device.address, hint[:1].upper() + hint[1:])
        )
        (problems if is_linux() and problems else notes).append(text)
    for name, device in devices:
        if name == BOOTLOADER:
            continue
        try:
            identity = request_identity(usb, device)
        except (ProbeError, usb.core.USBError, NotImplementedError) as error:
            problems.append("%s %04x:%04x: no identity (%s)" % (name, device.idVendor, device.idProduct, error))
            continue
        finally:
            usb.util.dispose_resources(device)
        if identity is None:
            problems.append(
                "%s %04x:%04x: the firmware is from before the identity request: update the firmware"
                % (name, device.idVendor, device.idProduct)
            )
    return problems, notes, len(devices)
