#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Checks an installed package (.deb, .rpm or Arch) without a probe. The CI runs it after the installation.
# With EXPECT_GUI=1, a missing PySide6 is an error. Without it, the test only checks the message of mupp-gui then.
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

# The .deb and the .rpm: mupp ran as root above, but it must not write __pycache__ into the package directory
if [ -d /usr/share/openmupp ] && find /usr/share/openmupp -name __pycache__ | grep .; then
    echo "mupp wrote __pycache__ into /usr/share/openmupp"
    exit 1
fi

# Debian 12 and Ubuntu 22.04/24.04 have no PySide6 package. There, mupp-gui must stop with the instructions.
if ! python3 -c "import PySide6.QtWidgets" 2>/dev/null; then
    if [ "${EXPECT_GUI:-0}" = 1 ]; then
        echo "PySide6 is missing, but the distribution has a PySide6 package"
        exit 1
    fi
    output=$(mupp-gui 2>&1)
    status=$?
    echo "$output"
    test "$status" -ne 0 || { echo "mupp-gui without PySide6 stopped with exit code 0"; exit 1; }
    grep -q "pipx install" <<<"$output" || { echo "mupp-gui does not tell how to get PySide6"; exit 1; }
    echo "smoke test passed, without PySide6"
    exit 0
fi

# The GUI starts on the platform "offscreen" and runs until timeout stops it (exit code 124)
QT_QPA_PLATFORM=offscreen timeout 10 mupp-gui
status=$?
test "$status" -eq 124 || { echo "mupp-gui stopped with exit code $status"; exit 1; }
echo "smoke test passed"
