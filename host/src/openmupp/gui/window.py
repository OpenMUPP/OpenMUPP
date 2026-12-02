# SPDX-License-Identifier: GPL-3.0-or-later
"""The main window of mupp-gui and the worker thread that does all USB access."""

import time

from PySide6.QtCore import QObject, QThread, QTimer, Signal, Slot
from PySide6.QtGui import QFontDatabase
from PySide6.QtWidgets import (
    QAbstractItemView,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QMessageBox,
    QMainWindow,
    QFileDialog,
    QProgressBar,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
)

from ..cli import UPDATE_STEPS
from ..probe import SUPPLY_FAULT_TEXT
from ..update import WRITE

# The fields of read_status() that only a CMSIS-DAP read with a claim of the interface gives
DAP_FIELDS = ("adapter", "supply", "supply_fault", "vtref_mv", "bridge", "uart")
from .actions import SETUP_CHECK, actions, can_read_release, recovery_command, run_action, setup_actions, status_lines, update_arguments
from .poll import COLUMNS, poll, row_texts

# libusb has no hot-plug events on Windows, so the worker polls
POLL_INTERVAL_MS = 1000


class ProbeWorker(QObject):
    """Polls the probes and runs the actions in its own thread. The probes signal sends each poll result,
    the done signal the result of an action."""

    probes = Signal(object, str)
    done = Signal(bool, str)
    # (step, done, total) of an update, see update.update()
    progress = Signal(str, int, int)

    def __init__(self, usb):
        super().__init__()
        self.usb = usb
        self.timer = None
        # The serial number of the probe whose CMSIS-DAP fields the next poll reads, one time
        self.dap_serial = None

    @Slot()
    def start(self):
        # The timer must live in the thread of the worker, so start() makes it there
        self.timer = QTimer(self)
        self.timer.setInterval(POLL_INTERVAL_MS)
        self.timer.timeout.connect(self.poll)
        self.timer.start()
        self.poll()

    @Slot()
    def poll(self):
        serial, self.dap_serial = self.dap_serial, None
        self.probes.emit(*poll(self.usb, serial))

    @Slot(object)
    def refresh(self, serial):
        """Reads the CMSIS-DAP fields of this probe now. The timer never does: a claim each second can make
        the start of a debugger fail. After a failed claim, the next read waits for the next request."""
        self.dap_serial = serial
        self.poll()

    @Slot(object, object)
    def run(self, serial, arguments):
        """Runs an action, then reads the fields again. The poll waits, because it runs in the same thread."""
        self.done.emit(*run_action(self.usb, serial, arguments, self.progress.emit))
        self.refresh(serial)


