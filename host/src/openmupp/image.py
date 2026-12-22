# SPDX-License-Identifier: GPL-3.0-or-later
"""Firmware images for the updater: load a .bin or .hex file, and check it.

check() accepts only an image that the bootloader of the board starts: an
app-8k image with the application image header of openmupp-bootloader, in
the size limit of the board. The header is at offset 0x1C of the image:

    0x1C  magic 0x314C5356 ("VSL1")
    0x20  image length in bytes, a multiple of 4, from the application start
    0x24  CRC32 of the image (STM32F1 CRC unit, header words count as zero)
    0x28  reserved, 0

The rules are the rules of "mupp-stamp-image.py --check" in
dependencies/openmupp-bootloader/tools. The terms (image type, start
address, size) are the terms of the release manifest.json
(docs/development.md, "Release").
"""

import os
import re
import struct
from typing import NamedTuple, Optional

FLASH_BASE = 0x08000000
# The start of the app-32k image (CMakeLists.txt, MUPP_APP_OFFSET_app-32k)
APP_32K_START = FLASH_BASE + 0x8000
APP_8K = "app-8k"

MAGIC = 0x314C5356
MAGIC_OFFSET = 0x1C
LENGTH_OFFSET = 0x20
CRC_OFFSET = 0x24
RESERVED_OFFSET = 0x28
HEADER_END = RESERVED_OFFSET + 4
MIN_LENGTH = 64
# The Cortex-M3 initial SP must point into the 20 KB RAM of the STM32F103x8.
RAM_START = 0x20000000
RAM_SIZE = 20 * 1024
CRC_POLY = 0x04C11DB7
# A .hex file with data further apart is not one application image, for
# example an image with option bytes.
MAX_HEX_SPAN = 16 * 1024 * 1024


class ImageError(Exception):
    pass


class Target(NamedTuple):
    """Where the bootloader of a board writes an image of one image type."""

    board: str
    image_type: str
    start_address: int
    max_size: int
    arch: str  # "cortex-m3" or "riscv": the check of word 0 of the image


def _app_8k_limit(flash):
    # The flash behind the 8 KB bootloader, as the bootloader checks it. The
    # build keeps an image with a settings page out of that page itself.
    return flash - 8 * 1024


# The boards with openmupp-bootloader (cmake/Boards.cmake). The CH32V307
# image links into the first 256 KB of the flash.
_STM32F1_LIMIT = _app_8k_limit(64 * 1024)
TARGETS = {
    target.board: target
    for target in (
        Target("mini", APP_8K, FLASH_BASE + 0x2000, _STM32F1_LIMIT, "cortex-m3"),
        Target("otheruse", APP_8K, FLASH_BASE + 0x2000, _STM32F1_LIMIT, "cortex-m3"),
        Target("stlinkv21", APP_8K, FLASH_BASE + 0x2000, _STM32F1_LIMIT, "cortex-m3"),
        Target("stlinkv2miniclone", APP_8K, FLASH_BASE + 0x2000, _STM32F1_LIMIT, "cortex-m3"),
        Target("openmuppv1", APP_8K, FLASH_BASE + 0x2000, _app_8k_limit(256 * 1024), "riscv"),
    )
}


class Image(NamedTuple):
    """The bytes of an image file, from its first address."""

    data: bytes
    # The first address of a .hex file in the 0x08000000 flash window, None for a .bin file
    start_address: Optional[int]


class Header(NamedTuple):
    length: int
    crc: int


def target(board, image_type=APP_8K):
    """The Target of a board and an image type, or ImageError."""
    if image_type != APP_8K:
        raise ImageError("the updater writes only %s images, not %s images. Write a standalone image with a debug probe" % (APP_8K, image_type))
    if board not in TARGETS:
        raise ImageError("the updater does not know the board %r. Boards: %s" % (board, ", ".join(TARGETS)))
    return TARGETS[board]


