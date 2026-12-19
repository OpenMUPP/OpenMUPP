# OpenMUPP host tools in Rust

This directory holds the Rust version of the host tools. The Python host tools in [`../host`](../host) stay the supported tools until the Rust tools replace them.

The Cargo workspace has these crates:

- `openmupp`: the library that the tools use. It has the USB access, the identity request, the status reads, the check of firmware images (`.bin` and `.hex` files), the DFU writer of the OpenMUPP v1 bootloader, the AN3155 writer for the bootloader of the STM32F1 boards (over the USB serial port) and the host setup (the udev rules, built into the program). Its tests use a fake USB device, a fake serial port and the test images in [`../host/tests/data`](../host/tests/data), so they need no hardware.
- `mupp`: the command line tool. It has the commands `show`, `status`, `setup`, `switch`, `reset`, `bridge`, `jtag-mode`, `power` and `uart`, with the same options, output and exit codes as the Python `mupp`, with the [known differences](#known-differences-from-the-python-tools).
- `mupp-gui`: the graphical tool. It is a stub now.

## Known differences from the Python tools

- A USB error message has no errno prefix. With real hardware, the Python `mupp` shows `no identity ([Errno 110] Operation timed out)`, and the Rust `mupp` shows `no identity (Operation timed out)`. The `Error:` field of `status` and the `"error"` field of `status --json` have the same difference.
- `mupp setup --check` shows `Cannot list the USB devices (<error>): check that libusb 1.0 works` when libusb does not start. The Python tool shows `No libusb (...)`.
- `mupp setup` has the udev rules built into the program. It writes them to a private directory in the temporary directory and installs them from there. After a failure, the printed `sudo` commands use the files in this directory, and the directory stays.
- When the installation process of `mupp setup` is stopped by a signal, the Rust tool shows `The installation failed (stopped by a signal)`. The Python tool shows `The installation failed (exit code -9)`.
- A `.hex` file with an address that does not fit in 64 bits gives the error `the address is too large`. The Python tools read such a file and refuse it later in the check of the image.
- The DFU writer refuses an image with more than 65535 blocks (64 MiB) before the download, because the request field for the block number has 16 bits. The Python writer has no such check.
- During the wait of `mupp switch` and `mupp reset` for the dongle to enumerate again, a failed USB device list counts as "no dongle yet", and the tool tries again until the time ends. The Python tool stops with a traceback.

## Build and test

You need a Rust toolchain with `rustfmt` and `clippy` (for example from [rustup](https://rustup.rs)).

On Linux, the tools use the libusb and the OpenSSL of the system. Install their development files and `pkg-config` (on Debian and Ubuntu: the packages `libusb-1.0-0-dev`, `libssl-dev` and `pkg-config`). Without the libusb files, the build compiles the libusb source of the `libusb1-sys` crate. Without the OpenSSL files, the build fails. On Windows, the build always links libusb statically, and HTTPS uses the TLS of Windows (SChannel).

```sh
cd host-rs
cargo build
cargo test --workspace
cargo run -p mupp -- --version
cargo run -p mupp -- show
```

CI also runs these checks:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo audit
cargo deny check
```

`cargo audit` and `cargo deny` are separate tools. Install them with `cargo install cargo-audit cargo-deny`.
