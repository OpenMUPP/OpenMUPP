# SPDX-License-Identifier: GPL-3.0-or-later
# PyInstaller spec: one folder "openmupp" with the two programs mupp and mupp-gui. They share the libraries in _internal.
# build.ps1 runs it.
import os

from PyInstaller.utils.hooks import collect_data_files, collect_dynamic_libs

# The udev rules of "mupp setup", and the libusb of libusb-package
datas = collect_data_files("openmupp") + collect_data_files("libusb_package")
binaries = collect_dynamic_libs("libusb_package")

cli = Analysis([os.path.join(SPECPATH, "mupp.py")], datas=datas, binaries=binaries, excludes=["tkinter"])
gui = Analysis([os.path.join(SPECPATH, "mupp-gui.py")], datas=datas, binaries=binaries, excludes=["tkinter"])

cli_exe = EXE(PYZ(cli.pure), cli.scripts, exclude_binaries=True, name="mupp", console=True)
gui_exe = EXE(PYZ(gui.pure), gui.scripts, exclude_binaries=True, name="mupp-gui", console=False)

COLLECT(cli_exe, cli.binaries, cli.datas, gui_exe, gui.binaries, gui.datas, name="openmupp")
