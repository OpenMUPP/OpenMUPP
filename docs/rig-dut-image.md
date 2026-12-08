# Factory test rig: DUT test image

The factory test rig tests each OpenMUPP v1 board after assembly.
The board under test is the DUT.
During the test, the DUT runs the **DUT test image**.
The image does what the rig firmware tells it (see [rig-firmware.md](rig-firmware.md)).
It reports its own measurements.
The host program on the test PC relays the commands between the rig and the DUT (see [rig-protocol.md](rig-protocol.md)).

The DUT test image is in `rig/dut/`.
It is a separate image, not a personality of the probe firmware.
The production images contain no test code.
It runs on OpenMUPP v1 only.

This version has the commands of the digital-path tests.
It also has the target supply and VPP commands, with the safety rules of the board.
The UART commands are not in this version: they give the status UnknownCode.

## Build

Use the preset `openmuppv1-dut`:

```sh
cmake --preset openmuppv1-dut
cmake --build --preset openmuppv1-dut
```

The preset sets the CMake option `MUPP_RIG=ON` for `BOARD=openmuppv1`.
With `MUPP_RIG=ON`, the build makes only the DUT test image, not the probe images and not the bootloader.
The build directory `build/openmuppv1-dut` gets these files:

- `openmupp-dut.hex` and `openmupp-dut.bin`.
- A copy of each, with the board, the build type and the version in the name.

The image starts at `0x08000000` and has no bootloader.
To write it, hold SW1 (BOOT0) on the DUT while you connect USB.
The ROM bootloader of the CH32V307 then starts, and the host program writes the image with wchisp.

## USB

The DUT is a USB device with one CDC-ACM serial port, `1209:0001`, with the product string "OpenMUPP DUT test image".
It uses high speed when the host has it.
The serial number is the chip UID.
The host program finds the DUT with a Ping to each serial port: the DUT replies with the role DUT.
A DUT without its crystal does not start USB. It sets the red state LED (D4) on.

## Safe state

At the start, the image puts the board into the safe state:

- The target supply and VPP are off.
- The MCU pins of the J4 lines with an output shifter are inputs.
- `DIR_OUT`, `DIR_SWDIO` and the UART TX direction are low outputs. Thus no shifter drives a J4 line.
- The nRESET drive (gate of Q1) is a low output.

The image sets the pins to inputs before it sets the directions low.
Thus no MCU pin drives against its level shifter.

## Signals

