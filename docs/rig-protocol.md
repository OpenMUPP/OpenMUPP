# Factory test rig: command protocol

The factory test rig tests each OpenMUPP v1 board after assembly.
This document specifies the messages between its three parts:

- The **rig firmware** runs on a YD-CH32V307VCT6 board. It runs the test sequence and decides PASS or FAIL.
- The **host program** runs on the test PC. It relays commands between the rig and the board under test (DUT). It shows the operator messages. It has no test logic.
- The **DUT test image** runs on the DUT. It does what the rig tells it and reports its own measurements.

The C++ implementation is `rig/common/RigProtocol.h`.
The rig firmware and the DUT test image ([rig-dut-image.md](rig-dut-image.md)) include it.
The C++ unit tests are in `tests/TestRigProtocol.cpp`.
The host program ([rig-host.md](rig-host.md)) has a Python codec, `host/src/openmupp/rig/protocol.py`, with the same tests in `host/tests/test_rig_protocol.py`.

## Links

```mermaid
flowchart LR
    rig["Rig firmware"] -- "USB" --- host["Host program"]
    host -- "USB" --- dut["DUT test image"]
```

The rig and the DUT each connect to the test PC with USB.
The rig has no direct command link to the DUT.
The rig sends each DUT command to the host program, and the host program sends it to the DUT.
Thus the command link works at each target voltage (`VTREF`), also when `VTREF` is off.
The UART on J4 stays free for its own test.

Both links use the same frames on a byte stream, for example a CDC-ACM serial port.
The line coding of the serial port has no effect.

## Frame

All multi-byte values are little-endian.

| Offset | Size | Field | Value |
|---|---|---|---|
| 0 | 1 | Sync | `0xA5` |
| 1 | 1 | Route | Bits 0 to 3: the destination. Bits 4 to 7: the source. The endpoint values are 0 host, 1 rig, 2 DUT. |
| 2 | 1 | Sequence | Set by the sender of a request. The reply has the same value. |
| 3 | 1 | Code | The command code. A reply has bit 7 set (the request code plus `0x80`). |
| 4 | 1 | Length | Payload length, 0 to 57 |
| 5 | Length | Payload | |
| 5 + Length | 2 | CRC | CRC-16/CCITT-FALSE (polynomial `0x1021`, initial value `0xFFFF`) of the bytes from offset 1 to the end of the payload |

A frame is 64 bytes or less, so that it fits one full-speed bulk packet.

### Rules

- Each request gets exactly one reply.
  The reply goes to the source of the request.
  The source of the reply is the role of the endpoint that replies.
- The first payload byte of each reply is the status (see below).
  The data of the reply follows the status.
- A receiver drops bytes until it finds a sync byte.
  It drops a frame with a destination or a source above 2, a length above 57, or a bad CRC.
  Then it searches for the next sync byte after the start of the dropped frame.
- The host program relays a frame by its destination only.
  It does not decode the payload of a relayed frame:
  - From the rig, destination DUT: the host program sends the frame to the DUT.
  - From the DUT, destination rig: the host program sends the frame to the rig.
  - Destination host: the host program executes the command and replies.
- The rig and the DUT ignore a frame with a different destination, except Ping (see below).
- The protocol has no retry.
  A sender that gets no reply within its timeout reports an error.

### Status

| Value | Name | Meaning |
|---|---|---|
| 0 | Ok | The command is done. |
| 1 | UnknownCode | The receiver does not know the code. |
| 2 | BadLength | The payload length is wrong for the code. |
| 3 | BadArgument | A payload value is out of range. |
| 4 | Refused | A safety rule of the board refuses the command, for example the VPP gate or the target supply order. |
| 5 | Failed | The command started but did not complete, for example a supply fault. |

## Commands

The protocol version is 1.

### All endpoints

| Code | Name | Request payload | Reply data |
|---|---|---|---|
| `0x00` | Ping | none | Version (u8), role (u8, the endpoint value of the receiver) |

