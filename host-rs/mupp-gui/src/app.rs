// SPDX-License-Identifier: GPL-3.0-or-later
//! The window of mupp-gui: it shows the [`GuiState`] and sends the requests to the [`Worker`].

use crate::poll::{COLUMNS, row_texts};
use crate::state::{GuiState, Request};
use crate::worker::{Reply, Worker};
use eframe::egui;
use openmupp::usb::Usb;

pub struct App {
    state: GuiState,
    worker: Worker,
}

impl App {
    /// The window on usb. The worker thread starts now.
    pub fn new<U: Usb + Send + 'static>(ctx: &egui::Context, usb: U) -> App {
        let ctx = ctx.clone();
        App {
            state: GuiState::default(),
            worker: Worker::start(usb, move || ctx.request_repaint()),
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> &GuiState {
        &self.state
    }

    /// The probe list. Returns the request of a new selection.
    fn probe_list(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        let mut request = None;
        egui::Grid::new("probes")
            .num_columns(COLUMNS.len())
            .striped(true)
            .show(ui, |ui| {
                for title in COLUMNS {
                    ui.strong(title);
                }
                ui.end_row();
                let mut clicked = None;
                for row in self.state.rows() {
                    let serial = row.status.serial.clone();
                    let selected = serial.is_some() && serial.as_deref() == self.state.selected();
                    for text in row_texts(&row.status) {
                        // A probe without a serial number cannot be selected: the actions need it
                        if ui.selectable_label(selected, text).clicked() && serial.is_some() {
                            clicked = Some(serial.clone());
                        }
                    }
                    ui.end_row();
                }
                if let Some(serial) = clicked {
                    request = self.state.select(serial);
                }
            });
        request
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        for reply in self.worker.replies() {
            match reply {
                Reply::Probes(rows, message) => self.state.show_probes(rows, message),
                Reply::Done(ok, text) => self.state.action_done(ok, text),
            }
        }
        let mut requests = Vec::new();
        egui::Panel::bottom("status_bar").show(ui, |ui| {
            ui.label(self.state.message());
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let enabled = !self.state.busy();
            // The worker does the action, so it also does no poll until the action ends
            ui.add_enabled_ui(enabled, |ui| requests.extend(self.probe_list(ui)));
            ui.separator();
            ui.monospace(self.state.status_text());
            ui.add_enabled_ui(enabled, |ui| {
                if ui.button("Refresh").clicked() {
                    requests.extend(self.state.refresh());
                }
                ui.horizontal_wrapped(|ui| {
                    for (label, arguments) in self.state.buttons() {
                        if ui.button(&label).clicked() {
                            requests.extend(self.state.start_action(&label, arguments));
                        }
                    }
                });
            });
            ui.label(self.state.result());
        });
        for request in requests {
            self.worker.send(request);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_data::{cmsis_dap, cmsis_dap_with, dap_replies};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use openmupp::usb::UsbError;
    use openmupp::usb::fake::{Call, FakeDevice, FakeUsb};
    use std::time::{Duration, Instant};

    fn window(devices: &[FakeDevice]) -> Harness<'static, App> {
        let usb = FakeUsb::new(devices);
        Harness::builder()
            .with_size(egui::vec2(720.0, 560.0))
            .build_eframe(move |cc| App::new(&cc.egui_ctx, usb))
    }

    /// Runs frames until the check passes. Panics after 5 s.
    fn wait_for(harness: &mut Harness<App>, mut check: impl FnMut(&Harness<App>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            harness.step();
            if check(harness) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "timeout; status panel:\n{}\nresult: {}",
            harness.state().state().status_text(),
            harness.state().state().result()
        );
    }

    fn status_has(harness: &Harness<App>, text: &str) -> bool {
        harness.state().state().status_text().contains(text)
    }

    fn claims(device: &FakeDevice) -> usize {
        device
            .calls()
            .iter()
            .filter(|call| matches!(call, Call::Claim(_)))
            .count()
    }

    fn identities(device: &FakeDevice) -> usize {
        device
            .calls()
            .iter()
            .filter(|call| matches!(call, Call::ControlIn { .. }))
            .count()
    }

    /// The window with the probe selected and its CMSIS-DAP fields read.
    fn select(harness: &mut Harness<App>) {
        wait_for(harness, |harness| harness.query_by_label("A").is_some());
        harness.get_by_label("A").click();
        wait_for(harness, |harness| {
            status_has(harness, "Supply:        3.3V")
        });
    }

    #[test]
    fn status_panel_and_action() {
        let mut replies = dap_replies();
        replies.insert(vec![0x86, 0x00], vec![0x86, 0, 0]);
        let device = cmsis_dap_with("A", replies);
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        harness.get_by_label("UART normal").click();
        wait_for(&mut harness, |harness| {
            harness.state().state().result() == "UART mode: normal (two wires)"
        });
        assert!(device.writes().contains(&vec![0x86, 0x00]));
        assert!(!harness.state().state().busy());
    }

    #[test]
    fn timer_polls_do_not_claim() {
        // A claim each second can make the start of a debugger fail
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let (claimed, read) = (claims(&device), identities(&device));
        wait_for(&mut harness, |_| identities(&device) >= read + 2);
        assert_eq!(claims(&device), claimed);
        assert!(status_has(&harness, "Supply:        3.3V"));
        assert!(status_has(&harness, "CMSIS-DAP fields: read "));
    }

    #[test]
    fn refresh_reads_again() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let claimed = claims(&device);
        harness.get_by_label("Refresh").click();
        wait_for(&mut harness, |_| claims(&device) == claimed + 1);
    }

    #[test]
    fn failed_claim_keeps_the_old_values() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let _ = device.clone().claim_error(UsbError::Busy);
        harness.get_by_label("Refresh").click();
        wait_for(&mut harness, |harness| {
            status_has(harness, "The last read failed")
        });
        assert!(status_has(&harness, "Resource busy"));
        assert!(status_has(&harness, "Supply:        3.3V"));
        assert!(harness.query_by_label("Power on").is_some());
        // No retry until the next request
        let (claimed, read) = (claims(&device), identities(&device));
        wait_for(&mut harness, |_| identities(&device) >= read + 2);
        assert_eq!(claims(&device), claimed);
    }

