#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Checks an installed package (.deb, .rpm or Arch) without a probe. The CI runs it after the installation.
set -uxo pipefail

mupp --help >/dev/null || exit 1
for file in /usr/lib/udev/rules.d/70-openmupp-cmsis-dap.rules /usr/share/applications/openmupp.desktop \
    /usr/share/icons/hicolor/scalable/apps/openmupp.svg; do
    test -f "$file" || { echo "$file is missing"; exit 1; }
done
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate /usr/share/applications/openmupp.desktop || exit 1
fi

# The udev rules of the package and libusb satisfy "mupp setup --check". A container has no probe and maybe no USB, so
# only these problems are errors.
output=$(mupp setup --check 2>&1)
echo "$output"
if grep -E "No udev rules|is not the version of this package|No libusb" <<<"$output"; then
    exit 1
fi

# The GUI starts on the platform "offscreen" and runs until timeout stops it (exit code 124)
QT_QPA_PLATFORM=offscreen timeout 10 mupp-gui
status=$?
test "$status" -eq 124 || { echo "mupp-gui stopped with exit code $status"; exit 1; }
echo "smoke test passed"
