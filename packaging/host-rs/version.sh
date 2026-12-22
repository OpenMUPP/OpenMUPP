#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Prints the version of the Rust host tools, from the Git tags (the Python tools use setuptools-scm in the same way).
#   version.sh          semantic version: 0.16.0 on a release, 0.16.1-dev.12+g1234abc after 12 commits since v0.16.0
#   version.sh msi      numeric version for the MSI (cargo-wix takes three numbers): 0.16.0 on a release, 0.16.1 for a
#                       development version
#   version.sh arch     Arch pkgver: 0.16.0 on a release, 0.16.0.r12.g1234abc (sorts before 0.16.1) otherwise
# On a tag build (GITHUB_REF_TYPE=tag), the version is the tag without "v". Run it in the checkout, with all tags.
# The second argument replaces the output of "git describe --long" (for the test version-test.sh).
set -euo pipefail

mode=${1:-semver}
describe=${2:-}

if [ "${GITHUB_REF_TYPE:-}" = tag ]; then
    describe="${GITHUB_REF_NAME}-0-g0"
elif [ -z "$describe" ]; then
    describe=$(git describe --tags --match 'v[0-9]*' --long 2>/dev/null ||
        echo "v0.0.0-$(git rev-list --count HEAD)-g$(git rev-parse --short HEAD)")
fi
re='^v([0-9]+)\.([0-9]+)\.([0-9]+)-([0-9]+)-g([0-9a-f]+)$'
if ! [[ $describe =~ $re ]]; then
    echo "version.sh: '$describe' is not vMAJOR.MINOR.BUILD" >&2
    exit 1
fi
major=${BASH_REMATCH[1]} minor=${BASH_REMATCH[2]} patch=${BASH_REMATCH[3]} commits=${BASH_REMATCH[4]} sha=${BASH_REMATCH[5]}

if [ "$commits" -eq 0 ]; then
    echo "$major.$minor.$patch"
elif [ "$mode" = msi ]; then
    echo "$major.$minor.$((patch + 1))"
elif [ "$mode" = arch ]; then
    echo "$major.$minor.$patch.r$commits.g$sha"
else
    echo "$major.$minor.$((patch + 1))-dev.$commits+g$sha"
fi