    #[test]
    fn power_on_into_a_short_keeps_the_fault() {
        // The supply switch trips during the switch-on: the reply of "on" takes the fault report, the poll does not
        // see it
        let mut replies = dap_replies();
        replies.insert(vec![0x82, 0x02], vec![0x82, 0, 0, 0, 0]);
        replies.insert(vec![0x82, 0x01], vec![0x82, 0, 0, 0, 0x80]);
        let device = cmsis_dap_with("A", replies);
        let mut harness = window(std::slice::from_ref(&device));
        wait_for(&mut harness, |harness| {
            harness.query_by_label("A").is_some()
        });
        harness.get_by_label("A").click();
        wait_for(&mut harness, |harness| {
            harness.query_by_label("Power on").is_some()
        });
        harness.get_by_label("Power on").click();
        wait_for(&mut harness, |harness| {
            harness.state().state().result().starts_with("Failed: ")
        });
        assert!(
            harness
                .state()
                .state()
                .result()
                .contains("a fault switched it off")
        );
        // The polls after the action read no fault, the panel keeps it
        let read = identities(&device);
        wait_for(&mut harness, |_| identities(&device) >= read + 2);
        assert!(status_has(
            &harness,
            "Supply:        off, a fault switched it off"
        ));
        assert!(harness.query_by_label("Clear fault").is_some());
        harness.get_by_label("Clear fault").click();
        harness.run();
        assert!(!status_has(&harness, "fault"));
        assert!(harness.query_by_label("Clear fault").is_none());
    }
}
