#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""The mupp command of the openmupp package (host/), for the docs and the scripts in tools/hwtest.

It runs the package of this checkout, also when the package is not installed. "mupp_probe.py --help" shows the
commands. Needs pyusb.
"""

import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), os.pardir, "host", "src"))

from openmupp.cli import main  # noqa: E402

if __name__ == "__main__":
    sys.exit(main())
