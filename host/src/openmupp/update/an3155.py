# SPDX-License-Identifier: GPL-3.0-or-later
"""ST AN3155 writer for openmupp-bootloader on the STM32F1 boards (USB CDC port 0483:5740).

The bootloader (dependencies/openmupp-bootloader, src/protocol/An3155Protocol.h)
speaks AN3155 version 3.1 over the USB serial port. It accepts Write Memory,
the erase and Go only for the application area from 0x08002000, and Go only
for a valid image (header and CRC). It discards a command with a gap of more
than 1 s between two bytes, so each command goes out in one write.

download() erases only the 1 KB pages under the image, never the bootloader
area or the settings page at the end of the flash. It writes 256-byte blocks,
reads each block back, and then sends Go.
"""

import time

ACK = 0x79
NACK = 0x1F
SYNC = 0x7F
GET = 0x00
READ_MEMORY = 0x11
GO = 0x21
WRITE_MEMORY = 0x31
ERASE = 0x43
EXTENDED_ERASE = 0x44

USB_ID = (0x0483, 0x5740)
PRODUCT = "Bootloader"
FLASH_BASE = 0x08000000
APP_START = 0x08002000
PAGE_SIZE = 1024
BLOCK_SIZE = 256
# Read timeout of one reply. The erase replies after the last page: about
# 20-40 ms for each page of the STM32F103.
TIMEOUT_S = 2.0
ERASE_TIMEOUT_S = 10.0
# The bootloader discards a half command after 1 s without a byte.
COMMAND_TIMEOUT_S = 1.1
SYNC_TRIES = 3


class An3155Error(Exception):
    pass


def find_port(serial_number=None, comports=None):
    """The serial port device of the bootloader, with this USB serial number if given.

    comports is serial.tools.list_ports.comports, or a fake for the tests.
    """
    if comports is None:
        from serial.tools import list_ports
        comports = list_ports.comports
    # Other devices use 0483:5740 too (the ST virtual COM port). Not each OS
    # gives the product string, so it only excludes a port that has another one.
    ports = [port for port in comports()
             if (port.vid, port.pid) == USB_ID and port.product in (None, PRODUCT)
             and serial_number in (None, port.serial_number)]
    if not ports:
        raise An3155Error("no openmupp-bootloader serial port (%04x:%04x%s)" % (
            USB_ID + ((", serial number %s" % serial_number) if serial_number else "",)))
    if len(ports) > 1:
        raise An3155Error("more than one openmupp-bootloader serial port (%s): give the serial number" % ", ".join(p.device for p in ports))
    return ports[0].device


def _checksum(data):
    result = 0
    for byte in data:
        result ^= byte
    return result


def _with_checksum(data):
    return bytes(data) + bytes([_checksum(data)])


class _Session:
    def __init__(self, port):
        self.port = port

    def read(self, size, what, timeout_s=TIMEOUT_S):
        self.port.timeout = timeout_s
        reply = bytes(self.port.read(size))
        if len(reply) != size:
            raise An3155Error("%s: no reply from the bootloader" % what)
        return reply

    def expect_ack(self, what, refused, timeout_s=TIMEOUT_S):
        reply = self.read(1, what, timeout_s)[0]
        if reply == NACK:
            raise An3155Error("%s: the bootloader refused it (NACK): %s" % (what, refused))
        if reply != ACK:
            raise An3155Error("%s: unexpected reply 0x%02X" % (what, reply))

    def command(self, code, what):
        self.port.write(bytes([code, code ^ 0xFF]))
        self.expect_ack(what, "unknown command")

    def address(self, address, what, refused):
        self.port.write(_with_checksum(address.to_bytes(4, "big")))
        self.expect_ack(what, refused)


def _sync(session, sleep):
    for _ in range(SYNC_TRIES):
        session.port.reset_input_buffer()
        session.port.write(bytes([SYNC]))
        session.port.timeout = TIMEOUT_S
        reply = bytes(session.port.read(1))
        if reply == bytes([ACK]):
            return
        # A half command from an earlier try: the bootloader drops it after 1 s
        sleep(COMMAND_TIMEOUT_S)
    raise An3155Error("no ACK to the synchronisation byte 0x7F: is this the openmupp-bootloader port?")


def get_commands(session):
    """The bootloader version and the list of command codes (Get)."""
    session.command(GET, "Get")
    count = session.read(1, "Get")[0]
    reply = session.read(count + 1, "Get")
    session.expect_ack("Get", "")
    return reply[0], set(reply[1:])


def _erase(session, pages, extended):
    what = "erase of pages %d-%d" % (pages[0], pages[-1])
    refused = "a page is write-protected or outside the application area"
    if extended:
        session.command(EXTENDED_ERASE, what)
        payload = (len(pages) - 1).to_bytes(2, "big") + b"".join(page.to_bytes(2, "big") for page in pages)
    else:
        session.command(ERASE, what)
        payload = bytes([len(pages) - 1] + list(pages))
    session.port.write(_with_checksum(payload))
    session.expect_ack(what, refused, ERASE_TIMEOUT_S)


def _write_block(session, address, block):
    what = "write at 0x%08X" % address
    session.command(WRITE_MEMORY, what)
    session.address(address, what, "outside the application area")
    session.port.write(_with_checksum(bytes([len(block) - 1]) + block))
    session.expect_ack(what, "write-protected, or the flash write failed")


def _read_block(session, address, size):
    what = "read at 0x%08X" % address
    session.command(READ_MEMORY, what)
    session.address(address, what, "not readable")
    session.port.write(bytes([size - 1, (size - 1) ^ 0xFF]))
    session.expect_ack(what, "not readable")
    return session.read(size, what)


def download(port, data, progress=None, sleep=time.sleep):
    """Writes the image data from 0x08002000, reads it back, and starts it with Go.

    port is an open serial port (pyserial Serial, or a fake) of the
    bootloader. progress gets (bytes done, total bytes) after each block;
    the total counts the write and the read-back. Raises An3155Error. After
    an error, the probe stays in the bootloader and a new download can start.
    """
    data = bytes(data)
    if not data:
        raise An3155Error("the image is empty")
    # The flash takes whole words; the bootloader pads with 0xFF too
    data += b"\xff" * (-len(data) % 4)
    session = _Session(port)
    _sync(session, sleep)
    _version, commands = get_commands(session)
    missing = {WRITE_MEMORY, READ_MEMORY, GO} - commands
    if missing or not commands & {ERASE, EXTENDED_ERASE}:
        raise An3155Error("the bootloader does not have the commands Write Memory, Read Memory, Go and an erase")

    first = (APP_START - FLASH_BASE) // PAGE_SIZE
    pages = list(range(first, first + -(-len(data) // PAGE_SIZE)))
    _erase(session, pages, EXTENDED_ERASE in commands)

    total = 2 * len(data)
    blocks = range(0, len(data), BLOCK_SIZE)
    for offset in blocks:
        _write_block(session, APP_START + offset, data[offset:offset + BLOCK_SIZE])
        if progress is not None:
            progress(offset + len(data[offset:offset + BLOCK_SIZE]), total)
    for offset in blocks:
        block = data[offset:offset + BLOCK_SIZE]
        if _read_block(session, APP_START + offset, len(block)) != block:
            raise An3155Error("the read-back at 0x%08X is not equal to the image" % (APP_START + offset))
        if progress is not None:
            progress(len(data) + offset + len(block), total)

    session.command(GO, "Go")
    session.address(APP_START, "Go", "the image header or the CRC is not valid")
