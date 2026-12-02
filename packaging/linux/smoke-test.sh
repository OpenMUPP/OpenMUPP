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

# The .deb and the .rpm: the dependencies of the package give all libraries of the Qt platform plugins. The test below
# uses the platform "offscreen", so it does not load xcb and wayland. The PyInstaller bootloader sets LD_LIBRARY_PATH to
# _internal, so ldd uses it too.
internal=/opt/openmupp/_internal
if [ -d "$internal" ]; then
    command -v ldd >/dev/null || { echo "ldd is missing"; exit 1; }
    plugins=("$internal"/PySide6/Qt/plugins/platforms/libqxcb.so "$internal"/PySide6/Qt/plugins/platforms/libqwayland-*.so)
    missing=$(LD_LIBRARY_PATH="$internal:$internal/PySide6/Qt/lib" ldd "${plugins[@]}" | grep -E "^/|not found")
    echo "$missing"
    if grep -q "not found" <<<"$missing"; then
        echo "a Qt platform plugin needs a library that is not a dependency of the package"
        exit 1
    fi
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
