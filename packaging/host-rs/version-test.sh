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
check msi v0.16.0-12-gabc1234 0.16.1.12
check msi v0.16.0-0-gabc1234 0.16.0
check msi v1.2.3-70000-gabc1234 1.2.4.65535
[ "$(GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v0.17.2 ./version.sh)" = 0.17.2 ]
! GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v0.17 ./version.sh 2>/dev/null
echo "version.sh test passed"