The rig and the DUT reply to a Ping with any destination.
The host program sends Ping with the source host to each serial port, because it does not know the role of a port yet.
The reply goes back to the host program, and the role tells it which port is the rig and which port is the DUT.
The rig can also send Ping with the destination DUT and the source rig through the host program.
The DUT then replies to the rig.

### Destination host

The rig sends these commands.

| Code | Name | Request payload | Reply data |
|---|---|---|---|
| `0x01` | Log | UTF-8 text, no terminator | none |
| `0x02` | Prompt | UTF-8 text, a question for the operator | Answer (u8): 0 no, 1 yes |
| `0x03` | Result | u8: 0 FAIL, 1 PASS | none |

### Destination DUT

The rig sends these commands through the host program.

| Code | Name | Request payload | Reply data |
|---|---|---|---|
| `0x10` | SetPin | Signal (u8), level (u8: 0 low, 1 high) | none |
| `0x11` | SetPinMode | Signal (u8), mode (u8: 0 input, 1 push-pull output, 2 open-drain output) | none |
| `0x12` | ReadPin | Signal (u8) | Level (u8) |
| `0x13` | ReadAdc | ADC channel (u8) | Voltage in mV (u16) |
| `0x14` | SetSupply | Target supply (u8: 0 off, 1 3.3 V, 2 5 V) | none |
| `0x15` | SetVpp | VPP in mV (u16), 0 is off | none |
| `0x16` | SetUartMode | Mode (u8: 0 off, 1 two-wire, 2 single-wire), baud rate (u32) | none |
| `0x17` | UartSend | The bytes to send, 1 to 57 | none |
| `0x18` | UartRead | Maximum count (u8, 1 to 56) | The received bytes |
| `0x19` | SetLed | LED (u8: 0 power, 1 state, 2 USB), state (u8: 0 off, 1 on) | none |
| `0x1A` | ReadUid | none | The chip UID, 12 bytes |

In single-wire mode, the DUT reverses the UART TX level shifter (U6) and reads J4 pin 13.

The DUT keeps the safety rules of the board for SetSupply and SetVpp: the target supply order, the VPP gate and sequence, and the fault handling.
It replies Refused when a rule refuses the command.

### Signals

The signal values 1 to 20 are the J4 pin numbers.
The DUT maps each J4 pin to its MCU pin.
A J4 pin without an MCU pin (GND, `VTREF`, VPP) gives BadArgument.
Pin 12 (nRESET) and pin 16 (adapter ID) also give BadArgument.
For nRESET, use the board signals nRESET drive and nRESET read-back. For the adapter ID, use ReadAdc.

The other signal values are board signals of OpenMUPP v1:

| Value | Signal | Note |
|---|---|---|
| `0x40` | `DIR_OUT` | Direction of the output level shifter |
| `0x41` | `DIR_SWDIO` | Direction of the SWDIO level shifter |
| `0x42` | UART TX direction | Direction of U6 |
| `0x43` | TCK read-back | |
| `0x44` | TDI read-back | |
| `0x45` | `AUX1` read-back | |
| `0x46` | nRESET read-back | |
| `0x47` | nRESET drive | Gate of Q1. High pulls nRESET low. |
| `0x48` | `~FAULT` 3.3 V | |
| `0x49` | `~FAULT` 5 V | |
| `0x4A` | Key SW1 | |

### ADC channels

| Value | Channel | Value in the reply |
|---|---|---|
| 0 | `VTREF` | mV at J4 pin 1, divider ratio corrected |
| 1 | +5V | mV of the USB supply, divider ratio corrected |
| 2 | `VPP_SENSE` | mV of the VPP boost output, divider ratio corrected |
| 3 | `VPP_SENSE2` | mV at J4 pin 19, divider ratio corrected |
| 4 | Adapter ID | mV at the ADC pin |
| 5 | Board ID | mV at the ADC pin |
