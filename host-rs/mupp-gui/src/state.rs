// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of the window, without egui, so that the tests need no window.

use crate::actions::{
    Arguments, Button, Group, STORE, can_read_release, groups, recovery_command, status_lines,
    update_arguments,
};
use crate::poll::Row;
use openmupp::probe::{SUPPLY_FAULT_TEXT, Status};
use openmupp::setup::{CANCELLED_REASON, SETUP_HINT};
use openmupp::update::Step;
use openmupp::usb::Personality;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// A request of the window to the worker thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Poll now, and read the CMSIS-DAP fields of the probe with this serial number.
    Refresh(String),
    /// Run mupp with the arguments on the probe with this serial number, then refresh it.
    Run {
        serial: String,
        arguments: Arguments,
    },
    /// Run `mupp setup --check` (check true) or `mupp setup`, without a probe selection.
    Setup { check: bool },
}

/// The fields of [`Status`] that only a CMSIS-DAP read with a claim of the interface gives.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct DapFields {
    adapter: Option<String>,
    supply: Option<String>,
    supply_fault: Option<bool>,
    vtref_mv: Option<u16>,
    bridge: Option<String>,
    bridge_stored: Option<String>,
    uart: Option<String>,
    jtag_mode: Option<String>,
    jtag_wire: Option<String>,
}

impl DapFields {
    fn of(status: &Status) -> DapFields {
        DapFields {
            adapter: status.adapter.clone(),
            supply: status.supply.clone(),
            supply_fault: status.supply_fault,
            vtref_mv: status.vtref_mv,
            bridge: status.bridge.clone(),
            bridge_stored: status.bridge_stored.clone(),
            uart: status.uart.clone(),
            jtag_mode: status.jtag_mode.clone(),
            jtag_wire: status.jtag_wire.clone(),
        }
    }

    fn apply(&self, status: &mut Status) {
        status.adapter = self.adapter.clone();
        status.supply = self.supply.clone();
        status.supply_fault = self.supply_fault;
        status.vtref_mv = self.vtref_mv;
        status.bridge = self.bridge.clone();
        status.bridge_stored = self.bridge_stored.clone();
        status.uart = self.uart.clone();
        status.jtag_mode = self.jtag_mode.clone();
        status.jtag_wire = self.jtag_wire.clone();
    }
}

/// The last CMSIS-DAP read of the selected probe.
#[derive(Clone, Debug)]
struct DapRead {
    fields: DapFields,
    /// The time of the last read that worked. None: no read worked yet.
    read_at: Option<Instant>,
    /// The error of the last read, None when it worked.
    error: Option<String>,
}

/// "5 s ago" or "3 min ago".
fn age(duration: Duration) -> String {
    match duration.as_secs() {
        seconds @ 0..60 => format!("{seconds} s ago"),
        seconds => format!("{} min ago", seconds / 60),
    }
}

/// The note of the window when the user closes it during an update.
pub const CLOSE_NOTE: &str = "An update is running. Close the window after it ends, else the probe can stay in the bootloader.";
/// The note of the window when the user closes it during the setup: the worker waits for the password dialog of pkexec.
pub const SETUP_CLOSE_NOTE: &str =
    "The setup runs. Answer the password dialog first, then close the window.";
/// The button at the probe list that searches for probes and runs `mupp setup --check`.
pub const CHECK_LABEL: &str = "Check for probes";
/// The button that runs `mupp setup`.
pub const INSTALL_LABEL: &str = "Install udev rules";
/// The line for all missing or old udev rule files together. The button for the fix is above it.
pub const RULES_TEXT: &str = "The udev rules are not installed or are old.";
/// The button that reads the CMSIS-DAP fields of the selected probe.
pub const READ_LABEL: &str = "Read CMSIS-DAP fields";

/// The state of the window: the probe list, the selection, the status panel, the firmware panel and the running
/// action.
#[derive(Debug, Default)]
pub struct GuiState {
    rows: Vec<Row>,
    /// The text of the status bar.
    message: String,
    /// The serial number of the selected probe.
    selected: Option<String>,
    /// The status of the selected probe, with the last CMSIS-DAP fields.
    current: Option<Status>,
    dap: Option<DapRead>,
    /// The serial numbers of the probes with a supply fault that the user did not clear yet.
    faults: HashSet<String>,
    /// (serial number, mupp arguments) of the running action, no serial number for the setup. The worker does no poll
    /// until it ends.
    pending: Option<(Option<String>, Arguments)>,
    /// The result of the last action.
    result: String,
    /// The board of each serial number from an earlier identity, for an update of a probe in the bootloader.
    boards: HashMap<String, String>,
    /// The result of the last "Check latest" for the selected probe.
    firmware: String,
    /// (bytes done, bytes total) of the running update, total 0 while the step has no byte count.
    progress: Option<(usize, usize)>,
    /// The note that the window shows after a close request during an update or the setup.
    close_note: Option<&'static str>,
    /// The button to 5 V that waits for the confirmation of the user.
    confirm_5v: Option<Button>,
    /// The titles of the groups whose buttons also store the setting. Only for the selected probe.
    store: HashSet<&'static str>,
    /// The output of the last check for probes and its time. None: no check yet.
    check: Option<(String, Instant)>,
    /// The output of "mupp setup" until the check after it ends.
    install_result: String,
}

