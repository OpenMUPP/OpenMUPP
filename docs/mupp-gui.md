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

## Status panel

Select a probe to see its status panel. The panel shows the fields of `mupp status`.
The identity fields update each second.
The CMSIS-DAP fields are the adapter, the supply, VTREF, the bridge mode and the UART mode.
To read them, the GUI claims the USB interface. A claim can make the start of a debugger fail.
Thus the GUI reads these fields only at these times:

- when you select the probe,
- after each action,
- when you click "Refresh".

The panel shows the age of the last read.
When a read fails, for example because a debugger uses the probe, the panel keeps the old values and shows the error.

## Action groups

Below the status panel, each function of the probe has a group.
A group has a title, a short text that tells what the setting does, and the buttons.
"Now:" shows the current value of the setting. The status panel shows the same value.

| Group | Buttons | Function |
|---|---|---|
| Personality | "Switch to ..." | Selects the USB protocol of the probe, and thus the tools that can use it. |
| Target power | "Power 3.3 V", "Power 5 V", "Power off", "Clear fault" | Selects the supply of the target from the probe (see [Target power](#target-power)). |
| RISC-V bridge | "Bridge off", "Bridge on", "Bridge auto" | Lets OpenOCD and probe-rs debug a CH32V target through CMSIS-DAP. |
| UART | "UART normal", "UART single" | Selects two wires (TX and RX), or one wire on the TX pin. |
| Reset | "Reset probe" | Restarts the probe. This group has no value. |

The GUI shows only the groups that the active personality and the firmware support.

The bottom of the window shows the result of the last action. It stays in view when you scroll the panels.

### Target power

The group marks the button of the active setting: 3.3 V, 5 V or off.

"Power 5 V" is there only when the board has a 5 V supply. The GUI knows this from the board name, and only OpenMUPP v1 has this supply.
When the board shows `-`, the GUI does not offer 5 V.

5 V can damage a 3.3 V target.
Thus "Power 5 V" first shows a warning. Click "Switch to 5 V" to confirm.
The warning ignores clicks in the first second, so that a double click on "Power 5 V" does not confirm it.
"Cancel", the Esc key and a click outside of the warning send nothing to the probe.

The firmware can refuse a switch-on. The result then shows the possible causes, for example a target that has its own supply (see [Target power](cmsis-dap.md#target-power) in `cmsis-dap.md`).

The firmware reports a supply fault in one reply only.
The status panel and the group keep the text "a fault switched it off" until you click "Clear fault", or until a switch-on at 3.3 V or 5 V succeeds.
"Clear fault" is there only after a supply fault.

## Firmware panel

- "Check latest" shows the installed version and the version of the latest release (`mupp update --check`).
- "Update" writes the image of the latest release (`mupp update latest`).
- "Update from file" writes the `.bin` or `.hex` image of the path in the text field (`mupp update --file`).

During an update, the GUI takes no other action, and the window does not close.
When an update fails, the GUI shows the message of `mupp update`, which tells how to recover.
A probe that stays in the bootloader cannot tell its personalities, thus only "Update from file" is available for it.

## Setup panel

The setup panel checks the host, not one probe:

- "Check setup" shows the result of `mupp setup --check`.
- "Install udev rules" runs `mupp setup`. The button is there only on Linux.
  `pkexec` asks for your password in a dialog. While the dialog is open, the window does not close.
  After the installation, the GUI runs the check again. Then plug in the probe again.
