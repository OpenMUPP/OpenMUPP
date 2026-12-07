# openmupp

The host tools of the [OpenMUPP](https://github.com/OpenMUPP/OpenMUPP) debug probe.
The package gives the command `mupp`.

## Install

Install the released version from PyPI:

```sh
pipx install openmupp
```

To install the version of a checkout, run this command in the root of the repository:

```sh
pipx install ./host
```

On Linux, the GitHub Release also has a `.deb` and an `.rpm` package, and `packaging/arch/PKGBUILD` makes an Arch Linux package.
The packages have `mupp`, `mupp-gui` and the udev rules (see the [main README](https://github.com/OpenMUPP/OpenMUPP#tools)).
They use Python, pyusb, pyserial and PySide6 of the distribution.
On Windows, the GitHub Release has an installer with `mupp` and `mupp-gui` (see the same section).

After an installation with `pipx` on Linux, run `mupp setup` to get access to the probe without `sudo`.
It installs the udev rules of the package (`src/openmupp/data/70-openmupp-*.rules`) in `/etc/udev/rules.d/`.
Then plug in the probe again.
`mupp setup --check` reports the problems of the host on each system.

## Use

```sh
mupp show
mupp status --json
mupp switch cmsis-dap
mupp update --file openmupp-app-8k.bin
mupp update latest
mupp --help
```

The main [README](https://github.com/OpenMUPP/OpenMUPP#tools) describes each command.
`python -m openmupp` is the same as `mupp`.

## GUI

The extra `gui` gives the GUI `mupp-gui`. It needs PySide6:

```sh
pipx install "openmupp[gui]"
mupp-gui
```

The window lists each probe with its serial number, board, personality and firmware version.
The list updates each second, so it shows a probe that you plug in or remove.
libusb has no hot-plug events on Windows, thus the GUI polls.
A worker thread does all USB access, so the window does not wait for USB.
The poll reads only the identity request on EP0. It does not claim the interface, so on Linux a debugger can use the probe at the same time.
On Windows, WinUSB lets only one program open the probe. While a debugger has the probe open, the probe can go out of the list.
The status bar then tells that a device is in use or without access.
A failed read shows `-` in the list, the same as old firmware. The status bar shows the serial number and the error.
A probe with firmware from before the identity request shows `-` for the board and the version.

Select a probe to see its status panel. The panel shows the fields of `mupp status`.
The identity fields update each second. They come from the identity request on EP0.
The CMSIS-DAP fields are the adapter, the supply, VTREF, the bridge mode and the UART mode.
To read them, the GUI claims the USB interface. A claim each second can make the start of a debugger fail, thus the GUI reads these fields only at these times:

- when you select the probe,
- after each action,
- when you click "Refresh".

The panel shows the time of the last read.
When a read fails, for example because a debugger uses the probe, the panel keeps the old values and shows the error.
The GUI does not try again until the next of these times.
The buttons under the panel switch the personality, switch the target supply on and off, set the bridge mode and the UART mode, and reset the probe.
The GUI shows only the buttons for the commands that the active personality and the firmware have.
A button runs the `mupp` command with `--serial` of the probe, so it does the same checks and shows the same messages.
The other buttons stay disabled until the command ends.
The firmware reports a supply fault in one reply only: the next CMSIS-DAP read or the reply of "Power on" or "Power off".
The panel keeps "a fault switched it off" from either reply until you click "Clear fault", or until "Power on" succeeds without a new fault.

The firmware panel updates the selected probe:

- "Check latest" shows the installed version and the version of the latest release (`mupp update --check`).
- "Update" writes the image of the latest release (`mupp update latest`).
- "Update from file" writes a `.bin` or `.hex` image that you select (`mupp update --file`).

The buttons run the `mupp update` command in the worker thread, so the GUI uses the same checks and writers.
A progress bar shows each step and the bytes of the write.
During an update, the GUI disables the list and all buttons, and it does not poll.
When an update fails, the GUI shows the message of `mupp update`, which tells how to recover.
When the probe stays in the bootloader after "Update from file", the GUI also shows the command that completes the update in a terminal.
This command has `--serial` and, from an earlier identity of the probe, `--board`.
After a failed "Update", the message of `mupp update` gives the command with the downloaded image and `--serial`.
While an update runs, the GUI does not close: it tells you to close the window after the end of the update.

The setup panel checks the host, not one probe:

- "Check setup" shows the result of `mupp setup --check`: the number of probes, the problems and the notes.
- "Install udev rules" runs `mupp setup`. It shows only on Linux. It installs the udev rules with `pkexec`, which asks for your password in a dialog. When `pkexec` is not available, the GUI shows the `sudo` commands. After the installation, the GUI runs the check again. Then plug in the probe again. While the password dialog is open, the window does not close.

On Windows and macOS, the panel has only "Check setup". It shows the problems that apply there, for example no libusb or firmware from before the identity request.
A probe that stays in the bootloader cannot tell its personalities, thus only "Update from file" is available for it.
For a probe in the bootloader, the GUI adds `--board` with the board from an earlier identity of the probe.

## Modules

| Module | Purpose |
|---|---|
| `openmupp.usb` | Find the probes, send EP0 requests and DAP vendor commands. |
| `openmupp.probe` | Read and change the state of a probe. |
| `openmupp.setup` | The udev rules and the checks of `mupp setup`. |
| `openmupp.image` | Load a `.bin` or `.hex` firmware image for the updater. Check the application image header (magic, length, CRC32), the start address, the size limit and the board name of the board. |
| `openmupp.update.dfu` | Write an image to the DFU bootloader of OpenMUPP v1 (DFU 1.1). Each status code of the device, for example `errVERIFY` for a refused image, gives a `DfuError`. |
| `openmupp.update.an3155` | Write an image to `openmupp-bootloader` on the STM32F1 boards (ST AN3155 over the USB serial port `0483:5740`). It erases only the pages under the image, reads each block back, and starts the image with Go. Each NACK gives an `An3155Error`. |
| `openmupp.rig` | The host program `mupp rig` of the factory test rig (see [docs/rig-host.md](../docs/rig-host.md)). `openmupp.rig.protocol` is the frame codec. `openmupp.rig.host` finds the ports, calls `wchisp` and relays the frames. |
| `openmupp.gui` | The GUI `mupp-gui`. `openmupp.gui.poll` makes the probe list and `openmupp.gui.actions` the status panel and the actions, both without Qt. `openmupp.gui.window` has the window and the worker thread. The GUI has no protocol logic: it calls the other modules. |
| `openmupp.releases` | Read the latest GitHub Release, or the release of one tag, and its `manifest.json`. Select the image for the board, the image type and the personalities of the probe. Download it to the cache directory and check its size and SHA-256. |

`openmupp.image` accepts only `app-8k` images, because the updater writes only through `openmupp-bootloader`.
The size limit is 248 KB on OpenMUPP v1 and 56 KB on the STM32F1 boards, as in the bootloader.
An STM32F1 image larger than 55 KB has no settings page. Its update erases the stored settings, which it does not use.
The module refuses an `app-32k` image by its reset vector, also as a `.bin` file.

## Tests

The tests need no hardware, no network and no `pyusb`. They give a fake `usb` module to `openmupp.cli.main()`.
The window tests of the GUI need PySide6 (`pip install -e "./host[test,gui]"`). Without PySide6, the tests skip them.
They use the Qt platform `offscreen`, so they need no display.

```sh
pip install -e "./host[test]"
pytest host
```
