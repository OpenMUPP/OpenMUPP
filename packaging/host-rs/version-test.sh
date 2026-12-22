#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Self-check of version.sh. The CI runs it.
set -euo pipefail
cd "$(dirname "$0")"
check() {
    local got
    got=$(env -u GITHUB_REF_TYPE ./version.sh "$1" "$2")
    [ "$got" = "$3" ] || { echo "version.sh $1 $2: '$got' is not '$3'"; exit 1; }
}
check semver v0.16.0-0-gabc1234 0.16.0
check semver v0.16.0-12-gabc1234 0.16.1-dev.12+gabc1234
check msi v0.16.0-12-gabc1234 0.16.1
check msi v0.16.0-0-gabc1234 0.16.0
check arch v0.16.0-12-gabc1234 0.16.0.r12.gabc1234
check arch v0.16.0-0-gabc1234 0.16.0
[ "$(GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v0.17.2 ./version.sh)" = 0.17.2 ]
# Not "! command": set -e ignores its status
if GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v0.17 ./version.sh 2>/dev/null; then echo "version.sh accepts v0.17"; exit 1; fi
echo "version.sh test passed"
