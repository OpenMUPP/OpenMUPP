# SPDX-License-Identifier: GPL-3.0-or-later
"""Entry script of the PyInstaller build: the mupp command."""

import sys

from openmupp.cli import main

sys.exit(main())