impl GuiState {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn result(&self) -> &str {
        &self.result
    }

    /// True while an action runs: the window then takes no other request.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// True while an update (or its check) runs.
    pub fn updating(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, arguments)| arguments[0] == "update")
    }

    /// True while the setup (or its check) runs.
    pub fn setting_up(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, arguments)| arguments[0] == "setup")
    }

    /// The result of the last check for probes, with its age: the list above it can be newer. None: no check yet.
    pub fn check_text(&self) -> Option<String> {
        let (text, time) = self.check.as_ref()?;
        let mut lines = vec![format!("Last check: {}", age(time.elapsed()))];
        for line in text.lines() {
            // mupp tells each rule file: here, the first one gives the line for all
            if !line.contains(SETUP_HINT) {
                lines.push(line.to_owned());
            } else if !lines.iter().any(|line| line == RULES_TEXT) {
                lines.push(RULES_TEXT.to_owned());
            }
        }
        Some(lines.join("\n"))
    }

    /// True when the last check found missing or old udev rules. Only Linux has them.
    pub fn can_install_rules(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|(text, _)| text.contains(SETUP_HINT))
    }

    /// The "Check for probes" button. It needs no selected probe, and it does not claim the interface of a probe.
    pub fn check_probes(&mut self) -> Option<Request> {
        self.start_setup(CHECK_LABEL, true)
    }

    /// The "Install udev rules" button.
    pub fn install_rules(&mut self) -> Option<Request> {
        self.start_setup(INSTALL_LABEL, false)
    }

    fn start_setup(&mut self, label: &str, check: bool) -> Option<Request> {
        if self.busy() {
            return None;
        }
        let mut arguments = vec!["setup".to_owned()];
        if check {
            arguments.push("--check".to_owned());
        }
        self.result = format!("{label} ...");
        self.pending = Some((None, arguments));
        Some(Request::Setup { check })
    }

    /// The result of the last "Check latest".
    pub fn firmware(&self) -> &str {
        &self.firmware
    }

    /// (bytes done, bytes total) of the running update, total 0 while the step has no byte count. None: no update
    /// runs.
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.progress
    }

    /// True when the window can start an update from a file.
    pub fn can_update_from_file(&self) -> bool {
        self.current.is_some() && !self.busy()
    }

    /// True when the window can check or install the latest release: the probe must tell its board.
    pub fn can_use_release(&self) -> bool {
        !self.busy() && self.current.as_ref().is_some_and(can_read_release)
    }

    /// The "Check latest" button.
    pub fn check_latest(&mut self) -> Option<Request> {
        if !self.can_use_release() {
            return None;
        }
        let arguments = vec!["update".to_owned(), "--check".to_owned()];
        self.start_action("Checking the latest release", Some(arguments))
    }

    /// The "Update" button (path None) and the "Update from file" button.
    pub fn start_update(&mut self, path: Option<&str>) -> Option<Request> {
        let allowed = match path {
            Some(_) => self.can_update_from_file(),
            None => self.can_use_release(),
        };
        let status = self.current.as_ref().filter(|_| allowed)?;
        let in_bootloader = status.personality == Personality::Bootloader.name();
        let board = status
            .serial
            .as_ref()
            .and_then(|serial| self.boards.get(serial));
        let arguments = update_arguments(in_bootloader, board.map(String::as_str), path);
        let request = self.start_action("Update", Some(arguments))?;
        self.progress = Some((0, 0));
        Some(request)
    }

    /// A progress report of the running update.
    pub fn show_progress(&mut self, step: Step, done: usize, total: usize) {
        if !self.updating() {
            return;
        }
        if step == Step::Write && total > 0 {
            self.progress = Some((done, total));
            self.result = format!("Writing {total} bytes ...");
        } else {
            self.progress = Some((0, 0));
            self.result = format!("{} ...", mupp::step_text(step));
        }
    }

    /// The request of the user to close the window. False: the window stays open and shows the note of
    /// [`GuiState::close_note`]. A stop in the middle of the write of an update leaves the probe in the bootloader,
    /// and during the setup the worker waits for the password dialog.
    pub fn close_requested(&mut self) -> bool {
        self.close_note = if self.updating() {
            Some(CLOSE_NOTE)
        } else if self.setting_up() {
            Some(SETUP_CLOSE_NOTE)
        } else {
            None
        };
        self.close_note.is_none()
    }

    /// The note that the window shows after a refused close: [`CLOSE_NOTE`] or [`SETUP_CLOSE_NOTE`].
    pub fn close_note(&self) -> Option<&'static str> {
        self.close_note
    }

    pub fn dismiss_close_note(&mut self) {
        self.close_note = None;
    }

    /// Shows the result of a poll. The selected probe stays selected while it is in the list.
    pub fn show_probes(&mut self, rows: Vec<Row>, message: String) {
        self.rows = rows;
        self.message = message;
        for status in self.rows.iter().map(|row| &row.status) {
            if let (Some(serial), Some(board)) = (&status.serial, &status.board) {
                self.boards.insert(serial.clone(), board.clone());
            }
        }
        let row = self.selected.as_deref().and_then(|serial| {
            self.rows
                .iter()
                .find(|row| row.status.serial.as_deref() == Some(serial))
                .cloned()
        });
        if row.is_none() {
            self.selected = None;
            self.dap = None;
            // The probe is gone: a confirmation must not switch another one
            self.confirm_5v = None;
            self.store.clear();
        }
        let status = self.merge_dap(row);
        if let Some(Status {
            serial: Some(serial),
            supply_fault: Some(true),
            ..
        }) = &status
        {
            self.faults.insert(serial.clone());
        }
        self.current = status;
    }

    /// Selects the probe with this serial number. A new selection reads its CMSIS-DAP fields one time.
    pub fn select(&mut self, serial: Option<String>) -> Option<Request> {
        if self.busy() || serial == self.selected {
            return None;
        }
        self.selected = serial.clone();
        self.dap = None;
        self.confirm_5v = None;
        self.store.clear();
        self.firmware.clear();
        // The refresh poll comes soon and fills the panel
        self.current = None;
        serial.map(Request::Refresh)
    }

    /// True when the selected probe has CMSIS-DAP fields. The poll already updates the other fields.
    pub fn has_dap_fields(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|status| status.personality == Personality::CmsisDap.name())
    }

    /// The "Read CMSIS-DAP fields" button.
    pub fn refresh(&self) -> Option<Request> {
        if self.busy() {
            return None;
        }
        self.selected.clone().map(Request::Refresh)
    }

    /// The click on a button of [`GuiState::groups`]. A switch to 5 V gives no request: it waits for
    /// [`GuiState::answer_5v`].
    pub fn click(&mut self, button: Button) -> Option<Request> {
        if button.confirm_5v {
            if !self.busy() {
                self.confirm_5v = Some(button);
            }
            return None;
        }
        self.start_action(&button.name, button.arguments)
    }

    /// True while the window shows the 5 V warning and waits for [`GuiState::answer_5v`].
    pub fn asks_5v(&self) -> bool {
        self.confirm_5v.is_some()
    }

    /// The answer to the 5 V warning. Only confirmed true gives a request.
    pub fn answer_5v(&mut self, confirmed: bool) -> Option<Request> {
        let button = self.confirm_5v.take().filter(|_| confirmed)?;
        self.start_action(&button.name, button.arguments)
    }

    /// Starts an action on the selected probe. arguments None is "Clear fault".
    pub fn start_action(&mut self, label: &str, arguments: Option<Arguments>) -> Option<Request> {
        if self.busy() {
            return None;
        }
        let serial = self.selected.clone()?;
        let Some(arguments) = arguments else {
            // "Clear fault". The last poll can be the one with the fault: it must not latch it again.
            self.faults.remove(&serial);
            if let Some(current) = &mut self.current {
                current.supply_fault = Some(false);
            }
            return None;
        };
        self.result = format!("{label} ...");
        self.pending = Some((Some(serial.clone()), arguments.clone()));
        Some(Request::Run { serial, arguments })
    }

    /// The end of the running action: (ok, text) of [`crate::actions::run_action`] or [`crate::actions::run_setup`].
    /// Returns the request of the check after "mupp setup".
    pub fn action_done(&mut self, ok: bool, mut text: String) -> Option<Request> {
        let (serial, arguments) = self.pending.take()?;
        self.progress = None;
        let Some(serial) = serial else {
            return self.setup_done(ok, text, &arguments);
        };
        if arguments[0] == "update" {
            if arguments.contains(&"--check".to_owned()) {
                self.firmware = text.clone();
            } else if !ok && text.contains("stays in the bootloader") {
                // The output of mupp tells how to recover. This command line makes "run the same command again"
                // exact.
                let board = self.boards.get(&serial).map(String::as_str);
                if let Some(command) = recovery_command(&serial, &arguments, board) {
                    text += &format!("\nTo complete the update in a terminal: {command}");
                }
            }
        }
        // The reply of each power operation takes the one-shot fault report, so the next poll does not see it
        if arguments[0] == "power" && text.contains(SUPPLY_FAULT_TEXT) {
            self.faults.insert(serial);
        } else if ok && arguments[0] == "power" && arguments[1] != "off" {
            self.faults.remove(&serial);
        }
        self.result = if ok { text } else { format!("Failed: {text}") };
        None
    }

    /// The end of the setup or its check. Returns the request of the check after "mupp setup".
    fn setup_done(&mut self, ok: bool, text: String, arguments: &[String]) -> Option<Request> {
        if arguments.contains(&"--check".to_owned()) {
            // A check that finds problems gives exit code 1: its output is the result, not a failure
            self.check = Some((text, Instant::now()));
            self.result = std::mem::take(&mut self.install_result);
            return None;
        }
        // Show the state after the installation, and keep the message of the installation
        self.install_result = if ok {
            text
        } else {
            let reason = if text.contains(CANCELLED_REASON) {
                "The installation was cancelled"
            } else {
                &text
            };
            format!("{reason}. To install in a terminal, run: mupp setup")
        };
        self.check_probes()
    }

    /// The text of the status panel.
    pub fn status_text(&self) -> String {
        let Some(status) = &self.current else {
            return if self.selected.is_some() {
                "Reading the probe ...".to_owned()
            } else {
                "Select a probe".to_owned()
            };
        };
        let mut lines = status_lines(status, self.has_fault(status));
        lines.extend(self.dap_note(status));
        lines.join("\n")
    }

    /// The groups of the action buttons. The buttons of a group with [`GuiState::stores`] also store the setting.
    pub fn groups(&self) -> Vec<Group> {
        let mut result = self
            .current
            .as_ref()
            .map_or_else(Vec::new, |status| groups(status, self.has_fault(status)));
        for group in &mut result {
            if group.can_store && self.stores(group.title) {
                for arguments in group
                    .buttons
                    .iter_mut()
                    .filter_map(|b| b.arguments.as_mut())
                {
                    arguments.push(STORE.to_owned());
                }
            }
        }
        result
    }

    /// True when the buttons of the group with this title also store the setting. False until the user selects it.
    pub fn stores(&self, title: &str) -> bool {
        self.store.contains(title)
    }

    /// The checkbox of a group with [`Group::can_store`].
    pub fn set_store(&mut self, title: &'static str, store: bool) {
        if store {
            self.store.insert(title);
        } else {
            self.store.remove(title);
        }
    }

    /// True when the probe has a supply fault that the user did not clear yet.
    fn has_fault(&self, status: &Status) -> bool {
        status
            .serial
            .as_ref()
            .is_some_and(|serial| self.faults.contains(serial))
    }

    /// The status of the row with the last CMSIS-DAP fields. A poll without a DAP read keeps them, a failed read
    /// marks them as old.
    fn merge_dap(&mut self, row: Option<Row>) -> Option<Status> {
        let Row {
            mut status,
            dap_read,
        } = row?;
        if status.personality != Personality::CmsisDap.name() {
            return Some(status);
        }
        if dap_read {
            let fields = DapFields::of(&status);
            match (&status.error, &mut self.dap) {
                (None, _) => {
                    self.dap = Some(DapRead {
                        fields,
                        read_at: Some(Instant::now()),
                        error: None,
                    });
                }
                (Some(error), None) => {
                    self.dap = Some(DapRead {
                        fields,
                        read_at: None,
                        error: Some(error.clone()),
                    });
                }
                (Some(error), Some(dap)) => dap.error = Some(error.clone()),
            }
        }
        let Some(dap) = &self.dap else {
            return Some(status);
        };
        // The fault report is one-shot: only the read that got it latches it
        let fault = if dap_read { status.supply_fault } else { None };
        dap.fields.apply(&mut status);
        status.supply_fault = fault;
        Some(status)
    }

    /// The line about the age of the CMSIS-DAP fields in the panel.
    fn dap_note(&self, status: &Status) -> Option<String> {
        if status.personality != Personality::CmsisDap.name() {
            return None;
        }
        let Some(dap) = &self.dap else {
            return Some("CMSIS-DAP fields: not read".to_owned());
        };
        let read = dap.read_at.map(|time| age(time.elapsed()));
        Some(match (&dap.error, read) {
            (None, read) => format!("CMSIS-DAP fields: read {}", read.unwrap_or_default()),
            (Some(error), read) => format!(
                "CMSIS-DAP fields: {}. The last read failed, the probe can be in use by another program: {error}",
                read.map_or_else(|| "not read".to_owned(), |read| format!("from {read}"))
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(serial: &str) -> Status {
        Status {
            personality: "versaloon".to_owned(),
            serial: Some(serial.to_owned()),
            board: Some("stlinkv21".to_owned()),
            version: Some("v0.13.0".to_owned()),
            ..Status::default()
        }
    }

    /// A CMSIS-DAP probe with the supply off.
    fn dap_status(serial: &str, fault: Option<bool>) -> Status {
        Status {
            personality: "cmsis-dap".to_owned(),
            supply: Some("off".to_owned()),
            supply_fault: fault,
            vtref_mv: Some(0),
            ..status(serial)
        }
    }

    fn rows(states: &[Status], dap_read: bool) -> Vec<Row> {
        states
            .iter()
            .map(|status| Row {
                status: status.clone(),
                dap_read,
            })
            .collect()
    }

    fn labels(state: &GuiState) -> Vec<String> {
        state
            .groups()
            .into_iter()
            .flat_map(|group| group.buttons)
            .map(|button| button.name)
            .collect()
    }

    fn click(state: &mut GuiState, label: &str) -> Option<Request> {
        let button = state
            .groups()
            .into_iter()
            .flat_map(|group| group.buttons)
            .find(|button| button.name == label)
            .unwrap_or_else(|| panic!("no button {label}"));
        state.click(button)
    }

    #[test]
    fn selection_follows_the_probe() {
        let mut state = GuiState::default();
        state.show_probes(rows(&[status("A"), status("B")], false), String::new());
        assert_eq!(
            state.select(Some("B".to_owned())),
            Some(Request::Refresh("B".to_owned()))
        );
        // The same selection again reads nothing
        assert_eq!(state.select(Some("B".to_owned())), None);
        state.show_probes(rows(&[status("B"), status("C")], false), String::new());
        assert_eq!(state.selected(), Some("B"));
        assert!(state.status_text().contains("Serial:        B"));
        state.show_probes(rows(&[status("C")], false), String::new());
        assert_eq!(state.selected(), None);
        assert_eq!(state.status_text(), "Select a probe");
    }

    #[test]
    fn supply_fault_stays_until_cleared() {
        let mut state = GuiState::default();
        state.show_probes(rows(&[dap_status("A", Some(false))], false), String::new());
        state.select(Some("A".to_owned()));
        state.show_probes(rows(&[dap_status("A", Some(true))], true), String::new());
        state.show_probes(rows(&[dap_status("A", Some(false))], true), String::new());
        state.show_probes(rows(&[dap_status("A", None)], false), String::new());
        assert!(state.status_text().contains("off, a fault switched it off"));
        assert_eq!(click(&mut state, "Clear fault"), None);
        assert!(!state.status_text().contains("fault"));
        assert!(!labels(&state).contains(&"Clear fault".to_owned()));
    }

    #[test]
    fn clear_fault_right_after_the_fault_poll() {
        let mut state = GuiState::default();
        state.show_probes(rows(&[dap_status("A", Some(false))], false), String::new());
        state.select(Some("A".to_owned()));
        state.show_probes(rows(&[dap_status("A", Some(true))], true), String::new());
        click(&mut state, "Clear fault");
        assert!(!state.status_text().contains("fault"));
        assert!(!labels(&state).contains(&"Clear fault".to_owned()));
        // The next timer poll reads no fault report: the fault stays cleared
        state.show_probes(rows(&[dap_status("A", None)], false), String::new());
        assert!(!state.status_text().contains("fault"));
    }

    #[test]
    fn bootloader_has_no_buttons() {
        let bootloader = Status {
            personality: "bootloader".to_owned(),
            board: None,
            version: None,
            ..status("A")
        };
        let mut state = GuiState::default();
        state.show_probes(
            rows(std::slice::from_ref(&bootloader), false),
            String::new(),
        );
        state.select(Some("A".to_owned()));
        state.show_probes(rows(&[bootloader], false), String::new());
        assert!(state.groups().is_empty());
    }

    #[test]
    fn power_on_into_a_short_keeps_the_fault() {
        let mut state = GuiState::default();
        state.select(Some("A".to_owned()));
        state.show_probes(rows(&[dap_status("A", Some(false))], true), String::new());
        assert_eq!(
            click(&mut state, "Target power: 3.3 V"),
            Some(Request::Run {
                serial: "A".to_owned(),
                arguments: vec!["power".to_owned(), "3.3V".to_owned()]
            })
        );
        assert!(state.busy());
        assert_eq!(state.result(), "Target power: 3.3 V ...");
        // The other requests wait for the end of the action
        assert_eq!(state.refresh(), None);
        assert_eq!(click(&mut state, "Reset probe"), None);
        state.action_done(
            false,
            "Supply: off, a fault switched it off, VTREF 0 mV".to_owned(),
        );
        assert!(!state.busy());
        assert!(state.result().starts_with("Failed: "));
        // The read after the action does not get the fault report: the panel keeps it
        state.show_probes(rows(&[dap_status("A", Some(false))], true), String::new());
        assert!(
            state
                .status_text()
                .contains("Supply:        off, a fault switched it off")
        );
        assert!(labels(&state).contains(&"Clear fault".to_owned()));
        // A switch-on that works clears it
        click(&mut state, "Target power: 3.3 V");
        state.action_done(true, "Supply: 3.3V, VTREF 3300 mV".to_owned());
        assert!(!labels(&state).contains(&"Clear fault".to_owned()));
    }

    #[test]
    fn switch_to_5v_needs_a_confirmation() {
        let mut state = firmware_window();
        assert_eq!(click(&mut state, "Target power: 5 V"), None);
        assert!(state.asks_5v() && !state.busy());
        // Cancel
        assert_eq!(state.answer_5v(false), None);
        assert!(!state.asks_5v() && !state.busy());
        assert_eq!(state.result(), "");
        assert_eq!(state.answer_5v(true), None);
        // Confirm
        click(&mut state, "Target power: 5 V");
        assert_eq!(
            state.answer_5v(true),
            Some(Request::Run {
                serial: "A".to_owned(),
                arguments: vec!["power".to_owned(), "5V".to_owned()]
            })
        );
        assert!(!state.asks_5v());
        // The other buttons wait for the end of the action
        assert_eq!(click(&mut state, "Target power: 5 V"), None);
        assert!(!state.asks_5v());
    }

    #[test]
    fn store_adds_the_option_only_to_its_group() {
        let bridge = Status {
            bridge: Some("auto".to_owned()),
            ..dap_status("A", None)
        };
        let mut state = GuiState::default();
        state.select(Some("A".to_owned()));
        state.show_probes(rows(std::slice::from_ref(&bridge), true), String::new());
        let run = |state: &mut GuiState, label: &str| {
            let request = click(state, label);
            state.action_done(true, String::new());
            match request {
                Some(Request::Run { arguments, .. }) => arguments.join(" "),
                request => panic!("{request:?}"),
            }
        };
        assert_eq!(run(&mut state, "RISC-V bridge: On"), "bridge on");
        state.set_store("RISC-V bridge", true);
        assert_eq!(run(&mut state, "RISC-V bridge: On"), "bridge on --store");
        assert_eq!(run(&mut state, "Target power: Off"), "power off");
        // A poll keeps the checkbox, and the user can clear it
        state.show_probes(rows(std::slice::from_ref(&bridge), true), String::new());
        assert!(state.stores("RISC-V bridge"));
        state.set_store("RISC-V bridge", false);
        assert_eq!(run(&mut state, "RISC-V bridge: Auto"), "bridge auto");
        // Another probe, or the same one after an unplug, starts without the store
        state.set_store("RISC-V bridge", true);
        state.select(Some("B".to_owned()));
        assert!(!state.stores("RISC-V bridge"));
        state.set_store("RISC-V bridge", true);
        state.show_probes(Vec::new(), String::new());
        assert!(!state.stores("RISC-V bridge"));
    }

    #[test]
    fn confirmation_ends_when_the_probe_goes_away() {
        let mut state = firmware_window();
        click(&mut state, "Target power: 5 V");
        state.show_probes(rows(&[status("B")], false), String::new());
        assert!(!state.asks_5v());
        assert_eq!(state.answer_5v(true), None);
        let mut state = firmware_window();
        click(&mut state, "Target power: 5 V");
        state.select(Some("B".to_owned()));
        assert!(!state.asks_5v());
    }

    #[test]
    fn a_fault_at_5v_stays_until_a_switch_on_works() {
        let mut state = firmware_window();
        click(&mut state, "Target power: 5 V");
        state.answer_5v(true);
        state.action_done(
            false,
            "the target supply is off, a fault switched it off (target voltage 0 mV)".to_owned(),
        );
        assert!(labels(&state).contains(&"Clear fault".to_owned()));
        // "off" does not clear it
        click(&mut state, "Target power: Off");
        state.action_done(true, "The target power is off".to_owned());
        assert!(labels(&state).contains(&"Clear fault".to_owned()));
        click(&mut state, "Target power: 5 V");
        state.answer_5v(true);
        state.action_done(true, "The target power is 5V".to_owned());
        assert!(!labels(&state).contains(&"Clear fault".to_owned()));
    }

    #[test]
    fn failed_claim_keeps_the_old_values() {
        let mut state = GuiState::default();
        let read = Status {
            supply: Some("3.3V".to_owned()),
            supply_fault: Some(false),
            vtref_mv: Some(3300),
            uart: Some("single wire".to_owned()),
            ..dap_status("A", None)
        };
        state.select(Some("A".to_owned()));
        state.show_probes(rows(std::slice::from_ref(&read), true), String::new());
        assert!(
            state
                .status_text()
                .contains("CMSIS-DAP fields: read 0 s ago")
        );
        // A timer poll keeps the fields
        let identity = Status {
            supply: None,
            supply_fault: None,
            vtref_mv: None,
            uart: None,
            ..read.clone()
        };
        state.show_probes(rows(std::slice::from_ref(&identity), false), String::new());
        assert!(state.status_text().contains("Supply:        3.3V"));
        // A failed claim marks them as old
        let failed = Status {
            error: Some("Resource busy".to_owned()),
            ..identity
        };
        state.show_probes(rows(&[failed], true), String::new());
        let text = state.status_text();
        assert!(text.contains("Supply:        3.3V"), "{text}");
        assert!(
            text.contains("CMSIS-DAP fields: from 0 s ago. The last read failed"),
            "{text}"
        );
        assert!(text.contains("Resource busy"), "{text}");
        assert!(labels(&state).contains(&"Target power: 3.3 V".to_owned()));
    }

    #[test]
    fn failed_first_read() {
        let mut state = GuiState::default();
        let failed = Status {
            error: Some("Resource busy".to_owned()),
            ..dap_status("A", None)
        };
        state.select(Some("A".to_owned()));
        state.show_probes(rows(&[failed], true), String::new());
        assert!(
            state
                .status_text()
                .contains("CMSIS-DAP fields: not read. The last read failed")
        );
    }

    #[test]
    fn unread_dap_fields() {
        let mut state = GuiState::default();
        state.show_probes(rows(&[dap_status("A", None)], false), String::new());
        assert_eq!(
            state.select(Some("A".to_owned())),
            Some(Request::Refresh("A".to_owned()))
        );
        assert_eq!(state.status_text(), "Reading the probe ...");
        state.show_probes(rows(&[dap_status("A", None)], false), String::new());
        assert!(state.status_text().ends_with("CMSIS-DAP fields: not read"));
        assert_eq!(state.refresh(), Some(Request::Refresh("A".to_owned())));
    }

    /// The window with probe A (board openmuppv1, firmware) selected.
    fn firmware_window() -> GuiState {
        let mut state = GuiState::default();
        let firmware = Status {
            board: Some("openmuppv1".to_owned()),
            ..dap_status("A", None)
        };
        state.select(Some("A".to_owned()));
        state.show_probes(rows(&[firmware], true), String::new());
        state
    }

    fn bootloader(serial: &str) -> Status {
        Status {
            personality: "bootloader".to_owned(),
            board: None,
            version: None,
            ..status(serial)
        }
    }

    #[test]
    fn update_blocks_the_other_actions_and_the_close() {
        let mut state = firmware_window();
        assert!(state.can_use_release() && state.can_update_from_file());
        assert!(state.close_requested());
        assert_eq!(
            state.start_update(Some("a.bin")),
            Some(Request::Run {
                serial: "A".to_owned(),
                arguments: vec!["update".to_owned(), "--file".to_owned(), "a.bin".to_owned()]
            })
        );
        assert_eq!(state.progress(), Some((0, 0)));
        // The other actions wait for the end of the update
        assert!(state.busy() && state.updating());
        assert!(!state.can_use_release() && !state.can_update_from_file());
        assert_eq!(state.refresh(), None);
        assert_eq!(state.select(None), None);
        assert_eq!(state.check_latest(), None);
        assert_eq!(state.start_update(None), None);
        assert_eq!(click(&mut state, "Reset probe"), None);
        state.show_progress(Step::Check, 0, 0);
        assert_eq!(state.result(), "Checking the image ...");
        state.show_progress(Step::Write, 0, 1000);
        assert_eq!(state.result(), "Writing 1000 bytes ...");
        state.show_progress(Step::Write, 500, 1000);
        assert_eq!(state.progress(), Some((500, 1000)));
        // The window does not close during the update
        assert!(!state.close_requested());
        assert_eq!(state.close_note(), Some(CLOSE_NOTE));
        state.dismiss_close_note();
        assert_eq!(state.close_note(), None);
        state.action_done(true, "The probe runs firmware v0.16.0".to_owned());
        assert_eq!(state.progress(), None);
        assert_eq!(state.result(), "The probe runs firmware v0.16.0");
        assert!(state.can_update_from_file());
        assert!(state.close_requested());
    }

    #[test]
    fn failed_update_shows_the_recovery_command() {
        let mut state = firmware_window();
        state.start_update(Some("a.bin"));
        state.action_done(
            false,
            "The update failed: the DFU write failed\nThe probe stays in the bootloader. Run the same command again"
                .to_owned(),
        );
        assert!(state.result().starts_with("Failed: The update failed"));
        assert!(state.result().ends_with(
            "\nTo complete the update in a terminal: mupp --serial A update --file a.bin --board openmuppv1"
        ));
        // The probe in the bootloader cannot tell its personalities: only the update from a file stays
        state.show_probes(rows(&[bootloader("A")], false), String::new());
        assert!(state.can_update_from_file());
        assert!(!state.can_use_release());
        assert_eq!(state.check_latest(), None);
        // The board from the identity before the update
        assert_eq!(
            state.start_update(Some("a.bin")),
            Some(Request::Run {
                serial: "A".to_owned(),
                arguments: ["update", "--file", "a.bin", "--board", "openmuppv1"]
                    .map(str::to_owned)
                    .to_vec()
            })
        );
    }

    #[test]
    fn failed_stm32f1_update_gives_the_board() {
        let mut state = GuiState::default();
        let mini = Status {
            board: Some("mini".to_owned()),
            ..status("A")
        };
        state.select(Some("A".to_owned()));
        state.show_probes(rows(&[mini], false), String::new());
        state.start_update(Some("/my dir/a.hex"));
        state.action_done(
            false,
            "The update failed: the write failed\nThe probe stays in the bootloader. Run the same command again with --board mini"
                .to_owned(),
        );
        let path = mupp::quote_word("/my dir/a.hex");
        assert!(
            state.result().ends_with(&format!(
                "To complete the update in a terminal: mupp --serial A update --file {path} --board mini"
            )),
            "{}",
            state.result()
        );
    }

    #[test]
    fn failed_update_of_the_latest_release_keeps_the_command_of_mupp() {
        let mut state = firmware_window();
        assert_eq!(
            state.start_update(None),
            Some(Request::Run {
                serial: "A".to_owned(),
                arguments: vec!["update".to_owned(), "latest".to_owned()]
            })
        );
        let text = "The update failed: x\nThe probe stays in the bootloader. Run: mupp update --file a.bin --board openmuppv1 --serial A";
        state.action_done(false, text.to_owned());
        assert_eq!(state.result(), format!("Failed: {text}"));
    }

    #[test]
    fn check_latest_fills_the_firmware_panel() {
        let mut state = firmware_window();
        assert_eq!(
            state.check_latest(),
            Some(Request::Run {
                serial: "A".to_owned(),
                arguments: vec!["update".to_owned(), "--check".to_owned()]
            })
        );
        assert_eq!(state.result(), "Checking the latest release ...");
        // A check is no write: no progress bar
        assert_eq!(state.progress(), None);
        assert!(!state.close_requested());
        state.action_done(true, "Installed: v0.14.0\nLatest: v0.16.0".to_owned());
        assert_eq!(state.firmware(), "Installed: v0.14.0\nLatest: v0.16.0");
        state.select(Some("B".to_owned()));
        assert_eq!(state.firmware(), "");
    }

    #[test]
    fn no_firmware_buttons_without_a_probe() {
        let mut state = GuiState::default();
        assert!(!state.can_update_from_file() && !state.can_use_release());
        assert_eq!(state.start_update(Some("a.bin")), None);
        assert_eq!(state.check_latest(), None);
    }

    const MISSING: &str = "Probes found: 0\nNo udev rules 70-openmupp-avr.rules: run 'mupp setup'\n/etc/udev/rules.d/70-openmupp-swim.rules is not the version of this package: run 'mupp setup'\nNote: x";
    /// MISSING in the window: one line for all rule files.
    const MISSING_TEXT: &str = "Last check: 0 s ago\nProbes found: 0\nThe udev rules are not installed or are old.\nNote: x";

    #[test]
    fn check_needs_no_probe() {
        let mut state = GuiState::default();
        assert_eq!(state.check_text(), None);
        assert!(!state.can_install_rules());
        assert_eq!(state.check_probes(), Some(Request::Setup { check: true }));
        assert_eq!(state.result(), "Check for probes ...");
        assert!(state.busy() && state.setting_up() && !state.updating());
        // A check with problems gives exit code 1: the list shows it, no failure
        assert_eq!(state.action_done(false, MISSING.to_owned()), None);
        assert_eq!(state.check_text().as_deref(), Some(MISSING_TEXT));
        assert!(state.can_install_rules());
        assert_eq!(state.result(), "");
        assert!(!state.busy());
    }

    #[test]
    fn install_then_check() {
        let mut state = GuiState::default();
        state.install_rules();
        assert_eq!(state.result(), "Install udev rules ...");
        // The check after the installation shows the new state
        assert_eq!(
            state.action_done(
                true,
                "The udev rules are installed in /etc/udev/rules.d. Plug in the probe again"
                    .to_owned()
            ),
            Some(Request::Setup { check: true })
        );
        assert!(state.setting_up());
        assert_eq!(state.result(), "Check for probes ...");
        state.action_done(true, "Probes found: 0\nNo problems found".to_owned());
        assert_eq!(
            state.check_text().as_deref(),
            Some("Last check: 0 s ago\nProbes found: 0\nNo problems found")
        );
        assert!(!state.can_install_rules());
        assert_eq!(
            state.result(),
            "The udev rules are installed in /etc/udev/rules.d. Plug in the probe again"
        );
        assert!(!state.busy());
    }

    #[test]
    fn failed_install_keeps_its_message() {
        for (text, reason) in [
            (
                "The installation failed (exit code 126): the password dialog was cancelled",
                "The installation was cancelled",
            ),
            ("pkexec is not available", "pkexec is not available"),
        ] {
            let mut state = GuiState::default();
            state.install_rules();
            assert!(state.action_done(false, text.to_owned()).is_some());
            state.action_done(false, MISSING.to_owned());
            assert_eq!(state.check_text().as_deref(), Some(MISSING_TEXT));
            assert!(state.can_install_rules());
            assert_eq!(
                state.result(),
                format!("{reason}. To install in a terminal, run: mupp setup")
            );
        }
    }

    #[test]
    fn setup_blocks_the_other_actions_and_the_close() {
        let mut state = firmware_window();
        state.install_rules();
        assert!(!state.can_use_release() && !state.can_update_from_file());
        assert_eq!(state.refresh(), None);
        assert_eq!(state.select(None), None);
        assert_eq!(state.check_latest(), None);
        assert_eq!(click(&mut state, "Reset probe"), None);
        assert_eq!(state.check_probes(), None);
        // The worker waits for the password dialog
        assert!(!state.close_requested());
        assert_eq!(state.close_note(), Some(SETUP_CLOSE_NOTE));
        state.dismiss_close_note();
        state.action_done(false, "The installation failed (exit code 126)".to_owned());
        assert!(!state.close_requested());
        state.action_done(false, MISSING.to_owned());
        assert!(state.close_requested());
        assert_eq!(state.selected(), Some("A"));
    }

    #[test]
    fn update_blocks_the_setup() {
        let mut state = firmware_window();
        state.start_update(Some("a.bin"));
        assert_eq!(state.check_probes(), None);
        assert!(state.updating() && !state.setting_up());
    }

    #[test]
    fn ages() {
        assert_eq!(age(Duration::from_secs(59)), "59 s ago");
        assert_eq!(age(Duration::from_secs(150)), "2 min ago");
    }
}