`rig/dut/DutSignals.h` has the signal table.
It gives the behavior of the table in [rig-firmware.md](rig-firmware.md#dut-signals):

| Signal | MCU pin | SetPinMode | SetPin | ReadPin |
|---|---|---|---|---|
| J4 pin 4 (TMS/SWDIO) | PC11 | yes | yes | yes |
| J4 pin 6 (TCK) | PB13 | yes | yes | yes |
| J4 pin 8 (TDO) | PB14 | no | no | yes |
| J4 pin 10 (TDI) | PB15 | yes | yes | yes |
| J4 pin 11 (RTCK) | PA8 | no | no | yes |
| J4 pin 13 (UART TX) | PA6 | yes | yes | yes |
| J4 pin 14 (UART RX) | PA7 | no | no | yes |
| J4 pin 15 (TRST) | PB9 | yes | yes | yes |
| J4 pin 17 (`AUX1`) | PA2 | yes | yes | yes |
| J4 pin 18 (`AUX2`) | PA0 | yes | yes | yes |
| `DIR_OUT` | PB10 | no | yes | yes |
| `DIR_SWDIO` | PC3 | no | yes | yes |
| UART TX direction | PC9 | no | yes | yes |
| TCK, TDI, `AUX1` read-back | PC6, PC7, PC8 | no | no | yes |
| nRESET read-back | PB11 | no | no | yes |
| nRESET drive (gate of Q1) | PB12 | no | yes | yes |
| `~FAULT` 3.3 V, `~FAULT` 5 V | PA11, PA12 | no | no | yes |
| Key SW1 | PB3 | no | no | yes |

- "no" gives the status BadArgument, and the pin does not change.
- The fixed level shifter U4 drives the MCU pins of TDO, RTCK, UART RX and the read-backs. Thus these pins stay inputs.
- The direction pins and the nRESET drive are always outputs. SetPin sets their level.
- SetPin on a J4 line sets the output level. The level has an effect only when the pin is an output.
- ReadPin gives the level at the MCU pin, also for an output.
- The other J4 pins give BadArgument: GND, `VTREF`, VPP, pin 2, pin 12 (nRESET) and pin 16 (adapter ID).

The image does not check the order of the pin modes and the directions.
The rig firmware does it (see [rig-firmware.md](rig-firmware.md#test-sequence)).

## ADC channels

ReadAdc reads ADC1, with the mean of 8 conversions.
The ADC reference is the 3.3 V supply of the board.

| Channel | MCU pin | Scale |
|---|---|---|
| `VTREF` | PB0 | Divider R5, R6: × 2 |
| +5V | PC0 | Divider R45, R46: × 2 |
| `VPP_SENSE` | PA4 | Divider R47, R48: × 127 / 27 |
| `VPP_SENSE2` | PC1 | Divider R50, R51: × 127 / 27 |
| Adapter ID | PB1 | mV at the pin |
| Board ID | PC2 | mV at the pin |

A failed conversion gives the status Failed.

## Target supply and VPP

SetSupply and SetVpp use the drivers of the probe firmware (`src/protocol/TargetPower.h`, `src/protocol/Vpp.h`).
Thus they keep the safety rules of OpenMUPP v1 (see `docs/hardware.md` in [openmupp-v1](https://github.com/OpenMUPP/openmupp-v1)):

- **Target supply order.** A change between 3.3 V and 5 V turns off both switches first. For 5 V to 3.3 V, the driver also waits until `VTREF` is below 3.4 V.
- **External supply.** The driver does not turn on a switch when the target has its own supply.
- **Fault handling.** A falling edge on a `~FAULT` line turns off both switches in the interrupt. The main loop also turns off the supply when `VTREF` stays low.
- **VPP sequence.** The driver sets the DAC before `VPP_EN`, and it checks `VPP_SENSE` before `VPP_ON`. A short on pin 19 turns VPP off.

The gates read the board ID and the adapter ID again at each command:

- The target supply needs a known board ID and an adapter ID that is not a fault.
- VPP also needs an adapter ID that allows VPP (slot 8 or slot 9), with the adapter limit of the probe firmware.

The rig shield has the adapter ID 7 (27 kΩ), a free ID.
Thus the DUT replies Refused to SetVpp on the rig, until the analog tests define their rule.

The status of SetSupply and SetVpp:

| Status | Meaning |
|---|---|
| Ok | The supply or VPP is at the requested state. |
| Refused | A rule refused the command. An overload that holds the rail low also gives Refused. |
| Failed | A `~FAULT` line went low during the switch-on, or VPP did not reach its level, or pin 19 has a short. |

After Refused or Failed, the supply or VPP is off, or stays as it was.

## Tests

The host unit tests (`tests/TestRigDut.cpp`) run the command handler on fake pins, a fake target supply and a fake VPP boost.
They check these items:

- Ping with each destination, and no reply to other frames to the rig or the host.
- The safe state at the start, with the pins as inputs before the directions go low.
- The signal table: the MCU pin and the permitted commands of each signal.
- The status of each command: wrong lengths, wrong values, unknown codes.
- ReadAdc with the divider scale of each channel.
- SetSupply: the change sequence, an external supply, the gate, an overload and a switch fault.
- SetVpp: the gate on the rig shield and on a high-voltage adapter, the adapter limit and a short on pin 19.
