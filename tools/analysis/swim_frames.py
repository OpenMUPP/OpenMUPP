#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later

"""Decode SWIM frames from a Saleae Logic 2 digital CSV export.

Usage: swim_frames.py FILE.csv [COLUMN]
COLUMN is the CSV column of the SWIM line (default 1: the first channel).
Prints the long low pulses (entry sequence, communication reset, sync frame)
and one line per SRST, ROTF or WOTF command with the count, the address and the data.

The value of a bit comes from its low time: < 0.6 us is 1, 0.6 to 1.2 us is 0 at
high speed, 1.8 to 5 us is 0 at low speed. Both sides use these widths, so the
decoder needs no clock. Use a sample rate of at least 100 MS/s.
Limit: the decoder follows the frame grammar from the first frame and has no resync.
A NACK on a command frame or a truncated capture ends the decode of that command.
"""
import csv
import sys

CMD = {0: 'SRST', 1: 'ROTF', 2: 'WOTF'}

def edges(path, col):
    with open(path) as f:
        rows = list(csv.reader(f))[1:]
    ev, prev = [], rows[0][col]
    for r in rows[1:]:
        if r[col] != prev:
            ev.append((float(r[0]), int(r[col])))
            prev = r[col]
    return ev

def bits(ev):
    """One entry per low pulse: (time, value or None, low time in us, speed)."""
    out = []
    for (t, v), (t2, _) in zip(ev, ev[1:]):
        if v != 0:
            continue
        w = (t2 - t) * 1e6
        if w < 0.6:
            out.append((t, 1, w, ''))
        elif w < 1.2:
            out.append((t, 0, w, 'HS'))
        elif 1.8 < w < 5:
            out.append((t, 0, w, 'LS'))
        else:
            out.append((t, None, w, ''))
    return out

def decode(b):
    i, out = 0, []

    def take(n):
        nonlocal i
        seg = b[i:i + n]
        i += n
        return seg

    def value(seg):
        x = 0
        for e in seg:
            x = (x << 1) | (e[1] or 0)
        return x

    def byte_frame():
        """A 10-bit byte frame and its ACK. A NACK repeats the frame."""
        while True:
            fr, ak = take(10), take(1)
            if len(fr) < 10 or not ak:
                return None
            if ak[0][1] == 1:
                return value(fr[1:9])
            out.append(f'    NACK on byte {value(fr[1:9]):#04x}')

    while i < len(b):
        t, v, w, _ = b[i]
        if v is None:
            out.append(f'{t * 1e6:12.3f} us  low {w:.2f} us')
            i += 1
            continue
        f, ack = take(5), take(1)
        if len(f) < 5 or not ack:
            break
        cmd = value(f[1:4])
        speed = 'HS' if any(e[3] == 'HS' for e in f) else 'LS' if any(e[3] == 'LS' for e in f) else '??'
        line = f'{t * 1e6:12.3f} us  {speed} {CMD.get(cmd, f"cmd{cmd}")} ack={ack[0][1]}'
        if ack[0][1] != 1 or cmd not in (1, 2):
            out.append(line)
            continue
        n, a = byte_frame(), [byte_frame() for _ in range(3)]
        if n is None or None in a:
            out.append(line + ' (truncated)')
            break
        data = [d for d in (byte_frame() for _ in range(n)) if d is not None]
        addr = a[0] << 16 | a[1] << 8 | a[2]
        shown = ' '.join(f'{d:02x}' for d in data[:16]) + (' ...' if len(data) > 16 else '')
        out.append(f'{line} n={n} addr={addr:#08x} data={shown}')
    return out

def selftest():
    """Synthetic low-speed WOTF of b0 to 0x7f80, with an ACK after each frame."""
    ev, t = [], 0.0

    def bit(x):
        nonlocal t
        low = 0.25e-6 if x else 2.5e-6
        ev.extend([(t, 0), (t + low, 1)])
        t += 2.75e-6

    def frame(v, n):
        bs = [(v >> k) & 1 for k in reversed(range(n))]
        for x in [0] + bs + [sum(bs) & 1, 1]:  # header, data, parity, ACK
            bit(x)

    frame(2, 3)
    for v in (1, 0x00, 0x7f, 0x80, 0xb0):
        frame(v, 8)
    ev.append((t + 1e-3, 0))
    got = decode(bits(ev))
    assert got == ['       0.000 us  LS WOTF ack=1 n=1 addr=0x007f80 data=b0'], got
    print('selftest ok')

if __name__ == '__main__':
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    if sys.argv[1] == '--selftest':
        selftest()
        sys.exit()
    col = int(sys.argv[2]) if len(sys.argv) > 2 else 1
    print('\n'.join(decode(bits(edges(sys.argv[1], col)))))
