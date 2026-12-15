# SWIM captures of a real ST-Link/V2

This directory holds USB and wire captures of OpenOCD and stm8flash with a real ST-Link/V2 in SWIM mode.
The captures check the host sequences and the firmware rules in [swim.md](../swim.md).
SWIM is the single wire interface module, the debug interface of the STM8.

## Setup

| Item | Value |
|---|---|
| Probe and target | STM8-SO8-DISCO. The on-board probe is an ST-Link/V2 (`0483:3748`, version reply V2 J0 S7). The target is the STM8S001J3 module of the kit, at 3.3 V. |
| Target firmware | The factory demo firmware of the kit. The flash at the end of the captures is the same as at the start. |
| OpenOCD | `0.12.0+dev-01707-gf7037392b` (local build, 2026-10-24), `interface/stlink.cfg` and `target/stm8s003.cfg`. The STM8S001J3 has the memory sizes of the STM8S003. |
| stm8flash | `b2b5818` (Arch Linux package `stm8flash-git` `r368.b2b5818-1`), `-c stlinkv2 -p stm8s001j3` |
| USB capture | Linux `usbmon` with `dumpcap -i usbmon3`. The files hold only the transfers of the ST-Link. |
| Wire capture | Saleae Logic Pro 8, 500 MS/s digital. Channel 0 is the SWIM line at the target. Channel 1 is the NRST output of the probe. The trigger is the first falling edge on channel 0. |
| Date | 2026-12-15 |

The STM8S001J3 has no NRST pin.
Thus NRST from the probe does not reset the target, and only a power cycle stops an active SWIM.
The kit gets its power from USB, so a power cycle of the kit also resets the probe.

## Captures

| Name | USB device | Command | State of the target at the start |
|---|---|---|---|
| `openocd-connect-cold` | 16 | `openocd -f interface/stlink.cfg -f target/stm8s003.cfg -c init -c halt -c 'reg pc' -c 'mdb 0x8000 16' -c resume -c shutdown` | Power-on reset, SWIM off |
| `openocd-connect-warm` | 12 | The same, plus `mdb 0x4800 16`, `mdb 0x7f80 16`, `mwb 0x0000 0xa5` and `mdb 0x0000 1` | SWIM active from an earlier session |
| `stm8flash-read-flash` | 12 | `stm8flash -c stlinkv2 -p stm8s001j3 -s flash -r flash.bin` | SWIM active |
| `stm8flash-write-unchanged` | 12 | `stm8flash ... -s flash -w flash.bin` with the image that is in the flash | SWIM active |
| `stm8flash-write-block` | 12 | `stm8flash ... -s flash -w flash.bin`. Before this run, a write changed the last byte of the flash (`0x9fff`) from `00` to `01`. | SWIM active |

Each name has these files:

| File | Content |
|---|---|
| `<name>.pcapng` | The USB capture |
| `<name>-swim.txt` | The SWIM frames, from `tools/analysis/swim_frames.py` |
| `<name>-wire.csv` | The digital export of the wire capture: time, channel 0, channel 1. Only the two OpenOCD captures have this file. |

The Saleae `.sal` files are not in the repository, because each file is 4 to 12 MB.

The flash of the target holds the ST demo firmware, which is not ours to distribute.
Thus the `stm8flash-*` files have no flash data:

- In each `.pcapng`, the `READBUF` replies of a `READMEM` in the flash (`0x8000` to `0x9fff`) are overwritten with `00`. The lengths and the timestamps do not change.
- In each `-swim.txt`, the data of a `ROTF` in the flash shows `(masked)`.

The OpenOCD captures keep their flash reads of 16 and 32 bytes at `0x8000`. These bytes are the start of the interrupt vector table.

To decode a capture:

```
python3 tools/analysis/usbpcap/stlink.py docs/swim-captures/<name>.pcapng <device>
python3 tools/analysis/usbpcap/stlink.py docs/swim-captures/<name>.pcapng <device> --trace
python3 tools/analysis/swim_frames.py docs/swim-captures/<name>-wire.csv
```

## Results

[swim.md](../swim.md) has the rules that come from these results.

### USB

- `GET_VERSION` replies `20 07 83 04 48 37`: ST-Link version 2, JTAG version 0, SWIM version 7, USB ID `0483:3748`.
- After a power cycle, `GET_CURRENT_MODE` replies `00` (DFU). After `DFU_EXIT`, and after the `EXIT` of an earlier session, it replies `01` (mass storage).
- `READ_CAP 01` replies `00 01 02 07 00 00 00 00`.
- `READBUFSIZE` replies `00 18`: 6144, little-endian.
- `ENTER_SEQ` is busy for less than about 10 ms. The entry sequence takes 9.35 ms on the wire.
  OpenOCD polls after 1, 2, 4 and 8 ms, so it sees the OK status after about 16 ms. stm8flash polls every 10 ms and sees it at the second `READSTATUS`.
