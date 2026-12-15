# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of openmupp.update.dfu with a fake DFU bootloader. The fake follows
src/protocol/DfuProtocol.cpp of openmupp-bootloader."""

import gzip
import unittest

from openmupp import image
from openmupp.update import dfu
from test_image import DATA
from test_mupp import FakeUsbError, fake_usb, stall

START = 0x08002000
AREA = 248 * 1024


class FakeDfuBootloader:
    """The OpenMUPP v1 DFU bootloader on EP0."""

    idVendor = 0x1209
    idProduct = 0x0001

    def __init__(self, state=dfu.STATE_IDLE, status=0, configured=True, poll_ms=5):
        self.state = state
        self.status = status
        self.configured = configured
        self.poll_ms = poll_ms
        self.flash = bytearray(b"\xff" * AREA)
        self.requests = []
        self.interface_calls = []
        self.claimed = []
        self.claim_error = None
        self.work = False
        self.next_block = 0
        self.block = b""
        self.manifested = False
        self.start_pending = False
        self.started = False

    # pyusb device
    def get_active_configuration(self):
        if not self.configured:
            raise FakeUsbError("Configuration not set")

    def set_configuration(self):
        self.configured = True

    def is_kernel_driver_active(self, _interface):
        return False

    def ctrl_transfer(self, request_type, request, value, index, data, _timeout):
        self.requests.append((request_type, request, value, len(data) if isinstance(data, (bytes, bytearray)) else data))
        assert self.configured and index == 0
        if self.start_pending:
            # The status stage of the GETSTATUS that reported dfuIDLE
            self.started = True
            raise FakeUsbError("No such device", -4)
        if request_type == dfu.REQUEST_OUT and request == dfu.DNLOAD:
            return self.dnload(value, bytes(data or b""))
        if request_type == dfu.REQUEST_IN and request == dfu.GETSTATUS:
            return self.get_status()
        if request_type == dfu.REQUEST_IN and request == dfu.GETSTATE:
            return bytes([self.state])
        if request_type == dfu.REQUEST_OUT and request == dfu.CLRSTATUS and self.state == dfu.STATE_ERROR:
            self.state, self.status = dfu.STATE_IDLE, 0
            return 0
        if request_type == dfu.REQUEST_OUT and request == dfu.ABORT and self.state in (2, 3, 5, 6, 9):
            self.state = dfu.STATE_IDLE
            return 0
        return self.stall(0x0F)

    def stall(self, status):
        self.state, self.status, self.work = dfu.STATE_ERROR, status, False
        raise stall()

    def dnload(self, block, data):
        if self.state == dfu.STATE_IDLE:
            if not data or block != 0:
                self.stall(0x0F)
            self.next_block = 0
            self.block = b""
            self.manifested = False
        elif self.state != dfu.STATE_DNLOAD_IDLE:
            self.stall(0x0F)
        if not data:
            self.state = 6  # dfuMANIFEST-SYNC
            return 0
        offset = block * dfu.TRANSFER_SIZE
        if block != self.next_block or len(data) > dfu.TRANSFER_SIZE or len(self.block) % dfu.TRANSFER_SIZE:
            self.stall(0x0F)
        if offset + len(data) > AREA:
            self.stall(0x08)
        self.block = data
        self.state = 3  # dfuDNLOAD-SYNC
        return len(data)

    def run_work(self):
        self.work = False
        if self.state == dfu.STATE_DNBUSY:
            offset = self.next_block * dfu.TRANSFER_SIZE
            self.flash[offset:offset + len(self.block)] = self.block
            self.next_block += 1
            self.state = dfu.STATE_DNLOAD_IDLE
        elif self.state == dfu.STATE_MANIFEST:
            # ApplicationImage::isValid of the bootloader
            if image.header_errors(bytes(self.flash), START, AREA, "riscv"):
                self.state, self.status = dfu.STATE_ERROR, dfu.STATUS_VERIFY
            else:
                self.state = dfu.STATE_IDLE
                self.manifested = True

    def get_status(self):
        if self.work:
            self.run_work()  # the main loop ran between two requests
        poll = 0
        if self.state in (3, dfu.STATE_DNBUSY):
            self.state, poll, self.work = dfu.STATE_DNBUSY, self.poll_ms, True
        elif self.state in (6, dfu.STATE_MANIFEST):
            self.state, poll, self.work = dfu.STATE_MANIFEST, self.poll_ms, True
        elif self.state == dfu.STATE_IDLE and self.manifested:
            self.start_pending = True
        return bytes([self.status]) + poll.to_bytes(3, "little") + bytes([self.state, 0])


def real_image():
    return gzip.decompress((DATA / "openmuppv1-cmsis-dap-app-8k.bin.gz").read_bytes())


def stamped(size):
    """A small valid RISC-V image: word 0 jumps behind the header."""
    data = bytearray(b"\x00" * size)
    data[0:4] = (0x0000006F | (0x40 >> 1) << 21).to_bytes(4, "little")  # j +0x40
    data[image.LENGTH_OFFSET:image.LENGTH_OFFSET + 4] = size.to_bytes(4, "little")
    data[image.MAGIC_OFFSET:image.MAGIC_OFFSET + 4] = image.MAGIC.to_bytes(4, "little")
    data[image.CRC_OFFSET:image.CRC_OFFSET + 4] = image.image_crc(data).to_bytes(4, "little")
    return bytes(data)


class DownloadTest(unittest.TestCase):
    def download(self, device, data, **kwargs):
        self.sleeps = []
        dfu.download(fake_usb([device]), device, data, sleep=self.sleeps.append, **kwargs)

    def test_real_image(self):
        device = FakeDfuBootloader()
        data = real_image()
        progress = []
        self.download(device, data, progress=lambda done, total: progress.append((done, total)))
        self.assertEqual(bytes(device.flash[:len(data)]), data)
        self.assertTrue(device.start_pending)
        self.assertEqual(progress[-1], (len(data), len(data)))
        self.assertEqual(len(progress), -(-len(data) // dfu.TRANSFER_SIZE))
        self.assertEqual(device.interface_calls, ["claim", "release"])
        # The DFU download claims interface 0, not the interface of OUT_ENDPOINT
        self.assertEqual(device.claimed, [0])
        # bwPollTimeout of the device, in seconds
        self.assertEqual(set(self.sleeps), {0.005})

    def test_blocks_and_the_end(self):
        device = FakeDfuBootloader()
        self.download(device, stamped(2 * dfu.TRANSFER_SIZE))
        dnloads = [(value, length) for kind, request, value, length in device.requests if request == dfu.DNLOAD]
        self.assertEqual(dnloads, [(0, 1024), (1, 1024), (2, None)])

    def test_short_last_block(self):
        device = FakeDfuBootloader()
        data = stamped(dfu.TRANSFER_SIZE + 64)
        self.download(device, data)
        self.assertEqual(bytes(device.flash[:len(data)]), data)

    def test_errverify(self):
        device = FakeDfuBootloader()
        data = bytearray(real_image())
        data[0x1000] ^= 1
        with self.assertRaises(dfu.DfuError) as raised:
            self.download(device, data)
        self.assertEqual(raised.exception.status, dfu.STATUS_VERIFY)
        self.assertEqual(raised.exception.state, dfu.STATE_ERROR)
        self.assertIn("the bootloader refused the image", str(raised.exception))
        self.assertIn("errVERIFY", str(raised.exception))
        self.assertFalse(device.start_pending)

    def test_image_larger_than_the_area(self):
        device = FakeDfuBootloader()
        with self.assertRaisesRegex(dfu.DfuError, "block 248 .*errADDRESS"):
            self.download(device, b"\x00" * (AREA + 4))

    def test_clears_an_old_error(self):
        # For example the errVERIFY of the last download
        device = FakeDfuBootloader(state=dfu.STATE_ERROR, status=dfu.STATUS_VERIFY)
        self.download(device, stamped(256))
        self.assertIn((dfu.REQUEST_OUT, dfu.CLRSTATUS, 0, None), device.requests)
        self.assertTrue(device.start_pending)

    def test_aborts_an_old_download(self):
        device = FakeDfuBootloader(state=dfu.STATE_DNLOAD_IDLE)
        self.download(device, stamped(256))
        self.assertIn((dfu.REQUEST_OUT, dfu.ABORT, 0, None), device.requests)

    def test_no_getstatus_before_the_download(self):
        # GETSTATUS in dfuIDLE after a valid manifestation starts the application
        device = FakeDfuBootloader()
        self.download(device, stamped(256))
        self.assertEqual(device.requests[0][1], dfu.GETSTATE)

    def test_sets_the_configuration(self):
        device = FakeDfuBootloader(configured=False)
        self.download(device, stamped(256))
        self.assertTrue(device.start_pending)

    def test_busy_device(self):
        device = FakeDfuBootloader()
        device.run_work = lambda: None
        with self.assertRaisesRegex(dfu.DfuError, "still busy after 1000 status requests"):
            self.download(device, stamped(256))

    def test_usb_error_is_raised(self):
        device = FakeDfuBootloader()
        device.ctrl_transfer = lambda *args: (_ for _ in ()).throw(FakeUsbError("No such device", -4))
        with self.assertRaises(FakeUsbError):
            self.download(device, stamped(256))

    def test_empty_image(self):
        with self.assertRaisesRegex(dfu.DfuError, "empty"):
            self.download(FakeDfuBootloader(), b"")

    def test_status_text(self):
        self.assertEqual(dfu.status_text(0x08), "the image is larger than the application area (errADDRESS)")
        self.assertEqual(dfu.status_text(0x42), "unknown status (status 0x42)")


if __name__ == "__main__":
    unittest.main()
