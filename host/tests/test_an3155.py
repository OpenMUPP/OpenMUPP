# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of openmupp.update.an3155 with a fake serial port. The fake follows
src/protocol/An3155Protocol.cpp of openmupp-bootloader."""

import gzip
import types
import unittest

from openmupp import image
from openmupp.update import an3155
from test_image import DATA

FLASH_SIZE = 64 * 1024
BOOTLOADER_SIZE = 8 * 1024
SUPPORTED = [0x00, 0x01, 0x02, 0x11, 0x21, 0x31, 0x44, 0x63, 0x73, 0x82, 0x92]


class FakeBootloaderPort:
    """The USB serial port of openmupp-bootloader on a 64 KB STM32F103."""

    def __init__(self, commands=SUPPORTED, protected_pages=(), corrupt_reads=False, silent=False):
        self.commands = list(commands)
        self.protected_pages = set(protected_pages)
        self.corrupt_reads = corrupt_reads
        self.silent = silent
        # The bootloader area and the settings page have content that must stay
        self.flash = bytearray(b"\xaa" * BOOTLOADER_SIZE + b"\x00" * (FLASH_SIZE - BOOTLOADER_SIZE - 1024) + b"\x55" * 1024)
        self.erased_pages = []
        self.started = False
        self.timeout = None
        self.timeouts = []
        self.output = bytearray()
        self.protocol = self.run()
        next(self.protocol)

    # pyserial
    def write(self, data):
        for byte in data:
            self.protocol.send(byte)
        return len(data)

    def read(self, size):
        self.timeouts.append(self.timeout)
        reply = bytes(self.output[:size])
        del self.output[:size]
        return reply

    def reset_input_buffer(self):
        self.output.clear()

    # The protocol: each yield takes one byte from the host
    def put(self, *data):
        if not self.silent:
            self.output.extend(data)

    def take(self, count):
        data = []
        for _ in range(count):
            data.append((yield))
        return bytes(data)

    def run(self):
        while True:
            code = yield
            if code == an3155.SYNC:
                self.put(an3155.ACK)
                continue
            if (yield) != code ^ 0xFF or code not in self.commands:
                self.put(an3155.NACK)
                continue
            self.put(an3155.ACK)
            if code == an3155.GET:
                self.put(len(self.commands), 0x31, *self.commands, an3155.ACK)
            elif code in (an3155.WRITE_MEMORY, an3155.READ_MEMORY, an3155.GO):
                field = yield from self.take(5)
                if an3155._checksum(field[:4]) != field[4]:
                    self.put(an3155.NACK)
                    continue
                address = int.from_bytes(field[:4], "big")
                yield from getattr(self, "command_%02x" % code)(address)
            elif code == an3155.EXTENDED_ERASE:
                count = yield from self.take(2)
                pages = yield from self.take(2 * (int.from_bytes(count, "big") + 1))
                checksum = yield
                self.erase(count + pages, [int.from_bytes(pages[i:i + 2], "big") for i in range(0, len(pages), 2)], checksum)
            elif code == an3155.ERASE:
                count = yield
                pages = yield from self.take(count + 1)
                checksum = yield
                self.erase(bytes([count]) + pages, list(pages), checksum)

    def erase(self, payload, pages, checksum):
        # All pages are checked before the first erase
        if checksum != an3155._checksum(payload) or any(
                page < BOOTLOADER_SIZE // 1024 or page >= FLASH_SIZE // 1024 or page in self.protected_pages for page in pages):
            self.put(an3155.NACK)
            return
        for page in pages:
            self.flash[page * 1024:(page + 1) * 1024] = b"\xff" * 1024
        self.erased_pages.extend(pages)
        self.put(an3155.ACK)

    def offset(self, address, size):
        offset = address - an3155.FLASH_BASE
        return offset if BOOTLOADER_SIZE <= offset and offset + size <= FLASH_SIZE else None

    def command_31(self, address):  # Write Memory
        if address % 4 or self.offset(address, 1) is None:
            self.put(an3155.NACK)
            return
        self.put(an3155.ACK)
        length = (yield) + 1
        data = yield from self.take(length)
        checksum = yield
        offset = self.offset(address, length)
        if checksum != an3155._checksum(bytes([length - 1]) + data) or offset is None or offset // 1024 in self.protected_pages:
            self.put(an3155.NACK)
            return
        # The flash can only clear bits
        self.flash[offset:offset + length] = bytes(a & b for a, b in zip(self.flash[offset:offset + length], data))
        self.put(an3155.ACK)

    def command_11(self, address):  # Read Memory
        self.put(an3155.ACK)
        length, complement = yield from self.take(2)
        if complement != length ^ 0xFF:
            self.put(an3155.NACK)
            return
        offset = address - an3155.FLASH_BASE
        data = bytearray(self.flash[offset:offset + length + 1])
        if self.corrupt_reads:
            data[0] ^= 1
        self.put(an3155.ACK, *data)

    def command_21(self, address):  # Go
        application = bytes(self.flash[BOOTLOADER_SIZE:])
        if address != an3155.APP_START or image.header_errors(application, address, len(application), "cortex-m3"):
            self.put(an3155.NACK)
            return
        self.put(an3155.ACK)
        self.started = True
        yield


def mini_image():
    text = gzip.decompress((DATA / "mini-cmsis-dap-app-8k.hex.gz").read_bytes()).decode()
    return image.read_hex(text).data


class DownloadTest(unittest.TestCase):
    def download(self, port, data, **kwargs):
        self.sleeps = []
        an3155.download(port, data, sleep=self.sleeps.append, **kwargs)

    def test_real_image(self):
        port = FakeBootloaderPort()
        data = mini_image()
        progress = []
        self.download(port, data, progress=lambda done, total: progress.append((done, total)))
        self.assertEqual(bytes(port.flash[BOOTLOADER_SIZE:BOOTLOADER_SIZE + len(data)]), data)
        self.assertTrue(port.started)
        self.assertEqual(progress[-1], (2 * len(data), 2 * len(data)))
        self.assertEqual(len(progress), 2 * -(-len(data) // 256))
        # Only the pages under the image: not the bootloader, not the settings page
        self.assertEqual(port.erased_pages, list(range(8, 8 + -(-len(data) // 1024))))
        self.assertEqual(bytes(port.flash[:BOOTLOADER_SIZE]), b"\xaa" * BOOTLOADER_SIZE)
        self.assertEqual(bytes(port.flash[-1024:]), b"\x55" * 1024)
        self.assertIn(an3155.ERASE_TIMEOUT_S, port.timeouts)

    def test_legacy_erase(self):
        port = FakeBootloaderPort(commands=[0x00, 0x11, 0x21, 0x31, 0x43])
        data = mini_image()
        self.download(port, data)
        self.assertTrue(port.started)

    def test_padding_to_words(self):
        port = FakeBootloaderPort()
        with self.assertRaisesRegex(an3155.An3155Error, "Go: the bootloader refused it .*header or the CRC"):
            self.download(port, b"\x01\x02\x03\x04\x05")
        self.assertEqual(bytes(port.flash[BOOTLOADER_SIZE:BOOTLOADER_SIZE + 8]), b"\x01\x02\x03\x04\x05\xff\xff\xff")

    def test_bad_crc_is_refused_by_go(self):
        port = FakeBootloaderPort()
        data = bytearray(mini_image())
        data[0x1000] ^= 1
        with self.assertRaisesRegex(an3155.An3155Error, "Go: the bootloader refused it"):
            self.download(port, data)
        self.assertFalse(port.started)

    def test_write_protected_page(self):
        port = FakeBootloaderPort(protected_pages={20})
        with self.assertRaisesRegex(an3155.An3155Error, "erase of pages 8-52: .*write-protected"):
            self.download(port, mini_image())
        self.assertEqual(port.erased_pages, [])

    def test_read_back_differs(self):
        port = FakeBootloaderPort(corrupt_reads=True)
        with self.assertRaisesRegex(an3155.An3155Error, "read-back at 0x08002000"):
            self.download(port, mini_image())
        self.assertFalse(port.started)

    def test_no_reply(self):
        port = FakeBootloaderPort(silent=True)
        with self.assertRaisesRegex(an3155.An3155Error, "no ACK to the synchronisation byte"):
            self.download(port, mini_image())
        # It waits for the bootloader to drop a half command between the tries
        self.assertEqual(self.sleeps, [an3155.COMMAND_TIMEOUT_S] * an3155.SYNC_TRIES)

    def test_missing_commands(self):
        port = FakeBootloaderPort(commands=[0x00, 0x11, 0x31, 0x44])
        with self.assertRaisesRegex(an3155.An3155Error, "does not have the commands"):
            self.download(port, mini_image())

    def test_empty_image(self):
        with self.assertRaisesRegex(an3155.An3155Error, "empty"):
            self.download(FakeBootloaderPort(), b"")


def port_info(device, vid=0x0483, pid=0x5740, serial_number="SN1", product="Bootloader"):
    return types.SimpleNamespace(device=device, vid=vid, pid=pid, serial_number=serial_number, product=product)


class FindPortTest(unittest.TestCase):
    def test_by_serial_number(self):
        ports = [port_info("/dev/ttyACM0", serial_number="A"), port_info("/dev/ttyACM1", serial_number="B")]
        self.assertEqual(an3155.find_port("B", lambda: ports), "/dev/ttyACM1")

    def test_other_product_on_the_st_id(self):
        ports = [port_info("COM3", product="STM32 Virtual ComPort"), port_info("COM4", product=None)]
        self.assertEqual(an3155.find_port(None, lambda: ports), "COM4")

    def test_two_ports_need_the_serial_number(self):
        ports = [port_info("/dev/ttyACM0", serial_number="A"), port_info("/dev/ttyACM1", serial_number="B")]
        with self.assertRaisesRegex(an3155.An3155Error, "give the serial number"):
            an3155.find_port(None, lambda: ports)

    def test_no_port(self):
        with self.assertRaisesRegex(an3155.An3155Error, "no openmupp-bootloader serial port \\(0483:5740, serial number X\\)"):
            an3155.find_port("X", lambda: [port_info("/dev/ttyUSB0", vid=0x1A86, pid=0x7523)])


if __name__ == "__main__":
    unittest.main()
