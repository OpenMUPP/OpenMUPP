#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the wheel of the openmupp package and unpacks it for the .deb and the .rpm package. Run it in the root of the
# repository, with python3, pip and git, and network access for the build dependencies:
#   packaging/linux/build.sh
# Output: build/linux/openmupp/ (the package openmupp and its .dist-info) and build/linux/version.
set -euo pipefail

rm -rf build/linux
mkdir -p build/linux
python3 -m pip wheel --no-deps --wheel-dir build/linux/wheel ./host
# A wheel of pure Python code is a zip file of the directory tree that site-packages gets. The .dist-info gives
# importlib.metadata the version of the package.
python3 -m zipfile -e build/linux/wheel/openmupp-*.whl build/linux/openmupp
sed -n 's/^Version: //p' build/linux/openmupp/openmupp-*.dist-info/METADATA > build/linux/version
test -s build/linux/version
echo "openmupp $(cat build/linux/version) in build/linux/openmupp"
