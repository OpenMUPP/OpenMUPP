# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of openmupp.image with real images (tests/data/README.md) and damaged copies of them."""

import gzip
import struct
import tempfile
import unittest
from pathlib import Path

from openmupp import image

DATA = Path(__file__).parent / "data"


def real_file(name, directory):
    """Unpack the real image tests/data/<name>.gz into directory, return its path."""
    path = Path(directory, name)
    path.write_bytes(gzip.decompress((DATA / (name + ".gz")).read_bytes()))
    return path


def to_hex(data, start):
    """Intel HEX text of data at start, as objcopy writes it."""
    def record(record_type, address, payload):
        body = bytes([len(payload)]) + address.to_bytes(2, "big") + bytes([record_type]) + payload
        return ":" + (body + bytes([-sum(body) & 0xFF])).hex().upper()

    lines = []
    upper = None
    for offset in range(0, len(data), 16):
        address = start + offset
        if address >> 16 != upper:
            upper = address >> 16
            lines.append(record(0x04, 0, upper.to_bytes(2, "big")))
        lines.append(record(0x00, address & 0xFFFF, data[offset:offset + 16]))
    lines.append(record(0x01, 0, b""))
    return "\n".join(lines) + "\n"


def restamp(data):
    """data with a correct length and CRC in the header."""
    data = bytearray(data)
    struct.pack_into("<I", data, image.LENGTH_OFFSET, len(data))
    struct.pack_into("<I", data, image.CRC_OFFSET, image.image_crc(data))
    return bytes(data)


def with_word(data, offset, value):
    data = bytearray(data)
    struct.pack_into("<I", data, offset, value)
    return bytes(data)


class RealImagesTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with tempfile.TemporaryDirectory() as temp:
            cls.mini = image.load(real_file("mini-cmsis-dap-app-8k.hex", temp))
            cls.v1 = image.load(real_file("openmuppv1-cmsis-dap-app-8k.bin", temp))
            cls.clone = image.load(real_file("stlinkv2miniclone-cmsis-dap-app-8k.bin", temp))

    def test_mini_hex(self):
        self.assertEqual(self.mini.start_address, 0x08002000)
        header = image.check(self.mini, "mini")
        self.assertEqual(header.length, len(self.mini.data))

    def test_openmuppv1_bin(self):
        self.assertIsNone(self.v1.start_address)
        self.assertEqual(image.check(self.v1, "openmuppv1").length, len(self.v1.data))

    def test_stlinkv2miniclone_bin(self):
        # A data byte 0x07 is directly before the board name (issue #309)
        self.assertIn(b"\x07stlinkv2miniclone\0", self.clone.data)
        self.assertNotIn(b"\0stlinkv2miniclone\0", self.clone.data)
        self.assertEqual(image.check(self.clone, "stlinkv2miniclone").length, len(self.clone.data))

    def test_ch32_hex_at_the_flash_alias(self):
        # The CH32 images link at 0x00002000, the alias of 0x08002000
        loaded = image.read_hex(to_hex(self.v1.data, 0x00002000))
        self.assertEqual(loaded, image.Image(self.v1.data, 0x08002000))
        image.check(loaded, "openmuppv1")

    def assert_refused(self, loaded, board, text):
        with self.assertRaises(image.ImageError) as raised:
            image.check(loaded, board)
        self.assertIn(text, str(raised.exception))

    def test_bad_crc(self):
        data = bytearray(self.mini.data)
        data[0x1000] ^= 0x01
        self.assert_refused(image.Image(bytes(data), None), "mini", "the CRC is")

    def test_bad_length(self):
        too_long = with_word(self.mini.data, image.LENGTH_OFFSET, len(self.mini.data) + 4)
        self.assert_refused(image.Image(too_long, None), "mini", "is not between 64 and %d bytes" % len(self.mini.data))
        odd = with_word(self.mini.data, image.LENGTH_OFFSET, len(self.mini.data) - 2)
        self.assert_refused(image.Image(odd, None), "mini", "not a multiple of 4")
        # A shorter length gives another CRC range
        shorter = with_word(self.v1.data, image.LENGTH_OFFSET, len(self.v1.data) - 4)
        self.assert_refused(image.Image(shorter, None), "openmuppv1", "the CRC is")

    def test_no_header(self):
        data = bytearray(self.mini.data)
        data[image.MAGIC_OFFSET:image.HEADER_END] = bytes(image.HEADER_END - image.MAGIC_OFFSET)
        self.assert_refused(image.Image(bytes(data), None), "mini", "no application image header")

    def test_standalone_hex(self):
        standalone = image.read_hex(to_hex(self.mini.data, 0x08000000))
        self.assert_refused(standalone, "mini", "a standalone image?")

    def test_standalone_image_type(self):
        with self.assertRaisesRegex(image.ImageError, "only app-8k images, not standalone"):
            image.check(self.mini, "mini", "standalone")

    def test_image_of_another_board(self):
        self.assert_refused(self.v1, "mini", "the limit of the app-8k image of mini is 57344 bytes")
        self.assert_refused(image.Image(self.mini.data, None), "openmuppv1", "is not a jump into the image")

    def test_size_limit(self):
        limit = image.TARGETS["mini"].max_size
        padded = restamp(self.mini.data + b"\xff" * (limit - len(self.mini.data)))
        image.check(image.Image(padded, None), "mini")
        self.assert_refused(image.Image(restamp(padded + b"\xff" * 4), None), "mini", "the image is %d bytes" % (limit + 4))

    def test_app_32k_link(self):
        # The flash vectors of an app-32k link point 0x6000 further
        data = bytearray(self.mini.data)
        for offset in range(4, 0x130, 4):
            vector = struct.unpack_from("<I", data, offset)[0]
            if image.FLASH_BASE <= vector < image.FLASH_BASE + 0x10000:
                struct.pack_into("<I", data, offset, vector + 0x6000)
        self.assert_refused(image.Image(restamp(data), None), "mini", "an app-32k image?")

    def test_image_of_another_stm32f1_board(self):
        # The STM32F1 boards have the same start address and size limit
        self.assert_refused(self.mini, "stlinkv21", "the image is not for stlinkv21")
        # The C string and the copy in the identity reply
        self.assertEqual(self.mini.data.count(b"mini"), 2)
        data = restamp(self.mini.data.replace(b"mini", b"xxxx"))
        self.assert_refused(image.Image(data, 0x08002000), "mini", "does not have the board name 'mini'")

    def test_board_name_in_a_longer_text(self):
        self.assert_refused(self.clone, "stlinkv21", "does not have the board name 'stlinkv21'")
        # "mini" is a part of "stlinkv2miniclone"
        self.assert_refused(self.clone, "mini", "does not have the board name 'mini'")
        for text in (b"xmini\0", b"\0minix"):
            data = restamp(self.clone.data + text + bytes(-len(text) % 4))
            self.assert_refused(image.Image(data, None), "mini", "does not have the board name 'mini'")

    def test_unknown_board(self):
        with self.assertRaisesRegex(image.ImageError, "does not know the board 'weacth523'"):
            image.check(self.mini, "weacth523")


