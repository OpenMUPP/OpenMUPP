#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later

"""Decode the ST-Link/V2 SWIM transfers of a usbmon pcapng.

Usage: stlink.py FILE.pcapng DEV [--trace | --commands]
Default: one line per transfer with the time, the direction and a command name.
With --trace, it prints the transfers in the format of tests/replay/stlink-swim-*.trace
("> hex" OUT on 0x02, "< hex" IN on 0x81).
With --commands, it prints only the commands, one per line, and folds the
repeated READSTATUS polls into one line. This is for a compare with a trace.
"""
import sys
from pcap import usb

SWIM = {0x00: 'ENTER', 0x01: 'EXIT', 0x02: 'READ_CAP', 0x03: 'SPEED', 0x04: 'ENTER_SEQ',
        0x05: 'GEN_RST', 0x06: 'RESET', 0x07: 'ASSERT_RESET', 0x08: 'DEASSERT_RESET',
        0x09: 'READSTATUS', 0x0a: 'WRITEMEM', 0x0b: 'READMEM', 0x0c: 'READBUF', 0x0d: 'READBUFSIZE'}
TOP = {0xf1: 'GET_VERSION', 0xf2: 'DEBUG', 0xf3: 'DFU', 0xf5: 'GET_CURRENT_MODE', 0xf7: 'GET_TARGET_VOLTAGE'}

def name(d):
    if d[0] != 0xf4:
        return TOP.get(d[0], f'{d[0]:02x}') + (f' {d[1]:02x}' if d[0] in (0xf2, 0xf3) else '')
    n = SWIM.get(d[1], f'f4 {d[1]:02x}')
    if d[1] in (0x0a, 0x0b):
        ln, addr = int.from_bytes(d[2:4], 'big'), int.from_bytes(d[4:8], 'big')
        n += f' len={ln} addr={addr:#06x}'
        if d[1] == 0x0a:
            n += ' data=' + d[8:8 + min(ln, 8)].hex(' ')
    elif d[1] in (0x02, 0x03):
        n += f' {d[2]:02x}'
    return n

def transfers(path, dev):
    """Yield (time, dir, data): '>' for a submitted OUT on 0x02, '<' for a completed IN on 0x81."""
    for p in usb(path):
        if p['dev'] != dev or p['xfer'] != 3:
            continue
        if p['ep'] == 0x02 and p['type'] == 'S' and p['data']:
            yield p['ts'], '>', p['data']
        elif p['ep'] == 0x81 and p['type'] == 'C':
            yield p['ts'], '<', p['data']

def classify(xfers):
    """Add is_cmd to each (time, dir, data): False for IN transfers and for the data phase of WRITEMEM.
    The data phase has len - 8 bytes, so it can be 16 bytes long, as a command."""
    pending = 0
    for ts, d, data in xfers:
        is_cmd = d == '>' and pending == 0
        if is_cmd and data[:2] == b'\xf4\x0a':
            pending = max(int.from_bytes(data[2:4], 'big') - 8, 0)
        elif d == '>' and not is_cmd:
            pending = max(pending - len(data), 0)
        yield ts, d, data, is_cmd

def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    path, dev = sys.argv[1], int(sys.argv[2])
    mode = sys.argv[3] if len(sys.argv) > 3 else ''
    t0, last_cmd = None, None
    for ts, d, data, is_cmd in classify(transfers(path, dev)):
        t0 = ts if t0 is None else t0
        if mode == '--trace':
            print(f"{d} {data.hex(' ')}")
            continue
        if mode == '--commands':
            if is_cmd:
                n = name(data)
                if not (n == 'READSTATUS' and last_cmd == 'READSTATUS'):
                    print(n)
                last_cmd = n
            continue
        label = name(data) if is_cmd else ('data' if d == '>' else '')
        print(f"{ts - t0:10.6f} {d} {data.hex()}  {label}")

if __name__ == '__main__':
    main()
