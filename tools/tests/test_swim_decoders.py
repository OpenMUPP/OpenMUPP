# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests for tools/analysis/swim_frames.py and tools/analysis/usbpcap/stlink.py."""
import contextlib
import io
import os
import sys
import unittest

TOOLS = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO = os.path.dirname(TOOLS)
sys.path.insert(0, os.path.join(TOOLS, 'analysis'))
sys.path.insert(0, os.path.join(TOOLS, 'analysis', 'usbpcap'))
import stlink
import swim_frames

LS_PERIOD = 2.75e-6


def wire(*frames, ack=1):
    """Edges of low-speed frames: each frame is (value, bit count) or (value, bit count, ack).
    Each frame gets a header 0, parity and the ACK bit."""
    ev, t = [], 0.0
    for v, n, *a in frames:
        bs = [(v >> k) & 1 for k in reversed(range(n))]
        for x in [0] + bs + [sum(bs) & 1, a[0] if a else ack]:
            ev += [(t, 0), (t + (0.25e-6 if x else 2.5e-6), 1)]
            t += LS_PERIOD
    ev.append((t + 1e-3, 0))
    return ev


class SwimFramesTest(unittest.TestCase):
    def test_wotf_one_byte(self):
        ev = wire((2, 3), (1, 8), (0x00, 8), (0x7f, 8), (0x80, 8), (0xb0, 8))
        self.assertEqual(swim_frames.decode(swim_frames.bits(ev)),
                         ['       0.000 us  LS WOTF ack=1 n=1 addr=0x007f80 data=b0'])

    def test_srst(self):
        self.assertEqual(swim_frames.decode(swim_frames.bits(wire((0, 3)))), ['       0.000 us  LS SRST ack=1'])

    def test_nack_on_command(self):
        out = swim_frames.decode(swim_frames.bits(wire((1, 3), ack=0)))
        self.assertEqual(out, ['       0.000 us  LS ROTF ack=0'])

    def test_nack_on_data_byte_repeats_it(self):
        ev = wire((2, 3), (1, 8), (0x00, 8), (0x00, 8), (0x00, 8), (0x55, 8, 0), (0x55, 8))
        self.assertEqual(swim_frames.decode(swim_frames.bits(ev)),
                         ['    NACK on byte 0x55', '       0.000 us  LS WOTF ack=1 n=1 addr=0x000000 data=55'])

    def test_truncated_data(self):
        ev = wire((2, 3), (2, 8), (0x00, 8), (0x00, 8), (0x00, 8), (0x11, 8))
        self.assertEqual(swim_frames.decode(swim_frames.bits(ev)),
                         ['       0.000 us  LS WOTF ack=1 n=2 addr=0x000000 data=11 (truncated)'])

    def test_long_low_pulse(self):
        ev = [(0.0, 0), (1316.65e-6, 1), (2e-3, 0)]
        self.assertEqual(swim_frames.decode(swim_frames.bits(ev)), ['       0.000 us  low 1316.65 us'])

    def test_ringing_is_removed(self):
        # A 14 ns low and a 6 ns high before the falling edge of the header
        ev = [(-1e-6, 1), (-20e-9, 0), (-6e-9, 1)] + wire((0, 3))
        self.assertEqual(swim_frames.decode(swim_frames.bits(swim_frames.deglitch(ev))), ['       0.000 us  LS SRST ack=1'])

    def test_cold_capture(self):
        path = os.path.join(REPO, 'docs', 'swim-captures', 'openocd-connect-cold-wire.csv')
        out = swim_frames.decode(swim_frames.bits(swim_frames.edges(path, 1)))
        frames = [line.split('us  ', 1)[1] for line in out if 'ROTF' in line or 'WOTF' in line]
        self.assertEqual(frames[0], 'LS WOTF ack=1 n=1 addr=0x007f80 data=b0')
        self.assertIn('HS ROTF ack=1 n=16 addr=0x008000 data=82 00 81 93 82 00 8f eb 82 00 8f ec 82 00 8f ed', frames)


class StlinkTest(unittest.TestCase):
    def test_names(self):
        cmd = lambda *b: bytes(b) + bytes(16 - len(b))
        self.assertEqual(stlink.name(cmd(0xf1)), 'GET_VERSION')
        self.assertEqual(stlink.name(cmd(0xf3, 0x07)), 'DFU 07')
        self.assertEqual(stlink.name(cmd(0xf4, 0x03, 0x01)), 'SPEED 01')
        self.assertEqual(stlink.name(cmd(0xf4, 0x0a, 0, 1, 0, 0, 0x7f, 0x80, 0xb0)),
                         'WRITEMEM len=1 addr=0x7f80 data=b0')
        self.assertEqual(stlink.name(cmd(0xf4, 0x0b, 0x18, 0, 0, 0, 0x80, 0)), 'READMEM len=6144 addr=0x8000')

    def test_16_byte_data_phase_is_not_a_command(self):
        write24 = bytes([0xf4, 0x0a, 0, 24, 0, 0, 0, 0]) + bytes(range(8))
        xfers = [(0, '>', write24), (0, '>', bytes([0xf4] * 16)),
                 (0, '>', bytes([0xf4, 0x09]) + bytes(14)), (0, '<', bytes(4))]
        self.assertEqual([c for *_, c in stlink.classify(xfers)], [True, False, True, False])

    def test_cold_capture_commands(self):
        path = os.path.join(REPO, 'docs', 'swim-captures', 'openocd-connect-cold.pcapng')
        argv, sys.argv = sys.argv, ['stlink.py', path, '16', '--commands']
        buf = io.StringIO()
        try:
            with contextlib.redirect_stdout(buf):
                stlink.main()
        finally:
            sys.argv = argv
        cmds = buf.getvalue().split('\n')
        self.assertEqual(cmds[:12], ['GET_VERSION', 'GET_CURRENT_MODE', 'DFU 07', 'GET_CURRENT_MODE', 'ENTER',
                                     'GET_CURRENT_MODE', 'ENTER_SEQ', 'READSTATUS',
                                     'WRITEMEM len=1 addr=0x7f80 data=b0', 'READSTATUS', 'SPEED 01', 'READSTATUS'])


if __name__ == '__main__':
    unittest.main()
