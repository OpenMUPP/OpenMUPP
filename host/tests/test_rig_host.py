# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of openmupp.rig.host with fake serial ports and a fake wchisp. The fakes follow docs/rig-protocol.md."""

import types
import unittest

from openmupp.rig import host
from openmupp.rig.protocol import Decoder, Endpoint, Frame, Status, encode, make_reply

RIG_PRODUCT = "OpenMUPP test rig"
DUT_PRODUCT = "OpenMUPP DUT test image"


class FakePort:
    """A serial port. script(frame) gives the frames that the device sends after a frame from the host program."""

    def __init__(self, role=None, script=None, queued=()):
        self.role = role
        self.script = script
        # The frames of the rig that follow its reply to the discovery Ping
        self.queued = b"".join(encode(f) for f in queued)
        self.rx = bytearray()
        self.received = []
        self.raw = []
        self.decoder = Decoder()
        self.closed = False
        self.reads = 0

    @property
    def in_waiting(self):
        return len(self.rx)

    def read(self, size):
        self.reads += 1
        if self.reads > 1000:
            raise AssertionError("the relay does not end")
        data, self.rx = bytes(self.rx[:size]), self.rx[size:]
        return data

    def write(self, data):
        self.raw.append(bytes(data))
        for frame in self.decoder.feed(data):
            self.received.append(frame)
            if frame.code == 0 and self.role is not None:
                reply = make_reply(frame, self.role, Status.OK, bytes([1, self.role]))
                self.rx += encode(reply) + self.queued
                self.queued = b""
            elif self.script:
                for out in self.script(frame):
                    self.rx += encode(out)

    def close(self):
        self.closed = True


def info(device, product):
    # The rig has the USB ID 1209:0003, the DUT test image 1209:0001
    return types.SimpleNamespace(device=device, vid=0x1209, pid=0x0003 if product == RIG_PRODUCT else 0x0001, product=product)


def frame(to, source, sequence, code, data=b""):
    return Frame(to, source, sequence, code, bytes(data))


class Bench:
    def __init__(self, ports, answers=("y",)):
        self.ports = ports  # device -> (product, FakePort)
        self.answers = list(answers)
        self.lines = []
        self.questions = []
        self.flashed = []
        self.opened = []

    def comports(self):
        return [info(device, product) for device, (product, _) in self.ports.items()]

    def open_port(self, device):
        self.opened.append(device)
        return self.ports[device][1]

    def ask(self, text):
        self.questions.append(text)
        return self.answers.pop(0)

    def run(self, **kwargs):
        return host.run(self.comports, self.open_port, flash=self.flashed.append, ask=self.ask, out=self.lines.append,
                        sleep=lambda s: None, ping_timeout_s=0.001, dut_wait_s=0.01, **kwargs)


def standard(rig_queue=(), dut_script=None):
    rig = FakePort(Endpoint.RIG, queued=rig_queue)
    dut = FakePort(Endpoint.DUT, script=dut_script)
    return Bench({"/dev/ttyACM0": (DUT_PRODUCT, dut), "/dev/ttyACM1": (RIG_PRODUCT, rig)}), rig, dut


