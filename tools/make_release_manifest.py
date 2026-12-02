#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Collects the release images of some builds and writes manifest.json.

Usage:
    python3 make_release_manifest.py --out release-dir [--version v1.2.3] build/mini-cmsis-dap build/...

Each build directory is a release preset build (docs/development.md,
"Release"). The tool copies the app-8k image
openmupp-<board><tag>-app-8k-<build type>-<version>.bin into --out, under the
same name, and lists it in --out/manifest.json with the board, the
personalities, the default personality, the image type, the start address, the
size and the sha256. The board and the personalities come from the file
mupp-build.json of the build (CMakeLists.txt), the start address from the
.hex file.

The tool fails when a build is not a Release build, when two builds have the
same board and personalities, when the builds have different versions, or when --version is not the version of the builds.
The unit tests are in tools/tests/test_make_release_manifest.py.
"""

import argparse
import hashlib
import json
import os
import shutil
import sys

IMAGE_TYPE = "app-8k"
FLASH_BASE = 0x08000000
MANIFEST_FORMAT = 1


def hex_start_address(path):
    """The lowest data address of an Intel HEX file."""
    upper = 0
    lowest = None
    with open(path) as hex_file:
        for line in hex_file:
            line = line.strip()
            if not line:
                continue
            record = bytes.fromhex(line[1:])
            if sum(record) & 0xFF:
                raise ValueError(f"{path}: bad checksum: {line}")
            record_type = record[3]
            if record_type == 0x02:
                upper = int.from_bytes(record[4:6], "big") << 4
            elif record_type == 0x04:
                upper = int.from_bytes(record[4:6], "big") << 16
            elif record_type == 0x00 and record[0]:
                address = upper + int.from_bytes(record[1:3], "big")
                lowest = address if lowest is None else min(lowest, address)
    if lowest is None:
        raise ValueError(f"{path}: no data records")
    return lowest


def flash_address(address):
    """The address in the system flash window (0x08000000).

    The CH32 images link at 0x00002000, the alias of the flash at 0, while the
    bootloader and the README use 0x08002000 for all boards.
    """
    return address if address >= FLASH_BASE else FLASH_BASE + address


def image_entry(build_dir, out_dir):
    """Copies the image of one build into out_dir, returns its manifest entry."""
    with open(os.path.join(build_dir, "mupp-build.json")) as info_file:
        info = json.load(info_file)
    if info["build_type"] != "Release":
        raise ValueError(f"{build_dir}: not a Release build ({info['build_type']})")
    name = f"openmupp-{info['board']}{info['image_tag']}-{IMAGE_TYPE}-{info['build_type']}-{info['version']}.bin"
    source = os.path.join(build_dir, name)
    if not os.path.isfile(source):
        raise ValueError(f"{source} not found. Is the {IMAGE_TYPE} image skipped (MUPP_SKIP_IMAGES)?")
    shutil.copyfile(source, os.path.join(out_dir, name))
    with open(source, "rb") as image_file:
        data = image_file.read()
    start = flash_address(hex_start_address(os.path.join(build_dir, f"openmupp-{IMAGE_TYPE}.hex")))
    return info["version"], {
        "file": name,
        "board": info["board"],
        "personalities": info["personalities"],
        "default_personality": info["default_personality"],
        "image_type": IMAGE_TYPE,
        "start_address": f"0x{start:08X}",
        "size": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
    }


def make_manifest(build_dirs, out_dir, version=None):
    os.makedirs(out_dir, exist_ok=True)
    versions = set()
    images = []
    for build_dir in build_dirs:
        image_version, entry = image_entry(build_dir, out_dir)
        versions.add(image_version)
        images.append(entry)
    if len(versions) != 1:
        raise ValueError(f"the builds have different versions: {sorted(versions)}")
    (built_version,) = versions
    if version is not None and version != built_version:
        raise ValueError(f"the builds have version {built_version}, not {version}")
    # The updater selects an image by this key (docs/development.md, "Release")
    keys = [(e["board"], e["image_type"], tuple(e["personalities"])) for e in images]
    duplicates = sorted({key for key in keys if keys.count(key) > 1})
    if duplicates:
        raise ValueError(f"more than one image for (board, image type, personalities): {duplicates}")
    images.sort(key=lambda entry: entry["file"])
    manifest = {"format": MANIFEST_FORMAT, "version": built_version, "images": images}
    with open(os.path.join(out_dir, "manifest.json"), "w") as manifest_file:
        json.dump(manifest, manifest_file, indent=2)
        manifest_file.write("\n")
    return manifest


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("build_dirs", nargs="+", help="release preset build directories")
    parser.add_argument("--out", required=True, help="directory for the images and manifest.json")
    parser.add_argument("--version", help="fail when the builds have another version (the tag)")
    args = parser.parse_args(argv)
    try:
        manifest = make_manifest(args.build_dirs, args.out, args.version)
    except (ValueError, OSError, KeyError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 1
    print(f"{args.out}/manifest.json: version {manifest['version']}, {len(manifest['images'])} images")
    return 0


if __name__ == "__main__":
    sys.exit(main())
