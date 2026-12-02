#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# PyInstaller build of mupp and mupp-gui for the .deb and the .rpm package. Run it in the root of the repository, as
# root in a container of ubuntu:22.04:
#   docker run --rm -v "$PWD:/src" -w /src ubuntu:22.04 packaging/linux/build.sh
# The programs need the glibc of the build system or a later one. Ubuntu 22.04 (glibc 2.35) is the oldest system that
# the packages support. Output: build/linux/openmupp/ and build/linux/version.
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
apt-get update
# PyInstaller finds the libraries of Qt and libusb with ldd and objdump. They must be on the build system. PyInstaller
# also needs the shared library of Python (libpython3.10).
apt-get install -y --no-install-recommends ca-certificates git binutils python3 python3-venv libpython3.10 \
    libusb-1.0-0 libglib2.0-0 libegl1 libgl1 libxkbcommon-x11-0 libxcb-cursor0 libfontconfig1 libdbus-1-3

# setuptools-scm runs git in a checkout that belongs to another user
git config --global --add safe.directory "$PWD"

python3 -m venv /tmp/venv
# Fixed versions give the same build each time. Increase them together, and check the package tests in CI.
/tmp/venv/bin/pip install --no-cache-dir "./host[gui]" "PySide6==6.8.1" "pyinstaller==6.11.1" setuptools-scm

mkdir -p build/linux
(cd host && /tmp/venv/bin/python -m setuptools_scm) > build/linux/version
/tmp/venv/bin/pyinstaller --noconfirm --distpath build/linux --workpath build/linux/work packaging/linux/openmupp.spec
# Without a library of Qt on the build system, PyInstaller only warns and leaves out the Qt plugins
test -f build/linux/openmupp/_internal/PySide6/Qt/plugins/platforms/libqxcb.so
echo "openmupp $(cat build/linux/version) in build/linux/openmupp"
