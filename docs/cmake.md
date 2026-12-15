# CMake

This document describes the CMake options and the CMake presets of the firmware build.
The README shows how to build the firmware. [Development](development.md) describes the build outputs, the tests and CI.

## CMake options

The README shows the presets for the common builds.
These options select the board, the personality and the debug features:

| Option | Default | Description |
|---|---|---|
| `BOARD` | `mini` | Board to build for (`MUPP_BOARDS` in `cmake/Boards.cmake`, see [Boards](boards.md)). |
| `MUPP_BUILD_BOOTLOADER` | `ON` | Build `openmupp-bootloader` for the board. Only for the STM32F1 boards and OpenMUPP v1 (`openmuppv1`, the DFU bootloader with the RISC-V GCC of the build). |
| `MUPP_PERSONALITIES` | empty (`cmsis-dap`) | USB personalities of the image: one or more of `versaloon`, `cmsis-dap`, `wch-link` and `swim`. Separate them with `;` or `,`, for example `versaloon,cmsis-dap`. The order does not matter. The `cmsis-dap` personality has the CMSIS-DAP v2 interface, `1209:0001` (see [cmsis-dap.md](cmsis-dap.md)). The `wch-link` personality has the WCH-Link interface, `1209:0001`, and no serial port (see [wch-link.md](wch-link.md)). The `swim` personality has the ST-Link interface in SWIM mode for STM8 targets, `1209:0002` (see [swim.md](swim.md#usb-interface-of-the-probe)). Only a board with the SWIM wire (OpenMUPP v1) accepts it. The other personalities have the serial port and the UART bridge. An image with more than one personality is a multi image: one personality is active after each start (see [usb-device.md](usb-device.md#multi-image)). |
| `MUPP_DEFAULT_PERSONALITY` | empty | Only for a multi image: the personality when no personality is stored. It must be in `MUPP_PERSONALITIES`. Empty: `cmsis-dap` when the image has it, else the first one in the order `versaloon`, `cmsis-dap`, `wch-link`, `swim`. |
| `MUPP_WCH_LINK_WCH_USB_ID` | `OFF` | Only when `MUPP_PERSONALITIES` has `wch-link`: use the USB ID `1a86:8010` of WCH in the WCH-Link personality, so that `wlink` and `minichlink` find the probe. For personal use only: do not publish this image (see [wch-link.md](wch-link.md#usb-id)). |
| `MUPP_CMSIS_DAP_HID` | `ON` on the CH32V307 boards, else `OFF` | Add the CMSIS-DAP v1 (HID) interface to the CMSIS-DAP personality, next to the v2 interface (see [cmsis-dap.md](cmsis-dap.md#cmsis-dap-v1-hid)). The AVR support needs it. An image without `cmsis-dap` ignores the option. The STM32F1 boards refuse it: their USB packet memory has no room for two more endpoints. On the CH32V307 boards, `OFF` also needs `MUPP_CMSIS_DAP_AVR=OFF`. A build directory with `OFF` in its cache keeps `OFF`: use `--fresh` or `-DMUPP_CMSIS_DAP_HID=ON`. |
| `MUPP_CMSIS_DAP_AVR` | `ON` on the CH32V307 boards, else `OFF` | Add the AVR commands of the Microchip EDBG tools (avrdude, Bloom) to the CMSIS-DAP v1 (HID) interface (see [cmsis-dap.md](cmsis-dap.md#avr-commands)). It needs `MUPP_CMSIS_DAP_HID`. An image without `cmsis-dap` ignores the option. Only the CH32V307 boards accept it: the AVR ISP engine has no code for the other chips. A build directory with `OFF` in its cache keeps `OFF`: use `--fresh` or `-DMUPP_CMSIS_DAP_AVR=ON`. |
| `MUPP_AVR_USB_ID` | `own` | USB ID of an image with `MUPP_CMSIS_DAP_AVR`. `own` is `1209:0001`. `medbg` is the ID of the Atmel Xplained Mini (`03eb:2145`) with the HID interface at number 0, so that Bloom finds the probe (see [avr.md](avr.md#bloom)). Personal use only. `medbg` needs the `cmsis-dap` personality alone. |
| `MUPP_CMSIS_DAP_SWIM` | `ON` on the boards with the SWIM wire (OpenMUPP v1), else `OFF` | Add the ST-Link interface in SWIM mode to the CMSIS-DAP personality, at interface 0. CMSIS-DAP v2 then moves to interface 1 (see [swim.md](swim.md#usb-interface-of-the-probe)). An image without `cmsis-dap` ignores the option. Boards without the SWIM wire refuse it. It does not work with `MUPP_AVR_USB_ID=medbg`, because both need interface 0. A build directory with `OFF` in its cache keeps `OFF`: use `--fresh` or `-DMUPP_CMSIS_DAP_SWIM=ON`. |
| `MUPP_SWIM_ST_USB_ID` | `OFF` | Only when `MUPP_PERSONALITIES` is `swim` alone: use the USB ID `0483:3748` of the ST-Link/V2, with one interface and no serial port, so that stm8flash and the ST tools find the probe. For personal use only: do not publish this image. `MUPP_DEBUG_CDC` is not allowed with it. |
| `MUPP_CMSIS_DAP_RV_BRIDGE` | `ON` | Add the RISC-V bridge to the CMSIS-DAP personality, also in a multi image. The JTAG port can then be an emulated RISC-V DTM on the WCH debug wire. In the auto mode, the probe finds the target at the first JTAG command after `DAP_Connect`. The vendor command `ID_DAP_Vendor1` sets the mode and can store it (see [cmsis-dap.md](cmsis-dap.md#risc-v-dtm-bridge)). The stored mode needs the settings page, so an image with the bridge has 1 KB less flash on the STM32F103. On the CH32V307, the page is outside the flash of the image. An image without `cmsis-dap` ignores the option. A build directory with `OFF` in its cache keeps `OFF`: use `--fresh` or `-DMUPP_CMSIS_DAP_RV_BRIDGE=ON`. |
| `MUPP_RIG` | `OFF` | Build an image of the factory test rig instead of the probe images. `BOARD=ydch32v307` gives the rig firmware (see [rig-firmware.md](rig-firmware.md)). `BOARD=openmuppv1` gives the DUT test image (see [rig-dut-image.md](rig-dut-image.md)). Other boards refuse the option. |
| `MUPP_SWIM_BENCH` | `OFF` | The SWIM bench test: each second, the firmware sends the SWIM entry sequence, one `ROTF` at low speed, a `WOTF` that sets `HS`, and one `ROTF` at high speed (see [swim.md](swim.md#bench-test)). Only for a `Debug` build of `BOARD=openmuppv1`. No host tool may use the probe during the test. |
| `CMAKE_BUILD_TYPE` | `Release` | `Release` or `Debug`. |
| `MUPP_LTO` | `ON` in a `Release` build, else `OFF` | Link-time optimisation (LTO) of the firmware and of the libraries. The images are about 13 % smaller. The option sets `CMAKE_INTERPROCEDURAL_OPTIMIZATION`. CMake then makes the libraries with `gcc-ar` and `gcc-ranlib`, because `ar` and `ranlib` give no symbol index for LTO objects. |
| `MUPP_DEBUG_SWD` | `ON` in a `Debug` build, else `OFF` | Keep SWD of the dongle MCU on. The board has no LEDs on the SWD pins (see [boards.md](boards.md#board-definitions)). Not allowed in a `Release` build. |
| `MUPP_DEBUG_CDC` | `ON` in a `Debug` build, else `OFF` | Send the debug log to the serial port, instead of the UART bridge (see [debug-log.md](debug-log.md)). Not allowed in a `Release` build, and not allowed when `wch-link` is the only personality or with `MUPP_SWIM_ST_USB_ID`. In a multi image, the log is silent while the WCH-Link personality is active. |
| `MUPP_DEBUG_UART` | `ON` in a `Debug` build of a board with a debug UART (OpenMUPP v1), else `OFF` | Send the debug log to the debug UART of the board (see [debug-log.md](debug-log.md#debug-uart)). It works with or without `MUPP_DEBUG_CDC`, also in an image with only the `wch-link` personality. Not allowed in a `Release` build, and not allowed for a board without a debug UART. |
| `MUPP_STRICT_SIZE` | `OFF` (CI: `ON`) | What the build does when an image does not fit its flash limit (see [Images that do not fit](#images-that-do-not-fit)). `OFF`: the build skips the image with a warning and continues. `ON`: the build stops with an error. |
| `MUPP_SKIP_IMAGES` | empty | Application images to leave out of the build: a list of `standalone`, `app-8k` and `app-32k`, separated by `,` or `;`, for example `app-8k,app-32k`. Without `app-8k`, the build makes no `with-bootloader` image. |
| `GCC_TOOLCHAIN_PREFIX` | `/usr` | Install directory of the GNU toolchain: the Arm GNU Toolchain, or the RISC-V GCC for a CH32 board. |

The `MUPP_` options had the `VSL_` prefix before.
The configure step stops with an error if it finds a `VSL_` option.
Rename the option, and use `cmake --fresh` for a build directory from before the rename.

### Image names

The tag after the board in the file name tells the personalities of the image:

- An image with the `versaloon` personality only has the tag `-vsl`.
  An image with one other personality has the tag `-` and the personality, for example `-cmsis-dap` or `-wch-link`.
- A multi image has `-` and the short names of its personalities, joined with `+`.
  The default personality comes first, then the other ones in the order `versaloon`, `cmsis-dap`, `wch-link`, `swim`.
  The short names are `vsl` (`versaloon`), `dap` (`cmsis-dap`), `wch` (`wch-link`) and `swim` (`swim`).
- With `MUPP_WCH_LINK_WCH_USB_ID=ON`, the tag ends with `-wch-id`, for example `-wch-link-wch-id`.
- With `MUPP_SWIM_ST_USB_ID=ON`, the tag is `-swim-st-id`.
- On a board with the SWIM wire, an image with `cmsis-dap` and `MUPP_CMSIS_DAP_SWIM=OFF` has `-no-swim` after `-no-rv-bridge`, for example `-cmsis-dap-no-swim-hid-avr`.
- An image with `cmsis-dap` and `MUPP_CMSIS_DAP_RV_BRIDGE=OFF` has a tag that ends with `-no-rv-bridge`, for example `-cmsis-dap-no-rv-bridge` or `-dap+vsl-no-rv-bridge`.
- An image with `MUPP_CMSIS_DAP_HID=ON` has a tag that ends with `-hid`, for example `-cmsis-dap-hid` or `-dap+vsl+wch-hid`.
- An image with `MUPP_CMSIS_DAP_AVR=ON` has `-avr` after `-hid`, for example `-cmsis-dap-hid-avr`.
- With `MUPP_AVR_USB_ID=medbg`, the tag ends with `-medbg`, for example `-cmsis-dap-hid-avr-medbg`.

| `MUPP_PERSONALITIES` | `MUPP_DEFAULT_PERSONALITY` | Tag |
|---|---|---|
| `versaloon` | - | `-vsl` |
| `cmsis-dap` | - | `-cmsis-dap` |
| `wch-link` | - | `-wch-link` |
| `versaloon,cmsis-dap` | - | `-dap+vsl` |
| `versaloon,cmsis-dap` | `versaloon` | `-vsl+dap` |
| `versaloon,cmsis-dap` | `cmsis-dap` | `-dap+vsl` |
| `versaloon,cmsis-dap,wch-link` | `versaloon` | `-vsl+dap+wch` |
| `cmsis-dap,wch-link` | `cmsis-dap` | `-dap+wch` |
| `cmsis-dap,wch-link` | `wch-link` | `-wch+dap` |

### Images that do not fit

Each image has a flash limit: the flash behind its bootloader, without the settings page of a multi image or an image with the RISC-V bridge.
`mupp-images.txt` lists the limits.
Some sets of personalities do not fit each image, for example the Debug build of `versaloon,cmsis-dap,wch-link`.
The size of an image is only known after the link.
Thus a post-build step, `cmake/ImageSize.cmake`, compares the `.bin` file of each image with its limit.

With `MUPP_STRICT_SIZE=OFF`, the build skips an image that does not fit:

- The FLASH region of the linker script (`__flash_length`) is 64 KB larger (`MUPP_FLASH_SLACK`), so the link does not fail.
- The post-build step removes the `.hex` and `.bin` files of the image and their copies, and shows a CMake warning.
- The build continues and makes the other images.
- When the build skips the `app-8k` image, it also skips the combined image (`cmake/CombinedImage.cmake`).
- The `.elf` and `.map` files of a skipped image stay in the build directory. Do not program them.

An example: the Release build of `versaloon,cmsis-dap,wch-link` for the Mini fits all images, but the `app-8k` image uses 95 % of its limit.
A larger image, for example a `Debug` build, can fit only the `app-32k` image.

With `MUPP_STRICT_SIZE=ON`, the FLASH region has no slack, and the link of an image that does not fit fails.
The post-build step does not run.
The CI build jobs set `MUPP_STRICT_SIZE=ON`, so each image of each CI build must fit.
The presets do not set it: a preset with another `MUPP_PERSONALITIES` skips the images that do not fit.

`mupp-images.txt` also lists a skipped image.
Thus `ci/check-size.sh` fails on a skipped image, because its `.bin` file does not exist.

The host test build runs the post-build steps in CMake script mode on fake files (`tests/cmake/ImageSizeCase.cmake`, tests `image-size.*`).

### Add a personality

`cmake/Personalities.cmake` has one `mupp_personality()` block for each personality.
A block has the code of the personality, the short name, the `MUPP_WITH_<P>` define and the sources that only this personality uses.
The blocks are in code order.
An image without a personality does not compile its sources.
The shared sources (`BoardSwd`, `BoardJtag`, `BoardGpio`) are in each image.
The linker option `-gc-sections` removes the code that an image does not use.
`mupp_resolve_personalities()` checks the options and sets the defines, the sources to remove and the tag.
The host test build runs these checks in CMake script mode (`tests/cmake/ResolvePersonalities.cmake`, tests `personalities.*`).

## CMake presets

`CMakePresets.json` has the configure, build and test presets.
It needs CMake 3.21 or later.
Run `cmake --preset <name>` to configure and `cmake --build --preset <name>` to build.
Each preset has its own build directory, `build/<name>`.
The presets for the STM32 boards use the toolchain file `cmake/gcc_arm.cmake`.
They read `GCC_TOOLCHAIN_PREFIX` from the environment.
The presets for the CH32 boards use `cmake/gcc_riscv.cmake` and read `RISCV_GCC_TOOLCHAIN_PREFIX` from the environment.
Thus one shell can build the two architectures.
The default is `/usr`.

| Preset | Board | Personalities (`MUPP_PERSONALITIES`) | Build type |
|---|---|---|---|
| `openmuppv1-cmsis-dap` | OpenMUPP v1 probe board | `cmsis-dap`, with `MUPP_CMSIS_DAP_HID`, `MUPP_CMSIS_DAP_AVR` and `MUPP_CMSIS_DAP_SWIM` by default (tag `-cmsis-dap-hid-avr`) | Release |
| `openmuppv1-dual` | OpenMUPP v1 probe board | `cmsis-dap,wch-link`, with `MUPP_CMSIS_DAP_HID`, `MUPP_CMSIS_DAP_AVR` and `MUPP_CMSIS_DAP_SWIM` by default (tag `-dap+wch-hid-avr`) | Release |
| `openmuppv1-swim` | OpenMUPP v1 probe board | `swim` (tag `-swim`) | Release |
| `openmuppv1-debug` | OpenMUPP v1 probe board | as `openmuppv1-cmsis-dap`, with the debug log on the CDC port and on UART5 | Debug |
| `openmuppv1-dut` | OpenMUPP v1 probe board | none: the DUT test image of the factory test rig (`MUPP_RIG=ON`, see [rig-dut-image.md](rig-dut-image.md)) | Release |
| `mini-cmsis-dap`, `stlinkv21-cmsis-dap`, `stlinkv2miniclone-cmsis-dap` | Mini, ST-Link/V2-1, ST-Link/V2 mini clone | `cmsis-dap` | Release |
| `mini-cmsis-dap-no-rv-bridge` | Mini | `cmsis-dap`, with `MUPP_CMSIS_DAP_RV_BRIDGE=OFF` (tag `-cmsis-dap-no-rv-bridge`) | Release |
| `mini-dual`, `stlinkv21-dual`, `stlinkv2miniclone-dual` | Mini, ST-Link/V2-1, ST-Link/V2 mini clone | `cmsis-dap,wch-link` (tag `-dap+wch`) | Release |
| `mini-debug` | Mini | `cmsis-dap`, with `MUPP_CMSIS_DAP_RV_BRIDGE=OFF`: with the bridge, the `app-8k` image does not fit (tag `-cmsis-dap-no-rv-bridge`) | Debug |
| `mini-wch-link`, `stlinkv21-wch-link`, `stlinkv2miniclone-wch-link` | Mini, ST-Link/V2-1, ST-Link/V2 mini clone | `wch-link` | Release |
| `mini-wch-link-wch-id` | Mini | `wch-link`, with `MUPP_WCH_LINK_WCH_USB_ID=ON` | Release |
| `mini`, `stlinkv21`, `stlinkv2miniclone` | Mini, ST-Link/V2-1, ST-Link/V2 mini clone | none (`cmsis-dap`, the same image as the `-cmsis-dap` preset) | Release |
| `mini-versaloon` | Mini | `versaloon` (tag `-vsl`) | Release |
| `ydch32v307` | YD-CH32V307VCT6 development board | none (`cmsis-dap`, the same image as the `-cmsis-dap` preset) | Release |
| `ydch32v307-cmsis-dap` | YD-CH32V307VCT6 development board | `cmsis-dap`, with `MUPP_CMSIS_DAP_HID` and `MUPP_CMSIS_DAP_AVR` by default (tag `-cmsis-dap-hid-avr`) | Release |
| `ydch32v307-dual` | YD-CH32V307VCT6 development board | `cmsis-dap,wch-link` (tag `-dap+wch-hid-avr`) | Release |
| `ydch32v307-all` | YD-CH32V307VCT6 development board | `cmsis-dap,wch-link,versaloon` (tag `-dap+vsl+wch-hid-avr`) | Release |
| `ydch32v307-wch-link` | YD-CH32V307VCT6 development board | `wch-link`: the image with the one-wire engine | Release |
| `ydch32v307-cmsis-dap-avr-medbg` | YD-CH32V307VCT6 development board | as `ydch32v307-cmsis-dap`, with `MUPP_AVR_USB_ID=medbg` (tag `-cmsis-dap-hid-avr-medbg`) | Release |
| `ydch32v307-rig` | YD-CH32V307VCT6 development board | none: the rig firmware of the factory test rig (`MUPP_RIG=ON`, see [rig-firmware.md](rig-firmware.md)) | Release |
| `host-tests` | Host | - | Debug |

The firmware presets all set `CMAKE_EXPORT_COMPILE_COMMANDS`.
Each firmware preset inherits a hidden `board-<board>` preset.
A preset with a suffix also inherits the hidden `personalities-<suffix>` preset.
The `personalities-*` presets set `MUPP_PERSONALITIES` and `MUPP_DEFAULT_PERSONALITY`.
They are for the common sets of personalities.
For another set, add `-DMUPP_PERSONALITIES=<list>` to a preset.
The `-dual` presets build `cmsis-dap,wch-link`.
The `-all` preset builds all personalities, with `cmsis-dap` as the default personality.
The `-cmsis-dap-wch-link` presets do not exist: use the `-dual` presets.
For a dual image with `versaloon,cmsis-dap`, add `-DMUPP_PERSONALITIES=versaloon,cmsis-dap` to a preset.
The `host-tests` preset has no toolchain file.
It has a build preset that builds the `mupp-tests`, `mupp-medbg-tests` and `mupp-swim-tests` targets, and a test preset that runs `ctest` with `--output-on-failure`.
CI builds `openmuppv1-cmsis-dap`, `openmuppv1-dual`, `openmuppv1-swim`, `openmuppv1-debug`, `openmuppv1-dut`, the `-cmsis-dap`, `-dual` and `-debug` presets, `mini-cmsis-dap-no-rv-bridge` and the `ydch32v307-` presets.
The other presets are for local builds only.
CI uses these presets (see [Continuous integration](development.md#continuous-integration)).

Add a preset for a local setup in `CMakeUserPresets.json`.
Git ignores this file.
This example inherits the `mini` preset and sets another toolchain:

```json
{
  "version": 3,
  "configurePresets": [
    {
      "name": "mini-local",
      "inherits": "mini",
      "cacheVariables": { "GCC_TOOLCHAIN_PREFIX": "/opt/arm-gnu-toolchain" }
    }
  ]
}
```
