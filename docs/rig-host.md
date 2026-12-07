# Factory test rig: host program

The factory test rig tests each OpenMUPP v1 board after assembly (see [rig-protocol.md](rig-protocol.md)).
The **host program** runs on the test PC.
It is the command `mupp rig` of the `openmupp` package in `host/`.
It has no test logic: the rig firmware decides PASS or FAIL.

The host program does these tasks:

1. It finds the rig and the DUT serial ports.
2. It writes the DUT test image with `wchisp`.
3. It relays each frame with the destination DUT from the rig to the DUT, and each reply back.
4. It shows the log lines of the rig and the result to the operator.
   It asks the operator each question of the rig.

## Requirements

- The `openmupp` package, with `pyserial` (see [host/README.md](../host/README.md)).
- The external command `wchisp` in the `PATH`, to write the DUT test image.
  The host program needs it only with `--image`.

## Use

1. Connect the rig to the test PC.
2. Hold SW1 (BOOT0) on the DUT while you connect its USB cable. The ROM bootloader of the CH32V307 starts.
3. Run the command:

   ```sh
   mupp rig --image build/openmuppv1-dut/openmupp-dut.bin
   ```

4. Wait for the line "Push the USR key of the rig to start the test". Then push the USR key.
5. Read the log lines and the result.

Without `--image`, the host program does not write the DUT.
Then the DUT must run the test image already.

The command ends after the first result.
The exit code is 0 for PASS, 1 for FAIL and 2 for an error (for example no rig, no DUT or a `wchisp` error).

## Find the ports

The host program checks each serial port with a USB ID and a product string:

| Role | USB ID | Product string |
|---|---|---|
| Rig | `1209:0003` | "OpenMUPP test rig" |
| DUT | `1209:0001` | "OpenMUPP DUT test image" |

A port with another product string gets no data.
Some systems give no product string, for example Windows with `pyserial`.
The host program then sends a Ping to each port with one of these USB IDs (`1209:0001` is also the ID of the probe images).
Thus on such a system, disconnect each other OpenMUPP probe from the test PC.
Else its UART bridge port gets the 7 bytes of the Ping on its target UART.
The role in the Ping reply decides if the port is the rig or the DUT (see [rig-protocol.md](rig-protocol.md)).
The command stops with an error when it finds more than one port for a role.

After `wchisp` writes the image, the DUT needs some seconds to enumerate.
The host program looks for the DUT for 20 s.

## Relay

The host program reads the frames of both ports and sends each frame by its destination only.
It does not decode a relayed payload.

| From | Destination | Action |
|---|---|---|
| Rig | DUT | Send the frame to the DUT. |
| DUT | Rig | Send the frame to the rig. |
| Rig | Host | Run the command and reply. |

The host program drops each other frame.
For the commands with the destination host:

- Log: show the text with the prefix `rig:`.
  The host program replaces the control characters of the text with `?`.
- Prompt: show the question and read `y` or `n` from the operator. The reply has the answer.
- Result: show PASS or FAIL and end.
- Ping: reply with the protocol version and the role host.
- Each other code gets the status UnknownCode.

The host program has no timeout in the relay: the rig and the DUT keep their own timeouts.
It does not repeat a frame (the protocol has no retry).
The host program drops the frames that arrive during the discovery.

## Code

| Module | Purpose |
|---|---|
| `openmupp.rig.protocol` | The frame codec. It matches `rig/common/RigProtocol.h`. |
| `openmupp.rig.host` | The discovery, the `wchisp` call, the relay and the operator output. |

## Tests

The unit tests are `host/tests/test_rig_protocol.py` and `host/tests/test_rig_host.py`.
They need no hardware, no `pyserial` and no `wchisp`.
The codec tests use the cases and the frame vectors of `tests/TestRigProtocol.cpp`.
The host tests use fake serial ports and a fake `wchisp` call.

The host program is not tested on real hardware yet.
