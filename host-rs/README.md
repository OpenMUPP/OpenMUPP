# OpenMUPP host tools in Rust

This directory holds the Rust version of the host tools. The Python host tools in [`../host`](../host) stay the supported tools until the Rust tools replace them.

The Cargo workspace has these crates:

- `openmupp`: the library that the tools use. It has the USB access, the identity request, the status reads and the check of firmware images (`.bin` and `.hex` files). Its tests use a fake USB device and the test images in [`../host/tests/data`](../host/tests/data), so they need no hardware.
- `mupp`: the command line tool. It has the commands `show` and `status`, with the same options, output and exit codes as the Python `mupp`, with the [known differences](#known-differences-from-the-python-tools).
- `mupp-gui`: the graphical tool. It is a stub now.

## Known differences from the Python tools

- A USB error message has no errno prefix. With real hardware, the Python `mupp` shows `no identity ([Errno 110] Operation timed out)`, and the Rust `mupp` shows `no identity (Operation timed out)`. The `Error:` field of `status` and the `"error"` field of `status --json` have the same difference.
- A `.hex` file with an address that does not fit in 64 bits gives the error `the address is too large`. The Python tools read such a file and refuse it later in the check of the image.

## Build and test

You need a Rust toolchain with `rustfmt` and `clippy` (for example from [rustup](https://rustup.rs)).

On Linux, the tools use the libusb of the system. Install its development files and `pkg-config` (on Debian and Ubuntu: the packages `libusb-1.0-0-dev` and `pkg-config`). Without them, the build compiles the libusb source of the `libusb1-sys` crate. On Windows, the build always links libusb statically.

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
