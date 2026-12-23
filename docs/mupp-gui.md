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

The result is below the button. One line shows the number of probes and the age of the check. Below it, each problem has its own line. The text of a problem also tells the fix when the check knows it.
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

Select a probe to see its status panel. It is to the right of the probe list, or below the list in a narrow window.
The panel shows only the fields of `mupp status` that neither the list nor a group shows: the USB ID, the image, the adapter and VTREF.
A VTREF below 100 mV shows as 0 mV, because the level shifters of OpenMUPP v1 isolate the target below this voltage.
With no target, the offset of the ADC gives some mV. `mupp adapter` shows the measured value.
The identity fields update each second.
The CMSIS-DAP fields are the adapter, VTREF and the settings in the groups, for example the target power.
To read them, the GUI claims the USB interface. A claim can make the start of a debugger fail.
Thus the GUI reads these fields only at these times:

- when you select the probe,
- after each action,
- when you click "Read CMSIS-DAP fields".

"Read CMSIS-DAP fields" is below the fields. It is there only when the selected probe has the CMSIS-DAP personality.
"Check for probes" does not read these fields.

"Last read" shows the age of the CMSIS-DAP fields.
When a read fails, for example because a debugger uses the probe, the panel keeps the old values and shows the error.

"Reset probe" restarts the probe. Its USB connection stops for a moment.

## Action groups

Below the probe list, each function of the probe has a group.
The groups are in up to three columns. The window width sets the number of columns.
A line below the title tells what the setting is for.
The group marks the button of the active setting.
Text next to the title tells only what the mark cannot show, for example another stored mode or a supply fault.
The tooltip of a button tells what the setting does. It opens under the pointer, and also when you go to the button with the Tab key.
A screen reader reads the title and the button, for example "RISC-V bridge: Off". The tooltip is the description.

| Group | Buttons | Function |
|---|---|---|
| Personality | One for each personality of the firmware image | Selects the USB protocol of the probe, and thus the tools that can use it. A click on the active personality does nothing. An image with one personality does not have this group. |
| Target power | "Off", "3.3 V", "5 V", "Clear fault" | Selects the supply of the target from the probe (see [Target power](#target-power)). |
| UART | "Normal", "Single wire" | Selects two wires (TX and RX), or one wire on the TX pin. |
| RISC-V bridge | "Auto", "Off", "On" | Lets OpenOCD and probe-rs debug a CH32V target through CMSIS-DAP (see [RISC-V bridge](#risc-v-bridge)). |
| JTAG wire | "Auto", "4-wire", "cJTAG" | Selects 4-wire JTAG or 2-pin cJTAG. Only OpenMUPP v1 has this group (see [JTAG wire](#jtag-wire)). |

The GUI shows only the groups that the active personality and the firmware support.

The bottom of the window shows the result of the last action. It stays in view when you scroll the panels. At the start size, the window needs no scrollbar for three probes.

### Target power

"5 V" is there only when the board has a 5 V supply. The GUI knows this from the board name, and only OpenMUPP v1 has this supply.
When the board shows `-`, the GUI does not offer 5 V.

5 V can damage a 3.3 V target.
Thus "5 V" first shows a warning. Click "Switch to 5 V" to confirm.
The warning ignores clicks in the first second, so that a double click on "5 V" does not confirm it.
"Cancel", the Esc key and a click outside of the warning send nothing to the probe.

The firmware can refuse a switch-on. The result then shows the possible causes, for example a target that has its own supply (see [Target power](cmsis-dap.md#target-power) in `cmsis-dap.md`).

The firmware reports a supply fault in one reply only.
The group keeps the text "A fault switched it off" until you click "Clear fault", or until a switch-on at 3.3 V or 5 V succeeds.
"Clear fault" is there only after a supply fault.

### RISC-V bridge

The RISC-V bridge is not the UART bridge.
It lets the JTAG commands of CMSIS-DAP debug a CH32V target on the WCH debug wires (see [RISC-V DTM bridge](cmsis-dap.md#risc-v-dtm-bridge)).

| Mode | Function |
|---|---|
| Auto | The probe finds the target at the first JTAG command after each connect. |
| Off | JTAG goes to the JTAG pins. |
| On | JTAG always goes to the bridge, for a CH32V target. |

The group marks the button of the mode that is active now. When the stored mode is another mode, the group also shows it, for example "Stored: Auto".
The stored mode is the mode at power-up and after a USB reset.

### JTAG wire

| Mode | Function |
|---|---|
| Auto | The probe finds the wire at the first JTAG command after each connect. The group then also shows the wire of the last port start, for example "cJTAG at the last port start". Before the first port start, it shows no wire. |
| 4-wire | JTAG on TCK, TMS, TDI and TDO. |
| cJTAG | 2-pin JTAG on TCK and TMS (see [cJTAG](cmsis-dap.md#cjtag)). |

The group marks the button of the mode that is active now.
The firmware does not tell the stored mode, so the GUI cannot show it.

### Store a mode

The groups "RISC-V bridge" and "JTAG wire" each have the checkbox "Store as default".
It selects what a click on a mode does. Its tooltip tells the same:

- **Not selected:** the click sets the mode only until the next USB reset or power-up (`mupp bridge <mode>`, `mupp jtag-mode <mode>`).
- **Selected:** the click also stores the mode (with `--store`).

The checkbox alone sends nothing to the probe. To store the mode that is active now, select the checkbox and click the marked button.
The checkbox is clear again when you select another probe, or when you unplug the probe.
It stays selected after an action of the GUI that restarts the probe, for example a switch of the personality or "Reset probe".

Do not store a mode during a target session: on some boards, the UART bridge can lose bytes during the store (see [Stored mode](cmsis-dap.md#stored-mode)).

## Firmware panel

- "Check latest" shows the installed version and the version of the latest release (`mupp update --check`).
- "Update" writes the image of the latest release (`mupp update latest`).
- "Update from file" writes the `.bin` or `.hex` image of the path in the text field (`mupp update --file`).

During an update, the GUI takes no other action, and the window does not close.
When an update fails, the GUI shows the message of `mupp update`, which tells how to recover.
A probe that stays in the bootloader cannot tell its personalities, thus only "Update from file" is available for it.
