# OpenMUPP host tools in Rust

This directory holds the Rust version of the host tools. The Python host tools in [`../host`](../host) stay the supported tools until the Rust tools replace them.

The Cargo workspace has these crates:

- `openmupp`: the library that the tools use. It has the USB access, the identity request, the frame codec and the host run of the factory test rig, the status reads, the check of firmware images (`.bin` and `.hex` files), the DFU writer of the OpenMUPP v1 bootloader, the AN3155 writer for the bootloader of the STM32F1 boards (over the USB serial port), the firmware update procedure, the access to the GitHub Releases (HTTPS with the TLS library of the operating system) and the host setup (the udev rules, built into the program). Its tests use a fake USB device, a fake serial port, a fake release API and the test images in [`../host/tests/data`](../host/tests/data), so they need no hardware and no network.
- `mupp`: the command line tool. It has the commands `show`, `status`, `setup`, `switch`, `reset`, `bridge`, `jtag-mode`, `power`, `uart`, `adapter`, `vpp`, `vpp-setting`, `rig` and `update`, with the same options, output and exit codes as the Python `mupp`, with the [known differences](#known-differences-from-the-python-tools). The commands are in the library of this crate, so `mupp-gui` runs the same commands.
- `mupp-gui`: the graphical tool, made with egui (eframe). It has the probe list, the status panel, the action buttons of the probe (personality switch, supply, bridge, UART mode and reset) and the firmware panel (check of the latest release, update from the latest release or from a file, with progress). It also has the setup panel: the check of the host and, on Linux, the installation of the udev rules with `pkexec`. A worker thread does all USB access. The tests start the window without a display (`egui_kittest`).

## Known differences from the Python tools

- A USB error message has no errno prefix. With real hardware, the Python `mupp` shows `no identity ([Errno 110] Operation timed out)`, and the Rust `mupp` shows `no identity (Operation timed out)`. The `Error:` field of `status` and the `"error"` field of `status --json` have the same difference.
- `mupp setup --check` shows `Cannot list the USB devices (<error>): check that libusb 1.0 works` when libusb does not start. The Python tool shows `No libusb (...)`.
- `mupp setup` has the udev rules built into the program. It writes them to a private directory in the temporary directory and installs them from there. After a failure, the printed `sudo` commands use the files in this directory, and the directory stays.
- When the installation process of `mupp setup` is stopped by a signal, the Rust tool shows `The installation failed (stopped by a signal)`. The Python tool shows `The installation failed (exit code -9)`.
- A `.hex` file with an address that does not fit in 64 bits gives the error `the address is too large`. The Python tools read such a file and refuse it later in the check of the image.
- The DFU writer refuses an image with more than 65535 blocks (64 MiB) before the download, because the request field for the block number has 16 bits. The Python writer has no such check.
- During the wait of `mupp switch` and `mupp reset` for the dongle to enumerate again, a failed USB device list counts as "no dongle yet", and the tool tries again until the time ends. The Python tool stops with a traceback. The waits of `mupp update` do the same.
- When `mupp update` cannot list the USB devices, it shows `cannot list the USB devices: <error>`. The Python tool stops with a traceback.
- When `mupp update latest` fails after the start of the write, it prints a `mupp update --file` command. This command always has `--serial` with the serial number of the probe. A path with a space or another special character is in quotes: single quotes, or double quotes on Windows. The command comes after `Run: `, without the outer single quotes of the Python tool, because these quotes look like shell quotes. The Python tool gives `--serial` only when the command line has it, and it does not quote the path.
- When the firmware does not confirm the start of the bootloader, `mupp update` does not show `No status stage (...)` or `No reply (...)`. It waits for the bootloader, as the Python tool does.
- `mupp update latest` refuses a release tag that is not a valid directory name (for example with a `/`). The Python tool uses the tag as it is.
- The status panel of `mupp-gui` shows the age of the CMSIS-DAP fields (for example `read 5 s ago`). The Python GUI shows the time of the read (`read at 14:02:11`).
- The firmware panel of `mupp-gui` has a text field for the path of the image file. The Python GUI opens a file dialog. egui has no file dialog, and a dialog crate adds many dependencies.
- After a failed update from a file, `mupp-gui` shows the terminal command with the quotes of `mupp update latest`: single quotes, or double quotes on Windows. The Python GUI always uses double quotes.
- An error message for a file that `mupp update --file` cannot read has the text of the operating system, for example `Cannot read the image: No such file or directory (os error 2)`. The Python tool shows `Cannot read the image: [Errno 2] No such file or directory: 'image.bin'`.
- `mupp rig` asks the operator on the terminal. When the input ends before the answer, it stops with `cannot read the answer: end of input` and exit code 2. The Python tool stops with a traceback. The `wchisp` call has the same 120 s limit, and a missing `wchisp` gives the same message.
- `mupp rig` replaces a control character in a log line of the rig with `?` by the character classes that Rust knows (control characters and white space other than the space, and the invisible format characters). Python replaces each character that `str.isprintable()` refuses, which can be a few more.

## Install

The GitHub Release has these packages of the Rust tools. They have `mupp`, `mupp-gui`, the udev rules (Linux), a menu entry and an icon. The Python packages are in the same release until the Python tools are removed. Both kinds of package install the same program names, so use only one kind.

- Windows: `openmupp-<version>-x86_64.msi`. Double-click it, or run `msiexec /i openmupp-<version>-x86_64.msi`. It puts `mupp.exe` and `mupp-gui.exe` in `Program Files\OpenMUPP` and makes the Start menu entries "OpenMUPP GUI" and "OpenMUPP command prompt". The feature "PATH Environment Variable" (on by default) adds `mupp` to the `PATH`. The MSI links libusb into the programs and has no driver step. Remove it in "Installed apps".
- Debian 12 or later, Ubuntu 22.04 or later: `sudo apt install ./openmupp_<version>_amd64.deb`.
- Fedora: `sudo dnf install ./openmupp-<version>-1.x86_64.rpm`.
- Arch Linux: run `makepkg -si -p PKGBUILD-rs` in `packaging/arch/` of the checkout. Then plug in a connected probe again.

The Linux packages need the libusb and the OpenSSL of the system. They recommend the graphics and window system libraries that `mupp-gui` loads at run time. The `.deb` and the `.rpm` are for x86-64.

### Windows SmartScreen

The MSI is not signed. When Windows SmartScreen shows "Windows protected your PC", select "More info", then "Run anyway".
The warning is about the missing signature, not about a problem that Windows found. To check the file, compare its SHA-256 hash (`Get-FileHash <file>`) with the hash that GitHub shows for the release file.

## Build and test

You need a Rust toolchain with `rustfmt` and `clippy` (for example from [rustup](https://rustup.rs)).

On Linux, the tools use the libusb and the OpenSSL of the system. Install their development files and `pkg-config` (on Debian and Ubuntu: the packages `libusb-1.0-0-dev`, `libssl-dev` and `pkg-config`). Without the libusb files, the build compiles the libusb source of the `libusb1-sys` crate. Without the OpenSSL files, the build fails. On Windows, the build always links libusb statically, and HTTPS uses the TLS of Windows (SChannel). On Linux, `mupp-gui` needs an X11 or a Wayland display and OpenGL at run time.

```sh
cd host-rs
cargo build
cargo test --workspace
cargo run -p mupp -- --version
cargo run -p mupp -- show
cargo run -p mupp-gui
```

The tools show the version of the workspace `Cargo.toml` (`0.1.0`). To build with another version, set `OPENMUPP_VERSION` for `cargo build`, for example `OPENMUPP_VERSION=0.16.0 cargo build --release`. The release builds do this with the release tag ([`packaging/host-rs/version.sh`](../packaging/host-rs/version.sh)).

CI also runs these checks:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo audit
cargo deny check
```

`cargo audit` and `cargo deny` are separate tools. Install them with `cargo install cargo-audit cargo-deny`.
