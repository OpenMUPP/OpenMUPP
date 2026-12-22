# Test images

Real firmware images for `tests/image.rs` and the other tests of the host tools. The files are compressed with `gzip` to keep the repository small.

| File | Source |
|---|---|
| `mini-cmsis-dap-app-8k.hex.gz` | The `app-8k` `.hex` file of the CI artifact `openmupp-mini-cmsis-dap`, commit `9bb0762`. |
| `openmuppv1-cmsis-dap-app-8k.bin.gz` | The `app-8k` `.bin` file of the preset `openmuppv1-cmsis-dap`, built on commit `c304b75` with `ci/compile-preset.sh`. CI does not upload the OpenMUPP v1 images. |
| `stlinkv2miniclone-cmsis-dap-app-8k.bin.gz` | The file `openmupp-stlinkv2miniclone-cmsis-dap-app-8k-Release-v0.16.0.bin` of the release `v0.16.0`. |

`mupp-stamp-image.py --check` of the bootloader accepts all images.
Replace them only with images that it accepts.