- `RESET` and `GEN_RST` are busy for one `READSTATUS` or less.
- While a `READMEM` or a `WRITEMEM` is busy, the status reply is `01`.
  Bytes 1 to 3 hold the number of bytes done, as a 24-bit little-endian value. Example: `01 1e 01 00` (286), then `00 00 18 00` (6144, done).
- One `READMEM` of 6144 bytes passes (`stm8flash-read-flash`, `stm8flash-write-unchanged`).
- OpenOCD writes `SWIM_CSR` itself: `WRITEMEM 0001 00007f80 b0` comes directly after `ENTER_SEQ` and before `SPEED 01`. Then OpenOCD sends `DEASSERT_RESET`.
- stm8flash writes `SWIM_CSR` = `a1` after `ENTER_SEQ`. `SWIM_CSR` reads `a1` in all 11 reads, so `HSIT` stays 0. stm8flash then sends `RESET` and stays at low speed.
- For a write, stm8flash reads the full flash range of the image first. It writes only the blocks that are different. In `stm8flash-write-unchanged`, no block is different, so stm8flash writes no block.
- In `stm8flash-write-block`, stm8flash writes one 64-byte block at `0x9fc0` with standard programming (`FLASH_CR2` = `01`, `FLASH_NCR2` = `fe`). The `WRITEMEM` command holds the first 8 bytes. A second OUT transfer holds the other 56 bytes.
- After a write, stm8flash ends with `SWIM_CSR` = `a5` (`RST` set), `GEN_RST` and `EXIT`. After a read, it sends only `EXIT`.
- A `READMEM` of 6144 bytes at low speed takes 224 ms on the real probe, about 36 µs for each byte.

### Wire

The entry sequence, from `openocd-connect-cold-wire.csv`:

| Step | Measured |
|---|---|
| Line low | 1316.7 µs |
| Four periods at 750 Hz | 666.7 µs high, 666.7 µs low |
| Four periods at 1500 Hz | 333.3 µs high, 333.3 µs low. The fourth low ends the sequence. |
| Sync frame of the target | It starts 31.4 µs after the last rising edge. It is 16.13 µs low: 128 periods of a 7.94 MHz SWIM clock. |
| First command | `WOTF` of `SWIM_CSR` at low speed. The gap after the sync frame depends on the poll interval of the host: 6.3 ms with OpenOCD, 0.9 ms with stm8flash. |

- The real probe follows the sequence in the OpenOCD comment (1.3 ms, 750 Hz, 1.5 kHz). It does not follow UM0470 (16 µs, 1 kHz, 2 kHz).
- When SWIM is already active (`openocd-connect-warm-wire.csv`), the target sees each long low of the entry sequence as a communication reset. It replies to each one with a sync frame of 16.1 µs, 0.5 µs after the probe releases the line.
- `RESET` on the wire: the probe holds the line low for 16.6 µs. The target sends the sync frame 0.5 µs after the release.
- `GEN_RST` on the wire is the SWIM `SRST` command frame. NRST does not change.
- `ASSERT_RESET` (stm8flash) holds NRST low for about 20 ms, until `DEASSERT_RESET`. OpenOCD sends only `DEASSERT_RESET`, so NRST does not change in the OpenOCD captures.
- The probe splits a `READMEM` into `ROTF` frames of 128 bytes. A `WRITEMEM` of 64 bytes is one `WOTF`.
- Low time of a probe bit: 1 is 0.36 to 0.39 µs at both speeds. 0 is 2.37 to 2.48 µs at low speed and 0.86 to 0.91 µs at high speed.
- Low time of a target bit: 1 is 0.23 to 0.24 µs at both speeds. 0 is 2.51 µs at low speed (20 periods of about 7.97 MHz) and 0.99 to 1.00 µs at high speed (8 periods).
- The probe bits do not have the 2-period and 20-period low times of UM0470. The target accepts them, because it decodes the bit from the number of samples low (see [Bit format](../swim.md#bit-format)).
- At high speed, OpenOCD writes `HS` without a check of `HSIT`, and the target accepts it.

## Limits of these captures

- The target has no NRST pin. Thus these captures do not show the target response to NRST, or `HSIT` = 1 after the option bytes load.
- No capture has a target that does not answer. The status codes for this case (`04`, `05`) are not captured.
- No capture has a NACK.
- The rise time of the line is not measured. The `.sal` files have the analog data at 3.125 MS/s, which is too slow for a rise time of less than 100 ns.
