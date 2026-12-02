# Test images

Real firmware images for `test_image.py`. The files are compressed with `gzip` to keep the repository small.

| File | Source |
|---|---|
| `mini-cmsis-dap-app-8k.hex.gz` | The `app-8k` `.hex` file of the CI artifact `openmupp-mini-cmsis-dap`, commit `9bb0762`. |
| `openmuppv1-cmsis-dap-app-8k.bin.gz` | The `app-8k` `.bin` file of the preset `openmuppv1-cmsis-dap`, built on commit `c304b75` with `ci/compile-preset.sh`. CI does not upload the OpenMUPP v1 images. |

`mupp-stamp-image.py --check` of the bootloader accepts both images.
Replace them only with images that it accepts.
