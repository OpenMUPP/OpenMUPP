# Factory test rig: rig firmware

The factory test rig tests each OpenMUPP v1 board after assembly.
The rig is a YD-CH32V307VCT6 development board with the rig shield on its headers P2 and P3.
A straight ribbon cable connects the rig shield to J4 of the board under test (DUT).
The **rig firmware** runs the test sequence on the rig, measures the J4 lines and decides PASS or FAIL.
The DUT runs the DUT test image (see [rig-dut-image.md](rig-dut-image.md)).
The host program on the test PC relays the commands between the rig and the DUT (see [rig-protocol.md](rig-protocol.md)).

The rig firmware is in `rig/`.
It is a separate image, not a personality of the probe firmware.
It runs on the YD-CH32V307VCT6 board only.

This version has the digital-path and level tests at `VTREF` 3.3 V.
The analog tests (target supply, VPP, overcurrent), the LDO and the loads are not in this version.

## Build

Use the preset `ydch32v307-rig`:

```sh
cmake --preset ydch32v307-rig
cmake --build --preset ydch32v307-rig
```

The preset sets the CMake option `MUPP_RIG=ON` for `BOARD=ydch32v307`.
With `MUPP_RIG=ON`, the build makes only the rig firmware, not the probe images.
The build directory `build/ydch32v307-rig` gets these files:

- `openmupp-rig.hex` and `openmupp-rig.bin`.
- A copy of each, with the board, the build type and the version in the name.

The image starts at `0x08000000` and has no bootloader.
Write it with wchisp through the ROM bootloader of the CH32V307, or with a WCH-Link probe.

## Prepare the YD board

- Remove the SPI flash U4 (W25Qxx). Then PA2, PA5, PA6 and PA7 are free ADC inputs.
  The YD schematic shows an exposed pad (pin 9) on U4, so the package is possibly WSON-8, not SOIC-8.
  Examine the package on the board before you select the tool.
- Bridge the solder jumper `USB-VIN`.
  Diode D3 of the YD board goes from `VIN` (P3 pin 47) to `V+`.
  Without the bridge, `VIN` has no voltage when USB supplies the board, and the `VTREF` LDO has no supply.
- Do not use the microSD slot.

## Pins

| Function | Pins | Note |
|---|---|---|
| Drive of the J4 lines 4, 6, 8, 10, 11, 12, 13, 14, 15, 17, 18 | PE0 to PE6, PE9 to PE12 | Open-drain, 470 Ω to the line. The firmware only pulls a line low or releases it. |
| ADC read of the same J4 lines | PA0, PA1, PA3, PB0, PB1, PC2, PC3, PC4, PC5, PA2, PA6 | Divider 100 kΩ / 150 kΩ: the pin has 0.6 of the line voltage. |
| ADC read of `VTREF` (J4 pin 1) | PA5 | Divider 100 kΩ / 150 kΩ |
| ADC read of VPP (J4 pin 19) | PA7 | Divider 100 kΩ / 27 kΩ |
| LDO enable, `VTREF` load, VPP load | PE13, PE15, PE7 | Low outputs: off. High: on. |
| LDO switch (U201 ON) | PE14 | Low output: off. High: on. At reset, PE14 is an input and R201 holds the switch off. |
| LDO set point | PA4 (DAC channel 1) | Not used in this version. When PA4 has high impedance, the LDO output goes to about 4.2 V. Thus set the DAC before you set PE13 high. |
| Start key | PB3 (USR key) | Active low |
| PASS LED | PB4 (green) | |
| FAIL LED | PA15 (red) | |
| USB to the test PC | PB6, PB7 (USBHS) | One CDC-ACM serial port |

The ADC reference is the 3.3 V supply of the YD board.
The firmware does not calibrate it yet.
Each reading is the mean of 8 conversions with the longest sample time.

## Safe state

The rig firmware keeps the rig shield safe:

- At reset, all drive pins are inputs, so all J4 lines are released.
  The pull-down resistors on the shield hold the LDO and the loads off.
- At start, the firmware sets the LDO enable, the LDO switch and the loads to low outputs.
- After each test, the firmware releases all lines.
  It tells the DUT to make its pins inputs, to turn off its directions and its nRESET drive, and to turn off its target supply.
  When the DUT did not reply to the first Ping, the firmware sends no DUT commands, because each one only waits for its timeout.

## Operation

1. Connect the rig and the DUT to the test PC, and start the host program.
2. Push the USR key of the rig.
   Both LEDs come on while the test runs.
3. Read the result: the green LED shows PASS, the red LED shows FAIL.
   The LED stays on until the next test.

The rig starts a test only when the host program has the serial port configured.
A rig without its crystal shows FAIL and does not start USB.

## Test sequence

The rig sends each DUT command through the host program and waits 500 ms or less for each reply.
A DUT command that does not get the status Ok stops the test with FAIL.
After each change, the rig waits 5 ms for the RC filters at its ADC pins.

