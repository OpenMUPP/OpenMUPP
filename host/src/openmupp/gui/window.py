# SPDX-License-Identifier: GPL-3.0-or-later
"""The main window of mupp-gui and the worker thread that does all USB access."""

from PySide6.QtCore import QObject, QThread, QTimer, Signal, Slot
from PySide6.QtGui import QFontDatabase
from PySide6.QtWidgets import (
    QAbstractItemView,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QMainWindow,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
)

from ..probe import SUPPLY_FAULT_TEXT
from .actions import actions, run_action, status_lines
from .poll import COLUMNS, poll, row_texts

# libusb has no hot-plug events on Windows, so the worker polls
POLL_INTERVAL_MS = 1000


class ProbeWorker(QObject):
    """Polls the probes and runs the actions in its own thread. The probes signal sends each poll result,
    the done signal the result of an action."""

    probes = Signal(object, str)
    done = Signal(bool, str)

    def __init__(self, usb):
        super().__init__()
        self.usb = usb
        self.timer = None
        # The serial number of the probe for the status panel. The GUI thread sets it: one assignment is atomic.
        self.selected = None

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
        self.probes.emit(*poll(self.usb, self.selected))

    @Slot(object, object)
    def run(self, serial, arguments):
        """Runs an action. The poll waits, because it runs in the same thread."""
        self.done.emit(*run_action(self.usb, serial, arguments))
        self.poll()


class MainWindow(QMainWindow):
    # (serial number, mupp arguments) to the worker
    action = Signal(object, object)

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
        self.button_actions = []
        # The serial numbers of the probes with a supply fault that the user did not clear yet
        self.faults = set()
        self.busy = False
        # (serial number, mupp arguments) of the running action
        self.pending = None
        # The read_status() of the selected probe
        self.current = None

        layout = QVBoxLayout()
        layout.addWidget(self.table, 1)
        layout.addWidget(self.status)
        layout.addLayout(self.buttons)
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
        self.poll_thread.start()

    def selected_serial(self):
        """The serial number of the selected probe, or None."""
        rows = self.table.selectionModel().selectedRows()
        return self.table.item(rows[0].row(), 0).text() if rows else None

    @Slot()
    def selection_changed(self):
        self.worker.selected = self.selected_serial()

    @Slot(object, str)
    def show_probes(self, rows, message):
        """Shows the result of poll(). The selected probe stays selected while it is in the list."""
        selected = self.selected_serial()
        self.table.setRowCount(len(rows))
        current = None
        for row, status in enumerate(rows):
            for column, text in enumerate(row_texts(status)):
                self.table.setItem(row, column, QTableWidgetItem(text))
            if status["serial"] is not None and status["serial"] == selected:
                self.table.selectRow(row)
                current = status
        if selected is not None and current is None:
            self.table.clearSelection()
        self.show_status(current)
        self.statusBar().showMessage(message)

    def show_status(self, status):
        """Fills the status panel and the action buttons for the selected probe, or empties them."""
        self.current = status
        if status is None:
            self.status.setText("Select a probe")
            self.set_buttons([])
            return
        serial = status["serial"]
        if status["supply_fault"]:
            self.faults.add(serial)
        self.status.setText("\n".join(status_lines(status, serial in self.faults)))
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
        for index in range(self.buttons.count()):
            self.buttons.itemAt(index).widget().setEnabled(not busy)

    def start_action(self, label, arguments):
        serial = self.selected_serial()
        if serial is None:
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

    @Slot(bool, str)
    def action_done(self, ok, text):
        serial, arguments = self.pending
        # The reply of each power operation takes the one-shot fault report, so the next poll does not see it
        if arguments[0] == "power" and SUPPLY_FAULT_TEXT in text:
            self.faults.add(serial)
        elif ok and arguments == ["power", "on"]:
            self.faults.discard(serial)
        self.set_busy(False)
        self.result.setText(text if ok else "Failed: " + text)

    def closeEvent(self, event):
        self.poll_thread.quit()
        self.poll_thread.wait()
        super().closeEvent(event)
