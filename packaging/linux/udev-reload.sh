#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# After the installation or the removal of the package: udev reads the rules again and applies them to the connected USB
# devices, so a connected probe gets the access without a replug. In a container without udev, the commands fail. This
# is not an error.
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload >/dev/null 2>&1 || true
    udevadm trigger --subsystem-match=usb --action=change >/dev/null 2>&1 || true
fi
exit 0
