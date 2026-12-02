# SPDX-License-Identifier: GPL-3.0-or-later

"""Host tests for make_release_manifest.py.

Run: python3 -m unittest discover -s tools -p "test_*.py"
"""

import hashlib
import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import make_release_manifest as mrm  # noqa: E402


def ihex_record(record_type, address, data):
    record = bytes([len(data), address >> 8, address & 0xFF, record_type]) + data
    return ":" + (record + bytes([(-sum(record)) & 0xFF])).hex().upper() + "\n"


def make_build(root, board, personalities, default, version="v1.2.3", build_type="Release",
               image=b"\x01\x02\x03\x04", start=0x08002000):
    build_dir = os.path.join(root, f"{board}-build")
    os.makedirs(build_dir)
    tag = "-test"
    info = {"board": board, "personalities": personalities, "default_personality": default,
            "build_type": build_type, "version": version, "image_tag": tag}
    with open(os.path.join(build_dir, "mupp-build.json"), "w") as f:
        json.dump(info, f)
    with open(os.path.join(build_dir, f"openmupp-{board}{tag}-app-8k-{build_type}-{version}.bin"), "wb") as f:
        f.write(image)
    with open(os.path.join(build_dir, "openmupp-app-8k.hex"), "w") as f:
        f.write(ihex_record(0x04, 0, (start >> 16).to_bytes(2, "big")))
        f.write(ihex_record(0x00, start & 0xFFFF, image))
        f.write(ihex_record(0x01, 0, b""))
    return build_dir


class ManifestTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = self.tmp.name
        self.out = os.path.join(self.root, "out")

    def test_entry_has_all_fields(self):
        build = make_build(self.root, "mini", ["cmsis-dap", "wch-link"], "cmsis-dap")
        manifest = mrm.make_manifest([build], self.out, "v1.2.3")
        self.assertEqual(manifest["version"], "v1.2.3")
        self.assertEqual(manifest["format"], 1)
        entry = manifest["images"][0]
        self.assertEqual(entry, {
            "file": "openmupp-mini-test-app-8k-Release-v1.2.3.bin",
            "board": "mini",
            "personalities": ["cmsis-dap", "wch-link"],
            "default_personality": "cmsis-dap",
            "image_type": "app-8k",
            "start_address": "0x08002000",
            "size": 4,
            "sha256": hashlib.sha256(b"\x01\x02\x03\x04").hexdigest(),
        })
        self.assertTrue(os.path.isfile(os.path.join(self.out, entry["file"])))
        with open(os.path.join(self.out, "manifest.json")) as f:
            self.assertEqual(json.load(f), manifest)

    def test_version_mismatch_between_builds(self):
        a = make_build(self.root, "mini", ["cmsis-dap"], "cmsis-dap")
        b = make_build(self.root, "stlinkv21", ["cmsis-dap"], "cmsis-dap", version="v1.2.4")
        with self.assertRaises(ValueError):
            mrm.make_manifest([a, b], self.out)

    def test_version_differs_from_tag(self):
        build = make_build(self.root, "mini", ["cmsis-dap"], "cmsis-dap", version="v1.2.3-4-gabc")
        with self.assertRaises(ValueError):
            mrm.make_manifest([build], self.out, "v1.2.3")

    def test_same_board_and_personalities_twice(self):
        a = make_build(self.root, "mini", ["cmsis-dap"], "cmsis-dap")
        os.rename(a, a + "-1")
        b = make_build(self.root, "mini", ["cmsis-dap"], "cmsis-dap")
        with self.assertRaises(ValueError):
            mrm.make_manifest([a + "-1", b], self.out)

    def test_debug_build_is_refused(self):
        build = make_build(self.root, "mini", ["cmsis-dap"], "cmsis-dap", build_type="Debug")
        with self.assertRaises(ValueError):
            mrm.make_manifest([build], self.out)

    def test_ch32_alias_and_segment_records(self):
        path = os.path.join(self.root, "ch32.hex")
        with open(path, "w") as f:
            f.write(ihex_record(0x02, 0, (0x1000).to_bytes(2, "big")))
            f.write(ihex_record(0x00, 0, b"\x01"))
            f.write(ihex_record(0x02, 0, (0x0000).to_bytes(2, "big")))
            f.write(ihex_record(0x00, 0x2000, b"\x02"))
        self.assertEqual(mrm.hex_start_address(path), 0x2000)
        self.assertEqual(mrm.flash_address(0x2000), 0x08002000)
        self.assertEqual(mrm.flash_address(0x08002000), 0x08002000)

    def test_hex_without_data_is_refused(self):
        path = os.path.join(self.root, "empty.hex")
        with open(path, "w") as f:
            f.write(ihex_record(0x01, 0, b""))
        with self.assertRaises(ValueError):
            mrm.hex_start_address(path)


if __name__ == "__main__":
    unittest.main()