1. **DUT check.** The rig sends Ping to the DUT. The DUT must reply with the protocol version and the role DUT.
2. **Static check at `VTREF` 0 V.** The DUT turns off its target supply. All DUT pins become inputs. Then the DUT turns off its direction pins and its nRESET drive. The rig releases all lines. `VTREF`, VPP and each J4 line must be low.
3. **Target supply.** The DUT turns on its 3.3 V target supply. `VTREF` must be in its limits. Else the test stops, because the level limits use `VTREF`.
4. **Idle.** All lines must be high: a pull-up on the shield or on the DUT holds each line high.
5. **Rig pull-downs, DUT drivers off.** The rig pulls one line low at a time. The rig ADC must read that line low and all other lines high. The DUT reads all lines and the read-backs of TCK, TDI and `AUX1`. Only the pulled line may read low. This step finds shorts, open lines and faults of the DUT input paths and read-back paths.
6. **DUT outputs high.** Steps 6 to 8 run only when steps 1 to 5 found no fault. The DUT sets its pins high and makes them outputs. Then it sets `DIR_OUT`, `DIR_SWDIO` and the UART TX direction high. The lines that the DUT drives must be at the driven high level.
7. **Walking 0.** The DUT drives one line low at a time: an MCU pin, or Q1 for nRESET. That line must be low, and all other lines must stay high.
8. **Walking 1.** The rig pulls the DUT inputs (TDO, RTCK, UART RX) low, and the DUT drives all its outputs low. Then the DUT drives one output high at a time. That line must be high, and all other lines must stay low.
9. **End.** The rig releases all lines. The DUT makes its pins inputs. Then it turns its directions and its nRESET drive off, and turns its target supply off.

While a direction is low, its level shifter drives the MCU pin from the line.
The DUT pins become outputs only in step 6, after steps 4 and 5 found all lines correct.
At the end, the DUT pins become inputs before the directions go low.
Thus no DUT MCU pin drives against a level shifter, also on a DUT with a short or an open line.

The rig sends a log line to the host program for each measured value and each DUT read.
At the end, it sends the result (PASS or FAIL) to the host program.

## Limits

`rig/firmware/RigLimits.h` has the limits as one table.
A limit is in mV, or in per mille of the measured `VTREF`.

| Check | Limit | Reason |
|---|---|---|
| `vtref-off` | 0 mV to 200 mV | `VTREF` with the DUT supply off |
| `static-low` | 0 mV to 200 mV | A J4 line or VPP with the DUT supply off |
| `vtref` | 3135 mV to 3465 mV | The 3.3 V target supply, ±5 % |
| `released-high` | 90 % to 105 % of `VTREF` | A line that only a pull-up holds high. The 250 kΩ rig divider takes about 3.8 % from a 10 kΩ pull-up. |
| `driven-high` | 95 % to 105 % of `VTREF` | A line that a DUT output drives high |
| `dut-low` | 0 mV to 250 mV | A line that a DUT output or Q1 pulls low |
| `rig-low` | 0 mV to 700 mV | A line that the rig pulls low through 470 Ω. Against the 2.2 kΩ SWDIO pull-up at 3.3 V, the level is about 0.6 V. Against 10 kΩ, it is about 0.15 V. |

## DUT signals

The rig uses the J4 pin numbers and the board signals of the protocol (see [rig-protocol.md](rig-protocol.md#signals)).
`rig/firmware/RigLines.h` has the table of the 11 lines:

| J4 pin | Line | DUT driver | DUT read |
|---|---|---|---|
| 4 | TMS/SWDIO | MCU pin, with `DIR_SWDIO` high | MCU pin, with `DIR_SWDIO` low |
| 6 | TCK | MCU pin, with `DIR_OUT` high | MCU pin, with `DIR_OUT` low, and the TCK read-back |
| 8 | TDO | none | MCU pin |
| 10 | TDI | MCU pin, with `DIR_OUT` high | MCU pin, with `DIR_OUT` low, and the TDI read-back |
| 11 | RTCK | none | MCU pin |
| 12 | nRESET | Q1 (nRESET drive) pulls low | nRESET read-back |
| 13 | UART TX | MCU pin, with the UART TX direction high | MCU pin, with the UART TX direction low |
| 14 | UART RX | none | MCU pin |
| 15 | TRST | MCU pin, with `DIR_OUT` high | MCU pin, with `DIR_OUT` low |
| 17 | `AUX1` | MCU pin, with `DIR_OUT` high | MCU pin, with `DIR_OUT` low, and the `AUX1` read-back |
| 18 | `AUX2` | MCU pin, with `DIR_OUT` high | MCU pin, with `DIR_OUT` low |

The DUT test image must give these signals the behavior in this table.
Not verified on hardware: that the TCK, TDI and `AUX1` read-backs show the line level while `DIR_OUT` is low.

## USB

The rig is a USB device with one CDC-ACM serial port, `1209:0003`, with the product string "OpenMUPP test rig".
The probe images and the DUT test image use `1209:0001`, so the rig has its own ID.
The rig uses high speed when the host has it.
The host program finds the rig with a Ping to each serial port: the rig replies with the role rig.
The rig replies to Ping also while a test runs.

## Tests

The host unit tests (`tests/TestRigDigital.cpp`) run the link and the test sequence on a fake rig, a fake host program and a fake DUT (`tests/FakeRigBench.h`).
The fake has a model of the J4 lines: the pull-ups, the rig pull-downs and the DUT drivers.
The tests check these items:

- A good DUT passes.
- On a good DUT and on each faulty DUT, no DUT MCU pin drives against its level shifter.
- Shorts between lines and to GND, open lines, dead DUT drivers, stuck DUT inputs and read-backs, and a low target supply each give FAIL.
- The rig and the DUT end in the safe state after each run.
- A DUT that does not reply gives FAIL after one timeout, and the rig still sends the result.
- The link replies to a Ping from the host program, also during a call, and drops a late reply.
