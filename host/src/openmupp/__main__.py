# SPDX-License-Identifier: GPL-3.0-or-later
"""python -m openmupp: the same as the mupp command."""

import sys

from .cli import main

sys.exit(main())
