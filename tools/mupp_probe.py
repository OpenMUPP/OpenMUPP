#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Shows and changes the state of a probe from the checkout, for the development and the scripts in tools/hwtest.

The code is in tools/openmupp. "mupp_probe.py --help" shows the commands. Needs pyusb. The released tool is mupp
(host-rs/), which also has the commands setup, update and rig.
"""

import sys

from openmupp.cli import main

if __name__ == "__main__":
    sys.exit(main())
