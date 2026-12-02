# SPDX-License-Identifier: GPL-3.0-or-later
"""mupp-gui: the PySide6 GUI of the host tools. It has no protocol logic: it calls the other openmupp modules."""

import sys


def main(argv=None, usb=None):
    try:
        from PySide6.QtWidgets import QApplication
    except ImportError:
        sys.exit("PySide6 is missing: install openmupp[gui]")
    from ..usb import import_usb
    from .window import MainWindow

    app = QApplication(sys.argv if argv is None else argv)
    # The name of the .desktop file of the Linux packages: the desktop shows its icon for the window
    app.setDesktopFileName("openmupp")
    window = MainWindow(import_usb() if usb is None else usb)
    window.show()
    return app.exec()
