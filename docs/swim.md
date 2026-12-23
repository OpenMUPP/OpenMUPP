# STM8 SWIM with the ST-Link protocol

This document describes the USB protocol of the ST-Link/V2 in SWIM mode, and the SWIM wire protocol between the probe and an STM8 target.
SWIM (single wire interface module) is the debug interface of the STM8.
OpenMUPP v1 speaks this protocol, so that OpenOCD can program and debug STM8 targets, and stm8flash can program them.

Status: implemented on the OpenMUPP v1. The firmware has the SWIM engine (see [SWIM engine](#swim-engine)), the wire of the OpenMUPP v1 (see [Wire of the OpenMUPP v1](#wire-of-the-openmupp-v1)), the ST-Link command processor (see [ST-Link processor](#st-link-processor)) and the USB interface (see [USB interface of the probe](#usb-interface-of-the-probe)).
The OpenMUPP v1 passed the hardware test on Linux with OpenOCD and stm8flash, on an STM8L050J3. The test did not examine NRST, other STM8 devices, Windows or macOS (see [Hardware test of the OpenMUPP v1](#hardware-test-of-the-openmupp-v1)).
The facts in this document come from ST UM0470, the OpenOCD source, the stm8flash source and captures of a real ST-Link/V2 (see [Sources](#sources)).
The captures confirm or correct the facts from the sources. [Open questions](#open-questions) lists the facts that no capture shows.
No vendor code was copied.

## Sources

| Source | Version | Use |
|---|---|---|
| ST UM0470, "STM8 SWIM communication protocol and debug module" | DocID14024 Rev 4 | The wire protocol, the SWIM registers |
| OpenOCD, `src/jtag/drivers/stlink_usb.c`, `src/target/stm8.c`, `src/jtag/adapter.c` | Commit `eda6152ee` (2026-12-04) | The USB commands, the order of the commands, the status handling |
| stm8flash, `stlinkv2.c`, `main.c` | Commit `b2b5818` (2026-02-11) | The USB commands of a second host, `READBUFSIZE`, the status handling |
| USB and wire captures of a real ST-Link/V2 with an STM8S001J3 | [swim-captures/](swim-captures/README.md), 2026-12-15 | The replies of the real probe, the wire timing, the corrections in this document |

## Notation

- All bytes are hexadecimal, without `0x`. Example: `f4 09`.
- A number with `0x`, for example `0x7f80`, is a value: an address or a register value.
- `len16` is a u16 big-endian length. `addr32` is a u32 big-endian address. The STM8 uses 24 bits of it.
- "Wire" means the SWIM line between the probe and the target.

## USB interface

The host uses interface 0 and two bulk endpoints. The host does not read the descriptors.

| Item | ST-Link/V2 value | Source |
|---|---|---|
| Interface | 0 (`libusb_claim_interface(fd, 0)`) | OpenOCD, stm8flash |
| Command and data OUT | `0x02` | OpenOCD (V2 default), stm8flash (`ep = 2`) |
| Reply and data IN | `0x81` | OpenOCD (V2 default), stm8flash (`ep = 1`) |
| Trace IN | `0x83`. SWIM does not use it. | OpenOCD |

stm8flash uses endpoint `0x01` OUT for the ST-Link/V2-1 and V3 types. The OpenMUPP probe reports itself as a V2, so this case does not apply.

### Transfers

1. The host sends each command as one 16-byte transfer on `0x02`. The bytes after the command are 0.
2. Some commands have a data phase:
   - OUT: one more transfer on `0x02` (only `WRITEMEM`).
   - IN: one transfer on `0x81` with a fixed length.
3. Commands with no data phase have no reply. The host does not read `0x81` after them.

The host does not send a zero-length packet after a data phase.
The firmware must count the bytes of a data phase. It must not wait for a short packet.

OpenOCD submits the command transfer and the data transfer at the same time (libusb asynchronous transfers).
The firmware must accept the data packets directly after the command packet.

## Commands

### Commands of all modes

| Command | Request | Reply | Notes |
|---|---|---|---|
| `GET_VERSION` | `f1` | 6 bytes | See [Version reply](#version-reply). |
| `DEBUG_EXIT` | `f2 21` | None | The host sends it only when the mode is `02` (debug). |
| `DFU_EXIT` | `f3 07` | None | stm8flash sends it when the mode is `00`, `01` or `04`. OpenOCD sends it when the mode is `00`. |
| `GET_CURRENT_MODE` | `f5` | 2 bytes: mode, then 1 byte (`00`; `01` on the real probe after a power cycle) | See [Modes](#modes). The hosts ignore the second byte. |
| `GET_TARGET_VOLTAGE` | `f7` | 8 bytes: two u32 little-endian ADC values | OpenOCD sends it only when the JTAG version is 13 or more. stm8flash does not send it. |

### SWIM commands (`f4`)

| Sub | Name | Request | Data phase | Status | Function |
|---|---|---|---|---|---|
| `00` | `ENTER` | `f4 00` | None | None. OpenOCD does not read the status after it. | Go to the SWIM mode. |
| `01` | `EXIT` | `f4 01` | None | None | Leave the SWIM mode. |
| `02` | `READ_CAP` | `f4 02 01` | IN, 8 bytes | None | Unknown. The real ST-Link/V2 with SWIM version 7 replies `00 01 02 07 00 00 00 00` (capture). The OpenOCD comment gives `00 01 02 06 00 00 00 00` for SWIM version 6. stm8flash only prints the reply. OpenOCD does not use the command. |
| `03` | `SPEED` | `f4 03 nn` | None | Yes | Wire speed: `nn` = `00` low, `01` high. |
| `04` | `ENTER_SEQ` | `f4 04` | None | Yes | Send the entry sequence and wait for the sync frame. |
| `05` | `GEN_RST` | `f4 05` | None | Yes | Send the SWIM `SRST` command frame. NRST does not change (capture). |
| `06` | `RESET` | `f4 06` | None | Yes | Send the communication reset (line low for 16.6 µs) and wait for the sync frame (capture). |
| `07` | `ASSERT_RESET` | `f4 07` | None | Yes | Drive NRST low. |
| `08` | `DEASSERT_RESET` | `f4 08` | None | Yes | Release NRST. |
| `09` | `READSTATUS` | `f4 09` | IN, 4 bytes | It is the status | See [Status](#status). |
| `0a` | `WRITEMEM` | `f4 0a len16 addr32 d0..d7` | OUT, `len - 8` bytes when `len > 8` | Yes | Write `len` bytes to the target. |
| `0b` | `READMEM` | `f4 0b len16 addr32` | None | Yes | Read `len` bytes from the target into the probe buffer. |
| `0c` | `READBUF` | `f4 0c` | IN, `len` bytes of the last `READMEM` | None | Send the buffer to the host. |
| `0d` | `READBUFSIZE` | `f4 0d` | IN, 2 bytes, u16 little-endian | None | The size of the read buffer. Only stm8flash sends it. OpenOCD does not know this command. |

"Status: yes" means that the host sends `READSTATUS` after the command until the status is not busy.
OpenOCD does not send the command again on a busy status. It only reads the status again.

`WRITEMEM` puts the first 8 data bytes in the 16-byte command transfer. When `len` is 8 or less, the command transfer holds all data bytes.

`ASSERT_RESET` and `DEASSERT_RESET`: OpenOCD calls `stlink_swim_assert_reset(handle, 0)` to assert the reset. The argument is the line level, not the state. Thus `07` drives NRST low.

The maximum `len` of `WRITEMEM` and `READMEM` is 6144 (`STLINK_SWIM_DATA_SIZE`) in OpenOCD.
OpenOCD cuts larger accesses into parts of 6144 bytes. It does not read `READBUFSIZE`.
stm8flash cuts reads into parts of the `READBUFSIZE` value. It writes one flash block (64 or 128 bytes) for each `WRITEMEM`.

### Version reply

| Bytes | Content |
|---|---|
| 0–1 | u16 big-endian: bits 15–12 ST-Link version, bits 11–6 JTAG version, bits 5–0 SWIM version |
| 2–3 | USB VID, little-endian |
| 4–5 | USB PID, little-endian |

OpenOCD reads the VID and the PID from this reply, not from the USB descriptor.
It decodes bits 11–6 and 5–0 as MSD and SWIM version only for the V2-1 PIDs (`374b`, `3752`). For all other PIDs, they are the JTAG and the SWIM version.

For the SWIM mode, OpenOCD needs a SWIM version other than 0. Otherwise it stops with "mode (transport) not supported by device".
OpenOCD sets features from the JTAG version. A JTAG version of 13 or more makes OpenOCD send `GET_TARGET_VOLTAGE`.
For the hosts, a JTAG version of 0 means "no SWD and no JTAG". OpenOCD then refuses the SWD and the JTAG transports with a clear message.

### Modes

| Value | Mode |
|---|---|
| `00` | DFU |
| `01` | Mass storage |
| `02` | Debug (SWD or JTAG) |
| `03` | SWIM |
| `04` | Bootloader |

### Status

`READSTATUS` replies 4 bytes. Byte 0 is the status code.

| Code | Name | OpenOCD | stm8flash |
|---|---|---|---|
| `00` | OK | `ERROR_OK` | Done |
| `01` | Busy | `ERROR_WAIT`: read the status again after 1, 2, 4, … 128 ms. After 8 retries (about 255 ms) the access fails. | Read the status again after 10 ms |
| `04` | No response | `ERROR_FAIL`, debug message only | Error "SWIM error 0x04" after 5 equal replies |
| `05` | Bad state | `ERROR_FAIL`, debug message only | Error after 5 equal replies |
| Other | | `ERROR_FAIL`, debug message only | Error after 5 equal replies |

The names of `04` and `05` come from stm8flash. stm8flash marks `05` with "??".

OpenOCD reads only byte 0. stm8flash compares all 4 bytes of two replies in sequence. When 5 replies in sequence are equal and not OK, stm8flash stops with an error.
Thus with stm8flash, bytes 1 to 3 must change while the probe is busy, or the operation must end in less than about 40 ms.

On the real ST-Link/V2, bytes 1 to 3 hold the number of bytes done, as a 24-bit little-endian value (capture).
Example for a `READMEM` of 6144 bytes: `01 1e 01 00` (286 bytes done), then more busy replies, then `00 00 18 00` (6144 bytes, done).
After a command with no data, the bytes are `00 00 00`.

## Sequences of the hosts

### OpenOCD connect

The configuration is `interface/stlink.cfg` and `target/stm8s003.cfg` (`reset_config srst_only`, `adapter speed 800`).

1. `GET_VERSION`.
2. `GET_CURRENT_MODE`. If the mode is `03`, OpenOCD sends `EXIT`. If the mode is `00`, it sends `DFU_EXIT`. If the mode is `02`, it sends `DEBUG_EXIT`.
3. `GET_CURRENT_MODE` again. If the mode is not `00` and the JTAG version is 13 or more: `GET_TARGET_VOLTAGE`.
4. With `connect_assert_srst` only: `ASSERT_RESET` and status.
5. `ENTER`. No status.
6. `GET_CURRENT_MODE`.
7. `ENTER_SEQ` and status.
8. The adapter init sets the speed (800 kHz) through `stm8_speed`: `WRITEMEM 0001 00007f80 b0` (`SAFE_MASK`, `SWIM_DM`, `HS`) and status, then `SPEED 01` and status.
9. `DEASSERT_RESET` and status (`connect_deassert_srst`).
10. The target code reads `DM_CSR1` and `DM_CSR2`: `READMEM 0002 00007f98`, status, `READBUF` (2 bytes).

The capture `openocd-connect-cold` shows steps 1 to 10.
OpenOCD writes `SWIM_CSR` itself, so the probe does not write it in `ENTER_SEQ` or in `SPEED`.
An earlier version of this document said that `stm8_speed` is not active at the adapter init. The capture shows that this was wrong.
OpenOCD writes `HS` without a check of `HSIT`. On the STM8S001J3, `HSIT` is 0, and the target accepts the high speed.

### OpenOCD later speed change

The command `adapter speed` after the init calls `stm8_speed`:

1. `WRITEMEM 0001 00007f80 b0` (or `a0` for the low speed) and status.
2. `SPEED 01` (or `00`) and status.

### OpenOCD reconnect

When the examine of a known target fails, OpenOCD sends `ENTER`, then `RESET` and status.

### OpenOCD shutdown

`GET_CURRENT_MODE`, then `EXIT` when the mode is `03`.
If OpenOCD stops without the shutdown (for example after a crash), the probe does not get `EXIT`.

### stm8flash connect

1. `GET_VERSION`.
2. `GET_CURRENT_MODE`. Mode `02`: `DEBUG_EXIT`. Mode `00`, `01` or `04`: `DFU_EXIT`.
3. If the mode was not `03`: `ENTER`.
4. `READBUFSIZE`.
5. `READ_CAP 01`.
6. `ASSERT_RESET` and status.
7. `ENTER_SEQ` and status.
8. `WRITEMEM 0001 00007f80 a1` and status: `SAFE_MASK`, `SWIM_DM` and `PRI`.
9. `DEASSERT_RESET` and status, then a wait of 1 ms.
10. High speed: read `SWIM_CSR` until `HSIT` is 1 (up to 11 reads, 500 µs between them), `RESET` and status.
    If `HSIT` is 1: `WRITEMEM 0001 00007f80 (csr | 10)`, then `SPEED 01`.

stm8flash reads one byte with `READMEM 0001 addr32`, status, `READBUF` (1 byte).
It writes a flash block with `WRITEMEM len16 addr32` and the block data, then it reads `FLASH_IAPSR` until `EOP` is 1.
After a write, stm8flash writes `SWIM_CSR` with `RST` set, then it sends `GEN_RST` and `EXIT`. After a read, it sends only `EXIT`.

The captures `stm8flash-*` show this sequence. On the STM8S001J3, `HSIT` stays 0 in all 11 reads, so stm8flash sends `RESET` and stays at low speed.
Before a write, stm8flash reads the full address range of the image, in parts of up to 6144 bytes. It then writes only the blocks that are different.

## Firmware behaviour

These rules come from the host sequences above and from the [captures](swim-captures/README.md).
A rule with the mark "(open)" has no capture.

| Item | Rule |
|---|---|
| Idle mode | Before `ENTER` and after `EXIT`, `GET_CURRENT_MODE` replies `00`. `DFU_EXIT` and `DEBUG_EXIT` do nothing and have no reply. The real probe replies `00` after a power cycle and `01` (mass storage) after `DFU_EXIT` or `EXIT`. Both hosts accept `00` and `01`. |
| `ENTER_SEQ` | Send the entry sequence of the real probe (see [Activation](#activation)) and wait for the sync frame. Do not write `SWIM_CSR`: the hosts write it. The wire is then at low speed. |
| `SPEED` | Keep the requested speed and use its bit format for the next frames. Do not write `SWIM_CSR` and do not check `HSIT`: OpenOCD writes `HS` before `SPEED 01`, and stm8flash sends `SPEED 01` only when `HSIT` is 1. |
| `RESET` | Hold the line low for 16.6 µs, then wait for the sync frame. The communication reset sets `HS` = 0 in the target (UM0470 section 3.6). After the sync frame, use the low speed. (open: the real probe at high speed after `RESET`) |
| `GEN_RST` | Send the SWIM `SRST` command frame. Do not change NRST. |
| Status bytes 1–3 | Bytes 1 to 3 hold the number of bytes done, as a 24-bit little-endian value. The reply then changes while busy, and stm8flash does not stop on a long read. |
| `READMEM` | The probe must read all `len` bytes before the status is OK. OpenOCD sends `READBUF` only after an OK status, and it cannot get an error after `READBUF`. Thus the probe needs a read buffer of 6144 bytes. The real probe reads in `ROTF` frames of 128 bytes (see [Commands](#commands-1)). |
| Access time | A `READMEM` or `WRITEMEM` of 6144 bytes must end in less than about 250 ms, also at low speed. Otherwise OpenOCD stops the poll after 8 retries, and the access fails. The real probe needs 224 ms for a `READMEM` of 6144 bytes at low speed, about 36 µs for each byte. Thus keep the gaps between frames as small as on the real probe. |
| `WRITEMEM` | The probe can send WOTF frames while the data packets come in. The OUT endpoint NAKs while a frame runs. The status after the last byte reports an error (open: no capture has a NACK). A buffer is not necessary. |
| `READBUFSIZE` | Reply 6144 (`00 18`). |
| Pin ownership | Take the target pins at `ENTER`. Give them back at `EXIT` and at USB reset. While another function has the pins, the status after `ENTER_SEQ` and after each later command is `05`. This is an OpenMUPP decision, not a behaviour of the real probe. |

## SWIM engine

`src/swim/SwimEngine.h` is the wire protocol part of the firmware. It does not use the hardware directly.
A `Wire` type gives the access to the line, to NRST and to a cycle counter. The header comment lists its functions.
The board code of each family gives the `Wire` type. The host tests give a mock STM8 target (`tests/MockSwimTarget.h`).

| Function | Wire action |
|---|---|
| `enter()` | The entry sequence of the real probe, then the sync frame. The engine measures the SWIM clock from the sync frame. |
| `commReset()` | The line low for 16.6 µs, then the sync frame. The bit format goes back to the low speed. |
| `setSpeed()` | The bit format of the next frames. The engine does not write `SWIM_CSR`. |
| `srst()`, `rotf()`, `wotf()` | One `SRST`, `ROTF` or `WOTF` frame of 1 to 255 bytes |
| `read()`, `write()` | `ROTF` frames of 128 bytes, `WOTF` frames of up to 255 bytes. `bytesDone()` gives the bytes of the frames that ended. |
| `setReset()` | NRST low or released |

Rules of the engine:

- The probe bits use the measured SWIM clock. Their low times are those of the real probe: 3 periods for a 1, 19 periods (low speed) or 7 periods (high speed) for a 0.
- A target bit with a low time of less than 11 periods (low speed) or 5 periods (high speed) is a 1.
- The engine accepts a sync frame of 6 µs to 32 µs: a SWIM clock of 4 MHz to 21 MHz.
- On a NACK, the engine sends the frame again for up to 10 ms. On a `ROTF` byte with a wrong parity, it sends NACK, and the target sends the byte again.
- When no target bit starts in 1 ms, the result is `NoResponse`. The target can then be inside a frame, so the caller sends a communication reset.
- `transfer()` of the `Wire` type sends the probe bits, then measures the target bits. There is no gap between the two parts.
  The target does not wait for the probe: it starts its ACK about 0.5 µs after the rising edge of a last probe bit 0 (about 3 µs after its falling edge at low speed, about 1.5 µs at high speed), and its next `ROTF` byte about 1.9 µs after an ACK (capture `openocd-connect-warm`).
  Thus the board measures the low times with hardware, and the engine sends an ACK and measures the next target byte in one call.
  Each call sends bits first. The engine never expects target bits at the start of a call.

The host tests (`tests/TestSwimEngine.cpp`) check the entry timing, the frames at both speeds and at SWIM clocks of 4.5 MHz to 20 MHz, the retries and the errors.
The mock target sends each bit at its own time. A transfer that starts after a target bit started loses the bits, and the test fails.
The tests also check that a `READMEM` of 6144 bytes at low speed takes less than 250 ms, with a gap of 2 µs between two transfers of the board.
The test result is 218 ms.

### Wire of the OpenMUPP v1

`src/board/BoardSwim.h` and `src/board/BoardSwimV30x.cpp` give the `Wire` type on the OpenMUPP v1 (CH32V307).
The pins and the timers come from `docs/hardware.md` of the [openmupp-v1](https://github.com/OpenMUPP/openmupp-v1) repository.

| Function | Hardware |
|---|---|
| Probe bits | TIM10_CH4 on the SWDIO pin (PC11), with a DMA burst for each bit on DMA2 channel 11 (TIM10_UP). This is the timer and the DMA channel of the RISC-V one-wire frame. |
| Line drive | TIM10_CH3 makes `DIR_SWDIO` (PC3). It is high while the probe sends, so the shifter drives the line push-pull and each rising edge is fast. |
| Release | In the last sent bit, after its low time and half of its high time, `DIR_SWDIO` goes low. At the same time, the compare of TIM10_CH2 requests DMA2 channel 10, which writes `GPIOC_CFGHR`: PC11 becomes an input. The 2.2 kΩ pull-up keeps the line high. |
| Target bits | TIM2 on PA1 (TI2, R55 connects PA1 to the SWDIO net). IC1 captures each falling edge, IC2 each rising edge. The request of CC2 on DMA1 channel 7 reads both captures with a DMA burst. The low time is the difference. |
| NRST | The SRST pin (PB12) through Q1 |

- TIM10 and TIM2 run at the core clock (144 MHz). Thus all times of the `Wire` type are core cycles.
- The timers and the DMA make all edges and all captures.
  The interrupts are off in a transfer from the first probe bit until the transfer sets the request enable of the release (see below). This is 27 µs or less: 10 bits at low speed with a SWIM clock of 8 MHz.
  An interrupt before the enable made the enable too late. The transfer then failed, although the target sent its ACK, and the next frames of the host were out of step with the target. With OpenOCD on the bench, this occurred in most connections.
  The release in `drive()` and in the sync measurement is also a section with the interrupts off, because the target can start its sync frame 0.5 µs after the release.
- The capture also sees the probe bits. A transfer starts the capture before its first bit and drops the first pairs.
- A DMA request enable of a timer (`DMAINTENR`) is on only while its DMA channel is on.
  The CH32V307 keeps a request that comes while the DMA channel is off. The channel then does the transfer when it is enabled.
  Before this rule, the capture took a pair of an old edge of the entry sequence, and it did not see the sync frame (bench test).
- TIM10 also sets `CC2IF` at update events, not only at the release compare. The bench test shows this at the end of the lead, while `CH2CVR` is above `ATRLR`.
  Thus a transfer sets the request enable of the release in the middle of the bit before the last bit.
  In a frame of one bit, it sets the enable 32 cycles after the lead.
- A transfer starts its first probe bit one bit time or more after the last falling edge on the line (TIM2 `CNT` minus the last falling capture). Thus the probe does not send inside the last bit of the target, for example its ACK.
- DMA channels: DMA2 channels 10 and 11 are also the channels of the RISC-V one-wire frame, which does not run at the same time.
  DMA1 channel 7 is also the channel of USART2 TX, I2C1 RX and TIM4_UP. The firmware does not use them: SWO uses only the receiver of USART2 (DMA1 channel 6).
  The other DMA1 users are the JTAG fast path (channels 4 and 5).
  `TIM10_CH3` makes no DMA request, so DMA2 channel 9 stays with UART7 RX. SWIM does not use TIM5, the SWO timer.
- The release DMA writes the full `GPIOC_CFGHR` (PC8 to PC15). The other pins keep their configuration, because only the main loop changes it, and the main loop waits in the transfer.
- The SWIM wire uses the debug pins without the pin owner. The ST-Link interface (S4) adds the owner.

### Bench test

The CMake option `MUPP_SWIM_BENCH` gives a test of the wire without the ST-Link interface.
Each second, the firmware does these steps:

1. It sets NRST low and sends the entry sequence.
2. It reads `SWIM_CSR` with one `ROTF` at low speed.
3. It writes `b0` (`SAFE_MASK`, `SWIM_DM`, `HS`) to `SWIM_CSR` with one `WOTF` at low speed, as OpenOCD does.
4. It sets the high-speed bit format and reads `SWIM_CSR` with one `ROTF` at high speed.
5. It releases NRST.

The debug log shows one line for each test.
The option is for `Debug` builds of `BOARD=openmuppv1` only.
The test uses the debug pins without the pin owner. Thus no host tool may use the probe during the test.

Equipment:

- An OpenMUPP v1 and the pin header adapter (ID 8).
- An STM8 target with an NRST pin, for example an STM8S003 board, with its own supply.
  A target without an NRST pin, for example an STM8L050J3, also works. Then set the analyser trigger to the falling edge of channel 0.
- A logic analyser.

Procedure:

1. Build and flash the image:
   ```sh
   cmake --preset openmuppv1-debug -DMUPP_SWIM_BENCH=ON
   cmake --build --preset openmuppv1-debug
   ```
2. Connect the target to the 1 × 4 ST SWIM header of the adapter: VDD to the target supply, SWIM, GND and NRST.
3. Connect analyser channel 0 to the SWIM line at the target, and channel 1 to NRST. Use a sample rate of 25 MS/s or more. Set the trigger to the falling edge of NRST.
4. Open the debug log: the CDC port or the debug UART (see [debug-log.md](debug-log.md)).
5. Record one test. Export the digital data as CSV, and decode it:
   ```sh
   python3 tools/analysis/swim_frames.py <export>.csv
   ```

Expected result:

| Item | Expected |
|---|---|
| Entry sequence | 1316.7 µs low, 4 periods at 750 Hz, 4 periods at 1500 Hz, as in [Activation](#activation) |
| Sync frame | About 16 µs low (128 periods of the SWIM clock) |
| Frames | The decoder shows `LS ROTF ack=1 n=1 addr=0x007f80`, `LS WOTF ack=1 n=1 addr=0x007f80 data=b0` and `HS ROTF ack=1 n=1 addr=0x007f80`. The `HS ROTF` byte has `HS` (bit 4) set. |
| Probe bits, low speed | A bit is 2.8 µs (22 periods). A 1 is about 0.38 µs low, a 0 is about 2.4 µs low. |
| Probe bits, high speed | A bit is 1.27 µs (10 periods). A 1 is about 0.38 µs low (3 periods), a 0 is about 0.89 µs low (7 periods). |
| Target bits, high speed | A bit is about 1.25 µs. A 1 is about 0.24 µs low (2 periods), a 0 is about 1.0 µs low (8 periods), as in [Bit format](#bit-format). |
| Gaps | The next probe bit falls one bit time (2.75 µs at low speed, 1.27 µs at high speed) or more after the falling edge of each target ACK. The line has no short pulse at the release of the probe. |
| Debug log | `SWIM bench: enter 0, sync <cycles> cycles, ROTF 0, SWIM_CSR 0x<value>, WOTF HS 0, HS ROTF 0, SWIM_CSR 0x<value>`. 0 is `Ok`. The sync is about 2300 cycles at 144 MHz. |

The status numbers are those of `swim::SwimStatus`: 0 `Ok`, 1 `NoSync`, 2 `NoResponse`, 3 `Nack`, 4 `InvalidArgument`.

On a target without an NRST pin, `SWIM_CSR` keeps its value from one test to the next.
The entry sequence sets only `HS` to 0. Thus the low-speed `ROTF` reads `a2` on the STM8L050J3, and the high-speed `ROTF` reads `b2`.

## ST-Link processor

`src/protocol/stlink/StLinkSwimProcessor.h` decodes the ST-Link commands of [Commands](#commands) and follows the rules of [Firmware behaviour](#firmware-behaviour).
It does not use USB directly. The transport gives each OUT packet to `submit()` and sends the reply of `reply()`.
The main loop calls `runNext()`. Each call runs one command, or one frame of a command that runs.
Thus the processor replies to a `READSTATUS` between two frames, with the status `01` and the bytes done.
The processor uses the SWIM engine through `SwimPort` (`src/protocol/stlink/SwimPort.h`). `EngineSwimPort` connects the two.

| Item | Rule |
|---|---|
| `GET_VERSION` | V2, JTAG 0, SWIM 7, and the USB ID that the transport gives to the processor |
| `READMEM` | `ROTF` frames of 128 bytes into the read buffer of 6144 bytes |
| `WRITEMEM` | The data waits in the read buffer. A `WOTF` frame of up to 255 bytes starts when its data is in the buffer. Thus the frames start before the end of the data phase, and a write needs no other buffer. |
| A new command | A command other than `READSTATUS` stops the command that runs. |
| Status `04` | The target does not answer: no sync frame, no ACK, no data bit, or NACK until the time limit of the engine |
| Status `05` | A command before `ENTER`, another function owns the target pins, or a length of more than 6144 bytes |
| Unknown commands | No reply, no action. `GET_TARGET_VOLTAGE` is one of them, because the JTAG version is 0. |
| USB reset | `hostGone()`: as `EXIT`. The command, the reply and the data phase are dropped. |

The status codes `04` and `05` are an OpenMUPP decision. No capture shows the codes of the real probe for these cases (see [Open questions](#open-questions)).

The host tests (`tests/TestStLinkSwim.cpp`) run the processor on the SWIM engine and the mock STM8 target.
They check the replies, the status while a command runs, the read buffer, the write stream, the target pins and the errors.
They also replay the [reference transcripts](#reference-transcripts) and the USB captures of the real probe.

## USB interface of the probe

The ST-Link interface of the probe is interface 0 with bulk IN `0x81` and bulk OUT `0x02`, as on the ST-Link/V2 (see [USB interface](#usb-interface)).
Only a board with the SWIM wire has it. Today this is the OpenMUPP v1.
The interface is in two images:

- The `swim` personality (`MUPP_PERSONALITIES=swim`, preset `openmuppv1-swim`).
- The `cmsis-dap` personality with `MUPP_CMSIS_DAP_SWIM=ON`. On the OpenMUPP v1, this option is on by default.

[CMake](cmake.md#cmake-options) describes the options.

### Layout of the `swim` personality

The `swim` personality is a full-speed device with the USB ID `1209:0002`.

| Interface | Function | Endpoints |
|---|---|---|
| 0 | ST-Link SWIM (vendor class `0xFF`) | bulk IN `0x81`, bulk OUT `0x02`, 64 bytes |
| 1-2 | CDC-ACM serial port with IAD | notification `0x87`, OUT `0x04`, IN `0x84` |

The notification endpoint of the serial port is `0x87`, because `0x81` is the ST-Link IN endpoint.
The MS OS 2.0 descriptors give WinUSB to interface 0.

With `MUPP_SWIM_ST_USB_ID=ON`, the device has the USB ID of the ST-Link/V2 (`0483:3748`) and only interface 0.
It has no serial port and no BOS descriptor, as the ST-Link/V2.
The ST Windows driver, stm8flash and `interface/stlink.cfg` of OpenOCD then find the probe.
This image is for personal use only. Do not publish it.

### Layout of the `cmsis-dap` personality with SWIM

With `MUPP_CMSIS_DAP_SWIM=ON`, the ST-Link interface is interface 0. The other interfaces move up by one:

| Interface | Function | Endpoints |
|---|---|---|
| 0 | ST-Link SWIM | bulk IN `0x81`, bulk OUT `0x02` |
| 1 | CMSIS-DAP v2 | OUT `0x03`, IN `0x82`, SWO `0x86` |
| 2-3 | CDC-ACM serial port with IAD | notification `0x87`, OUT `0x04`, IN `0x84` |
| 4 | CMSIS-DAP v1 (HID) | OUT `0x05`, IN `0x85` |

- The CMSIS-DAP endpoints do not change. IN `0x82` and the ST-Link OUT `0x02` use the two directions of the endpoint number 2.
- OpenOCD and probe-rs find CMSIS-DAP v2 by the interface string. They read the endpoints from the descriptors.
- The MS OS 2.0 descriptors give WinUSB to interface 0 and to interface 1.
- At high speed, the bulk endpoints of the ST-Link interface have 512 bytes.
- The CMSIS-DAP OUT endpoint has one buffer, not two. The USB packet memory of the CH32V307 has 4096 bytes, and the second buffer does not fit.
- `MUPP_AVR_USB_ID=medbg` needs interface 0 for the HID interface. Thus CMake stops when this option and `MUPP_CMSIS_DAP_SWIM` are both on.

The ST-Link interface and the CMSIS-DAP interfaces share the target pins (`protocol/TargetPinOwner.h`).
The first interface that drives the pins owns them. `ENTER` gets the status `05` when another interface owns the pins.

### USB function

`src/usb/StLinkSwimFunction.h` connects the [ST-Link processor](#st-link-processor) to the endpoints:

- Each OUT packet goes to `submit()`. The OUT endpoint sends NAK while the processor takes no packet.
- The main loop runs one command or one frame, then delivers the USB events. Thus a `READSTATUS` gets its reply while a `READMEM` runs.
- Each reply is one IN transfer, without a zero-length packet.
- A USB reset or a deconfiguration calls `hostGone()`.

### Host configuration

| Image | VID:PID | OpenOCD config |
|---|---|---|
| `swim` | `1209:0002` | `etc/openocd/openmupp-swim.cfg` |
| `cmsis-dap` with SWIM | `1209:0001` | `etc/openocd/openmupp-swim.cfg` |
| `swim` with `MUPP_SWIM_ST_USB_ID=ON` | `0483:3748` | `interface/stlink.cfg` |

Example:

```sh
openocd -f etc/openocd/openmupp-swim.cfg -f target/stm8s003.cfg
```

stm8flash finds only the USB IDs of ST. Use the image with `MUPP_SWIM_ST_USB_ID=ON` for stm8flash.

The serial number of the probe is the chip UID as 24 hexadecimal characters, for example `DCC88CADF85060C739E339E3`.
stm8flash does not compare `-S` with this text. It compares `-S` with the hexadecimal codes of the characters, in upper case.
The reason is that the real ST-Link/V2 has binary bytes in its serial number, and stm8flash shows them as hexadecimal.
Thus for the probe above, give the 48-character value:

```sh
stm8flash -L
stm8flash -c stlinkv2 -S 444343383843414446383530363043373339453333394533 -p stm8l050j3 -r flash.bin
```

`stm8flash -L` shows the value to give with `-S`.
stm8flash reads a maximum of 31 characters of the serial number, thus it reads all 24 characters of the probe serial number.
OpenOCD compares `adapter serial` with the serial number text. Use `adapter serial DCC88CADF85060C739E339E3`.

The host tests (`tests/TestStLinkSwimUsb.cpp`, binary `mupp-swim-tests`) check the descriptors of both layouts.
They also run OpenOCD sequences through the USB function on the fake USB controller of libArT.
The CMSIS-DAP USB tests (`tests/TestCmsisDap.cpp`) run again in this binary, with the layout with SWIM.

## Hardware test of the OpenMUPP v1

Date: 2026-12-15. Firmware: `dev` at `2c66a59`.

Equipment:

- An OpenMUPP v1 with the pin header adapter. The target is on the 1 × 4 ST SWIM header.
- An STM8L050J3 (SO8 package) on a breadboard, with an external 3.3 V supply. The target supply of the probe is off.
- OpenOCD `0.12.0+dev-01707-gf7037392b` with `etc/openocd/openmupp-swim.cfg` and `target/stm8l.cfg`.
- stm8flash `b2b5818`, pyOCD, probe-rs.
- A logic analyser on the SWIM line, and the decoder `tools/analysis/swim_frames.py`.

The STM8L050J3 has no NRST pin. Thus this test does not examine NRST, and NRST of the probe is not connected.
OpenOCD uses `reset_config none`, and `reset halt` uses the SWIM `SRST` command.

OpenOCD settings for the STM8L050J3 (8 KB flash, 256 bytes of data EEPROM at `0x1000`):

```sh
openocd -f etc/openocd/openmupp-swim.cfg \
  -c "set FLASHEND 0x9fff; set EEPROMSTART 0x1000; set EEPROMEND 0x10ff" -f target/stm8l.cfg \
  -c "reset_config none" -c "adapter speed 800"
```

When more than one probe is connected, add `-c "adapter serial <serial number>"` after the first `-f`.

`adapter speed 363` gives low speed. `adapter speed 800` gives high speed: OpenOCD sets `HS` in `SWIM_CSR`.
The stm8 target of OpenOCD has no flash bank. Thus `flash write_image` does not exist for it. `load_image` writes the flash, and `verify_image` compares it.

Results:

| Test | Image | Result |
|---|---|---|
| OpenOCD `init`, `halt`, `reg`, `mdb`, `mwb` (RAM) | `cmsis-dap` with SWIM | Pass at both speeds |
| OpenOCD `load_image` and `verify_image` of an sdcc program (54 bytes) | `cmsis-dap` with SWIM | Pass at both speeds |
| OpenOCD `reset halt`, `step`, hardware breakpoint, `resume`, `halt` | `cmsis-dap` with SWIM | Pass at both speeds. The program counter stops at the breakpoint. A counter in RAM increases between two halts. |
| OpenOCD data EEPROM write with `mwb`, read back, write back the old value | `cmsis-dap` with SWIM | Pass at both speeds |
| Frame speed on the wire | `cmsis-dap` with SWIM | 363 kHz: all 365 frames at low speed. 800 kHz: one low-speed frame (the `WOTF` that sets `HS`), then 371 frames at high speed. No NACK. |
| GDB server of OpenOCD: `?`, `g`, `m`, `M`, `Z1`, `c`, `z1`, `D` | `cmsis-dap` with SWIM | Pass. The test used a GDB remote protocol client in Python, because no GDB with STM8 support was available. |
| SWIM and CMSIS-DAP at the same time: SWIM first | `cmsis-dap` with SWIM | Pass. While OpenOCD has the SWIM interface, `DAP_Connect` replies port 0. After OpenOCD ends, `DAP_Connect` replies SWD. |
| SWIM and CMSIS-DAP at the same time: CMSIS-DAP first | `cmsis-dap` with SWIM | Pass. While the CMSIS-DAP interface owns the pins, OpenOCD stops with `stlink_swim_enter_failed`. After `DAP_Disconnect`, OpenOCD connects. |
| CMSIS-DAP v2 on interface 1 | `cmsis-dap` with SWIM | Pass. probe-rs shows `1209:0001-1`. pyOCD and OpenOCD `interface/cmsis-dap.cfg` find the probe. |
| SWIM and the serial port at the same time | `swim` | Pass. The OpenOCD tests above pass at both speeds while a host writes to the serial port (126 KB in 25 s, no write timeout). No loopback was connected, so the test does not examine the data on the UART pins. |
| stm8flash `-c stlinkv2`: read, write, verify 8 KB of flash, read the data EEPROM | `swim` with `MUPP_SWIM_ST_USB_ID=ON` | Pass |
| stm8flash `-S` with the hexadecimal serial number | `swim` with `MUPP_SWIM_ST_USB_ID=ON` | Pass |
| stm8flash speed | `swim` with `MUPP_SWIM_ST_USB_ID=ON` | The target has `HSIT` = 1 (`SWIM_CSR` = `a3`). stm8flash writes `b3` and sends `SPEED`. Then all 64 `ROTF` frames of a flash read are at high speed. No NACK. |
| Interface claim of `mupp` (`mupp status`) on Linux | `cmsis-dap` with SWIM | Pass |

Not tested:

- NRST, and the status codes and the reset behaviour that need NRST. The target has no NRST pin.
- Windows enumeration (WinUSB on both interfaces). No Windows computer was available.
- The interface claim of `mupp` on Windows and macOS.
- SWIM clocks other than about 8 MHz, and other STM8 devices.

The tests found two faults of the wire. Both are fixed (see [Wire of the OpenMUPP v1](#wire-of-the-openmupp-v1)):

- The [bench test](#bench-test) found that the capture did not see the sync frame of the target.
- This test found that an interrupt before the request enable of the release made a transfer fail. With OpenOCD on the `swim` image, 9 of 10 connections failed.

## Wire protocol (UM0470)

### Line

The SWIM line is open drain, with an external pull-up. The target sinks 8 mA.
The rise time must be less than one sample period (100 ns ±4 % at a 10 MHz SWIM clock).

### SWIM clock

After the activation, the HSI (high-speed internal RC oscillator) is 16 MHz and the SWIM clock is HSI/2 = 8 MHz.
Some STM8 devices have `CLK_SWIMCCR` (product dependent address, `0x50cd` in UM0470). With `SWIMCLK` = 1, the SWIM clock is not divided by 2. UM0470 does not recommend it.
The timing table of UM0470 (Table 3) uses a SWIM clock of 10 MHz.

### Activation

1. Optional: NRST low. The SWIM can become active while NRST is low.
2. SWIM low for 16 µs.
3. Four pulses at 1 kHz, then four pulses at 2 kHz. The target detects the ratio of the two frequencies, so the frequency of the LSI (low-speed internal RC oscillator) does not matter. The sequence starts and ends with the line high.
4. The HSI starts. The target sends a sync frame: 128 SWIM clock periods low (16 µs at 8 MHz). An advanced host can measure the HSI with this frame.
5. The host keeps the line high for at least 300 ns.
6. The host writes `0xa0` to `SWIM_CSR` (`SAFE_MASK`, `SWIM_DM`).
7. The host releases NRST. The option bytes load. The host waits 1 ms.
8. The CPU is stalled, the SWIM clock is 8 MHz, and the wire is at low speed.
9. After the HSI trim, a communication reset gives a more accurate sync frame.

If the application uses the SWIM pin as an I/O, the host must hold NRST low during the entry sequence.

The real ST-Link/V2 sends a different entry sequence (capture `openocd-connect-cold`):

1. The line is low for 1316.7 µs.
2. Four periods at 750 Hz: 666.7 µs high, 666.7 µs low.
3. Four periods at 1500 Hz: 333.3 µs high, 333.3 µs low. The probe then releases the line.
4. The target starts the sync frame 31.4 µs after the last rising edge. The sync frame is 16.13 µs low: 128 periods of a 7.94 MHz SWIM clock.
5. The host sends the first `WRITEMEM` after `ENTER_SEQ` is OK. Thus the gap to the first frame depends on the poll interval of the host: 6.3 ms with OpenOCD, 0.9 ms with stm8flash.

When the SWIM is already active, the target sees each long low of the entry sequence as a communication reset.
It replies to each one with a sync frame (capture `openocd-connect-warm`).

### Bit format

A bit is "return to zero": each bit starts with a low time.

| Speed | Periods for each bit | Bit 0 | Bit 1 | Receiver decodes 1 | Receiver decodes 0 |
|---|---|---|---|---|---|
| Low | 22 (2.75 µs at 8 MHz) | 20 low, 2 high | 2 low, 20 high | ≤ 8 samples low | ≥ 9 samples low |
| High | 10 (1.25 µs at 8 MHz) | 8 low, 2 high | 2 low, 8 high | ≤ 4 samples low | ≥ 5 samples low |

The target sends with its own clock. Thus the probe measures the low time of each bit and does not sample at fixed times.

Table 3 of UM0470 (SWIM clock 10 MHz):

| Parameter | Min | Max |
|---|---|---|
| Fall time | | 50 ns |
| Rise time | | 96 ns |
| Low time of bit 0, high speed | 768 ns | 832 ns |
| Low time of bit 0, low speed | 1.6 µs | 2.4 µs |
| Low time of bit 1, high speed | 192 ns | 208 ns |
| Low time of bit 1, low speed | 150 ns | 250 ns |
| Time high between 2 bits | > 0 | |
| Time between 2 frames | 0 | |

The high speed is allowed only when `HSIT` in `SWIM_CSR` is 1 (the option bytes are loaded).

### Frames

Host to target, command:

| Field | Bits | Sent by |
|---|---|---|
| Header | 1, value 0 | Host |
| Command `b2..b0` | 3 | Host |
| Parity | 1, XOR of the command bits | Host |
| ACK | 1: 1 = ACK, 0 = NACK | Target |

Host to target, data byte (count, address, WOTF data): header 0, 8 data bits (MSB first), parity, ACK from the target.

Target to host, data byte (ROTF data): header 1, 8 data bits, parity, ACK from the host.

The header bit arbitrates when the host and the target start at the same time. The host header is 0, so the host wins.
The receiver sends NACK on a parity error, or when it is not ready.

### Commands

| Command | Code | Format |
|---|---|---|
| `SRST` | `000` | Command only. It resets the system only when `SWIM_DM` is 1. |
| `ROTF` | `001` | Command, `N` (1 to 255), address `E`, `H`, `L`, then `N` data bytes from the target |
| `WOTF` | `010` | Command, `N` (1 to 255), address `E`, `H`, `L`, then `N` data bytes from the host |
| Reserved | `011`, `1xx` | |

- ROTF: when the host sends NACK for a data byte, the target sends the same byte again.
- WOTF: when the target has not written byte `i`, byte `i+1` gets a NACK. The host sends byte `i+1` again until it gets an ACK.
  If the last byte is not written when the next command comes, the next command gets a NACK and the target ignores it.
- A new host command cancels a pending command, except a pending WOTF.
- When `SWIM_DM` is 0, ROTF and WOTF can access the SWIM registers only.

### Communication reset

The host holds the line low for 128 SWIM clock periods. The target resets its state machine when the line is low for more than 64 periods.
The reset sets `HS` = 0. The target then sends the sync frame (128 periods low).

### `SWIM_CSR` (`0x7f80`)

| Bit | Name | Function |
|---|---|---|
| 7 | `SAFE_MASK` | 1: mask the internal reset sources, the watchdog too |
| 6 | `NO_ACCESS` | Read only. 1: the bus is not accessible (HALT, WFI or readout protection) |
| 5 | `SWIM_DM` | 1: ROTF and WOTF can access all memory, and `SRST` resets the system |
| 4 | `HS` | 1: high-speed bit format. The change occurs when the wire is idle. |
| 3 | `OSCOFF` | 1: the HSI stops in Halt mode. A falling edge on the line starts it again. |
| 2 | `RST` | 1: `SRST` also resets the SWIM. The SWIM goes back to the off state. |
| 1 | `HSIT` | Read only. 1: the HSI is trimmed and the high speed is allowed |
| 0 | `PRI` | 1: the SWIM has priority on the bus and stalls the CPU |

The CPU registers are at `0x7f00` to `0x7f0a` (A, PCE, PCH, PCL, XH, XL, YH, YL, SPH, SPL, CC). A write is committed only when the CPU is stalled.

## Differences between the sources

| Item | UM0470 | OpenOCD comment | Capture of the real ST-Link/V2 |
|---|---|---|---|
| Entry sequence | 16 µs low, 4 pulses at 1 kHz, 4 pulses at 2 kHz | "1.3ms low then 750Hz then 1.5kHz" | 1.32 ms low, 4 periods at 750 Hz, 4 periods at 1500 Hz |
| Communication reset | Host 128 periods low (16 µs at 8 MHz). The target replies with 128 periods low. | "swim is pulled low for 16us, reply is 64 clks low" | Host 16.6 µs low. The target replies with 16.1 µs low (128 periods). |
| `GEN_RST` | | "nrst is pulled low for 50us". stm8flash and the OpenOCD reset fallback use it as the SWIM `SRST`. | The SWIM `SRST` command frame. NRST does not change. |

The ratio of the entry frequencies is 2 in all sources, so the target accepts both sequences.
The firmware follows the real probe.

## Reference transcripts

The files `tests/replay/stlink-swim-*.trace` hold the USB transfers of the host sequences above.
They come from the host sources. The replies are those that OpenMUPP will send, with a mock target.
The connect part of the OpenOCD traces has the same commands as the capture `openocd-connect-cold`.
The stm8flash trace takes `HSIT` = 1 and an erased block. Thus it has the high-speed path and fast block programming, which the captures do not have.
At high speed, `SWIM_CSR` reads `b3` (`HS` set). Thus stm8flash writes `b7` for the reset at the end.

The files `tests/replay/stlink-swim-capture-*.trace` hold the USB transfers of the [captures](swim-captures/README.md), from `tools/analysis/usbpcap/stlink.py --trace`.
The replies in them are those of the real probe.

The replay (`tests/TestStLinkSwim.cpp`) has these rules:

- Before each `READMEM`, the replay loads the data of the `READBUF` reply into the mock target. Thus the trace gives the data of the target.
- A `READSTATUS` with a busy reply (`01`) runs no frame before it. The replay checks byte 0 only, because the bytes done depend on the time.
  Before a `READSTATUS` with another reply, the command that runs ends. The replay then checks all bytes.
- `GET_CURRENT_MODE`: the replay checks the mode byte only. The mode `01` of the real probe matches `00` (see [Firmware behaviour](#firmware-behaviour)).

| File | Content |
|---|---|
| `stlink-swim-openocd-connect.trace` | OpenOCD connect, one poll, shutdown |
| `stlink-swim-openocd-memory.trace` | OpenOCD read of 6144 bytes, write of 100 bytes, later speed change, reconnect |
| `stlink-swim-stm8flash-write.trace` | stm8flash connect, one flash block write, close |
| `stlink-swim-capture-<name>.trace` | The USB transfers of the capture `<name>` |

## Decoders

Two scripts decode the captures:

| Script | Input | Output |
|---|---|---|
| [tools/analysis/usbpcap/stlink.py](../tools/analysis/usbpcap/stlink.py) | A `usbmon` pcapng and the USB device address | One line for each transfer with the command name. `--trace` prints the format of `tests/replay`. `--commands` prints only the commands, for a compare with a trace. |
| [tools/analysis/swim_frames.py](../tools/analysis/swim_frames.py) | A Saleae Logic 2 digital CSV export of the SWIM line | The long low pulses and one line for each `SRST`, `ROTF` and `WOTF` command, with the count, the address and the data. The decoder removes pulses shorter than 50 ns (ringing on the line). |

## Open questions

The [captures](swim-captures/README.md) answer these questions:

| Question | Answer |
|---|---|
| The version reply of the real probe | `20 07 83 04 48 37`: ST-Link version 2, JTAG version 0, SWIM version 7. OpenMUPP reports the same versions. |
| The mode before `ENTER` and after `EXIT` | `00` after a power cycle, `01` after `DFU_EXIT` or `EXIT`. See [Firmware behaviour](#firmware-behaviour). |
| Does `ENTER_SEQ` write `SWIM_CSR`? | No. The hosts write it. |
| Does `SPEED` write `HS`? | No. OpenOCD writes `HS` before `SPEED`. stm8flash sends `SPEED` only when `HSIT` is 1. |
| The meaning of the status bytes 1 to 3 | The number of bytes done, 24-bit little-endian |
| The entry sequence and the communication reset | See [Differences between the sources](#differences-between-the-sources) |
| `GEN_RST` on the wire | The SWIM `SRST` command frame |
| The reply of `READ_CAP` for SWIM version 7 | `00 01 02 07 00 00 00 00` |

The [hardware test](#hardware-test-of-the-openmupp-v1) answers this question for OpenMUPP:

| Question | Answer |
|---|---|
| The stm8flash high-speed path with `HSIT` = 1 | stm8flash reads `SWIM_CSR` = `a3`, writes `b3` (`HS` = 1) and sends `SPEED`. OpenMUPP then reads the flash at high speed. No capture of the real probe shows this path. |

These questions are still open. The target of the captures has no NRST pin, so a target with NRST (for example the STM8S003) must answer them:

1. The status codes when the target does not answer.
2. The behaviour of the real probe after `RESET` at high speed.
3. The rise time of the line. The analog data of the captures (3.125 MS/s) is too slow to measure it.