class MainWindow(QMainWindow):
    # (serial number, mupp arguments) to the worker
    action = Signal(object, object)
    # The serial number of the probe whose CMSIS-DAP fields the worker reads now
    refresh = Signal(object)

    def __init__(self, usb):
        super().__init__()
        self.setWindowTitle("OpenMUPP")
        self.table = QTableWidget(0, len(COLUMNS))
        self.table.setHorizontalHeaderLabels([title for _key, title in COLUMNS])
        self.table.horizontalHeader().setSectionResizeMode(QHeaderView.ResizeMode.Stretch)
        self.table.verticalHeader().setVisible(False)
        self.table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.table.itemSelectionChanged.connect(self.selection_changed)

        self.status = QLabel("Select a probe")
        self.status.setFont(QFontDatabase.systemFont(QFontDatabase.SystemFont.FixedFont))
        self.result = QLabel()
        self.result.setWordWrap(True)
        self.buttons = QHBoxLayout()
        self.refresh_button = QPushButton("Refresh")
        self.refresh_button.clicked.connect(self.refresh_clicked)
        self.button_actions = []

        # The firmware panel. The installed version is in the status panel.
        self.firmware = QLabel()
        self.firmware.setWordWrap(True)
        self.update_bar = QProgressBar()
        self.update_bar.hide()
        self.check_button = QPushButton("Check latest")
        self.check_button.clicked.connect(lambda: self.start_action("Checking the latest release", ["update", "--check"]))
        self.latest_button = QPushButton("Update")
        self.latest_button.setToolTip("Update to the latest release")
        self.latest_button.clicked.connect(self.update_latest_clicked)
        self.file_button = QPushButton("Update from file")
        self.file_button.clicked.connect(self.update_file_clicked)
        firmware_buttons = QHBoxLayout()
        for button in (self.check_button, self.latest_button, self.file_button):
            firmware_buttons.addWidget(button)

        # The setup panel: the host, not one probe
        self.setup_text = QLabel("Click \"Check setup\" to check the host for the probe.")
        self.setup_text.setWordWrap(True)
        self.setup_buttons = []
        # The output of "mupp setup" until the check after it ends
        self.install_result = ""
        setup_row = QHBoxLayout()
        for label, arguments in setup_actions():
            button = QPushButton(label)
            button.clicked.connect(lambda _checked=False, label=label, arguments=arguments: self.start_action(label, arguments, probe=False))
            setup_row.addWidget(button)
            self.setup_buttons.append(button)
        # The board of each serial number from an earlier identity, for an update of a probe in the bootloader
        self.boards = {}
        # The serial numbers of the probes with a supply fault that the user did not clear yet
        self.faults = set()
        self.busy = False
        # (serial number, mupp arguments) of the running action
        self.pending = None
        # The read_status() of the selected probe
        self.current = None
        # The serial number that selection_changed() saw last
        self.selected = None
        # The last CMSIS-DAP read of the selected probe: {"fields", "time", "error"}, or None
        self.dap = None

        layout = QVBoxLayout()
        layout.addWidget(self.table, 1)
        layout.addWidget(self.status)
        layout.addWidget(self.refresh_button)
        layout.addLayout(self.buttons)
        layout.addWidget(self.firmware)
        layout.addLayout(firmware_buttons)
        layout.addWidget(self.update_bar)
        layout.addWidget(self.setup_text)
        layout.addLayout(setup_row)
        layout.addWidget(self.result)
        central = QWidget()
        central.setLayout(layout)
        self.setCentralWidget(central)
        self.resize(720, 560)

        self.poll_thread = QThread(self)
        self.worker = ProbeWorker(usb)
        self.worker.moveToThread(self.poll_thread)
        self.poll_thread.started.connect(self.worker.start)
        self.poll_thread.finished.connect(self.worker.deleteLater)
        self.worker.probes.connect(self.show_probes)
        self.worker.done.connect(self.action_done)
        self.action.connect(self.worker.run)
        self.worker.progress.connect(self.show_progress)
        self.refresh.connect(self.worker.refresh)
        self.set_firmware_buttons()
        self.poll_thread.start()

    def selected_serial(self):
        """The serial number of the selected probe, or None."""
        rows = self.table.selectionModel().selectedRows()
        return self.table.item(rows[0].row(), 0).text() if rows else None

    @Slot()
    def selection_changed(self):
        """A new selection reads the CMSIS-DAP fields one time. show_probes() selects the same row again: no read."""
        serial = self.selected_serial()
        if serial == self.selected:
            return
        self.selected = serial
        self.dap = None
        self.firmware.setText("")
        if serial is not None:
            self.refresh.emit(serial)

    def refresh_clicked(self):
        if self.selected is not None:
            self.refresh.emit(self.selected)

    def merge_dap(self, status):
        """status with the last CMSIS-DAP fields. A poll without a DAP read keeps them, a failed read marks them as old."""
        if status is None or status["personality"] != "cmsis-dap":
            return status
        if status["dap_read"]:
            fields = {key: status[key] for key in DAP_FIELDS}
            if status["error"] is None:
                self.dap = {"fields": fields, "time": time.strftime("%H:%M:%S"), "error": None}
            elif self.dap is None:
                self.dap = {"fields": fields, "time": None, "error": status["error"]}
            else:
                self.dap["error"] = status["error"]
        if self.dap is None:
            return status
        # The fault report is one-shot: only the read that got it latches it
        return dict(status, **dict(self.dap["fields"], supply_fault=status["supply_fault"] if status["dap_read"] else None))

    def dap_note(self, status):
        """The line about the age of the CMSIS-DAP fields in the panel."""
        if status["personality"] != "cmsis-dap":
            return []
        if self.dap is None:
            return ["CMSIS-DAP fields: not read. Click Refresh."]
        if self.dap["error"] is None:
            return ["CMSIS-DAP fields: read at %s. Click Refresh to read them again." % self.dap["time"]]
        age = "from %s" % self.dap["time"] if self.dap["time"] else "not read"
        return ["CMSIS-DAP fields: %s. The last read failed, the probe can be in use by another program: %s" % (age, self.dap["error"])]

    @Slot(object, str)
    def show_probes(self, rows, message):
        """Shows the result of poll(). The selected probe stays selected while it is in the list."""
        selected = self.selected_serial()
        self.table.setRowCount(len(rows))
        current = None
        for row, status in enumerate(rows):
            for column, text in enumerate(row_texts(status)):
                self.table.setItem(row, column, QTableWidgetItem(text))
            if status["serial"] is not None and status["board"] is not None:
                self.boards[status["serial"]] = status["board"]
            if status["serial"] is not None and status["serial"] == selected:
                self.table.selectRow(row)
                current = status
        if selected is not None and current is None:
            self.table.clearSelection()
        self.show_status(self.merge_dap(current))
        self.statusBar().showMessage(message)

    def show_status(self, status):
        """Fills the status panel and the action buttons for the selected probe, or empties them."""
        self.current = status
        self.set_firmware_buttons()
        if status is None:
            self.status.setText("Select a probe")
            self.set_buttons([])
            return
        serial = status["serial"]
        if status["supply_fault"]:
            self.faults.add(serial)
        self.status.setText("\n".join(status_lines(status, serial in self.faults) + self.dap_note(status)))
        buttons = actions(status)
        if serial in self.faults:
            buttons.append(("Clear fault", None))
        self.set_buttons(buttons)

    def set_buttons(self, buttons):
        """Makes a button for each (label, arguments). It keeps the buttons when the labels did not change."""
        if [label for label, _ in buttons] == [label for label, _ in self.button_actions]:
            return
        while self.buttons.count():
            self.buttons.takeAt(0).widget().deleteLater()
        for label, arguments in buttons:
            button = QPushButton(label)
            button.setEnabled(not self.busy)
            button.clicked.connect(lambda _checked=False, label=label, arguments=arguments: self.start_action(label, arguments))
            self.buttons.addWidget(button)
        self.button_actions = buttons

    def set_busy(self, busy):
        self.busy = busy
        # The worker does the action, so it also does no poll until the action ends
        self.table.setEnabled(not busy)
        self.refresh_button.setEnabled(not busy)
        for button in self.setup_buttons:
            button.setEnabled(not busy)
        self.set_firmware_buttons()
        for index in range(self.buttons.count()):
            self.buttons.itemAt(index).widget().setEnabled(not busy)

    def start_action(self, label, arguments, probe=True):
        """Runs mupp with the arguments in the worker. probe=False runs it without a probe selection (setup)."""
        serial = self.selected_serial() if probe else None
        if probe and serial is None:
            return
        if arguments is None:
            # "Clear fault". The last poll can be the one with the fault: it must not latch it again.
            self.faults.discard(serial)
            self.current = dict(self.current, supply_fault=False)
            self.show_status(self.current)
            return
        self.set_busy(True)
        self.pending = (serial, arguments)
        self.result.setText("%s ..." % label)
        self.action.emit(serial, arguments)

    def set_firmware_buttons(self):
        status = self.current
        self.file_button.setEnabled(status is not None and not self.busy)
        for button in (self.check_button, self.latest_button):
            button.setEnabled(status is not None and not self.busy and can_read_release(status))

    def ask_file(self):
        """The path of the image that the user selects, or None."""
        path, _filter = QFileDialog.getOpenFileName(self, "Firmware image", "", "Firmware images (*.bin *.hex)")
        return path or None

    def update_latest_clicked(self):
        self.start_update(None)

    def update_file_clicked(self):
        path = self.ask_file()
        if path is not None:
            self.start_update(path)

    def start_update(self, path):
        if self.current is None:
            return
        self.update_bar.setRange(0, 0)
        self.update_bar.show()
        self.start_action("Update", update_arguments(self.current, self.boards.get(self.current["serial"]), path))

    @Slot(str, int, int)
    def show_progress(self, step, done, total):
        if step == WRITE and total:
            self.update_bar.setRange(0, total)
            self.update_bar.setValue(done)
            self.result.setText("Writing %d bytes ..." % total)
        else:
            self.update_bar.setRange(0, 0)
            self.result.setText(UPDATE_STEPS.get(step, step) + " ...")

    @Slot(bool, str)
    def action_done(self, ok, text):
        serial, arguments = self.pending
        self.update_bar.hide()
        if arguments[0] == "update":
            if "--check" in arguments:
                self.firmware.setText(text)
            elif not ok and "stays in the bootloader" in text:
                # The output of mupp tells how to recover. This command line makes "run the same command again" exact.
                command = recovery_command(serial, arguments, self.boards.get(serial))
                if command is not None:
                    text += "\nTo complete the update in a terminal: " + command
        # The reply of each power operation takes the one-shot fault report, so the next poll does not see it
        if arguments[0] == "power" and SUPPLY_FAULT_TEXT in text:
            self.faults.add(serial)
        elif ok and arguments == ["power", "on"]:
            self.faults.discard(serial)
        self.set_busy(False)
        if arguments[0] == "setup":
            if arguments == SETUP_CHECK:
                # A check that finds problems gives exit code 1: its output is the result, not a failure
                self.setup_text.setText(text)
                self.result.setText(self.install_result)
                self.install_result = ""
                return
            # Show the state after the installation, and keep the message of the installation
            self.install_result = text if ok else "Failed: " + text
            self.start_action("Checking the setup", SETUP_CHECK, probe=False)
            return
        self.result.setText(text if ok else "Failed: " + text)

    def closeEvent(self, event):
        # quit() does not stop a running update, so wait() would freeze the window until its end. A forced quit then
        # stops the write in the middle.
        if self.busy and self.pending[1][0] == "update":
            QMessageBox.information(self, "Update", "An update is running. Close the window after it ends, else the probe can stay in the bootloader.")
            event.ignore()
            return
        # The worker waits for the pkexec dialog of "mupp setup", so wait() would freeze the window until its answer
        if self.busy and self.pending[1][0] == "setup":
            QMessageBox.information(self, "Setup", "The setup runs. Answer the password dialog first, then close the window.")
            event.ignore()
            return
        self.poll_thread.quit()
        self.poll_thread.wait()
        super().closeEvent(event)
