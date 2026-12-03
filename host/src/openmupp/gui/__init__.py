# SPDX-License-Identifier: GPL-3.0-or-later
"""mupp-gui: the PySide6 GUI of the host tools. It has no protocol logic: it calls the other openmupp modules."""

import shutil
import subprocess
import sys


def notify_missing_pyside6():
    """A desktop notification when there is no terminal, for example after a start from the menu entry."""
    if sys.stderr is not None and sys.stderr.isatty():
        return
    notify_send = shutil.which("notify-send")
    if notify_send is None:
        return
    try:
        text = "PySide6 is missing. Run mupp-gui in a terminal for the steps."
        subprocess.run([notify_send, "OpenMUPP", text], timeout=5, check=False)
    except (OSError, subprocess.SubprocessError):
        pass


def main(argv=None, usb=None):
    try:
        from PySide6.QtWidgets import QApplication
    except ImportError:
        # Debian 12 and Ubuntu 22.04/24.04 have no PySide6 package, but the .deb package installs there
        notify_missing_pyside6()
        sys.exit(
            "PySide6 is missing. Install the PySide6 package of your distribution:\n"
            "  Debian 13, Ubuntu 26.04 and later: python3-pyside6.qtwidgets\n"
            "  Fedora: python3-pyside6\n"
            "  Arch Linux: pyside6\n"
            'Or install the GUI with pipx: pipx install "openmupp[gui]"\n'
            "The command mupp does not need PySide6."
        )
    from ..usb import import_usb
    from .window import MainWindow

    app = QApplication(sys.argv if argv is None else argv)
    # The name of the .desktop file of the Linux packages: the desktop shows its icon for the window
    app.setDesktopFileName("openmupp")
    window = MainWindow(import_usb() if usb is None else usb)
    window.show()
    return app.exec()