class RigHostTest(unittest.TestCase):
    def test_finds_the_ports_by_their_role_not_their_order(self):
        bench, rig, dut = standard([frame(Endpoint.HOST, Endpoint.RIG, 1, 3, [1])])
        self.assertTrue(bench.run())
        self.assertIn("Rig: /dev/ttyACM1", bench.lines)
        self.assertIn("DUT: /dev/ttyACM0", bench.lines)
        self.assertTrue(rig.closed and dut.closed)

    def test_same_usb_id_other_product_gets_no_ping(self):
        bench, rig, dut = standard([frame(Endpoint.HOST, Endpoint.RIG, 1, 3, [1])])
        other = FakePort(Endpoint.RIG)
        bench.ports["/dev/ttyACM2"] = ("OpenMUPP CMSIS-DAP", other)
        self.assertTrue(bench.run())
        self.assertEqual(other.raw, [])
        self.assertNotIn("/dev/ttyACM2", bench.opened)

    def test_port_without_a_product_string_is_found_by_the_ping(self):
        bench, rig, dut = standard([frame(Endpoint.HOST, Endpoint.RIG, 1, 3, [0])])
        bench.comports = lambda: [types.SimpleNamespace(device="/dev/ttyACM1", vid=0x1209, pid=0x0003, product=None),
                                  info("/dev/ttyACM0", DUT_PRODUCT)]
        self.assertFalse(bench.run())

    def test_rig_with_the_dut_usb_id_is_not_found(self):
        bench, rig, dut = standard()
        bench.comports = lambda: [types.SimpleNamespace(device=d, vid=0x1209, pid=0x0001, product=p) for d, (p, _) in bench.ports.items()]
        with self.assertRaisesRegex(host.RigError, "no rig"):
            bench.run()
        self.assertEqual(rig.raw, [])

    def test_known_product_string_with_another_usb_id_gets_no_ping(self):
        bench, rig, dut = standard()
        bench.comports = lambda: [types.SimpleNamespace(device=d, vid=0x1209, pid=0x0002, product=p) for d, (p, _) in bench.ports.items()]
        with self.assertRaisesRegex(host.RigError, "no rig"):
            bench.run()
        self.assertEqual(rig.raw, [])

    def test_no_rig(self):
        bench = Bench({"/dev/ttyACM0": (DUT_PRODUCT, FakePort(Endpoint.DUT))})
        with self.assertRaisesRegex(host.RigError, "no rig"):
            bench.run()

    def test_no_dut(self):
        bench = Bench({"/dev/ttyACM1": (RIG_PRODUCT, FakePort(Endpoint.RIG))})
        with self.assertRaisesRegex(host.RigError, "no DUT"):
            bench.run()

    def test_two_rigs(self):
        bench = Bench({"/dev/ttyACM1": (RIG_PRODUCT, FakePort(Endpoint.RIG)), "/dev/ttyACM2": (RIG_PRODUCT, FakePort(Endpoint.RIG))})
        with self.assertRaisesRegex(host.RigError, "more than one rig"):
            bench.run()

    def test_image_is_written_before_the_dut_search_and_the_dut_may_show_late(self):
        bench, rig, dut = standard([frame(Endpoint.HOST, Endpoint.RIG, 1, 3, [1])])
        late = bench.ports.pop("/dev/ttyACM0")
        sleeps = []

        def sleep(seconds):
            sleeps.append(seconds)
            bench.ports["/dev/ttyACM0"] = late  # The DUT enumerates after the first poll

        self.assertTrue(host.run(bench.comports, bench.open_port, image="dut.bin", flash=bench.flashed.append, ask=bench.ask,
                                 out=bench.lines.append, sleep=sleep, ping_timeout_s=0.001, dut_wait_s=60))
        self.assertEqual(bench.flashed, ["dut.bin"])
        self.assertEqual(len(sleeps), 1)

    def test_flash_error_stops_the_run(self):
        bench, rig, dut = standard()

        def flash(image):
            raise host.RigError("wchisp is not installed")

        with self.assertRaisesRegex(host.RigError, "wchisp"):
            host.run(bench.comports, bench.open_port, image="dut.bin", flash=flash, out=bench.lines.append, ping_timeout_s=0.001)
        self.assertTrue(rig.closed)

    def test_run_wchisp_without_wchisp(self):
        from unittest import mock
        with mock.patch.object(host.shutil, "which", return_value=None):
            with self.assertRaisesRegex(host.RigError, "wchisp is not installed"):
                host.run_wchisp("dut.bin")

    def test_relays_the_dut_command_and_its_reply_unchanged(self):
        request = frame(Endpoint.DUT, Endpoint.RIG, 9, 0x13, [0])

        def dut_script(received):
            return [make_reply(received, Endpoint.DUT, Status.OK, bytes([0xE4, 0x0C]))]

        bench, rig, dut = standard([request, frame(Endpoint.HOST, Endpoint.RIG, 10, 3, [1])], dut_script)
        # The result frame is queued behind the request, so the reply is still to forward when the result comes:
        # the loop reads both ports each turn, so the reply goes out in the same turn as the request
        self.assertTrue(bench.run())
        self.assertEqual(dut.raw[-1], encode(request))
        reply = make_reply(request, Endpoint.DUT, Status.OK, bytes([0xE4, 0x0C]))
        self.assertIn(encode(reply), rig.raw)

    def test_does_not_relay_a_frame_for_the_host_or_a_frame_to_the_wrong_side(self):
        queued = [frame(Endpoint.HOST, Endpoint.RIG, 1, 1, b"hello"), frame(Endpoint.RIG, Endpoint.RIG, 2, 0x12, [1]),
                  frame(Endpoint.HOST, Endpoint.RIG, 3, 3, [1])]
        bench, rig, dut = standard(queued)
        bench.run()
        self.assertEqual({f.code for f in dut.received}, {0})  # Only discovery Pings

    def test_dut_frame_for_the_host_is_not_relayed_to_the_rig(self):
        bench, rig, dut = standard([frame(Endpoint.HOST, Endpoint.RIG, 3, 3, [1])])
        dut.rx += encode(frame(Endpoint.HOST, Endpoint.DUT, 4, 1, b"x"))
        bench.run()
        self.assertEqual([f.code for f in rig.received], [0, 0x83])  # The Ping and the reply to the result

    def test_log_prompt_and_result(self):
        queued = [frame(Endpoint.HOST, Endpoint.RIG, 1, 1, b"step 1: \x1b[31mok"),
                  frame(Endpoint.HOST, Endpoint.RIG, 2, 2, b"Is the LED on?"),
                  frame(Endpoint.HOST, Endpoint.RIG, 3, 3, [0])]
        bench, rig, dut = standard(queued, None)
        bench.answers = ["maybe", "n"]
        self.assertFalse(bench.run())
        self.assertIn("rig: step 1: ?[31mok", bench.lines)
        self.assertIn("Answer y or n", bench.lines)
        self.assertEqual(bench.questions, ["Is the LED on? [y/n] "] * 2)
        self.assertIn("Result: FAIL", bench.lines)
        replies = [f for f in rig.received if f.is_reply]
        self.assertEqual([(f.code, f.sequence, bytes(f.payload)) for f in replies],
                         [(0x81, 1, b"\x00"), (0x82, 2, b"\x00\x00"), (0x83, 3, b"\x00")])
        self.assertTrue(all(f.destination == Endpoint.RIG and f.source == Endpoint.HOST for f in replies))

    def test_host_commands_with_wrong_data_get_a_status(self):
        queued = [frame(Endpoint.HOST, Endpoint.RIG, 1, 0x7F), frame(Endpoint.HOST, Endpoint.RIG, 2, 3, [1, 1]),
                  frame(Endpoint.HOST, Endpoint.RIG, 3, 3, [2]), frame(Endpoint.HOST, Endpoint.RIG, 4, 0),
                  frame(Endpoint.HOST, Endpoint.RIG, 5, 3, [1])]
        bench, rig, dut = standard(queued)
        self.assertTrue(bench.run())
        replies = {f.sequence: bytes(f.payload) for f in rig.received if f.is_reply}
        self.assertEqual(replies, {1: bytes([Status.UNKNOWN_CODE]), 2: bytes([Status.BAD_LENGTH]),
                                   3: bytes([Status.BAD_ARGUMENT]), 4: bytes([Status.OK, 1, Endpoint.HOST]), 5: b"\x00"})

    def test_port_write_error_is_a_rig_error(self):
        bench, rig, dut = standard([frame(Endpoint.DUT, Endpoint.RIG, 1, 0x13, [0])])

        def broken(data):
            raise OSError("gone")

        dut.write = broken
        dut.role = None
        with self.assertRaises(host.RigError):
            bench.run()


if __name__ == "__main__":
    unittest.main()