def load(path):
    """Read a .bin or a .hex file. OSError when the file cannot be read."""
    extension = os.path.splitext(str(path))[1].lower()
    if extension == ".bin":
        with open(path, "rb") as file:
            return Image(file.read(), None)
    if extension == ".hex":
        with open(path, encoding="ascii", errors="replace") as file:
            return read_hex(file.read(), str(path))
    raise ImageError("%s: use a .bin or a .hex file" % path)


def flash_address(address):
    """The address in the flash window at 0x08000000.

    The CH32 images link at the flash alias 0x00002000, the bootloader and
    the manifest use 0x08002000 (tools/make_release_manifest.py).
    """
    return address if address >= FLASH_BASE else FLASH_BASE + address


def read_hex(text, name="<hex>"):
    """The Image of the Intel HEX text. Gaps are 0xFF, as erased flash."""
    upper = 0
    chunks = {}
    for number, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line:
            continue
        where = "%s line %d" % (name, number)
        try:
            if not line.startswith(":"):
                raise ValueError
            record = bytes.fromhex(line[1:])
        except ValueError:
            raise ImageError("%s: not an Intel HEX record" % where) from None
        if len(record) < 5 or len(record) != record[0] + 5:
            raise ImageError("%s: the record length is wrong" % where)
        if sum(record) & 0xFF:
            raise ImageError("%s: bad checksum" % where)
        record_type, payload = record[3], record[4:-1]
        if record_type == 0x00:
            address = upper + int.from_bytes(record[1:3], "big")
            if address in chunks:
                raise ImageError("%s: the address 0x%08X has data two times" % (where, address))
            chunks[address] = payload
        elif record_type == 0x01:
            break
        elif record_type == 0x02:
            upper = int.from_bytes(payload, "big") << 4
        elif record_type == 0x04:
            upper = int.from_bytes(payload, "big") << 16
        elif record_type not in (0x03, 0x05):  # start address records: not used
            raise ImageError("%s: unknown record type 0x%02X" % (where, record_type))
    else:
        # A file without the end record can be cut off, for example by a failed download.
        raise ImageError("%s: no end-of-file record" % name)
    chunks = {address: payload for address, payload in chunks.items() if payload}
    if not chunks:
        raise ImageError("%s: no data" % name)
    start = min(chunks)
    end = max(address + len(payload) for address, payload in chunks.items())
    if end - start > MAX_HEX_SPAN:
        raise ImageError("%s: the data is from 0x%08X to 0x%08X, too far apart for one image" % (name, start, end))
    data = bytearray(b"\xff" * (end - start))
    filled = bytearray(end - start)
    for address, payload in sorted(chunks.items()):
        offset = address - start
        if any(filled[offset:offset + len(payload)]):
            raise ImageError("%s: the data at 0x%08X overlaps other data" % (name, address))
        data[offset:offset + len(payload)] = payload
        filled[offset:offset + len(payload)] = b"\x01" * len(payload)
    return Image(bytes(data), flash_address(start))


def _make_crc_table():
    table = []
    for i in range(256):
        crc = i << 24
        for _ in range(8):
            crc = ((crc << 1) ^ CRC_POLY) if crc & 0x80000000 else (crc << 1)
        table.append(crc & 0xFFFFFFFF)
    return table


_CRC_TABLE = _make_crc_table()


def crc32_stm32(data, crc=0xFFFFFFFF):
    """CRC of the STM32F1 CRC unit (CRC-32/MPEG-2 on 32-bit little-endian words)."""
    if len(data) % 4:
        raise ValueError("the length must be a multiple of 4")
    for (word,) in struct.iter_unpack("<I", data):
        for shift in (24, 16, 8, 0):
            crc = ((crc << 8) & 0xFFFFFFFF) ^ _CRC_TABLE[((crc >> 24) ^ (word >> shift)) & 0xFF]
    return crc


def image_crc(image):
    """CRC of an image with the magic, length and CRC words as zero."""
    data = bytearray(image)
    data[MAGIC_OFFSET:CRC_OFFSET + 4] = bytes(CRC_OFFSET + 4 - MAGIC_OFFSET)
    return crc32_stm32(bytes(data))


