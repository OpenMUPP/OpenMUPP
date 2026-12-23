# mupp-gui

`mupp-gui` is the graphical tool for the probe.
The [README](../README.md#tools) tells how to install it.
Its buttons run the `mupp` commands, so it does the same checks and shows the same messages as the command line.

## Probe list

The window lists each probe with its serial number, board, personality and firmware version.
The list updates each second, so it shows a probe that you plug in or remove.
The update reads only the identity request on EP0, and it does not claim the USB interface.
Thus on Linux, a debugger can use the probe at the same time.
On Windows, only one program can open the probe. While a debugger has the probe open, the probe can go out of the list.
The status bar then shows a message.

A probe with firmware from before the identity request shows `-` for the board and the version.
A failed read also shows `-`. The status bar then shows the error.

### Check for probes

The list shows only the probes that the GUI can access.
On Linux, the status bar tells you to click "Check for probes" when a device gives no access.
When a probe is missing or does not work, click "Check for probes" below the list.
The GUI then searches for probes again and does the checks of `mupp setup --check`.
It does this check only after a click, and not at the start.
The check does not claim the USB interface.

The result is below the button. It shows the age of the check, the number of probes and each problem. The text of a problem also tells the fix when the check knows it.
The check finds these problems:

- libusb does not work.
- The udev rules are missing, or they are from another version (Linux). One line tells this for all rule files.
- The firmware of a probe is too old for the identity request, or the identity request fails.

A note tells about each device that has a known USB ID but gives no access. It can be a probe or another device.

"Install udev rules" is there only when the last check found missing or old rules, thus only on Linux.
It runs `mupp setup`. `pkexec` asks for your password in a dialog.
While the dialog is open, the window does not close.
After the installation, the GUI does the check again. Then plug in the probe again.
When the installation fails or you cancel it, the GUI shows the reason.
To install the rules in a terminal, run `mupp setup`. It shows the `sudo` commands when it cannot install the rules itself.

## Status panel

Select a probe to see its status panel. The panel shows the fields of `mupp status`.
The identity fields update each second.
The CMSIS-DAP fields are the adapter, the supply, VTREF, the mode of the RISC-V bridge, the UART mode and the JTAG wire mode.
To read them, the GUI claims the USB interface. A claim can make the start of a debugger fail.
Thus the GUI reads these fields only at these times:

- when you select the probe,
- after each action,
- when you click "Read CMSIS-DAP fields".

"Read CMSIS-DAP fields" is below the panel. It is there only when the selected probe has the CMSIS-DAP personality.
"Check for probes" does not read these fields.

The panel shows the age of the last read.
When a read fails, for example because a debugger uses the probe, the panel keeps the old values and shows the error.

## Action groups

Below the status panel, each function of the probe has a group.
A group has a title, a short text that tells what the setting does, and the buttons.
"Now:" shows the current value of the setting. The status panel shows the same value.
The group marks the button of the active setting. "Personality" has buttons only for the other personalities, so it marks none.
The buttons do not repeat the title of the group. A screen reader reads the title and the button, for example "RISC-V bridge: Off".

| Group | Buttons | Function |
|---|---|---|
| Personality | "Switch to ..." | Selects the USB protocol of the probe, and thus the tools that can use it. |
| Target power | "3.3 V", "5 V", "Off", "Clear fault" | Selects the supply of the target from the probe (see [Target power](#target-power)). |
| RISC-V bridge | "Off", "On", "Auto" | Lets OpenOCD and probe-rs debug a CH32V target through CMSIS-DAP (see [RISC-V bridge](#risc-v-bridge)). |
| UART | "Normal", "Single wire" | Selects two wires (TX and RX), or one wire on the TX pin. The status panel shows "single" for "Single wire". |
| JTAG wire | "4-wire", "cJTAG", "Auto" | Selects 4-wire JTAG or 2-pin cJTAG. Only OpenMUPP v1 has this group (see [JTAG wire](#jtag-wire)). |
| Reset | "Reset probe" | Restarts the probe. This group has no value. |

The GUI shows only the groups that the active personality and the firmware support.

The bottom of the window shows the result of the last action. It stays in view when you scroll the panels.

### Target power

"5 V" is there only when the board has a 5 V supply. The GUI knows this from the board name, and only OpenMUPP v1 has this supply.
When the board shows `-`, the GUI does not offer 5 V.

5 V can damage a 3.3 V target.
Thus "5 V" first shows a warning. Click "Switch to 5 V" to confirm.
The warning ignores clicks in the first second, so that a double click on "5 V" does not confirm it.
"Cancel", the Esc key and a click outside of the warning send nothing to the probe.

The firmware can refuse a switch-on. The result then shows the possible causes, for example a target that has its own supply (see [Target power](cmsis-dap.md#target-power) in `cmsis-dap.md`).

The firmware reports a supply fault in one reply only.
The status panel and the group keep the text "a fault switched it off" until you click "Clear fault", or until a switch-on at 3.3 V or 5 V succeeds.
"Clear fault" is there only after a supply fault.

### RISC-V bridge

The RISC-V bridge is not the UART bridge.
It lets the JTAG commands of CMSIS-DAP debug a CH32V target on the WCH debug wires (see [RISC-V DTM bridge](cmsis-dap.md#risc-v-dtm-bridge)).

| Mode | Function |
|---|---|
| Off | JTAG goes to the JTAG pins. |
| On | JTAG always goes to the bridge, for a CH32V target. |
| Auto | The probe finds the target at the first JTAG command after each connect. |

The group marks the button of the mode that is active now. "Now:" also shows the stored mode, for example "on, stored auto".
The stored mode is the mode at power-up and after a USB reset.

### JTAG wire

| Mode | Function |
|---|---|
| 4-wire | JTAG on TCK, TMS, TDI and TDO. |
| cJTAG | 2-pin JTAG on TCK and TMS (see [cJTAG](cmsis-dap.md#cjtag)). |
| Auto | The probe finds the wire at the first JTAG command after each connect. "Now:" then also shows the wire of the last port start. Before the first port start, it shows only "auto". |

The group marks the button of the mode that is active now.
The firmware does not tell the stored mode, so the GUI cannot show it.

### Store a mode

The groups "RISC-V bridge" and "JTAG wire" each have a checkbox, for example "Also store the JTAG wire mode".
It selects what a click on a mode does. The text below it tells the same:

- **Not selected:** the click sets the mode only until the next USB reset or power-up (`mupp bridge <mode>`, `mupp jtag-mode <mode>`).
- **Selected:** the click also stores the mode (with `--store`).

The checkbox alone sends nothing to the probe. To store the mode that is active now, select the checkbox and click the marked button.
The checkbox is clear again when you select another probe, or when you unplug the probe.
It stays selected after an action of the GUI that restarts the probe, for example "Switch to ..." or "Reset probe".

Do not store a mode during a target session: on some boards, the UART bridge can lose bytes during the store (see [Stored mode](cmsis-dap.md#stored-mode)).

## Firmware panel

- "Check latest" shows the installed version and the version of the latest release (`mupp update --check`).
- "Update" writes the image of the latest release (`mupp update latest`).
- "Update from file" writes the `.bin` or `.hex` image of the path in the text field (`mupp update --file`).

During an update, the GUI takes no other action, and the window does not close.
When an update fails, the GUI shows the message of `mupp update`, which tells how to recover.
A probe that stays in the bootloader cannot tell its personalities, thus only "Update from file" is available for it.