class LimitsTest(unittest.TestCase):
    def test_limits_of_cmake(self):
        # The app-8k area of the bootloader: flash - 8 KB bootloader
        self.assertEqual(image.TARGETS["openmuppv1"].max_size, 248 * 1024)
        self.assertEqual(image.TARGETS["stlinkv21"].max_size, 56 * 1024)


class CrcTest(unittest.TestCase):
    def test_vectors_of_the_bootloader(self):
        # openmupp-bootloader/tests/vectors/crc32-stm32.txt
        for crc, data in (("ffffffff", ""), ("df8a8a2b", "78563412"), ("c704dd7b", "00000000"),
                          ("7d24a31b", "78563412f0debc9a"), ("fefc54f9", "3132333435363738")):
            self.assertEqual(image.crc32_stm32(bytes.fromhex(data)), int(crc, 16), data)


class ReadHexTest(unittest.TestCase):
    def test_gap_is_erased_flash(self):
        text = to_hex(b"\x01\x02\x03\x04", 0x08002000).replace(":00000001FF\n", "") + to_hex(b"\x05", 0x08002008)
        self.assertEqual(image.read_hex(text), image.Image(b"\x01\x02\x03\x04\xff\xff\xff\xff\x05", 0x08002000))

    def test_bad_checksum(self):
        text = to_hex(b"\x01\x02\x03\x04", 0x08002000).replace("01020304", "01020305")
        with self.assertRaisesRegex(image.ImageError, "line 2: bad checksum"):
            image.read_hex(text)

    def test_cut_off_file(self):
        with self.assertRaisesRegex(image.ImageError, "no end-of-file record"):
            image.read_hex(to_hex(b"\x01\x02\x03\x04", 0x08002000).replace(":00000001FF\n", ""))

    def test_overlap(self):
        text = to_hex(b"\x01\x02\x03\x04", 0x08002000).replace(":00000001FF\n", "") + to_hex(b"\x05", 0x08002002)
        with self.assertRaisesRegex(image.ImageError, "overlaps"):
            image.read_hex(text)

    def test_not_hex(self):
        with self.assertRaisesRegex(image.ImageError, "line 1: not an Intel HEX record"):
            image.read_hex("hello\n")

    def test_other_extension(self):
        with self.assertRaisesRegex(image.ImageError, "use a .bin or a .hex file"):
            image.load("firmware.elf")


if __name__ == "__main__":
    unittest.main()
