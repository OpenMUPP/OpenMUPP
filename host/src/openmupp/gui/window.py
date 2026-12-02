# SPDX-License-Identifier: GPL-3.0-or-later
"""The main window of mupp-gui and the worker thread that does all USB access."""

from PySide6.QtCore import QObject, QThread, QTimer, Signal, Slot
from PySide6.QtWidgets import QAbstractItemView, QHeaderView, QMainWindow, QTableWidget, QTableWidgetItem

from .poll import COLUMNS, poll, row_texts

# libusb has no hot-plug events on Windows, so the worker polls
POLL_INTERVAL_MS = 1000


class ProbeWorker(QObject):
    """Polls the probes in its own thread and sends the result with the probes signal."""

    probes = Signal(object, str)

    def __init__(self, usb):
        super().__init__()
        self.usb = usb
        self.timer = None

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
        self.probes.emit(*poll(self.usb))


class MainWindow(QMainWindow):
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
        self.setCentralWidget(self.table)
        self.resize(640, 240)

        self.poll_thread = QThread(self)
        self.worker = ProbeWorker(usb)
        self.worker.moveToThread(self.poll_thread)
        self.poll_thread.started.connect(self.worker.start)
        self.poll_thread.finished.connect(self.worker.deleteLater)
        self.worker.probes.connect(self.show_probes)
        self.poll_thread.start()

    def selected_serial(self):
        """The serial number of the selected probe, or None."""
        rows = self.table.selectionModel().selectedRows()
        return self.table.item(rows[0].row(), 0).text() if rows else None

    @Slot(object, str)
    def show_probes(self, rows, message):
        """Shows the result of poll(). The selected probe stays selected while it is in the list."""
        selected = self.selected_serial()
        self.table.setRowCount(len(rows))
        for row, status in enumerate(rows):
            for column, text in enumerate(row_texts(status)):
                self.table.setItem(row, column, QTableWidgetItem(text))
            if status["serial"] is not None and status["serial"] == selected:
                self.table.selectRow(row)
        if selected is not None and self.selected_serial() != selected:
            self.table.clearSelection()
        self.statusBar().showMessage(message)

    def closeEvent(self, event):
        self.poll_thread.quit()
        self.poll_thread.wait()
        super().closeEvent(event)