def _word(data, offset):
    return struct.unpack_from("<I", data, offset)[0]


def _riscv_jump_offset(instruction):
    """The forward offset of a RISC-V "j" (JAL x0), else None."""
    if instruction & 0xFFF != 0x06F:
        return None
    offset = (((instruction >> 31) & 0x1) << 20 | ((instruction >> 12) & 0xFF) << 12
              | ((instruction >> 20) & 0x1) << 11 | ((instruction >> 21) & 0x3FF) << 1)
    return None if offset & (1 << 20) else offset


def header_errors(data, base, max_length, arch):
    """The rules of the header that the data breaks, as mupp-stamp-image.py --check. Empty means valid."""
    if len(data) < MIN_LENGTH:
        return ["the image is shorter than %d bytes" % MIN_LENGTH]
    magic = _word(data, MAGIC_OFFSET)
    if magic != MAGIC:
        return ["no application image header: the magic is 0x%08X, not 0x%08X (a standalone image?)" % (magic, MAGIC)]
    length = _word(data, LENGTH_OFFSET)
    limit = min(len(data), max_length)
    if length % 4:
        return ["the length %d in the header is not a multiple of 4" % length]
    if not MIN_LENGTH <= length <= limit:
        return ["the length %d in the header is not between %d and %d bytes" % (length, MIN_LENGTH, limit)]
    errors = []
    crc = _word(data, CRC_OFFSET)
    expected = image_crc(data[:length])
    if crc != expected:
        errors.append("the CRC is 0x%08X, expected 0x%08X" % (crc, expected))
    if arch == "riscv":
        jump = _riscv_jump_offset(_word(data, 0))
        if jump is None or not HEADER_END <= jump < length:
            errors.append("word 0 (0x%08X) is not a jump into the image behind the header" % _word(data, 0))
        return errors
    sp = _word(data, 0)
    if not RAM_START <= sp <= RAM_START + RAM_SIZE:
        errors.append("the initial SP 0x%08X is not in RAM" % sp)
    reset = _word(data, 4)
    if not reset & 1 or not base <= (reset & ~1) < base + length:
        errors.append("the reset vector 0x%08X is not odd or not inside the image" % reset)
    elif base < APP_32K_START <= reset & ~1:
        # The start-up code follows the vector table (.after_vectors), so the
        # reset handler of an app-8k image is in its first few KB.
        errors.append("the reset vector 0x%08X points into the app-32k area (an app-32k image?)" % reset)
    return errors


def check(image, board, image_type=APP_8K):
    """Check that the bootloader of the board accepts the image. Returns its Header, or ImageError."""
    where = target(board, image_type)
    if image.start_address is not None and image.start_address != where.start_address:
        hint = " (a standalone image?)" if image.start_address == FLASH_BASE else ""
        raise ImageError("the image starts at 0x%08X, the %s image of %s starts at 0x%08X%s" % (
            image.start_address, where.image_type, where.board, where.start_address, hint))
    if len(image.data) > where.max_size:
        raise ImageError("the image is %d bytes, the limit of the %s image of %s is %d bytes" % (
            len(image.data), where.image_type, where.board, where.max_size))
    errors = header_errors(image.data, where.start_address, where.max_size, where.arch)
    if errors:
        raise ImageError("not a valid %s image for %s: %s" % (where.image_type, where.board, "; ".join(errors)))
    # The header has no board field, and the STM32F1 boards have the same
    # target. The firmware has board::current.name as a C string after any
    # data byte, and in the identity reply between two length bytes (1 to 29).
    # Thus the name must stand between bytes that are not printable. Limit: a
    # build with neither copy needs a board field in the reserved header word.
    name = rb"[^ -~]" + re.escape(where.board.encode()) + rb"[^ -~]"
    if not re.search(name, image.data[:_word(image.data, LENGTH_OFFSET)]):
        raise ImageError("the image is not for %s: it does not have the board name %r" % (where.board, where.board))
    return Header(_word(image.data, LENGTH_OFFSET), _word(image.data, CRC_OFFSET))
