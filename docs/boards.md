# Boards

This document describes the board support of the firmware: the board definitions, the start-up and the LEDs.
The README describes the main boards. `MUPP_BOARDS` in `cmake/Boards.cmake` is the full list of boards, with the MCU of each board.
The main target is the [OpenMUPP v1 probe board](#openmupp-v1-probe-board).
The other boards are for development and tests, or they are older probe hardware.

## MCU family

The board selects the MCU family of the dongle.
The firmware knows three families: STM32F1, STM32H5 and CH32V30X.
OpenMUPP v1 uses a CH32V307RCT6, and the YD-CH32V307VCT6 board uses a CH32V307VCT6 (family CH32V30X, see [OpenMUPP v1 probe board](#openmupp-v1-probe-board) and [YD-CH32V307VCT6 development board](#yd-ch32v307vct6-development-board)).
The Mini and the ST-Link/V2-1 use an STM32F103x8 or STM32F103xB (family STM32F1).
The ST-Link/V2 mini clone uses an STM32F103 compatible MCU, with the same family.
The ST-Link/V2 mini clone has its own document with the measured pin map: [ST-Link/V2 mini clone](stlinkv2-mini-clone.md).
CMSIS has one device define (`STM32F103xB`) for both parts.
The STM32H5 code is from the WeAct STM32H523 core board (STM32H523CC), an earlier development board. It is not an active target.

`cmake/Boards.cmake` has one line for each board, with these values:

| Value | Use |
|---|---|
| Family | `STM32_FAMILY` of system-stm32, or `CH32_FAMILY` of [ch32v00x-system](https://github.com/armint/ch32v00x-system) for a family that starts with `CH32`. The toolchain file sets the CPU flags from it. |
| Device | `STM32_DEVICE` of system-stm32 (the CMSIS device define), or `CH32_DEVICE` of ch32v00x-system. |
| Crystal | `SYSTEM_STM32_HSE_VALUE` of system-stm32, or `CH32V00X_SYSTEM_HSE_VALUE` of ch32v00x-system, in Hz. 0 is a board without a crystal. |
| Linker script | The memory linker script in `ldscripts/` of the system library, for example `mem-F103x8.ld` or `mem-ch32v307.ld`. |
| Flash | The flash size in bytes. The size limit of each application image comes from it. The STM32F1 boards use 64 KB, the flash of the STM32F103x8. |

`CMakeLists.txt` reads `cmake/Boards.cmake` before `project()`.
The toolchain file needs the family before the compiler checks start.
`cmake/gcc_arm.cmake` has CPU flags for the STM32F1 (Cortex-M3) and the STM32H5 (Cortex-M33).
Both families use soft float, as system-stm32 and libart-stm32.
`cmake/gcc_riscv.cmake` has CPU flags for the CH32V30X (`rv32imafc`, single-precision float ABI `ilp32f`).
A board needs the toolchain file of its architecture.
With the wrong toolchain file, the configure step stops with an error.

## Board definitions

Each board has one `constexpr` board definition in `src/board/boards/`.
The board definition holds all board-specific data:

- The pin map: JTAG and SWD, UART, Vref sense, power switch, LEDs, key and USB pull-up.
- The MCU family.
- Optional blocks for the board functions of OpenMUPP v1 (see [OpenMUPP v1 probe board](#openmupp-v1-probe-board)):
  - `shifters`: the direction pins of the level shifters, the `AUX1` and `AUX2` pins, and the read-back inputs of TCK, TDI and `AUX1`.
  - `targetSupply`: the enable pins of the 3.3 V and 5 V target switches, their fault inputs and the 5 V sense input.
  - `vpp`: the DAC pin, the enable, on and pull-down pins, and the two sense inputs of the VPP supply.
  - `idSense`: the adapter ID and the board ID inputs.

  The other boards do not have these blocks.
- `debugUart`: the UART of the debug log. Only OpenMUPP v1 has it: UART5 on PC12 (TX) and PD2 (RX). See [Debug log](debug-log.md#debug-uart).
- The crystal frequency. The value 0 is a board without a crystal. Only an STM32H5 board can have no crystal: its USB clock comes from the HSI48 and the clock recovery system (CRS).
- The JTAG fast path (SPI and DMA, see [JTAG fast path](usb-device.md#jtag-fast-path)). It is only available when the board links TCK (PB13) to PB3.
- The hardware ID that `VERSALOON_GET_HARDWARE` returns.

`src/board/BoardDefinition.h` defines the types. It does not use CMSIS, so the host unit tests check all boards.
CMake defines `MUPP_BOARD_<BOARD>` (for example `MUPP_BOARD_MINI`), and `src/board/Board.h` selects `board::current` from it.
The protocol and the engines read board data only through `board::current`.
`src/board/BoardPins.h` maps a board pin to the system-stm32 `GpioPin` and `FastPin` drivers.

The family and the crystal share one 32-bit word.
Thus the family adds no byte to the board definition.
The firmware keeps the definition of the board in the flash.

Some functions come from the pin map and the family, not from a separate field:

- `board::adcChannelOf()` gives the ADC channel of the Vref pin and of the sense pins.
  The channels of the STM32F103 come from RM0008. The channels of the STM32H523/H533 come from DS14539.
  The CH32V307 has the same channels as the STM32F103 (CH32V307DS0 pin table).
- `board::dacChannelOf()` gives the DAC channel of the VPP DAC pin: PA4 is channel 1 and PA5 is channel 2.
  The CH32V307 and the STM32H5 have these channels. The STM32F103 of the boards has no DAC.
- `board::oneWireTimerOf()` gives the timer of the one-wire engine (WCH-Link) on the SWDIO output pin.
  On the STM32H5, only PA6 (TIM3_CH1) has a timer.
  On the CH32V307, only PC11 (TIM10_CH4) has a timer.
- `board::reservedPins()` gives the pins that no signal can use: the crystal pins and the pins of the USB port.
  The crystal pins are PD0 and PD1 on the STM32F103 and the CH32V307, and PH0 and PH1 on the STM32H5.
  The USB pins are D- and D+ (PA11, PA12) on the STM32F103 and the STM32H5, and the USB high-speed pins PB6 and PB7 on the CH32V307.
  The CH32V307 firmware keeps the full-speed USB port (USBFS) off. Thus PA11 and PA12 are normal pins on the CH32V307.
- `board::swjConfig()` gives the debug port (SWJ) setting of the dongle MCU.
  The setting frees all debug port pins that the board uses, and keeps the rest.
  The Mini uses PA14 for an LED, so it disables the debug port.
  The ST-Link/V2-1 uses PA15 (JTDI) for the USB pull-up, so it disables the JTAG-DP and keeps SWD.
  The ST-Link/V2 mini clone keeps JTAG and SWD.
  The debug port pins are the same on the two families.
  The STM32F103 frees the pins with `AFIO_MAPR.SWJ_CFG`.
  The STM32H5 has no AFIO. Its debug port pins are in AF0 after reset, and the GPIO mode of a pin frees the pin.
- `board::withSwd()` gives the board of a debug build with `MUPP_DEBUG_SWD`.
  It removes the LEDs on the SWD pins (PA13, PA14), so the debug port keeps SWD.
  On the Mini, the USB LED (PA14) is then not available.

The build fails when a board definition is not valid.
Examples are a pin that is used two times, or a crystal that is different from `SYSTEM_STM32_HSE_VALUE`.
Each sense pin (Vref, 5 V, VPP, adapter ID, board ID) must have an ADC channel, and the VPP DAC pin must have a DAC channel.
The build also fails when the family of the board definition is different from `STM32_FAMILY` (or the CH32 device, `CH32_DEVICE`).
The JTAG fast path has fixed pins. TMS is on SPI1 MISO: PB4 on the STM32F103, PA6 on the STM32H5.
PB4 can also be SPI1 MISO on the STM32H5. The pin map of the H5 boards uses PB4 for TRST, so the firmware uses PA6.
On the CH32V307, TMS is on SPI3 MISO (PC11) and the TCK link is on SPI3 SCK (PC10), with the SPI3 remap.
The crystal range is 4 MHz to 16 MHz on the STM32F103, 4 MHz to 50 MHz on the STM32H5, and 3 MHz to 25 MHz on the CH32V307.
The clock code of ch32v00x-system supports only an 8 MHz crystal.

To add a board:

1. Add a header with the board definition in `src/board/boards/`.
2. Add the board to `src/board/Board.h`.
3. Add the board to `MUPP_BOARDS` in `cmake/Boards.cmake`, with its family, device, crystal and linker script.
   A new family also needs CPU flags in `cmake/gcc_arm.cmake`.
4. Add a build job to `.gitlab-ci.yml` and `.github/workflows/ci.yml`, and a test to `tests/TestBoards.cpp`.

## Start-up and LEDs

The start-up code of system-stm32 (or ch32v00x-system on the CH32V307) calls `os_startup_initialize_hardware()` (`src/initialize_hardware.cpp`) before `main()`.
This function does these steps:

1. It sets the system clock from the board crystal, and the SysTick to 1 ms.
   The STM32F1 runs at 72 MHz.
   The STM32H5 runs at 250 MHz, with the instruction cache on.
   On the CH32V307, `SystemInit()` of ch32v00x-system already set 144 MHz in `os_startup_initialize_hardware_early()`.
   The function only reads the clock source: the PLL means that the crystal runs.
2. On the CH32V307, it resets USBFS and turns off its clock, so PA11 and PA12 are free for the board.
   The firmware uses only the USB high-speed port.
3. It sets the debug port (SWJ) of the dongle MCU from `board::swjConfig()`.
   The CH32V307 skips this step, so SWD stays on.
   A CH32V307 board must not use PA13 and PA14 (`isValid()`).
   The Mini disables the debug port. A debug probe can then connect only under reset.
   With `MUPP_DEBUG_SWD` (default in a `Debug` build), SWD stays on and JTAG is off.
   Then a debug probe can run and step the firmware.
4. It puts the board pins into a safe state:
   - All LEDs are off, but the power LED is on. The main loop then drives the LEDs (see below).
   - The USB pull-up is off, so the host does not see the device.
   - The target power is off (the switch pin floats).
   - The direction pins of the level shifters are low outputs, so the target side of the shifters is high-impedance.
     The UART TX direction pin is a high output, so UART TX drives the target.
   - Both target switches are off (low outputs). The fault inputs have internal pull-ups.
   - VPP is off: the VPP enable, VPP on and pull-down pins are low outputs. A reset of the DAC turns it off.
   - The key pin has a pull resistor to the released level.

The JTAG, SWD, UART and Vref pins stay inputs until their drivers configure them.

`main()` starts the USB device when the clock comes from the crystal (see [USB device](usb-device.md)).
The STM32F1 gets the USB clock from the PLL.
The STM32H5 gets the USB clock from the HSI48, and the clock recovery system (CRS) trims it from the USB start-of-frame packets.
The main loop runs the USB device and the UART bridge. It also drives the LEDs.
A `wch-link` image has no serial port and no UART bridge (see [WCH-Link personality](wch-link.md)).

| LED | Meaning |
|---|---|
| Power | On when the target can be used: the Vref pin has a voltage above 1.15 V. The level shifters work from 1.2 V, and the 50 mV margin is for the measurement error. Off when the voltage is below 1.05 V. The dongle measures the voltage each 100 ms. |
| State | Off when the dongle is idle. One flash of 40 ms for each command of the host (Versaloon, CMSIS-DAP or WCH-Link). |
| USB | On when the host has configured the USB device. |

The power LED shows the target voltage, from the target supply or from the dongle supply.
A board without a working Vref sense keeps the power LED on all the time. This includes a board where the ADC calibration failed.
The dongle has no idle indication of the firmware. An idle dongle with no target and no USB host has all LEDs off. A hung main loop shows the same.
A continuous command stream gives a steady flicker on the state LED, because the LED stays off for at least 40 ms after each flash.

A board can have two LEDs on the state pin, one to each supply (`stateTwoColour` in the board definition).
One pin level lights one LED, and the other level lights the other LED.
On such a board, the state LED works in a different way:

| State | Pin | LEDs (ST-Link/V2 mini clone) |
|---|---|---|
| Idle | Asserted level | Blue on |
| Activity: the flash of a command, or of the key gesture | Analog mode | Both off |
| Fault: the flashes of a probe error or of a clock fault | The other level | Red on |

Thus the dongle shows that the firmware runs: the idle state is a lit LED, not a dark one.
The activity state uses the analog mode of the pin, not a digital input.
With a digital input, the red LED of the mini clone glows a little. In analog mode, both LEDs are off.

Four fault and event patterns replace the normal function:

| LED | Pattern | Meaning |
|---|---|---|
| State | Continuously on | The firmware refuses the target (OpenMUPP v1 only): the board ID is not a known revision, the ADC fails, or pin 16 of the adapter is shorted to GND (adapter fault). The firmware reads the adapter ID each 100 ms, also between the connects. The LED goes back to the normal function when the fault is removed. While it is on, the state LED does not show the command activity or the double flash. |
| State | Double flash: two flashes of 60 ms, each 600 ms | A JTAG or SWD transfer failed. The pattern starts at the first error and stops 2 s after the last error. Each new error restarts the 2 s. During the pattern, the state LED does not show the command activity. |
| State | Fast flash, five times each second | The crystal or the PLL did not start. The clock is HSI (8 MHz) and USB cannot work. The power LED still shows the target voltage. |
| All | Three flashes in 0.6 s, then on | The key has been down for 3 s: the dongle switches the personality of a multi image. After the flashes, all LEDs stay on until you release the key. The dongle then resets. |

A probe error is a transfer that ends with a FAULT acknowledge, no acknowledge, a parity error, or a WAIT acknowledge after all retries.
In the CMSIS-DAP personality, these are the transfers of `DAP_Transfer` and `DAP_TransferBlock`, on SWD and on JTAG.
A JTAG-DP has one acknowledge value for OK and FAULT.
A fault on JTAG only sets the STICKYERR bit in CTRL/STAT, and the dongle does not read this bit.
Thus on JTAG, only these errors count: a WAIT after all retries, an acknowledge that is not valid, and a failed scan.
A WAIT that `DAP_TransferAbort` stops and a value mismatch are not probe errors.
In the Versaloon personality, these are the failed `IN_OUT` transfers of the `SWD` block.
The `JTAG_RAW` block has no acknowledge, so the Versaloon personality does not show JTAG errors.
A host can cause probe errors in normal operation, for example when it scans for access ports that are not there.
Thus a short double flash at the connection is not always a problem.
The WCH-Link personality counts no transfer errors.
On OpenMUPP v1, a failed connect self-test is also a probe error, in all personalities (see [OpenMUPP v1 probe board](#openmupp-v1-probe-board)).
A target power fault is also a probe error, in the Versaloon and CMSIS-DAP personalities (see [Target power on OpenMUPP v1](#target-power-on-openmupp-v1)).

The reset of the switch waits until the key is up for 50 ms, because a key that is down at the reset starts the bootloader.
The bootloader (openmupp-bootloader) keeps its own LED patterns, and the patterns of this firmware do not change them.
A build with `MUPP_DEBUG_SWD` has no USB LED on the Mini.

## OpenMUPP v1 probe board

OpenMUPP v1 is the probe board of this project.
It is open hardware.
It has a CH32V307RCT6 (LQFP64), an 8 MHz crystal and level shifters for targets from 1.2 V to 5 V.
The schematics, the design notes and the full pin map are in the repository [openmupp-v1](https://github.com/OpenMUPP/openmupp-v1) (`docs/hardware.md`).

The board `openmuppv1` is the board definition `src/board/boards/OpenMuppV1.h`.
The presets `openmuppv1-cmsis-dap` and `openmuppv1-dual` build its firmware images.
The YD-CH32V307VCT6 board is the test board for the same MCU.
The definition uses the pin map of the YD board for the JTAG, SWD and debugWIRE pins and the TCK link (PC10, through R10).
These items are different:

- UART bridge: UART7 on its remap pins, PA6 (TX) and PA7 (RX), with DMA (see [DMA on the CH32V307](uart-bridge.md#dma-on-the-ch32v307)).
- `SRST` (PB12) drives the gate of a low-side FET (Q1). High pulls nRESET low (`srstActive` high).
  `DAP_ResetTarget`, `DAP_SWJ_Pins`, `DAP_Disconnect` and the Versaloon GPIO block use this polarity.
  These users set SRST as a push-pull output. A released SRST is a low output, not an input with pull-up.
  A read of nRESET (`DAP_SWJ_Pins`, GPIO `IN`) uses the read-back pin PB11.
- `VTREF_SENSE` (PB0) shows half of the target voltage.
- LEDs: power on PC4 (blue, the target voltage), state on PA10 (red), USB on PA9 (green). All are active high.
- Debug log: UART5 on J2, PC12 (TX) and PD2 (RX), 115200 baud 8N1 (see [Debug log](debug-log.md#debug-uart)).
- The key (SW1) is on the `BOOT0` net. PB3 reads it, active high.
- SWO: the TDO net also goes to PA3 (USART2 RX). The YD board needs a wire for this (see [YD-CH32V307VCT6 development board](#yd-ch32v307vct6-development-board)).

The `shifters`, `targetSupply`, `vpp` and `idSense` blocks of the board definition hold the pins of the level shifters, the power functions and the ID dividers (see the table below).
The start-up sets these pins to a safe state (see [Start-up and LEDs](#start-up-and-leds)).
The engines use the `shifters` block for `DIR_OUT` and `DIR_SWDIO` (see the direction rule below).
The target supply uses the `targetSupply` block (see [Target power on OpenMUPP v1](#target-power-on-openmupp-v1)).
The ID dividers use the `idSense` block (see [Adapter ID and board ID](#adapter-id-and-board-id)). The VPP driver uses the `vpp` block (see [VPP driver](#vpp-driver)).
All personalities build for this board.
The engines, the gpio requests and the UART bridge reach the target with these rules:

- The start-up sets `DIR_OUT` (PB10) and `DIR_SWDIO` (PC3) low. The external pull-downs hold them low while the MCU is in reset.
  Thus the TCK, TDI, TRST, AUX and SWDIO shifters work from the target to the probe. The target side stays high-impedance, and the shifters drive PB13, PB15, PB9, PA2, PA0 and PC11.
- Before `DIR_OUT` goes high, each engine sets all MCU pins of the `DIR_OUT` group to outputs. The pins that the engine does not use get an idle level: TRST and TDI high, `AUX1` and `AUX2` low.
  Then the engine sets `DIR_OUT` high.
  At the end, the engine sets `DIR_OUT` and `DIR_SWDIO` low first. Then it sets the MCU pins to inputs.
  The JTAG engines also set `DIR_SWDIO` high, because TMS is always an output.
  The SWD engine sets `DIR_SWDIO` at each turnaround. To drive SWDIO, it sets PC11 to an output first and then `DIR_SWDIO` high. To release SWDIO, it sets `DIR_SWDIO` low first and then PC11 to an input.
  The one-wire engine makes `DIR_SWDIO` with TIM10_CH3 during a frame. The value of the CH3 compare is in the DMA burst of each bit, so CH3 needs no DMA request.
  In each read bit, `DIR_SWDIO` goes high with the falling edge of the host pulse. It goes low one timer tick before the host releases the line.
- Connect self-test: when an engine starts, it sets TCK and TDI to the inverse level and back, one pin at a time. The test also runs when a gpio output already set `DIR_OUT` high, for example a TRST release of OpenOCD before the first transfer.
  After each step, the read-back inputs PC6 (TCK) and PC7 (TDI) must show the levels of both pins.
  A mismatch shows a short, or a target that drives against the probe. The firmware then counts a probe error, and the state LED shows the double flash.
  The engine continues, so the host sees the error in the transfers.
  The test gives one pulse on TCK and on TDI. At that time, JTAG holds TMS high, SWD and RVSWD have SWDIO released, and ISP holds RESET.
- `DAP_SWJ_Pins`, `DAP_Disconnect` and the Versaloon GPIO block follow the same rule for TCK, TDI, TRST and TMS.
  An output request on a pin of the `DIR_OUT` group sets the other pins of the group to their idle level, and TCK low. Then the pin becomes an output, and `DIR_OUT` goes high.
  `DIR_OUT` goes low again when the last of these outputs becomes an input and no engine runs. Then all pins of the group become inputs.
  While an engine runs or other outputs remain, an input request gives the pin its released level as an output: TCK low, TDI and TRST high.
  An engine start keeps the levels of these outputs. Thus a TRST that `DAP_SWJ_Pins` asserted stays asserted.
  A TMS output sets `DIR_SWDIO` high after the pin. A TMS input sets `DIR_SWDIO` low before the pin.
  Behind a shifter, an open-drain request gives a push-pull output, because an open-drain high leaves the shifter input open.
- The start-up sets `UART_TX_DIR` (PC9) high, as its pull-up does in reset. Thus UART TX drives the target. UART RX has a fixed shifter.
  In single-wire mode of the UART, the firmware sets `UART_TX_DIR` high only while UART7 sends (see [Single-wire mode](uart-bridge.md#single-wire-mode)).
- The start-up turns off the target power switches and VPP. Only the host control `ID_DAP_Vendor5` turns VPP on (see [VPP driver](#vpp-driver)).

The firmware must follow these rules when it adds these functions:

| Function | Pins | Rule for the firmware |
|---|---|---|
| Direction of the level shifters | `DIR_OUT` PB10, `DIR_SWDIO` PC3 | External pull-downs keep the target side high-impedance at reset. Set `DIR_OUT` high only while an engine runs or a gpio request drives a pin of its group. |
| One-wire SWDIO | `DIR_SWDIO` PC3 (TIM10_CH3), SWDIO PC11 | The one-wire engine changes the direction in each bit with TIM10_CH3. Do not enable the DMA request of TIM10_CH3: it is on DMA2 channel 9, which UART7 RX uses. The SWDIO pull-up to `VTREF` is 2.2 kΩ. |
| UART TX direction | `UART_TX_DIR` PC9 | High (pull-up) drives the target. Set it low to read the line. While it is low, U6 drives PA6, so PA6 must be an input or an open-drain output. Single-wire mode of the UART uses it (see [Single-wire mode](uart-bridge.md#single-wire-mode)). |
| Target power, 3.3 V | `TARGET_PWR_EN` PB8 | The limit is about 300 mA. With both switches off, `VTREF_SENSE` (PB0) shows half of the target voltage. |
| Target power, 5 V | `TARGET_5V_EN` PB5 | The limit is about 300 mA. See the sequence below. |
| Power faults | `3V3_OUT_FAULT` PA11, `5V_OUT_FAULT` PA12 | Open-drain, active low, no external pull-up. Turn on the internal pull-ups. Turn off the switch when its fault line goes low. Keep USBFS off: PA11 and PA12 are its pins. |
| High voltage (VPP) | `VPP_EN` PC14, `VPP_ON` PC15, `VPP_12V_ADJ` PA5 (DAC), `VPP_SENSE` PA4, `VPP_SENSE2` PC1, `VPP_PD` PC5 | Set the DAC before `VPP_EN`. Check `VPP_SENSE` before `VPP_ON`. Both `VPP_EN` and `VPP_ON` must be high. VPP is on J4 pin 19. See the sequence below. |
| Adapter ID, board ID | `ADAPTER_ID` PB1, `BOARD_ID` PC2 (ADC) | Dividers. See [Adapters](#adapters) for the ID table. Analog inputs (no internal pull), longest ADC sample time. See [Adapter ID and board ID](#adapter-id-and-board-id). |
| SWIM input | PA1 (TIM2_CH2) | R55 connects PA1 to SWDIO. Keep PA1 a floating input when SWIM does not run. |

### Adapters

A target adapter plugs onto the target connector J4 and maps J4 to the pinout of each target.
All adapters are passive. The high-voltage adapters also are passive, because the VPP supply is on the probe board.
Each adapter has one 1 % ID resistor (R<sub>ID</sub>) from J4 pin 16 to GND.
The firmware reads the resistor as an adapter ID from 1 to 15 (see [Adapter ID and board ID](#adapter-id-and-board-id)).

The [openmupp-v1](https://github.com/OpenMUPP/openmupp-v1) repository has the slot table (`README.md`) and the adapter schematics ([`adapters/`](https://github.com/OpenMUPP/openmupp-v1/tree/dev/adapters)).
This table is a copy of the slot table, with the support in the firmware.
If the two tables are different, the board repository is correct.

| ID | R<sub>ID</sub> | x | Adapter | Target connectors | Design | Firmware |
|---|---|---|---|---|---|---|
| — | 0 Ω (short) | 0.000 | Fault: pin 16 is shorted to GND | — | — | Refuses the target. |
| 1 | 1.1 kΩ | 0.099 | AVR variant A | Atmel-ICE 10-pin (1.27 mm), AVR JTAG 10-pin (2.54 mm), 2 × 3 ISP | Yes (`adapter-avr-jtag-isp`) | JTAG, ISP, debugWIRE, AVR JTAG |
| 10 | 1.8 kΩ | 0.153 | Free | — | — | Unknown adapter |
| 2 | 2.7 kΩ | 0.213 | AVR variant B (PDI) | Atmel-ICE 10-pin | No. Planned. | None. PDI is planned. |
| 11 | 3.6 kΩ | 0.265 | Free | — | — | Unknown adapter |
| 3 | 4.7 kΩ | 0.320 | AVR variant C (TPI, aWire) | Atmel-ICE 10-pin | No. Planned. | None. TPI and aWire are planned. |
| 4 | 6.8 kΩ | 0.405 | Arm | ARM JTAG 20-pin, Cortex Debug 10-pin, STDC14 | Yes (`adapter-arm`) | SWD, JTAG, RISC-V wire |
| 12 | 8.2 kΩ | 0.451 | Free | — | — | Unknown adapter |
| 5 | 10 kΩ | 0.500 | Pin header | 1 × 6 SWD / CH32 / SWIM, 1 × 4 ST SWIM, 2 × 5 WCH-LinkE layout | Yes (`adapter-pin-header`) | SWD, JTAG, RISC-V wire. SWIM is planned. |
| 13 | 12 kΩ | 0.545 | Free | — | — | Unknown adapter |
| 6 | 15 kΩ | 0.600 | Free | — | — | Unknown adapter |
| 14 | 20 kΩ | 0.667 | Free | — | — | Unknown adapter |
| 7 | 27 kΩ | 0.730 | Free. The shield of the factory test rig uses this ID. | — | — | Unknown adapter |
| 8 | 39 kΩ | 0.796 | AVR high voltage | DIP-8 and DIP-14 sockets (HVSP), 2 × 3 TPI and UPDI | Yes (`adapter-avr-hv`) | VPP up to 12.5 V. HVSP, TPI and UPDI are planned. |
| 15 | 56 kΩ | 0.848 | Reserved for a high-voltage adapter | — | — | Unknown adapter. No VPP. |
| 9 | 91 kΩ | 0.901 | PIC high voltage | PICkit ICSP 1 × 6 | Yes (`adapter-pic-hv`) | VPP up to 13.5 V. PIC programming is planned. |
| — | open | 1.000 | No adapter | — | — | No VPP, unless the setting "VPP without an adapter" is on. |

The x column is the ideal ratio R<sub>ID</sub> / (R<sub>ID</sub> + 10 kΩ).
The table is in the order of x, not in the order of the ID.
IDs 1 to 9 keep the ID resistors of the earlier 9-slot table, except IDs 2, 3 and 7.
These IDs had 2.4 kΩ, 4.3 kΩ and 24 kΩ. No built adapter uses these values.
Old firmware (with the 9-slot decoder) reads the new values of IDs 2, 3 and 7 as the same slot.
Thus old and new firmware show the same ID for IDs 1 to 9.
IDs 10 to 15 are new. Old firmware reads them as a neighbor slot, and it also allows the protocols of that slot.
Old firmware allows VPP on slots 8 and 9, and it reads ID 15 as slot 8 or 9.
Thus use ID 15 only for a high-voltage adapter that accepts 13.5 V on J4 pin 19.
No other new value is in the VPP range of old firmware (x from 0.75 to 0.95).
"RISC-V wire" is the one-wire and the two-wire debug interface of the WCH RISC-V MCUs.
HVSP is high-voltage serial programming.
A UPDI adapter for the Atmel-ICE 10-pin connector is also planned. It has no slot yet.
UPDI uses J4 pin 12 (nRESET), not SWDIO, because the 2.2 kΩ pull-up on SWDIO is too strong for the UPDI pin of the target.

### Adapter ID and board ID

Two dividers identify the target adapter on J4 and the board revision.
Each divider has a 10 kΩ pull-up to 3.3 V and an ID resistor to GND.
The ADC reads the ratio x = R<sub>ID</sub> / (R<sub>ID</sub> + 10 kΩ).
The ADC reference is the same 3.3 V, so the ratio does not change with the supply.
The pins are analog inputs, with no internal pull resistor.
The firmware uses the longest ADC sample time and the mean of 8 conversions.
`src/board/IdSense.h` has the decoders, and `src/board/BoardIdSense.h` reads the pins.
The board ID and the adapter ID use different decoders:

| x | Board ID (`idReadingOf()`) | Adapter ID (`adapterReadingOf()`) |
|---|---|---|
| Below 0.05 | Fault: the pin is shorted to GND. | Fault: pin 16 is shorted to GND, for example an adapter that is rotated by 180°. |
| 0.05 to 0.95 | Slot n for x in 0.1 n ± 0.05 (n = 1 to 9). | The ID with the nearest nominal x in the 15-slot table (see [Adapters](#adapters)). |
| Above 0.95 | No board ID resistor. | No adapter: pin 16 is open. |

A value on the edge between two slots is in the higher slot.
The firmware reads a free slot as an unknown adapter.
The free board ID slots are 6 and 7. The free adapter IDs are 6, 7 and 10 to 15.

The adapter ID table (`adapterSlots`) has the ID resistor of each ID.
The firmware calculates the nominal x of each ID and the edges at compile time.
The edge between two IDs is the midpoint of their nominal x values.
A `static_assert` makes sure that the table is sorted and that the x values of two neighbors are 0.045 or more apart.
Thus the margin from the nominal x to an edge is 0.0225 or more.
The worst-case error of the divider and the ADC is about 0.013.
This value includes the resistor tolerance (1 %), the temperature, the ADC offset and INL, and the input leakage of PB1.
The board ID keeps the 9 windows, because the 15-slot table has not enough margin for the 2.4 kΩ resistor of board revision 2.

**Board ID.** The firmware reads the board ID (PC2) once at start-up.
Revision 1 is slot 1 (R3 1 kΩ, x = 0.091).
Revision 2 is slot 2 (R3 2.4 kΩ, x = 0.194). Revision 2 adds a 10 kΩ pull-up from `T_UART_TX` to `VTREF` (see [Single-wire mode](uart-bridge.md#single-wire-mode)).
**Adapter ID.** The firmware reads the adapter ID (PB1) at start-up and again at each connect, because a user can change the adapter while the probe runs.
These commands are a connect:

- CMSIS-DAP: `DAP_Connect`.
- AVR commands: `ENTER_PROGMODE` and `ACTIVATE_PHYSICAL`.
- WCH-Link: the connect command.
- Versaloon: `INIT` of the SWD block and of the JTAG block.
- Target power: each switch-on (`ID_DAP_Vendor2`, the EDBG control scope, the Versaloon `POWER` block).

The firmware refuses the connect in these cases:

- The board ID is not a known revision.
- The adapter ID is a fault.
- The ADC fails.

A refused connect does not drive the target pins, and the target power stays off.
While one of these cases is present, the state LED (red) is continuously on (see [Start-up and LEDs](#start-up-and-leds)).
A supply that is on goes off in the next main loop iteration, also after a refused connect of a protocol.
The refusal is an error in the debug log.
The host sees the refusal as follows:

- `DAP_Connect` replies port 0. `DAP_SWJ_Pins` then only reads the pins, and `DAP_ResetTarget` replies `DAP_ERROR`.
- `ENTER_PROGMODE` replies `STATUS_CMD_FAILED`, and `ACTIVATE_PHYSICAL` fails with code `0x33`.
- The WCH-Link connect replies the error frame.
- The Versaloon `INIT` replies `FAILED`. The other sub-commands of the block then reply `FAILED` until an `INIT` that the firmware allows.
  A GPIO `CONFIG` of an output replies `FAILED`.
- A switch-on of the target power is refused.

This state stays until the next connect that the firmware allows.
The USB device still enumerates, and the commands that do not drive the target still work.

In the other cases, the protocol starts, also with a wrong adapter.
The debug log then has one warning for each connect:

- No adapter.
- An unknown adapter (a free ID: 6, 7 or 10 to 15).
- An adapter without a connector for the protocol. Adapter ID 1 (AVR) has JTAG, ISP, debugWIRE and AVR JTAG. Adapter ID 4 (Arm) and adapter ID 5 (pin header) have SWD, JTAG and the RISC-V wire (one-wire and two-wire).

The vendor string of `DAP_Info` also shows the adapter of the last reading: `OpenMUPP, adapter 4`, `OpenMUPP, adapter 12 (unknown)`, `OpenMUPP, no adapter` or `OpenMUPP, adapter fault`.
Most host tools do not show this string, so the debug log is the main warning.
`ID_DAP_Vendor4` and `python3 tools/mupp_probe.py adapter` show the board ID and the adapter ID (see [Board ID and adapter ID](cmsis-dap.md#board-id-and-adapter-id)).

**VPP rule.** VPP is allowed only on adapter ID 8 (AVR high-voltage adapter) and adapter ID 9 (PIC high-voltage adapter).
The setting "VPP without an adapter" also allows VPP when pin 16 is open.
The default is off. `ID_DAP_Vendor3` reads and writes the setting (see [VPP without an adapter](cmsis-dap.md#vpp-without-an-adapter)).
A fault and an unknown adapter never allow VPP. This includes the reserved ID 15.
The VPP driver uses `BoardTargetGate::isVppAllowed()` (`src/board/BoardIdSense.h`). It also refuses VPP in each case that refuses the connect: an unknown board revision, an adapter fault or an ADC failure.
Each switch-on of VPP is a connect without a protocol: the firmware reads the adapter ID again.

### Target power sequence

The two target switches share the output `VTREF`.
A hardware interlock gives priority to 3.3 V, but it does not remove the overlap in a change from 5 V to 3.3 V.
Use this sequence for each change:

1. If both switches are off, measure `VTREF_SENSE`. If the target has its own supply, do not turn on a switch.
2. Turn off both switches.
3. Wait at least 10 ms.
4. For a change from 5 V to 3.3 V, wait until `VTREF` is less than 3.4 V. `VTREF_SENSE` shows half of `VTREF`, so wait for less than 1.7 V.
5. Turn on one switch.

### Target power on OpenMUPP v1

The firmware selects 3.3 V or 5 V with `src/protocol/TargetPower.h`, and `src/board/BoardPower.cpp` drives the pins.
The host selects the voltage with `ID_DAP_Vendor2` (see [Target power](cmsis-dap.md#target-power)).
The Versaloon `POWER` block and the EDBG control scope select 3.3 V only. The EDBG control scope keeps a supply that is on.
The firmware uses the sequence above, with these values:

- Both switches stay off for 10 ms.
- For a change from 5 V to 3.3 V, the firmware reads `VTREF` each 1 ms.
  When `VTREF` is not below 3.4 V after 500 ms, the firmware keeps both switches off and refuses the change.
- Before 5 V, the firmware reads `V5_SENSE` (PC0, `+5V` divided by 2).
  When `+5V` is below 4.4 V or above 5.5 V, or the firmware cannot read it, the firmware refuses 5 V. The supply then stays as it was.
  4.4 V is the USB minimum at a low-power device.
  5.5 V is the USB-C maximum. The 5 V switch does not decrease the voltage, so a higher `+5V` goes directly to the target.
- 10 ms after the switch-on, `VTREF` must be above 1.8 V. Else the firmware turns the switch off again and refuses.

The fault inputs PA11 and PA12 have an EXTI interrupt on the falling edge.
The interrupt sets both enable pins low at once.
The main loop then counts the fault, writes an error line to the debug log, and shows a probe error on the state LED (the double flash).
The next `ID_DAP_Vendor2` response reports the fault to the host.

### VPP sequence

The DAC on PA5 sets VPP from 5 V to 14 V. A higher DAC voltage gives a lower VPP.
The boost cannot make less than its input: while it is off, it passes VBUS minus the drop of D3 through.
On the first board, this is 5.13 V.
With the DAC off, VPP is about 11.4 V. The hardware maximum is 14.7 V.
The boost converter cannot pull its output down. Use this sequence for each change:

1. Set `VPP_ON` low.
2. Set the DAC to the new level.
3. Keep `VPP_EN` high. Wait until `VPP_SENSE` shows the new level. If this takes more than 2 s, stop and report an error.
4. Set `VPP_ON` high.

Apply VPP only when the adapter ID shows a high-voltage adapter and the protocol needs VPP.
Limit the DAC setting to the maximum VPP of each target family.

### VPP driver

`src/protocol/Vpp.h` is the VPP driver, and `src/board/BoardVpp.cpp` drives the pins, the DAC and the ADC.
The host sets VPP with `ID_DAP_Vendor5` for the hardware test (see [VPP control](cmsis-dap.md#vpp-control)).
The AVR and PIC high-voltage protocols do not use the driver yet.

The driver accepts a level from 5.5 V to 14.7 V.
The minimum is 5.5 V, not 5 V, because the boost passes its input through (see [VPP sequence](#vpp-sequence)).
No protocol needs less: the programming voltage of the PIC parts is 8 V or more.
It refuses a level above the limit of the target family and above the limit of the adapter:

| Adapter | Limit |
|---|---|
| Adapter ID 8 (AVR high-voltage adapter) | 12.5 V. This is a margin below 13 V, the absolute maximum of the AVR `RESET` pin. |
| Adapter ID 9 (PIC high-voltage adapter) | 13.5 V. This is the typical maximum of VIHH, the programming voltage on the `MCLR` pin of the PIC parts. It stays until the firmware has a limit for each part. |
| No adapter, with the setting "VPP without an adapter" on | 14.7 V, the hardware maximum. |

The host control uses no family limit, only the limit of the adapter.

The driver maps the level to the DAC value with VPP = 14.1 V − 4.5 × V<sub>DAC</sub>.
This equation uses the typical values of the feedback divider and the 0.6 V reference of the boost.
The tolerances make this value inexact. Thus the driver reads `VPP_SENSE` each 10 ms and corrects the DAC by half of the error.
It corrects the DAC only while the output is steady (a change of 20 mV or less in 10 ms).
In a step down, only the dividers discharge the output capacitors, so the DAC stays until the output stops its fall.
The level is correct when three steady readings are in the window: the level ± 100 mV, but never above the limit.

The driver uses the [VPP sequence](#vpp-sequence) with these steps:

1. Set `VPP_PD` high, then `VPP_ON` low. Thus at a level change, pin 19 goes from VPP to 0 V, not to `VTREF`.
2. Set the DAC. Then set `VPP_EN` high.
3. Wait until `VPP_SENSE` shows the level. If this does not occur in 2 s, or the ADC fails, turn VPP off and report an error.
4. Set `VPP_ON` high. `VPP_PD` is still high. Wait 200 µs, then set `VPP_PD` low. Thus pin 19 goes from 0 V to VPP with no step at `VTREF`. The 200 µs are an estimate of the turn-on time of Q2. Measure it on the first board.
5. Wait 10 ms for the filter of `VPP_SENSE2`. Then `VPP_SENSE2` (pin 19) must be not more than 0.5 V below `VPP_SENSE`. Else pin 19 has a short or an overload: turn VPP off and report an error. 0.5 V includes the divider tolerances (0.3 V at 14 V) and some mA in R52.

To turn VPP off, the driver sets `VPP_PD` high, then `VPP_ON` low, then `VPP_EN` low. This is the program exit of the board (see "Pin 19 states" in `docs/hardware.md` of openmupp-v1). Thus pin 19 goes from VPP to 0 V directly, and stays at 0 V. The DAC goes off.
A USB reset or a suspend writes no pin when VPP is off. Thus pin 19 stays at the run level until the first switch-on.

VPP goes off in these cases:

- The host goes away: a USB reset or a suspend.
- A short or an overvoltage while VPP is on. Each 10 ms, the main loop reads both senses. VPP goes off when a read fails, when `VPP_SENSE2` is more than 0.5 V below `VPP_SENSE`, or when `VPP_SENSE` is more than 100 mV above the limit of the switch-on.
- A probe error: the error count of the state LED increases (see [Start-up and LEDs](#start-up-and-leds)).
- The VPP rule does not allow VPP any more, for example after a refused connect or a change of the setting.
- A switch-on is refused because the level is above the limit of the adapter, and VPP is above that limit. This occurs only after a change to an adapter with a lower limit.

## ST-Link/V2-1

The board `stlinkv21` is the ST-Link/V2-1 part of a Nucleo-64 board.
You can break this part off the Nucleo board and use it as a probe.
The pins come from the Nucleo-64 schematics MB1136 (revision C-04, sheet 4) and MB1360 (revision C-02, sheet 7).
The two boards use the same MCU pins. Only the solder bridge pads are different (see [SWD pads of the MCU](#swd-pads-of-the-mcu)).
The WCH-Link personality is tested on hardware: a CH32V006 on one wire, with the ST-Link part of an MB1360 board.

![Pinout of the ST-Link/V2-1 of a Nucleo-64 board](images/stlinkv21-pinout.svg)

The image shows the layout of MB1360 (from UM2324). On MB1136, the connector and pad names are different.

| Signal | MCU pin | Connector | Note |
|---|---|---|---|
| SWCLK (TCK) | PA5 | SWD connector pin 2 | PB13 is on the same net. The firmware does not use PB13. |
| SWDIO output (TMS out) | PB14 | SWD connector pin 4 | |
| SWDIO input (TMS in) | PB12 | | Through 100 Ω to SWDIO |
| NRST (SRST) | PB0 | SWD connector pin 5 | |
| GND | | SWD connector pin 3 | |
| UART TX, RX | PA2, PA3 (USART2) | TX/RX jumper header | On the Nucleo board, two solder bridges connect the UART to the target MCU. |
| Vref sense | PA0 | | Divider 2 from the 3.3 V of the Nucleo board. The resistor from SWD connector pin 1 is not fitted, so the target voltage does not reach PA0. A broken-off board reads 0 V. |
| State LED | PA9 | | Bicolor LED. High: red. Low: green. Idle is green, activity switches both off, a fault is red. |
| USB D+ pull-up | PA15 (`USB_RENUMn`) | | An NPN transistor connects the 1.5 kΩ pull-up. High connects, low disconnects. PA15 is an open-drain output (`usbPullUpOpenDrain` in the board definition). When PA15 is released, the divider on the base sets about 2.9 V on D+. A 3.3 V push-pull output gives only about 2.4 V. |

The board has these limits:

- The board has an SWD connector only. TDI (PA7) and TDO (PA6) are not connected, so JTAG does not reach a target.
- SWO (PA10) is on SWD connector pin 6. The firmware does not use it.
- A one-wire target (WCH-Link, CH32V00x) needs an external pull-up of 1 kΩ to 2.2 kΩ from SWDIO to 3.3 V.
  The internal pull-up of PB12 is too slow for the read bits (see [One-wire timer](wch-link.md#one-wire-timer)).
  Without the pull-up, a CH32V006 did not connect. With 1 kΩ on the target side, it connected.
  Put the pull-up on the target, or on the probe from SWD connector pin 4 to the 3.3 V pad (see [SWD pads of the MCU](#swd-pads-of-the-mcu)).
  SWD connector pin 1 is a sense input. It does not supply 3.3 V.
- The board has no key, no RTCK and no target power switch.
  The bootloader uses SWO (PA10) as its key: connect SWD connector pin 6 to GND (pin 3), then connect the board to USB.
  The firmware does not read this key, so the personality key gesture is not available.
  The bootloader reads this key at every reset, and the personality switch also goes through a reset.
  Thus an unpowered target, or a Nucleo target that holds PB3 low, can keep the probe in the bootloader.
  On an MB1136 Nucleo that is not broken off, SWO also connects to PB3 of the target MCU through SB15. If the target drives PB3 low, open SB15. Other Nucleo boards use other bridges. Read the user manual of your board.
- `PWR_ENn` (PB15) switches the 5 V of the Nucleo target side. Low is on. The firmware does not drive PB15, so a Nucleo that is not broken off gets no target power from the ST-Link USB, and Vref reads 0 V. Supply the Nucleo from another source, or break the ST-Link part off.
- PA15 is JTDI after the reset. Thus the firmware disables the JTAG-DP of the MCU, and SWD stays on.

### SWD pads of the MCU

The MCU (STM32F103CBT6) has no SWD header.
To write the bootloader, connect the debug probe to the solder bridge pads of the "reserved" group.
Use the pad on the side away from the jumper header.
On MB1360, this is the pad next to the silkscreen label of the solder bridge (for example `SB8`).
The pads are different on the two boards:

| Signal | MCU pin | MB1136 | MB1360 |
|---|---|---|---|
| SWCLK (`STM_JTCK`) | PA14 (pin 37) | SB6 | SB8 |
| SWDIO (`STM_JTMS`) | PA13 (pin 34) | SB10 | SB12 |
| NRST (`STM_RST`) | NRST (pin 7) | SB11. The other pad is GND. | JP1. The other pin is GND. |
| 3.3 V | | SB4 | SB6 |
| GND | | SB8 | SB10 |

The pads of the "reserved" group are open. Do not close them.
The pad on the side of the jumper header connects to a probe signal through a closed "default" solder bridge.
Make sure that solder does not touch the two pads of a bridge:

- GND bridge (SB8 on MB1136, SB10 on MB1360): the inner pad is SWDIO of the probe (PB14, SWD connector pin 4).
  A short on this bridge connects SWDIO to GND. SWDIO then reads low in all states, and no target connects.
- 3.3 V bridge (SB4 on MB1136, SB6 on MB1360): the inner pad is SWCLK of the probe (PA5 and PB13). A short connects SWCLK to 3.3 V.

If possible, connect the GND of the probe to SWD connector pin 3.
Measure each pad to its MCU pin before you connect the probe.
The original firmware has read protection: see [Install the bootloader](firmware-update.md#install-the-bootloader).

## YD-CH32V307VCT6 development board

The board `ydch32v307` is the YD-CH32V307VCT6 development board V1.0.
It has a CH32V307VCT6 (LQFP100), an 8 MHz crystal and a 32.768 kHz crystal.
It is the development board for the port of the firmware to the CH32V307, before OpenMUPP v1 was available.
The board start-up of the firmware (see [Start-up and LEDs](#start-up-and-leds)) sets the clock (144 MHz from the crystal), the 1 ms SysTick and the safe state of the board pins.
If the crystal or the PLL does not start, the clock stays on HSI and the state LED (`LED2`, PB4) flashes fast (the clock fault pattern).

The firmware image can have all personalities and the RISC-V bridge.
The presets `ydch32v307`, `ydch32v307-cmsis-dap`, `ydch32v307-dual` and `ydch32v307-all` build it.
These images have the CMSIS-DAP v1 (HID) interface and the AVR commands by default (see [AVR](avr.md)).
A multi image or an image with the RISC-V bridge keeps the stored personality and the bridge mode in the last 256-byte page of the 480 KB flash, at `0x08077F00` (see [Multi image](usb-device.md#multi-image)).
This page is in the non-zero-wait area of the flash. The image links into the zero-wait area (256 KB in the default memory split), so the page takes no flash from the image.
An erased half-word of the CH32V307 flash reads `0xE339`, not `0xFFFF`. The driver maps it to an erased slot.
For each erase and write of the page, the firmware sets HCLK to 72 MHz, because the flash clock must not be more than 60 MHz (RM section 32.1).
Then the baud rate of the UART bridge is wrong for up to 16 ms.
The preset `ydch32v307-wch-link` builds an image with only the WCH-Link personality. It has the one-wire engine (see [One-wire timer](wch-link.md#one-wire-timer)).
This image builds and links (37 KB).
On the YD board, USB, JTAG connect and SWD connect work.
The CMSIS-DAP image runs USB at high speed with 512-byte packets (see [High speed](usb-device.md#high-speed-ch32v307)).
The WCH-Link image runs USB at full speed.
Notes on the parts and their tests:

- The JTAG and SWD engines use the bit-bang code with the SysTick cycle counter (`SysTick->CNT`).
  The SWD timing is measured: timed up to 2 MHz, untimed with NOP pads above 2 MHz, 9.6 MHz at most (see [CH32V307 padded untimed engine](clock-pacing.md#ch32v307-padded-untimed-engine)).
- PCLK2 is HCLK (144 MHz). Each Vref measurement sets PCLK2 to HCLK / 2 (ADC clock 12 MHz), and the ADC clock is off between the measurements.
  The dongle measures Vref each 100 ms.
  The UART bridge uses UART7 on APB1 (144 MHz), so the change of PCLK2 has no effect on its baud rate.
  The UART bridge accepts 2198 baud to 9 Mbaud (see [Line coding](uart-bridge.md#line-coding)).
  DMA moves the UART data (see [DMA on the CH32V307](uart-bridge.md#dma-on-the-ch32v307)).
  A loopback test (wire from PC2 to PC3) passes all formats from 9600 baud to 2 Mbaud, and the formats 8N, 8E, 7E and 7O at 3, 4 and 6 Mbaud.
  The `DAP_UART_*` loopback test passes all formats up to 2 Mbaud.
  The receive errors are tested with a second UART on PC3 at 115200 baud and 1 Mbaud, with the bridge at 8E1.
  Data with odd parity sets the parity error bit of `DAP_UART_Status`, and data at half the baud rate sets the framing error bit.
  When the line is idle, the bits stay clear.
  JTAG bit-bang is within 0.12 % of the request up to 1124 kHz.
- The JTAG fast path (SPI and DMA) passes with OpenOCD from 1125 to 9000 kHz (see [CH32V307 JTAG](clock-pacing.md#ch32v307-jtag)).
  JTAG-DP transfers (pyOCD, `DAP_Transfer`) pass at 2250, 4500 and 9000 kHz with a wire as the TCK link. With a resistor, they fail ([issue #16](https://github.com/OpenMUPP/OpenMUPP/issues/16)).
- The one-wire engine (TIM10 and DMA2) passes with wlink and minichlink on a CH32V003 (see [CH32V003 on the YD-CH32V307VCT6](wch-link.md#ch32v003-on-the-yd-ch32v307vct6-one-wire)).
- There is no bootloader entry: `VERSALOON_FW_UPDATE` and the bootloader code of the switch commands are not available, and openmupp-bootloader does not support the board.
- The settings page (multi image, stored bridge mode) builds.

The board definition is `src/board/boards/YdCh32V307.h`.
The pin map uses only pins that the LQFP64 and QFN68 packages also have. OpenMUPP v1 uses the LQFP64 package and the same pins for JTAG, SWD and debugWIRE.
All signals are 3.3 V. The board has no level shifters and no target power switch.

![Pinout of the YD-CH32V307VCT6 development board](images/ydch32v307-pinout.svg)

The image is a top view of the board. P3 is on the top edge and P2 is on the bottom edge.
Pin 1 of the two headers is at the end with P4 and the USB2 connector. The nets come from the board schematic V1.0.

| Signal | Pin | Header pin |
|---|---|---|
| TCK / SWCLK | PB13 | P3-45 |
| TDI | PB15 | P3-43 |
| TDO | PB14 | P3-44 |
| TMS / SWDIO (out and in) | PC11 | P3-21 |
| TCK link (JTAG fast path) | PC10 | P3-22 |
| SRST | PB12 | P3-46 |
| TRST | PB9 | P3-5 |
| RTCK | PA8 | P3-30 |
| UART TX / RX (UART7) | PC2 / PC3 | P2-17 / P2-18 |
| SWO (USART2 RX) | PA3 | P2-22, wire to PB14 (P3-44) |
| Vref sense (3.3 V maximum) | PB0 | P2-29 |
| State LED (`LED2`, green, active high) | PB4 | on the board |
| USB LED (`LED1`, red, active high) | PA15 | on the board |
| Key (`USR`, active low) | PB3 | on the board |

The UART bridge uses UART7 on its default pins PC2 and PC3 (AFIO `USART7_RM` = 00).
The remap pins of UART7 (PA6, PA7) are not used: on this board, they are also DO and DI of the SPI flash U4.

The board has the JTAG fast path (see [JTAG fast path](usb-device.md#jtag-fast-path)).
Connect TCK (PB13, P3-45) to PC10 (P3-22). Do not connect PC10 to the target.
Without this link, JTAG fails at the speeds of the fast path (1125 kHz and more).

The board definition has PA3 (USART2 RX) as the SWO input (issue [#5](https://github.com/OpenMUPP/OpenMUPP/issues/5)).
PB14 (TDO) has no UART RX and no timer input capture, so it cannot receive SWO.
Connect a wire from PB14 (P3-44) to PA3 (P2-22). This is the same pattern as the TCK link.
On the board schematic V1.0, only the MCU and P2-22 connect to PA3.
The wire does not change JTAG: PA3 is a floating input while the SWO receiver is off.
While the receiver is on, PA3 has the internal pull-up in UART mode and the internal pull-down in Manchester mode. PB14 stays a floating input.

The board definition also has PB11 (USART3 RX) as the read-back pin of SRST, for debugWIRE.
The AVR commands use it for debugWIRE (see [avr.md](avr.md#debugwire)).
The USART3 receiver gives the lowest debugWIRE baud rate: 2198 baud at the 144 MHz APB1 clock (the BRR register has 16 bits).
debugWIRE runs at the target clock divided by 128. Thus the target clock must be 282 kHz or more.
A target on the 128 kHz oscillator cannot use debugWIRE on this board. ISP programming works at 128 kHz.

Use a wire as the link. With a resistor as the link, JTAG-DP transfers on the fast path fail (see [TCK link](clock-pacing.md#tck-link) and [issue #16](https://github.com/OpenMUPP/OpenMUPP/issues/16)):

- With 2.2 kΩ, a rising TMS edge on PC11 couples into PC10 as a short pulse. SPI3 counts it as a clock, and TMS is then one bit early.
- With 330 Ω, some AP memory reads return incorrect data. An analyzer probe on PC10 removes the fault. The cause is not measured.
- OpenOCD does not see the 2.2 kΩ fault, because each shift of its scans has one TMS value. pyOCD fails with both resistors.

Use pyOCD or `DAP_Transfer` to check the link, not only OpenOCD.

A resistor limits the current when other code drives PC10 as an output (for example UART4_TX or the microSD card). The wire gives no such protection.
For a probe PCB, it is not known if a resistor or a wire is better. Test the link on the PCB with pyOCD (`tools/hwtest/pyocd_jtag_test.py`) at 9000 kHz, not only with OpenOCD.
Keep the microSD slot empty: PC10 and PC11 are also DAT2 and DAT3 of the card.

The board uses the [ch32v00x-system](https://github.com/armint/ch32v00x-system) library (submodule `dependencies/ch32v00x-system`), not system-stm32.
The image has no bootloader: write it with a WCH-LinkE or another probe on the SWD header `P4` (PA13 SWDIO, PA14 SWCLK).
