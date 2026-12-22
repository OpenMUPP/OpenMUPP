# Development

This document is for developers of the firmware: build outputs, tests, the flash speed benchmark, code format, version, CI and branches.

## Build outputs

The README shows how to build the firmware.
The build writes these files into the build directory:

- `openmupp-<image>.elf`, `.hex` and `.bin` for each application image (`standalone`, `app-8k`, `app-32k`).
  The README lists the images and their start addresses.
- Copies of the `.hex` and `.bin` files with the board, the image, the build type and the version in the name.
  An example is `openmupp-mini-vsl-app-8k-Release-v0.1.0.hex`.
  The tag after the board tells the personalities of the image (see [Image names](cmake.md#image-names)).
  An example is `openmupp-mini-cmsis-dap-app-8k-Release-v0.1.0.hex`.
- `openmupp-<image>.map`, the linker map of each image.
- `openmupp-bootloader/openmupp-bootloader-<board>.elf`, `.hex` and `.bin`: the bootloader for the board.
- `openmupp-with-bootloader.hex` and `.bin`, and copies with the board, the build type and the version in the name: the combined image of the bootloader and the `app-8k` image.
  `tools/mupp_combine_images.py` makes it. The tests are in `tools/tests/test_mupp_combine_images.py`.
- `mupp-images.txt`: each image with its size limit. CI runs `ci/check-size.sh` on each line.
- `mupp-build.json`: the board, the personalities, the default personality, the build type, the version and the image tag of the build. `tools/make_release_manifest.py` reads it.

An image that does not fit its limit has no `.hex` and `.bin` files, and no copies (see [Images that do not fit](cmake.md#images-that-do-not-fit)).

All images use the same object files.
Only `src/main.cpp` is compiled for each image, because `MUPP_HAS_BOOTLOADER_ENTRY` changes it.
The memory linker script of the board links the `standalone` and `app-8k` images. The scripts are in `ldscripts/` of system-stm32. The STM32F1 boards use `mem-F103x8.ld` (see [MCU family](boards.md#mcu-family)).
The `app-32k` image uses the script of a part with 128 KB flash or more, `mem-F103xB.ld` for the Mini (`MUPP_BOOTLOADER_32K_<board>` in `cmake/Boards.cmake`).
CMake gives each image the start of the application with `-Wl,--defsym=__flash_offset=<bytes>`, and the FLASH length with `__flash_length`.
The settings page is the reserved flash at the end (`__flash_reserved_end`, `__flash_reserved_start`).
For these parameters, see "Linker scripts" in `docs/building.md` of system-stm32.
The CH32 boards use the memory linker scripts of ch32v00x-system. Their `mem-ch32v307.ld` has the same `__flash_offset` and `__flash_length` parameters (see "Linker scripts" in `docs/building.md` of ch32v00x-system).
The FLASH region of the link is the zero-wait area.
The settings page is the last page of the full flash (`MUPP_FLASH_TOTAL_<board>` in `cmake/Boards.cmake`), behind that region.
CMake gives its address with `-Wl,--defsym=__flash_reserved_start=<address>`.

For the boards in `MUPP_BOOTLOADER_BOARDS` (`cmake/Boards.cmake`), the build also makes `openmupp-bootloader` for the same board.
These boards are OpenMUPP v1 and the STM32F1 boards. On OpenMUPP v1, the bootloader is a DFU device, built with the RISC-V GCC of the build.
The target is `openmupp-bootloader`.
`cmake/Bootloader.cmake` builds the submodule with its own CMake build, as an `ExternalProject`.
Thus the firmware options and the build type do not change the bootloader image.
The bootloader build uses the compiler of the firmware build.
Only the boards with the 32 KB Versaloon bootloader (`MUPP_BOOTLOADER_32K_BOARDS`: the Mini) get the `app-32k` image.
There is no bootloader for the YD-CH32V307VCT6 board, and no bootloader when `MUPP_BUILD_BOOTLOADER` is `OFF`.

## Unit tests

The unit tests use doctest and run on the host.
They check the board definitions, the LED patterns (activity, probe error, target power, clock fault and the flashes of the personality switch), the version, the USB descriptors, the log sink, the line coding map of the UART bridge, the bootloader entry, the Versaloon command protocol, the `USB_TO_ALL` dispatcher, the `GPIO` block (with the release of SRST and TRST when the host goes away), the `JTAG_RAW` block, the JTAG bit-bang engine (on mock pins), the JTAG fast path (on a mock SPI, compared with the bit-bang engine), the `SWD` block, the SWD request and parity encoding, the SWD bit-bang engine (on mock pins with a mock target), the CMSIS-DAP command processor (on the SWD bit-bang engine, on the JTAG engines with a mock JTAG-DP, and on the emulated TAP of the RISC-V bridge, see [cmsis-dap.md](cmsis-dap.md#tests)), the `POWER` block, `ID_DAP_Vendor2` and the 3.3 V and 5 V target supply with its change sequence and faults (on fake power switches and a fake voltage sense), the VPP driver with its change sequence, its limits and its errors (on fake pins, a fake DAC and a fake ADC), the debugWIRE physical layer (on mock pins with a mock debugWIRE target), the SWIM engine (on a mock STM8 target, see [swim.md](swim.md#swim-engine)), the ST-Link command processor in SWIM mode (on the SWIM engine with the mock STM8 target, with the USB traces of OpenOCD, stm8flash and a real ST-Link/V2, see [swim.md](swim.md#st-link-processor)), the debugWIRE target operations (on a mock AVR with a debugWIRE module), the Vref scale, the frame codec of the factory test rig (see [rig-protocol.md](rig-protocol.md)), the link and the digital-path tests of the rig firmware (on a fake rig with a fake DUT, see [rig-firmware.md](rig-firmware.md#tests)), and the command handler of the DUT test image (on fake pins, a fake target supply and a fake VPP boost, see [rig-dut-image.md](rig-dut-image.md#tests)).
The USB tests also run the descriptors and the Versaloon function on the libArT USB device stack, with the fake USB controller of libArT.
The same tests run the descriptors and the function of the CMSIS-DAP personality, and check that its packet memory fits 512 bytes.
They also check the BOS and the MS OS 2.0 descriptor set, and run the requests of Windows for them.
The UART bridge tests run the bridge with the CDC-ACM function of libArT, the fake USB controller and a fake UART.
Two of these tests run a long JTAG shift on mock pins, with and without the serial service of the engines.
With the service, no UART data is lost.
Other tests check the serial-only mode of the USB event queue, and the calls of the serial service in the JTAG and SWD engines.
The binary `mupp-swim-tests` has the ST-Link interface (`MUPP_WITH_SWIM`, `MUPP_CMSIS_DAP_SWIM`).
It checks the descriptors of the `swim` personality and of the `cmsis-dap` personality with SWIM, and runs the ST-Link function on the fake USB controller.
It also runs the CMSIS-DAP USB tests again with the interface numbers of that layout (see [swim.md](swim.md#usb-interface-of-the-probe)).
Use the `host-tests` presets.
They configure without the toolchain file, in the Debug build type:

```sh
cmake --preset host-tests
cmake --build --preset host-tests -j
ctest --preset host-tests
```

The alternative is the plain commands:

```sh
cmake -B build/tests -DCMAKE_BUILD_TYPE=Debug
cmake --build build/tests -j
ctest --test-dir build/tests --output-on-failure
```

### Replay tests

`tests/TestReplay.cpp` replays the USB traffic of OpenOCD sessions through the Versaloon function and the `USB_TO_ALL` dispatcher.
The traces are in `tests/replay/`. There is one trace for JTAG mode and one trace for SWD mode.
A trace has one transfer on each line:

- `> 7f 06 00 7e 03 00` is an OUT transfer of the host.
- `< 00 08 00 ...` is the IN transfer that the firmware must send.
  A `*` at the end matches the remaining bytes of the reply.
- A line that starts with `#` is a comment.

The current traces come from the code of the OpenOCD `vsllink` driver, not from a capture.
The GPIO block is the real block, on fake pins.
The JTAG_RAW block is the real block on the bit-bang engine, with fake pins. The target of the fake pins drives TDO low.
The SWD block is the real block on the bit-bang engine, with the mock pins and the mock target of the engine tests. The mock target replies `OK`, and `0x1BA01477` to each read.

To replace a trace with a capture, do these steps:

1. Build the original Versaloon firmware with `USB_TO_XXX_EN 1` in `app_cfg.h`, and flash it.
2. Record the traffic with `usbmon`, for example with Wireshark on the `usbmonN` interface of the bus.
3. Run an OpenOCD session with `-f interface/vsllink.cfg`, in JTAG mode or in SWD mode.
4. Write the bulk transfers of endpoints `0x03` and `0x82` into the trace format.

## Flash speed benchmark

`tools/hwtest/flash_benchmark.py` measures the flash speed of the dongle with OpenOCD.
Use it to compare the old firmware and this firmware on the same target.
The target is an STM32F1, with JTAG, SWD and SRST connected.

The script writes a test image into the target flash, verifies it and reads it back.
It does these steps in JTAG mode and in SWD mode, at each adapter speed.
Each run is a new OpenOCD process.
The script reads the times from the OpenOCD output, and also measures the time of the full OpenOCD process.
It compares the read-back data with the image.

After reset, the target core runs at 8 MHz (HSI), and JTAG must not be faster than F_CPU / 6.
Thus the target speed limits the measurement.
For this reason, `tools/hwtest/stm32f1_clock.tcl` sets the target clock before the measurement:

1. OpenOCD connects and halts the target at 1000 kHz.
2. The `stm32f1_clock_max` procedure sets 64 MHz: HSI / 2 × 16 with the PLL, two flash wait states, APB1 at 32 MHz.
   64 MHz allows a TCK of 10.6 MHz, which is more than the 9 MHz of the fast path.
   The procedure does not use the HSE, because the crystal frequency of the target board is not known.
   A wrong PLL factor overclocks the target.
3. OpenOCD sets the adapter speed of the test.
   In JTAG mode, `jtag arp_init` then resets the TAP and the TAP state of OpenOCD.
   This is necessary for the old firmware: it sets up the JTAG pins again on each speed change, and the TAP goes to Test-Logic-Reset.

The results show the target clock.
`--no-clock-setup` keeps the target at 8 MHz.

The test image is pseudo-random data with a fixed seed.
Thus the two firmware versions write the same bytes.
The default image is 32 KiB. This fits into all STM32F103 devices with 32 KiB of flash or more.
Use `--size 65536` for an STM32F103x8 or a larger device.

**Caution:** the script erases the flash of the target.

Do these steps:

1. Write the old firmware into the dongle. Then run:

   ```sh
   python3 tools/hwtest/flash_benchmark.py run --label old --output old.json
   ```

2. Write this firmware into the dongle. Then run:

   ```sh
   python3 tools/hwtest/flash_benchmark.py run --label new --output new.json
   ```

3. Make the table for the merge request:

   ```sh
   python3 tools/hwtest/flash_benchmark.py compare old.json new.json
   ```

Each `run` prints a line for each run, and a Markdown table with the median times.
`compare` prints a Markdown table with the times of the two files and the ratio new / old.
A ratio above 1.00 means that the new firmware is slower.
`compare` lists the steps with a ratio above 1.05 as slower, and then exits with code 1.
Two runs of the same firmware differ by a few percent, so a smaller ratio is not a regression.
It also exits with code 1 when a run in one of the files failed.

The default speeds are 1000, 4500 and 9000 kHz for JTAG, and 250 and 2000 kHz for SWD.
At 1000 kHz, JTAG uses bit-bang. At 4500 and 9000 kHz, JTAG uses the SPI fast path.
The OpenOCD `vsllink` driver has fixed SWD steps: 250 kHz gives 235 kHz SWCLK, and 2000 kHz gives the fastest SWCLK (1.85 MHz in the table).
At this setting, the firmware does not time SWCLK. A logic analyzer measured 2.42 to 2.7 MHz on the Mini. The rate changes with the code layout, see [Clock pacing](clock-pacing.md).
All requests from 235 to 1849 kHz give 235 kHz.
These options change the run:

- `--transports jtag`, `--jtag-speeds 1000,9000`, `--swd-speeds 2000`: select the transports and the speeds.
- `--repeat 5`: the number of runs for each speed (default 3).
- `--openocd`, `-s`, `--interface`, `--target`: the OpenOCD executable and its scripts.
- `-c 'reset_config srst_only'`: an extra OpenOCD command after the target script.
- `--no-clock-setup`: do not change the target clock.

Write the results into a directory outside the source tree.
`python3 tools/hwtest/flash_benchmark.py run --help` shows all options.

## Code format

`.clang-format` defines the code style. The `clangformat` target formats all sources and tests in place:

```sh
cmake --build --preset host-tests --target clangformat
```

`etc/pre-commit.hook` formats the staged C and C++ files before each commit.
To use it, install it as an executable hook:

```sh
install -m 755 etc/pre-commit.hook "$(git rev-parse --git-path hooks)/pre-commit"
```

## Version

`cmake/generate_version.cmake` writes `Version.h` from `git describe`.
A tag `vMAJOR.MINOR.BUILD` sets the version numbers.
Without such a tag, the version is `0.0.0`, and the `git describe` output is the build revision.

## Continuous integration

`.gitlab-ci.yml` runs the jobs below.
`.github/workflows/ci.yml` runs the same checks on GitHub, in the public image `ghcr.io/armint/firmware-build-image`.

The jobs:

- `lint-code`: fails when `clangformat` changes a file.
- `run-unit-tests`: builds and runs the host unit tests with the `host-tests` presets.
- `run-tool-tests`: runs the unit tests of the Python scripts in `tools/` and of the package `openmupp` in `host/`.
- `host-package` (GitHub only): runs `pytest` on the package `openmupp` on Linux and on Windows, with Python 3.9 and the latest Python 3. It also builds the wheel.
- The workflow `.github/workflows/linux-packages.yml` (GitHub only) builds and tests the Linux packages. See [Linux packages](#linux-packages).
- The workflow `.github/workflows/windows-installer.yml` (GitHub only) builds and tests the Windows installer. See [Windows installer](#windows-installer).
- The workflow `.github/workflows/host-rs-packages.yml` (GitHub only) builds and tests the packages of the Rust host tools. See [Packages of the Rust host tools](#packages-of-the-rust-host-tools).
- The workflow `.github/workflows/host-rs.yml` (GitHub only) checks the Rust host tools in `host-rs/` (see [host-rs/README.md](../host-rs/README.md)). It runs on pushes to `dev`, on tags and on pull requests, and each week to find new advisories:
  - `fmt`: `cargo fmt --check`.
  - `test`: `cargo clippy` with `-D warnings`, `cargo test` and `mupp --version`, on Linux and on Windows. On Linux, the job installs `libusb-1.0-0-dev`, `libssl-dev` and `pkg-config`, so that the build links the system libusb and the system OpenSSL. Then `ldd` makes sure that `mupp` uses the system libusb.
  - `audit`: `cargo audit` fails on an advisory for a dependency.
  - `deny`: `cargo deny check` fails on an advisory, a license that `host-rs/deny.toml` does not allow, or an unknown crate source.
- Dependabot (`.github/dependabot.yml`) opens a pull request to `dev` each week for new versions of the Cargo dependencies.
- `build-openmuppv1-cmsis-dap`: build of the firmware image of the OpenMUPP v1 probe board with the `openmuppv1-cmsis-dap` preset, plus the size check.
  It builds the UART7 remap (PA6, PA7). This job keeps no artifacts.
  The build jobs configure with `-DMUPP_STRICT_SIZE=ON`: a build job fails when an image does not fit.
  The CH32 jobs read the toolchain directory from `RISCV_GCC_TOOLCHAIN_PREFIX`.
- `build-openmuppv1-dual`: build of the dual image (CMSIS-DAP and WCH-Link) of the same board with the `openmuppv1-dual` preset, plus the size check. This job keeps no artifacts.
- `build-openmuppv1-swim`: build of the image with the `swim` personality of the same board with the `openmuppv1-swim` preset, plus the size check. This job keeps no artifacts.
- `build-openmuppv1-debug`: build of the same board with the `openmuppv1-debug` preset, plus the size check.
  It builds the debug log on the CDC port and on UART5. This job keeps no artifacts.
- `build-mini`: release build of all images of the Mini with the `mini-cmsis-dap` preset, plus the size check of each image in `mupp-images.txt`.
  The jobs for the STM32F1 boards also build `openmupp-bootloader` and the combined image for the board.
- `build-mini-debug`: debug build of the Mini with the CMSIS-DAP personality without the RISC-V bridge (debug log on the serial port, SWD on), plus the size check.
- `build`: a `parallel:matrix` job with one release build and size check for each board and set of personalities.
  GitLab gives each build the name `build: [<values>]`, with the values of its matrix entry in order, for example `build: [mini, -dual, -dap+wch]`.
  It builds the preset `<board><suffix>` (see [CMake presets](cmake.md#cmake-presets)).

  | Personalities | Suffix | Tag | Boards |
  |---|---|---|---|
  | `cmsis-dap` | `-cmsis-dap` | `-cmsis-dap` | ST-Link (the Mini is `build-mini`) |
  | `cmsis-dap,wch-link` | `-dual` | `-dap+wch` | Mini, ST-Link |

  "ST-Link" is the ST-Link/V2-1 and the ST-Link/V2 mini clone.
  Each limit of a multi image or an image with the RISC-V bridge is 1 KB smaller, because the last flash page holds the stored personality and the bridge mode.
  CI builds no image with the Versaloon personality.
- `build-mini-cmsis-dap-no-rv-bridge`: release build of the Mini with `MUPP_PERSONALITIES=cmsis-dap` and `MUPP_CMSIS_DAP_RV_BRIDGE=OFF`, plus the size check.
  This job keeps no artifacts.
- `build-weacth523`: a `parallel:matrix` job for the WeAct STM32H523 core board, an earlier development board that is not an active target. It builds the presets `weacth523-cmsis-dap`, `weacth523-dual` and `weacth523-debug`, plus the size check.
  The limit of a multi image or an image with the RISC-V bridge is 8 KB smaller, because the last flash sector holds the stored personality and the bridge mode.
- `build-weacth523-hid`: build of the dual image of the WeAct STM32H523 core board with the CMSIS-DAP v1 (HID) interface (`weacth523-dual-hid` preset), plus the size check. This job keeps no artifacts.
- `build-ydch32v307-cmsis-dap`: build of the firmware image of the YD-CH32V307VCT6 board with the `ydch32v307-cmsis-dap` preset and the RISC-V GCC, plus the size check.
  This build finds CH32 build errors in the shared code. This job keeps no artifacts.
- `build-ydch32v307-multi`: a `parallel:matrix` job for the multi images of the YD-CH32V307VCT6 board with the `ydch32v307-dual` and `ydch32v307-all` presets, plus the size check.
  The limit is the full zero-wait area, because the settings page is in the non-zero-wait area. These jobs keep no artifacts.
- `build-ydch32v307-wch-link`: build of the firmware image of the YD-CH32V307VCT6 board with the `ydch32v307-wch-link` preset, plus the size check.
  It is the CH32 image that links the one-wire engine. This job keeps no artifacts.
- `build-ydch32v307-avr-medbg`: build of the YD-CH32V307VCT6 board with the `ydch32v307-cmsis-dap-avr-medbg` preset, plus the size check.
  This image has the USB ID of the Atmel Xplained Mini (`MUPP_AVR_USB_ID=medbg`). This job keeps no artifacts.

The build jobs of OpenMUPP v1, the Mini, the WeAct STM32H523 core board and the YD-CH32V307VCT6 board run in each pipeline.
The build jobs of the ST-Link boards are manual: start them in the pipeline view of GitLab.
A manual job can fail and not block the pipeline or the merge request (MR).
On a tag, all build jobs run.

The CI cache keeps the FetchContent sources in `build/_deps` between pipelines.
`build-mini`, `build-weacth523` and `run-unit-tests` update the cache, and the other jobs only read it.
`build-weacth523` has its own cache key, because the STM32H5 needs other CMSIS packages.
In CI, CMake checks each cached source against the declared tag, and fetches it again when the tag changes.
Outside CI, CMake uses a source in `build/_deps` as it is, and does not check the tag.
After you change the tag of a dependency, remove `build/_deps/<name>-src`.
The build jobs keep only the `.hex` and `.bin` files from `build/<preset>` as artifacts, with the board, the image, the build type and the version in the name.
The Mini has the `standalone`, `app-8k`, `app-32k` and `with-bootloader` images.
The ST-Link/V2-1 and the ST-Link/V2 mini clone have the `standalone`, `app-8k` and `with-bootloader` images.
The artifacts have no `.elf` or `.map` files, and no bootloader image alone.
The tag of a multi image has a `+`, also in the name of the artifact archive and of the matrix job.
In a URL, encode the full job name, for example in a link to `/-/jobs/artifacts/<ref>/download?job=<job>`.
Encode `+` as `%2B`, the space as `%20`, `,` as `%2C`, `[` as `%5B` and `]` as `%5D`.

## Release

The workflow `.github/workflows/release.yml` makes a release when a tag `v*` is pushed.
Push the tag on a commit of `dev`. The workflow refuses a tag on another commit.
It does these steps:

1. It builds the release presets with `ci/compile-preset.sh`, with the strict size check.
   These are the `-cmsis-dap` and the `-dual` preset of each board that has the `app-8k` image: `mini`, `stlinkv21`, `stlinkv2miniclone` and `openmuppv1`.
2. `tools/make_release_manifest.py` copies the `app-8k` `.bin` file of each build and writes `manifest.json`.
   The tool fails when a build is not a Release build, when two builds have the same board and personalities, or when the version of the builds is not the tag.
3. It makes a draft GitHub Release with the `.bin` files and `manifest.json`. A person publishes the draft.
4. The job `python-dist` builds the sdist (source distribution) and the wheel of the package `openmupp` in `host/`. It checks them with `twine check`.
   On a tag, the job fails when the package version is not the tag.
5. The job `linux-packages` runs the workflow `linux-packages.yml` (see [Linux packages](#linux-packages)). On a tag, it fails when the package version is not the tag.
   The draft release also gets the `.deb` and the `.rpm` package.
   The release has no Windows installer of the Python tools for v0.16.0. The workflow `windows-installer.yml` still runs in pull requests (see [Windows installer](#windows-installer)).
6. The job `host-rs-packages` runs the workflow `host-rs-packages.yml` (see [Packages of the Rust host tools](#packages-of-the-rust-host-tools)). The draft release also gets the `.deb`, the `.rpm` and the MSI of the Rust tools. On a tag, their version is the tag.
7. The job `pypi` uploads the sdist and the wheel to PyPI after the draft release.
   It uses PyPI trusted publishing: PyPI accepts a short-lived token from GitHub, so the repository keeps no PyPI token.
   The job runs in the GitHub environment `pypi`.

PyPI does not accept the same file two times.
If the job `pypi` fails after the upload of one file, run the job again.
The job skips the files that PyPI already has (`skip-existing`) and uploads the rest.
Do not run the full workflow again, because new builds of the files can differ from the uploaded files.

The files keep the names of the build (see [Image names](cmake.md#image-names)), for example `openmupp-mini-cmsis-dap-app-8k-Release-v0.16.0.bin`.
The manifest has all other data, so a tool must not read it from the file name.
The `.hex` files are not in the release.

`manifest.json` has the `format` (now 1), the `version`, and a list `images`.
Each image has these fields:

| Field | Meaning |
|---|---|
| `file` | The file name. |
| `board` | The board name (`mini`, `stlinkv21`, `stlinkv2miniclone`, `openmuppv1`). |
| `personalities` | The personalities of the image, in the order of the firmware. |
| `default_personality` | The personality when no personality is stored. |
| `image_type` | Always `app-8k` now. There is one image for each board, image type and set of personalities. A tool selects an image with these three fields. |
| `start_address` | The address where the bootloader writes the image, for example `0x08002000`. The CH32 image links at the alias `0x00002000`. The manifest gives `0x08002000`. |
| `size` | The size of the file in bytes. |
| `sha256` | The SHA-256 of the file, in lower-case hex. |

A manual run of the workflow, or a pull request that changes the release files, does the same steps without the release and without the PyPI upload.
It keeps the files and the manifest as the artifact `release` for 30 days.
It keeps the sdist and the wheel as the artifact `python-dist` for 30 days.
It keeps the `.deb` and the `.rpm` package as the artifact `linux-packages` for 30 days.
To make the manifest on your computer, build the release presets and run `python3 tools/make_release_manifest.py --out <dir> build/<preset> ...`.

### Linux packages

The directory `packaging/` has the files of the Linux packages:

| File | Purpose |
|---|---|
| `packaging/linux/build.sh` | Builds the wheel of the `openmupp` package and unpacks it. It writes `build/linux/openmupp/` and `build/linux/version`. |
| `packaging/linux/mupp`, `mupp-gui` | The two programs in `/usr/bin/` of the `.deb` and the `.rpm`. They add `/usr/share/openmupp` to the module path. |
| `packaging/linux/nfpm.yaml` | The nfpm configuration of the `.deb` and the `.rpm` package. |
| `packaging/linux/udev-reload.sh` | The script after the installation and after the removal. It reloads the udev rules and applies them to the connected probes. |
| `packaging/linux/openmupp.desktop`, `openmupp.svg` | The menu entry and the icon of `mupp-gui`. |
| `packaging/linux/smoke-test.sh` | The test of an installed package, without a probe. |
| `packaging/arch/PKGBUILD` | The Arch Linux package, from the files of the checkout. |

The `.deb` and the `.rpm` package contain only the `openmupp` code. They do not contain Python, Qt or libusb.
The distribution supplies these packages and their security fixes.
The packages install the files of the wheel in `/usr/share/openmupp/`.
This directory is not the `site-packages` directory of one Python version.
Thus one package works with each Python 3.9 or later, from Ubuntu 22.04 (Python 3.10) to Ubuntu 26.04 (Python 3.14).
The programs `/usr/bin/mupp` and `/usr/bin/mupp-gui` add the directory to the module path and start `openmupp`.
They do not write `__pycache__` files, because the package manager does not remove these files.

The packages need these packages of the distribution:

| Dependency | Debian, Ubuntu | Fedora |
|---|---|---|
| Python 3.9 or later | `python3` | `python3` |
| pyusb | `python3-usb` | `python3-pyusb` |
| pyserial | `python3-serial` | `python3-pyserial` |
| libusb 1.0 | `libusb-1.0-0` | `libusb1` |
| PySide6 (recommended only) | `python3-pyside6.qtwidgets` | `python3-pyside6` |

PySide6 is a recommended package, not a dependency.
Debian 12, Ubuntu 22.04 and Ubuntu 24.04 have no PySide6 package. The packages also install there.
On these systems, `mupp` works, and `mupp-gui` tells how to get PySide6.
Without a terminal, for example after a start from the menu entry, `mupp-gui` also sends a notification with `notify-send`, if it is installed.
Debian 13, Ubuntu 26.04 and later, and Fedora have a PySide6 package. apt and dnf install recommended packages by default.
The packages do not need `libusb-package`, because pyusb uses the libusb of the system.

The Arch package uses the Python packages of Arch Linux: `python-pyusb`, `python-pyserial` and `pyside6`.
After the installation of the `.deb` or the `.rpm`, the package script applies the udev rules to the connected probes.
pacman only reloads the udev rules. Thus on Arch Linux, plug in a connected probe again after the installation.

All packages install these files:

- The udev rules `70-openmupp-*.rules` in `/usr/lib/udev/rules.d/`. They are the same files as `mupp setup` installs, thus `mupp setup --check` accepts them.
- The menu entry `/usr/share/applications/openmupp.desktop`.
- The icon `/usr/share/icons/hicolor/scalable/apps/openmupp.svg`.

The package version comes from setuptools-scm. It is the same as the version of the Python package.
Only in the `.deb` and the `.rpm`, `.dev` of a development version becomes `~dev`, for example `0.15.1~dev12+g1234abc`.
Then dpkg and rpm sort the development version before the release `0.15.1`, and the release package can replace it.

The workflow `linux-packages.yml` runs on a pull request that changes `packaging/`, `host/` or the workflow.
It has these jobs:

- `build`: runs `build.sh` on the runner, then nfpm in the container `goreleaser/nfpm`. It keeps the `.deb` and the `.rpm` as the artifact `linux-packages` for 30 days.
- `test`: installs the package in a container of Debian 12, Debian 13, Ubuntu 22.04, Ubuntu 24.04, Ubuntu 26.04 and Fedora 44, then runs `smoke-test.sh`.
- `arch`: runs `makepkg` in a container of Arch Linux, installs the package and runs `smoke-test.sh`.

`smoke-test.sh` runs `mupp --help` and `mupp setup --check`.
It fails when a file is missing, or when `mupp setup --check` reports missing udev rules or no libusb.
It also fails when `mupp` writes `__pycache__` into `/usr/share/openmupp/`.
When PySide6 is installed, the test starts `mupp-gui` on the Qt platform `offscreen`.
When PySide6 is not installed, the test checks that `mupp-gui` stops with the instructions.
With `EXPECT_GUI=1`, a missing PySide6 is an error. The CI sets it for the distributions that have a PySide6 package.
The tests with a probe are hardware tests.

To build the `.deb` and the `.rpm` on your computer, run these commands in the root of the repository:

```sh
packaging/linux/build.sh
for p in deb rpm; do
  docker run --rm -v "$PWD:/src" -w /src -e VERSION="$(sed 's/\.dev/~dev/' build/linux/version)" goreleaser/nfpm:v2.41.1 \
    package --config packaging/linux/nfpm.yaml --packager $p --target build/linux/
done
```

`build.sh` needs Python 3, pip and Git, and network access for the build dependencies of the wheel.

On Arch Linux, run `makepkg -si` in `packaging/arch/`.
`makepkg` writes the version into `PKGBUILD`. Do not commit this change.
The publication of the Arch package in the AUR (Arch User Repository) is a separate task. An AUR package needs the Git URL as the source.

### Windows installer

The directory `packaging/windows/` has the files of the Windows installer:

| File | Purpose |
|---|---|
| `packaging/windows/build.ps1` | The PyInstaller build, then Inno Setup. It writes `build/windows/openmupp/`, `build/windows/version` and `build/windows/openmupp-setup-<version>.exe`. |
| `packaging/windows/openmupp.spec` | The PyInstaller configuration: one folder with the two programs. They share the libraries. |
| `packaging/windows/mupp.py`, `mupp-gui.py` | The entry scripts of the two programs for PyInstaller. |
| `packaging/windows/openmupp.iss` | The Inno Setup script of the installer. |
| `packaging/windows/smoke-test.ps1` | The test of the installer, without a probe: silent installation, checks, uninstallation. |

The folder has Python, PySide6, the libusb DLL and the two programs `mupp` and `mupp-gui`.
The installer has no driver step. The CMSIS-DAP personality and the bootloaders use the drivers of Windows (see [CMSIS-DAP](cmsis-dap.md)).
The installer is not signed. Thus Windows SmartScreen shows a warning when a user starts it.

The installer puts the folder in `Program Files\OpenMUPP`.
The user can choose an installation for the own account only, in the first dialog of the installer.
It makes the Start menu entries "OpenMUPP GUI" and "OpenMUPP command prompt".
The prompt has `mupp` in its `PATH`.
The optional task "Add the folder of mupp to the PATH" adds the folder to the `PATH` of the system, or of the user for an installation for the own account.
The uninstaller removes the entry again.

The workflow `windows-installer.yml` runs on a pull request that changes `packaging/windows/`, `host/` or the workflow.
The job `installer` runs on `windows-latest`. It builds the installer, then `smoke-test.ps1` does these steps:

1. A silent installation with the task for the `PATH`.
2. A check of the files, the libusb DLL, the `PATH` entry and the Start menu entries.
3. `mupp --help`.
4. A start of `mupp-gui` on the Qt platform `offscreen`. The GUI must run for 10 seconds.
5. A silent uninstallation, and a check that the installation folder, the `PATH` entry, the Start menu folder and the uninstall key of Windows are gone.

It keeps the installer as the artifact `windows-installer` for 30 days.
The tests with a probe are hardware tests.
To build the installer on your computer, install Python 3.12 and Inno Setup 6, then run `packaging/windows/build.ps1` in the root of the repository.

### Packages of the Rust host tools

The Rust host tools in `host-rs/` have their own packages, in the workflow `.github/workflows/host-rs-packages.yml`.
They come next to the Python packages until the Python tools are removed.
The files:

| File | Purpose |
|---|---|
| `packaging/host-rs/version.sh` | Prints the version from the Git tags. `version-test.sh` tests it. |
| `packaging/host-rs/nfpm.yaml` | The nfpm configuration of the `.deb` and the `.rpm` package. It reuses the udev rules, the `.desktop` file, the icon and `udev-reload.sh` of the Python packages. |
| `host-rs/mupp/wix/FONT-LICENSES.txt` | The license texts of the fonts that `mupp-gui` contains (the egui default fonts: OFL-1.1, Ubuntu Font Licence, MIT). Each package installs it: `/usr/share/licenses/openmupp/` (`.deb`, `.rpm`, Arch; not `/usr/share/doc`, because the Ubuntu container images exclude it), next to the programs (MSI). |
| `packaging/host-rs/smoke-test.sh` | The test of an installed Linux package, without a probe. |
| `packaging/arch/PKGBUILD-rs` | The Arch Linux package. It builds with `cargo`. Use it with `makepkg -p PKGBUILD-rs`. |
| `host-rs/mupp/wix/main.wxs` | The WiX 3 source of the MSI, for `cargo wix`. |
| `packaging/host-rs/msi.ps1` | Builds the binaries and the MSI. It writes `build/host-rs/openmupp-<version>-x86_64.msi` and `build/host-rs/version`. |
| `packaging/host-rs/smoke-test.ps1` | The test of the MSI, without a probe: silent installation, checks, silent uninstallation. |

The binaries take their version from the environment variable `OPENMUPP_VERSION` at build time (see `openmupp::VERSION`).
Without it, the version is the one of the workspace `Cargo.toml` (`0.1.0`).
`version.sh` gives the value. On a tag build, it is the tag without `v`.
Otherwise, it is the next patch version with `-dev.<commits since the last tag>+g<commit>`, for example `0.16.1-dev.12+g1234abc`.
In the `.deb` and the `.rpm`, `-dev.` becomes `~dev.`, so that dpkg and rpm sort the development version before the release.
The MSI has the numeric version `0.16.1` for a development version, and `0.16.0` for a release.
The `pkgver` of the Arch package is `0.16.0.r12.g1234abc` for a development version, so that pacman sorts it before the next release.

The workflow runs on a pull request that changes `host-rs/`, `packaging/host-rs/`, `packaging/arch/`, `packaging/linux/`, the udev rules (`host/src/openmupp/data/`) or the workflow. `release.yml` calls it on a tag.
It has these jobs:

- `version-test`: runs `version-test.sh`.
- `build`: builds `mupp` and `mupp-gui` on Ubuntu 22.04, so that the binaries run with the glibc of Debian 12 and Ubuntu 22.04. It checks that `mupp` uses the libusb of the system and shows the version. Then nfpm makes the `.deb` and the `.rpm`. They are the artifact `host-rs-linux-packages`.
- `test`: sets up the packages on Debian 12 and 13, Ubuntu 22.04, 24.04 and 26.04, and Fedora 44. Then `smoke-test.sh` checks the files and the version, runs `mupp setup --check`, and starts `mupp-gui` on a virtual display (Xvfb) for 10 seconds.
- `arch`: runs `makepkg` with `PKGBUILD-rs` in a container of Arch Linux, sets up the package and runs `smoke-test.sh`.
- `msi`: on `windows-latest`, `msi.ps1` builds the MSI with `cargo-wix` (artifact `host-rs-msi`). Then `smoke-test.ps1` does a silent installation, checks the files, the `PATH` entry and the Start menu entries, runs `mupp --version`, does a silent uninstallation and checks that nothing is left. The test does not start the GUI, because the runner has no display with OpenGL.

On Windows, libusb is linked into the programs (`rusb` feature `vendored`) and HTTPS uses SChannel. On Linux, the packages depend on the system libusb and OpenSSL.
The MSI is not signed, so Windows SmartScreen shows a warning. [host-rs/README.md](../host-rs/README.md#windows-smartscreen) tells users how to continue.

To build the MSI on your computer, get WiX Toolset 3 and `cargo-wix` (`cargo install cargo-wix --locked`), then run `packaging/host-rs/msi.ps1` in the root of the repository.
To build the `.deb` and the `.rpm`, build the binaries as in the workflow, then run nfpm as in the comment of `nfpm.yaml`.

### PyPI setup

The job `pypi` needs this setup one time, before the first release tag.
A maintainer of the GitHub repository and an account on PyPI must do these steps.

1. On GitHub, open **Settings > Environments** of the repository and make the environment `pypi`.
2. In the environment `pypi`, add one or more required reviewers.
   Then a person must approve each upload to PyPI.
3. In the environment `pypi`, set **Deployment branches and tags** to "Selected branches and tags".
   Add the tag rule `v*`.
4. On PyPI, open **Your account > Publishing** and add a pending publisher for GitHub.
   Use these values:

   | Field | Value |
   |---|---|
   | PyPI project name | `openmupp` |
   | Owner | `OpenMUPP` |
   | Repository name | `OpenMUPP` |
   | Workflow name | `release.yml` |
   | Environment name | `pypi` |

The first upload makes the project `openmupp` on PyPI, and the pending publisher becomes a normal trusted publisher.
A pending publisher does not reserve the name. Push the first tag soon after step 4.
After the first upload, add the other maintainers to the project on PyPI.

## Branches

The project has one branch: `dev`. All changes go into `dev` through pull requests. A tag marks each release.
