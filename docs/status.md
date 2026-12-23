# Status

This document lists the functions of the firmware and the state of the hardware tests.
The main target is the OpenMUPP v1 probe board (CH32V307, see [OpenMUPP v1 probe board](boards.md#openmupp-v1-probe-board)).
The firmware also builds for the boards in [Other boards](../README.md#other-boards) of the README.
The project developed and tested most functions on these boards before OpenMUPP v1 was available.

## OpenMUPP v1

The firmware has these functions on OpenMUPP v1:

- The board definition has the pins of the level shifters, the power functions and the ID dividers. The start-up sets these pins to a safe state.
- The debug engines and the UART bridge reach the target through the level shifters. Each engine runs a connect self-test on TCK and TDI when it starts.
- The firmware switches the target supply at 3.3 V or 5 V.
  It refuses 5 V when `+5V` is below 4.4 V or above 5.5 V.
  On a power fault, it turns the supply off and reports the fault (see [Target power on OpenMUPP v1](boards.md#target-power-on-openmupp-v1)).
- It reads the adapter ID and the board ID.
  It refuses the target on an adapter fault or an unknown board revision. The state LED is then continuously on.
- USB runs at high speed (480 Mbit/s) in the CMSIS-DAP image.
- The DFU bootloader `openmupp-bootloader` writes the `app-8k` image with `dfu-util` (see [OpenMUPP v1: DFU bootloader](firmware-update.md#openmupp-v1-dfu-bootloader)).
- `tools/mupp_probe.py` starts the bootloader (`switch bootloader`) and resets the probe (`reset`).
- The UART bridge uses UART7 with DMA. It has a single-wire mode on the TX line (see [Single-wire mode](uart-bridge.md#single-wire-mode)).
- A Debug build sends the debug log to UART5 (see [Debug log](debug-log.md#debug-uart)).
- A host control (`ID_DAP_Vendor5`) sets VPP for the hardware test (see [VPP control](cmsis-dap.md#vpp-control)). The AVR and PIC high-voltage protocols do not use VPP yet.
- The CMSIS-DAP image connects to 2-pin cJTAG targets (IEEE 1149.7 OScan1) on TCK and TMS/SWDIO. The JTAG wire mode is 4-wire, cJTAG or auto, and the probe can store it (see [cJTAG](cmsis-dap.md#cjtag)).
- An ST-Link interface in SWIM mode programs and debugs STM8 targets. It is in the CMSIS-DAP image and in the `swim` personality (see [swim.md](swim.md#usb-interface-of-the-probe)).

## Personalities

The Versaloon and CMSIS-DAP images have these functions:

- They set up the board and show the target power, the command activity and the USB state on the LEDs.
- They enumerate as a USB composite device: one debug interface and a CDC-ACM serial port.
- They bridge the serial port to the UART.
  The bridge continues to run during long JTAG and SWD commands.
- A host request starts the bootloader in the `app-8k` image (see [Start the bootloader](firmware-update.md#start-the-bootloader)).
  On the STM32F1 boards, the key at a reset also starts it.
  On OpenMUPP v1, the key is on BOOT0: the key at a reset starts the ROM ISP bootloader of WCH.

The Versaloon personality has the USB identity of the original Versaloon firmware:

- It receives Versaloon commands and replies to the common commands, for example `GET_INFO`.
- It runs the `USB_TO_ALL` command of OpenOCD, with the `INFO`, `DELAY`, `GPIO`, `JTAG_RAW`, `SWD` and `POWER` blocks. OpenOCD controls SRST and TRST through the `GPIO` block.
- It shifts JTAG bits through the `JTAG_RAW` block, with a fixed TCK frequency or with adaptive clocking (RTCK).
  The Mini and the CH32V307 boards have a fast path with SPI and DMA, up to 9 MHz TCK.
  The other bits and speeds use GPIO bit-bang.
  On the CH32V307, the fast path needs a link from TCK (PB13) to PC10 (see [JTAG fast path](usb-device.md#jtag-fast-path)).
  OpenMUPP v1 has this link on the board, through R10. With a resistor as the link, JTAG-DP transfers fail on the YD-CH32V307VCT6 ([issue #16](https://github.com/OpenMUPP/OpenMUPP/issues/16)).
- It runs SWD transfers with GPIO bit-bang through the `SWD` block, at the SWCLK frequencies of the OpenOCD `vsllink` driver.
- It switches the 3.3 V target supply through the `POWER` block, and replies the target voltage to `GET_TVCC`. It refuses to switch on a target that has its own supply.

The CMSIS-DAP personality is a CMSIS-DAP v2 probe:

- It runs SWD and JTAG transfers, and `DAP_TransferAbort` during a transfer command.
- It switches the target supply (3.3 V, and 5 V on OpenMUPP v1) and reads the target voltage with `ID_DAP_Vendor2`, with the protections of the `POWER` block (see [cmsis-dap.md](cmsis-dap.md#target-power)).
- It has a RISC-V bridge: the JTAG port can be an emulated RISC-V DTM on the WCH debug wire (see [RISC-V DTM bridge](cmsis-dap.md#risc-v-dtm-bridge)).
- On the CH32V307 boards, it captures SWO in UART mode and in Manchester mode with `DAP_SWO_Data` or the SWO trace endpoint (see [cmsis-dap.md](cmsis-dap.md#swo-commands)). The `DAP_UART_*` commands can take the UART from the CDC-ACM serial port (see [cmsis-dap.md](cmsis-dap.md#uart-commands)).
- On the CH32V307 boards, its HID interface has the AVR commands of the Microchip EDBG tools (`MUPP_CMSIS_DAP_AVR`): ISP programming, debugWIRE programming and debug, JTAG programming, and JTAG debug with hardware breakpoints, software breakpoints and data breakpoints (see [avr.md](avr.md)).

A multi image has more than one personality, for example CMSIS-DAP and WCH-Link.
A switch command, the switch request on EP0 or the key selects the next personality, and a flash page stores it.

The WCH-Link personality is a WCH-LinkE in RISC-V mode:

- It reads and writes the memory of a CH32V003 (one wire), a CH32V006 (one wire) and a CH32V20x (two wires), and it erases, programs, protects and unprotects the flash.
- It has no serial port and no UART bridge. Only a board with a debug UART has a debug log.
- A multi image can have it. The switch commands of the other personalities, the switch request on EP0 and the key switch to it. The switch request on EP0 and the key switch from it.

## Hardware test status

### OpenMUPP v1

These tests passed on OpenMUPP v1 with the `openmuppv1-cmsis-dap` image:

- USB at high speed.
- The board ID and the adapter ID: the Arm adapter reads as adapter ID 6, and the pin-header adapter reads as adapter ID 8. `tools/mupp_probe.py adapter` shows them.
- The target supply at 3.3 V and at 5 V. On a USB port with `+5V` at about 5.8 V, the firmware refuses 5 V and the supply stays as it was. The blue LED shows the target voltage.
- The UART bridge against a second OpenMUPP v1: 115200 baud, 1 Mbaud and 6 Mbaud, with 8N1, 8E1 and 7O1, in both directions, with no errors.
- SWD to an STM32F103 target, also after `tools/mupp_probe.py reset`.
- SWD to an STM32L476 target at 1.8 V through the level shifters (SWDIO, SWCLK).
- JTAG through the level shifters (TCK, TMS, TDI, TDO) on the Arm adapter, on 2026-12-01:
  - The target was an STM32F103 (high density) at 3.3 V.
  - OpenOCD at 1000, 4500 and 9000 kHz: scan chain, halt, step, a hardware breakpoint, resume, a 16 KiB RAM write and verify, and a 64 KiB flash read. It also wrote, verified and read back a random 32 KiB image.
  - `tools/hwtest/pyocd_jtag_test.py` at 1, 4.5 and 9 MHz: all checks passed, also the error replies of `DAP_JTAG_IDCODE` and `DAP_JTAG_Configure`.
- The TCK link of the JTAG fast path on the board (R10, PB13 to PC10, [issue #16](https://github.com/OpenMUPP/OpenMUPP/issues/16)): the pyOCD `DAP_Transfer` checks passed at 9 MHz. The AVR JTAG test at `-B 4MHz` also used the fast path (see below).
- JTAG and TRST on a Raspberry Pi 2 Model B (BCM2836, 4 Cortex-A7 cores) at 3.3 V, on the Arm adapter, on 2026-12-03:
  - OpenOCD with `target/bcm2836.cfg` at 500, 1000, 4000 and 9000 kHz: it examined the four cores, and it did halt, step and resume of cpu0 and 200 APB-AP reads at each speed.
  - A TRST pulse from `DAP_SWJ_Pins` reset the TAP from BYPASS to IDCODE. The read-back of nTRST showed low and high.
- The nRESET path: `DAP_SWJ_Pins` pulls nRESET low through Q1, and the read-back shows low and, after the release, high. OpenOCD `reset halt` with `reset_config srst_only` halted the core.
  The line rises slowly. A read directly after the release still showed low with the STM32F103 board. Thus the host must use the wait field of `DAP_SWJ_Pins`.
- SWO on a Nucleo-F401RE target at 3.3 V ([issue #5](https://github.com/OpenMUPP/OpenMUPP/issues/5)):
  - UART mode from 10 kbaud to 9 Mbaud, with `DAP_SWO_Data` and the SWO trace endpoint: no lost lines.
  - Manchester mode at 250 and 500 kbit/s with `DAP_SWO_Data` and the trace endpoint, and with OpenOCD at 50, 250 and 500 kbit/s: no lost lines.
  - The host tools OpenOCD and pyOCD at 1 Mbaud in UART mode: no lost lines. probe-rs decoded the capture, with one bad spot near the start.
- SWO at 1.8 V through the level shifter (TDO net, U4), in UART mode at 9 Mbaud ([issue #167](https://github.com/OpenMUPP/OpenMUPP/issues/167)).
  With the SWD test at 1.8 V (U3, U5), the three debug level shifters (U3, U4, U5) passed at 1.8 V.
  A JTAG test at 1.8 V adds only the timing margin of the round trip from U3 to U4 (up to 34 ns) at 9 MHz TCK.
- The VPP driver ([issue #154](https://github.com/OpenMUPP/OpenMUPP/issues/154)):
  - The levels 5.5 V, 12 V and 14 V agree with a meter.
  - The gate: VPP stays off with no adapter, with the Arm adapter (adapter ID 6), and on an adapter fault.
  - The adapter limits: adapter ID 13 accepts 12.5 V and refuses 12.6 V. Adapter ID 15 accepts 13.5 V and refuses 13.6 V.
  - The loads 11 kΩ and 220 Ω, and the current limit (about 15.5 mA).
  - VPP goes off at a USB bus reset and at a probe reset.
- AVR ISP and AVR JTAG programming with avrdude 8.3 on an ATmega2560 (Arduino Mega 2560, 16 MHz) at 5 V, on 2026-12-11:
  - ISP: signature, fuses and lock bits at `-B 125kHz`. A read of the flash (256 KiB) and the EEPROM (4 KiB) at `-B 125kHz` and `-B 2MHz`. An erase, write and verify of random data at `-B 2MHz`. The old flash and EEPROM were written back.
  - JTAG: connect, signature, fuses and lock bits at `-B 125kHz`. A read of the flash and the EEPROM at `-B 125kHz`, `-B 1MHz` and `-B 4MHz`. An erase, write and verify of random data at `-B 4MHz`. All reads agree with the ISP reads.
  - The target had its own supply. The JTAG test passed again with the target on the 5 V target supply of the probe. The supply stayed on through all avrdude sessions, with no fault.
  - The host must send `ID_DAP_Vendor2` with the level 5000 mV to select 5 V. `tools/mupp_probe.py power on` switches only 3.3 V.
- The state LED while the firmware refuses the target ([PR #161](https://github.com/OpenMUPP/OpenMUPP/pull/161)): with pin 16 of the adapter connector shorted to GND, the red LED is on.
- `tools/mupp_probe.py switch bootloader`: the probe enumerates as `OpenMUPP Bootloader` with the same serial number.
  The tool waits for the DFU bootloader and found it on two probes before `dfu-util` wrote the firmware ([issue #160](https://github.com/OpenMUPP/OpenMUPP/issues/160)).
- The firmware update with `dfu-util -D openmupp-app-8k.bin`: the download takes about 4.4 s, the firmware starts, and a read-back with `dfu-util -U` agrees with the image ([openmupp-bootloader issue #8](https://github.com/OpenMUPP/openmupp-bootloader/issues/8)).
- The write protection of `openmupp-bootloader` and its removal with `wchisp config unprotect` ([openmupp-bootloader#17](https://github.com/OpenMUPP/openmupp-bootloader/pull/17)).
- The BOOT0 key: it starts the ROM ISP bootloader of WCH, and `wchisp` wrote a board with it.
- The one-wire RISC-V engine, through the RISC-V bridge, on the pin-header adapter (2026-12-04, firmware `v0.15.0-273-g789ae4c`).
  The target was a CH32V003 on the 3.3 V target supply of the probe.
  OpenOCD with `ch32v003-cmsis-dap.cfg` and the `ch32v` flash driver examined the hart and identified the chip (`CH32V003, chip ID 0x00300500, 16 KiB flash`).
  It wrote and verified 8 example images, and it did halt, resume, reset and memory reads.
  At the same time, the UART bridge received the serial output of the target at 115200 baud and sent data to it.
- The two-wire RISC-V engine, through the RISC-V bridge, with the same probe, firmware, adapter and supply (2026-12-04).
  The target was a CH32V208.
  OpenOCD with `ch32v20x-cmsis-dap.cfg` and the `ch32v` flash driver identified the chip (`CH32V20x, chip ID 0x2080053c, 160 KiB flash`).
  It wrote and verified 12 example images, and it did halt, resume, `reset halt`, `reset run` and memory reads.
  At the same time, the UART bridge received the serial output of the target at 115200 baud, also during a run of 190 s.

- cJTAG (2-pin OScan1) with OpenOCD, on 2026-12-14 (see [cJTAG hardware test](cmsis-dap.md#cjtag-hardware-test)):
  - A TI CC1310 LaunchPad (Cortex-M3, ICEPick-C) on TCKC and TMSC only, in `cjtag` and `auto` mode: IDCODE, halt, memory reads, and a flash program, verify and erase.
    Connect and reads passed from 5 kHz to 30 000 kHz requested. The bit-bang engine gives about 2.4 MHz TCKC at most.
  - A GigaDevice GD32VW553 (Nuclei N307, RISC-V) on 2 wires in `cjtag` and `auto` mode, and on 4 wires in `4-wire` and `auto` mode, at 1 MHz and 4 MHz: IDCODE, halt and a flash read.
    Auto mode selected the correct wire on both targets.
  - In auto mode, a reconnect to a CC1310 that is still in OScan1 showed no contention on TMSC during the 4-wire try.
  - Both targets use the command window start-up. The escape start-up failed on the GD32VW553, so it is not shown to work on hardware.
- SWIM on an STM8L050J3 at 3.3 V, on the pin-header adapter, on 2026-12-15 (see [Hardware test of the OpenMUPP v1](swim.md#hardware-test-of-the-openmupp-v1)):
  - OpenOCD at low speed and at high speed: halt, step, a hardware breakpoint, resume, RAM and data EEPROM writes, and a flash write and verify.
  - stm8flash: a read, write and verify of the 8 KB flash, and a data EEPROM read. This test used the `swim` personality with `MUPP_SWIM_ST_USB_ID=ON`.

#### Scope measurements

A scope measured these signals on OpenMUPP v1 from 2026-12-08 to 2026-12-10, in the CMSIS-DAP personality.
The scope has a bandwidth of 50 MHz. Edges near 10 ns are at the limit of this scope.

- SWD to the STM32L476 at 1.8 V, on the target side of the level shifters:
  - The edges of SWCLK and SWDIO are 7 ns to 9 ns (10 % to 90 %).
  - The overshoot of SWDIO is to about 2.55 V and −0.61 V. The probe ground leads of the scope add a part of this ringing.
  - A request of 1, 4, 10 and 24 MHz gave an SWCLK of 0.99, 3.89, 8.47 and 9.62 MHz. There were no SWD errors at all four speeds.
- SWD edges at 1.5 V: 8 ns to 9 ns. At 1.5 V, the STM32L476 stays in reset (its minimum VDD is 1.71 V), thus only the edges of the probe were measured.
- nRESET with no target: the release takes 774 ns (10 % to 90 %), and the assert takes about 11 ns.
- The VPP switch-on on pin 19 of the adapter connector, with no load, at 8 V, 12 V and 14 V:
  - Pin 19 stays at 0 V during the hold time, when `VPP_ON` and `VPP_PD` are both on. Then it goes from 0 V to VPP with no step at the run level.
  - The rise (10 % to 90 %) takes 12 µs to 17 µs, and pin 19 is in ±1 % of the level after about 41 µs.
  - The cause of the slow rise is the Miller plateau of Q2. A scope on the gate of Q2 confirmed this cause. The gate-drain charge of Q2 flows through 50 kΩ (R36 ∥ R37). A firmware change cannot make the rise faster.
  - The hold time is 199 µs to 200 µs, as the firmware requests. This needs the `delayuS()` fix of ch32v00x-system ([PR #238](https://github.com/OpenMUPP/OpenMUPP/pull/238)). Before the fix, the hold time was 99 µs.
- The VPP ripple on pin 19, with no load: 19 mV to 24 mV peak to peak. The boost converter was stable at all levels.
- A short on pin 19 through 100 Ω to 470 Ω at 12 V: the current limit held the current at about 15.5 mA, and the firmware turned VPP off after 2.0 ms to 9.3 ms (mean 5.5 ms). After each short, VPP stayed off.
  The check trips only above about 15 mA. For example, 1 kΩ at 12 V gives 12 mA, and VPP stays on.

#### Back-feed into an open VTREF

On 2026-12-11, a target with its own 5 V supply stayed connected after the removal of the `VTREF` wire.
The target lifted `VTREF` to 1665 mV through the signal lines.
The cause is a path from the target line through the pull-up on TMS (SWDIO) or TDO to `VTREF`. This path is confirmed.
With the target supply of the probe off, the only known load on `VTREF` is the sense divider (200 kΩ). Thus a current of some µA is sufficient to lift `VTREF`.
The result:

- The probe reads a target voltage of 1 V to 1.7 V that is not there, and the blue LED is on.
- The target side of the level shifters runs at this voltage, and the isolation below 100 mV does not start.
- The probe does not switch on the target supply, because it sees a target supply.

One option for the next board revision is a bleeder resistor of 10 kΩ from `VTREF` to GND. This is not decided.
A bleeder stops only a small leak. A target that drives a line high through a pull-up still lifts an open `VTREF` to about half of the target voltage.

#### Open tests

These hardware tests on OpenMUPP v1 are open:

- The remaining items of the VPP driver ([issue #154](https://github.com/OpenMUPP/OpenMUPP/issues/154)):
  - The edges on pin 19 at the switch-off and at a level change.
  - The ripple with a load of some mA on pin 19.
  - The overvoltage trip, 100 mV above the limit. This test needs fault injection.
  - VPP off at a USB suspend. The firmware uses the same path as a bus reset.
  - A decision for the next board revision: keep the slow rise of VPP, or use lower values for R36 and R37. This needs a check against the limits of the target families, for example the HVSP entry window of the AVR.
- The target signals at 1.2 V, the low end of the design range (1.2 V to 5 V).
- The rise time of nRESET after the release, with a target. The reset capacitor of the target board against the 10 kΩ pull-up probably makes it slower than with no target.
- The isolation of the target when `VTREF` is below 100 mV. The back-feed test did not reach it (see [Back-feed into an open VTREF](#back-feed-into-an-open-vtref)).
- The output read-back taps of TCK, TDI and `AUX1` (PC6, PC7, PC8).
- The `AUX1` and `AUX2` outputs. No protocol uses them yet.
- RTCK. Only the Versaloon personality uses it. A Raspberry Pi 2 is wired for this test.
- The single-wire mode of the UART ([issue #151](https://github.com/OpenMUPP/OpenMUPP/issues/151)).
- cJTAG: the escape start-up on a target that starts offline, and the turnaround of U5 at the TDO slot with a scope (see [cJTAG hardware test](cmsis-dap.md#cjtag-hardware-test)).
- The switch-off of the target supply on an overcurrent fault of the TPS2553 ([PR #138](https://github.com/OpenMUPP/OpenMUPP/pull/138)).
- SWIM with NRST, SWIM on other STM8 devices, SWIM clocks other than about 8 MHz, and SWIM on Windows and macOS.
- debugWIRE, and AVR JTAG debug with Bloom and AVaRICE. These functions passed on the YD-CH32V307VCT6 board (see below).
- The adapter ID of the AVR adapter (adapter ID 1). The AVR adapter of the ATmega2560 test has no ID resistor, thus the probe showed no adapter.
- `tools/mupp_probe.py reset` in the Versaloon and WCH-Link personalities ([PR #146](https://github.com/OpenMUPP/OpenMUPP/pull/146)).
- The debug log on UART5 (J2) with a Debug build.
- The board ID of revision 2, and the 10 kΩ pull-up on `T_UART_TX`.

The board has VPP for the high-voltage protocols of AVR and PIC, but no firmware uses it for them yet.

### YD-CH32V307VCT6

The YD-CH32V307VCT6 board has the MCU family of OpenMUPP v1, but no level shifters and no target supply.
These tests passed on it:

- The JTAG fast path with OpenOCD from 1125 to 9000 kHz, and JTAG-DP transfers with pyOCD at 2250, 4500 and 9000 kHz, with a wire as the TCK link (see [CH32V307 JTAG](clock-pacing.md#ch32v307-jtag)).
- The UART bridge loopback: all formats from 9600 baud to 2 Mbaud, and the formats 8N, 8E, 7E and 7O at 3, 4 and 6 Mbaud. The `DAP_UART_*` loopback: all formats up to 2 Mbaud (see [YD-CH32V307VCT6 development board](boards.md#yd-ch32v307vct6-development-board)).
- AVR: ISP programming and JTAG programming on an ATmega32U4. JTAG debug with hardware breakpoints, software breakpoints and data breakpoints on an ATmega32U4 and an ATmega2560. debugWIRE on an ATtiny85 (see [avr.md](avr.md#hardware-test) and [JTAG debug hardware test](avr.md#jtag-debug-hardware-test)).
- The WCH-Link personality with a CH32V003 on one wire: wlink (status, dump, regs, halt, resume, reset, erase, flash, protect, unprotect) and minichlink (info, read, write) (see [wch-link.md](wch-link.md#ch32v003-on-the-yd-ch32v307vct6-one-wire)).

### STM32F1 boards

These tests passed on the Versaloon Mini, except where an item names another board:

- The Versaloon personality with OpenOCD in JTAG and SWD mode.
- The CMSIS-DAP personality on Linux with OpenOCD, pyOCD and probe-rs in SWD mode (see [cmsis-dap.md](cmsis-dap.md#hardware-test)), and with OpenOCD and pyOCD in JTAG mode (see [cmsis-dap.md](cmsis-dap.md#jtag-hardware-test)).
- The RISC-V bridge of the CMSIS-DAP personality with a CH32V003, a CH32V006 and a CH32V208 (see [Bridge hardware test](cmsis-dap.md#bridge-hardware-test)).
- The multi image `versaloon,cmsis-dap,wch-link` on the Mini, on Linux (see [usb-device.md](usb-device.md#multi-image-hardware-test)).
  The Versaloon personality passed with OpenOCD on SWD and JTAG.
  The CMSIS-DAP personality passed with OpenOCD, pyOCD and probe-rs on SWD and JTAG. probe-rs ran on JTAG only at 1000 kHz.
- The WCH-Link personality with a CH32V208 on two wires and a CH32V003 on one wire: wlink (status, dump, regs, halt, resume, reset, erase, flash, protect, unprotect) and minichlink (info, read, write) (see [wch-link.md](wch-link.md#hardware-test)).
  On the Mini, a minichlink read of the full CH32V003 flash fails.
- The WCH-Link personality on the ST-Link/V2-1 with a CH32V006 on one wire: probe-rs `info`, a read and a download with verify (see [Use the probe](wch-link.md#use-the-probe)).
- The ST-Link/V2 mini clone: the bootloader, and SWD with a target (see [ST-Link/V2 mini clone](stlinkv2-mini-clone.md#hardware-test)).

The WeAct STM32H523 core board was an earlier development board. These tests also passed on it:

- The multi image `versaloon,cmsis-dap` (see [usb-device.md](usb-device.md#multi-image-hardware-test)).
- The WCH-Link personality with a CH32V006 on one wire and a CH32V208 on two wires (see [wch-link.md](wch-link.md#ch32v006-on-the-weact-stm32h523-one-wire)).

### Open tests on all boards

- Windows, also the driverless WinUSB binding.
- The key switch on the STM32F1 boards.
- The WCH-Link personality of a multi image with a target. The switch to WCH-Link and back passed on the ST-Link/V2 mini clone.
