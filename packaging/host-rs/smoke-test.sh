#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Checks an installed package (.deb, .rpm or Arch) of the Rust host tools without a probe. The CI runs it after the
# installation, with the expected version in EXPECT_VERSION (the semantic version of version.sh).
set -uxo pipefail

# The binary has the version of the build, also in a development version
output=$(mupp --version) || exit 1
echo "$output"
test "$output" = "mupp $EXPECT_VERSION" || { echo "mupp has not the version $EXPECT_VERSION"; exit 1; }
mupp --help >/dev/null || exit 1

for file in /usr/lib/udev/rules.d/70-openmupp-cmsis-dap.rules /usr/share/applications/openmupp.desktop \
    /usr/share/icons/hicolor/scalable/apps/openmupp.svg; do
    test -f "$file" || { echo "$file is missing"; exit 1; }
done
# The license texts of the fonts in mupp-gui (the Arch package has them in /usr/share/licenses)
ls /usr/share/doc/openmupp/FONT-LICENSES.txt /usr/share/licenses/openmupp/FONT-LICENSES.txt 2>/dev/null | grep -q . ||
    { echo "FONT-LICENSES.txt is missing"; exit 1; }
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate /usr/share/applications/openmupp.desktop || exit 1
fi

# The system libraries must be there, and libusb must be the library of the system (not a copy in the program)
for program in mupp mupp-gui; do
    ldd "$(command -v "$program")" | tee /dev/stderr | { ! grep "not found"; } || exit 1
done
ldd "$(command -v mupp)" | grep -q libusb-1.0 || { echo "mupp does not use the libusb of the system"; exit 1; }

# The udev rules of the package and libusb satisfy "mupp setup --check". A container has no probe and maybe no USB, so
# only these problems are errors.
output=$(mupp setup --check 2>&1)
echo "$output"
if grep -E "No udev rules|is not the version of this package|check that libusb" <<<"$output"; then
    exit 1
fi

# The GUI starts on a virtual display with software OpenGL and runs until timeout stops it (exit code 124)
LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a timeout 10 mupp-gui
status=$?
test "$status" -eq 124 || { echo "mupp-gui stopped with exit code $status"; exit 1; }
echo "smoke test passed"
