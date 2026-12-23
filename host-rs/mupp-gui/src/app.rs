// SPDX-License-Identifier: GPL-3.0-or-later
//! The window of mupp-gui: it shows the [`GuiState`] and sends the requests to the [`Worker`].

use crate::actions::WARNING_5V;
use crate::poll::{COLUMNS, row_texts};
use crate::services::Services;
use crate::state::{CHECK_LABEL, GuiState, INSTALL_LABEL, READ_LABEL, Request};
use crate::worker::{Reply, Worker};
use eframe::egui;
use openmupp::usb::Usb;

/// The time in seconds from the opening of the 5 V warning until it takes a click. The dialog can open under the pointer:
/// the second click of a double click must not confirm it, and must not close it unread.
const CONFIRM_DELAY: f64 = 1.0;

/// The checkbox of a group whose setting the probe can store.
const STORE_LABEL: &str = "Store as default";
/// The tooltip of the checkbox. It tells what a click on a mode does.
const STORE_TEXT: &str = "Not selected: a click on a mode sets it only until the next USB reset or power-up. Then the stored mode is active again.\n\
    Selected: a click on a mode also stores it. It is then also the mode after a USB reset and at power-up.";

pub struct App {
    state: GuiState,
    worker: Worker,
    /// The path in the image field of the firmware panel.
    image_path: String,
    /// The egui time of the opening of the 5 V warning. None: it is not open.
    warned_at: Option<f64>,
}

impl App {
    /// The window on usb, with the services for an update. The worker thread starts now.
    pub fn new<U: Usb + Send + 'static, S: Services>(
        ctx: &egui::Context,
        usb: U,
        services: S,
    ) -> App {
        let ctx = ctx.clone();
        App {
            state: GuiState::default(),
            worker: Worker::start(usb, services, move || ctx.request_repaint()),
            image_path: String::new(),
            warned_at: None,
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> &GuiState {
        &self.state
    }

    /// The probe list. Returns the request of a new selection.
    fn probe_list(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        // The rows that can be selected. Their full width is known only after the grid.
        let mut targets = Vec::new();
        let grid = egui::Grid::new("probes")
            .num_columns(COLUMNS.len())
            .striped(true)
            .show(ui, |ui| {
                for title in COLUMNS {
                    ui.strong(title);
                }
                ui.end_row();
                for (index, row) in self.state.rows().iter().enumerate() {
                    let texts = row_texts(&row.status);
                    // A probe without a serial number cannot be selected: the actions need it
                    let Some(serial) = row.status.serial.clone() else {
                        for text in texts {
                            ui.add(egui::Label::new(text).selectable(false));
                        }
                        ui.end_row();
                        continue;
                    };
                    let id = egui::Id::unique(("probe_row", index));
                    let selected = self.state.selected() == Some(serial.as_str());
                    // A new row has no response yet
                    let color = ui.ctx().read_response(id).map_or(
                        ui.visuals().widgets.inactive.text_color(),
                        |response| {
                            let visuals = ui.style().interact_selectable(&response, selected);
                            visuals.text_color()
                        },
                    );
                    // The highlight goes behind the texts
                    let background = ui.painter().add(egui::Shape::Noop);
                    let top = ui.cursor().top();
                    for text in &texts {
                        let text = egui::RichText::new(text).color(color);
                        ui.add(egui::Label::new(text).selectable(false));
                    }
                    ui.end_row();
                    let height = top..=ui.cursor().top();
                    targets.push((id, serial, selected, texts.join(", "), height, background));
                }
            });
        // As wide as the stripes of the grid
        let width = grid.response.rect.expand(2.0).x_range();
        let mut clicked = None;
        for (id, serial, selected, name, height, background) in targets {
            let rect = egui::Rect::from_x_y_ranges(width, height);
            let response = ui.interact(rect, id, egui::Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::accesskit::Role::Button,
                    ui.is_enabled(),
                    selected,
                    &name,
                )
            });
            if selected || response.hovered() || response.has_focus() {
                let visuals = ui.style().interact_selectable(&response, selected);
                ui.painter().set(
                    background,
                    egui::epaint::RectShape::new(
                        rect,
                        visuals.corner_radius,
                        visuals.weak_bg_fill,
                        visuals.bg_stroke,
                        egui::StrokeKind::Inside,
                    ),
                );
            }
            if response.clicked() {
                clicked = Some(serial);
            }
        }
        clicked.and_then(|serial| self.state.select(Some(serial)))
    }

    /// The groups of the action buttons. Returns the request of a button.
    fn action_groups(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        let mut request = None;
        for group in self.state.groups() {
            ui.group(|ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.strong(group.title);
                    if let Some(value) = &group.value {
                        ui.label(format!("Now: {value}"));
                    }
                });
                ui.label(group.text);
                // Only the buttons wait for the end of an action: the texts stay readable
                ui.add_enabled_ui(!self.state.busy(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for button in group.buttons {
                            let mut widget = egui::Button::new(&button.label);
                            // selected(false) would make each button a toggle for a screen reader
                            if button.active {
                                widget = widget.selected(true);
                            }
                            let response = ui.add(widget);
                            // A screen reader reads the button without the title of the group
                            ui.ctx().accesskit_node_builder(response.id, |node| {
                                node.set_label(button.name.as_str());
                            });
                            if response.clicked() {
                                request = self.state.click(button);
                            }
                        }
                    });
                    if group.can_store {
                        let mut store = self.state.stores(group.title);
                        let response = ui
                            .checkbox(&mut store, STORE_LABEL)
                            .on_hover_text(STORE_TEXT);
                        // A screen reader reads no title and no tooltip
                        ui.ctx().accesskit_node_builder(response.id, |node| {
                            node.set_label(format!("{}: {STORE_LABEL}", group.title));
                            node.set_description(STORE_TEXT);
                        });
                        if response.changed() {
                            self.state.set_store(group.title, store);
                        }
                    }
                });
            });
        }
        request
    }

    /// The 5 V warning. Returns the request after a confirmation.
    fn confirm_5v(&mut self, ctx: &egui::Context) -> Option<Request> {
        if !self.state.asks_5v() {
            self.warned_at = None;
            return None;
        }
        let now = ctx.input(|input| input.time);
        let wait = *self.warned_at.get_or_insert(now) + CONFIRM_DELAY - now;
        let ready = wait <= 0.0;
        if !ready {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        let modal = egui::Modal::new(egui::Id::unique("confirm_5v")).show(ctx, |ui| {
            ui.label(WARNING_5V);
            ui.add_enabled_ui(ready, |ui| {
                ui.horizontal(|ui| {
                    let cancelled = ui.button("Cancel").clicked();
                    let confirmed = ui.button("Switch to 5 V").clicked();
                    (cancelled, confirmed)
                })
                .inner
            })
            .inner
        });
        let (cancelled, confirmed) = modal.inner;
        // Esc always closes the warning
        let closed = modal.should_close() && (ready || !modal.backdrop_response.clicked());
        if confirmed || cancelled || closed {
            return self.state.answer_5v(confirmed);
        }
        None
    }

    /// The firmware panel. The installed version is in the status panel. Returns the request of a button.
    fn firmware_panel(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        let mut request = None;
        ui.strong("Firmware");
        if !self.state.firmware().is_empty() {
            ui.label(self.state.firmware());
        }
        let release = self.state.can_use_release();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(release, egui::Button::new("Check latest"))
                .clicked()
            {
                request = self.state.check_latest();
            }
            if ui
                .add_enabled(release, egui::Button::new("Update"))
                .on_hover_text("Update to the latest release")
                .clicked()
            {
                request = self.state.start_update(None);
            }
        });
        ui.horizontal(|ui| {
            // A text field, not a file dialog: egui has none, and a dialog crate brings many dependencies
            let label = ui.label("Image file:");
            ui.add_enabled(
                !self.state.busy(),
                egui::TextEdit::singleline(&mut self.image_path).hint_text(".bin or .hex image"),
            )
            .labelled_by(label.id);
            let path = self.image_path.trim();
            if ui
                .add_enabled(
                    self.state.can_update_from_file() && !path.is_empty(),
                    egui::Button::new("Update from file"),
                )
                .clicked()
            {
                request = self.state.start_update(Some(path));
            }
        });
        if let Some((done, total)) = self.state.progress() {
            let bar = if total > 0 {
                egui::ProgressBar::new(done as f32 / total as f32).show_percentage()
            } else {
                egui::ProgressBar::new(0.0).animate(true)
            };
            ui.add(bar);
        }
        request
    }

    /// The check for probes, at the probe list: its buttons and its result. Returns the request of a button.
    fn check_panel(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        let mut request = None;
        ui.add_enabled_ui(!self.state.busy(), |ui| {
            ui.horizontal(|ui| {
                if ui.button(CHECK_LABEL).clicked() {
                    request = self.state.check_probes();
                }
                if self.state.can_install_rules() && ui.button(INSTALL_LABEL).clicked() {
                    request = self.state.install_rules();
                }
            });
        });
        if let Some(text) = self.state.check_text() {
            ui.label(text);
        }
        request
    }

    /// Keeps the window open during an update or the setup and shows the note of the state.
    fn check_close(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input.viewport().close_requested()) && !self.state.close_requested() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let Some(note) = self.state.close_note() else {
            return;
        };
        let modal = egui::Modal::new(egui::Id::unique("close_note")).show(ctx, |ui| {
            ui.label(note);
            ui.button("OK").clicked()
        });
        if modal.inner || modal.should_close() {
            self.state.dismiss_close_note();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let mut requests = Vec::new();
        for reply in self.worker.replies() {
            match reply {
                Reply::Probes(rows, message) => self.state.show_probes(rows, message),
                Reply::Done(ok, text) => requests.extend(self.state.action_done(ok, text)),
                Reply::Progress(step, done, total) => self.state.show_progress(step, done, total),
            }
        }
        self.check_close(ui.ctx());
        requests.extend(self.confirm_5v(ui.ctx()));
        egui::Panel::bottom("status_bar").show(ui, |ui| {
            // Here, not after the panels: the result of a click stays in view in a small window
            if !self.state.result().is_empty() {
                ui.label(self.state.result());
                ui.separator();
            }
            ui.label(self.state.message());
        });
        egui::CentralPanel::default().show(ui, |ui| {
            // The panels are higher than a small window
            egui::ScrollArea::vertical().show(ui, |ui| {
                let enabled = !self.state.busy();
                // The worker does the action, so it also does no poll until the action ends
                ui.add_enabled_ui(enabled, |ui| requests.extend(self.probe_list(ui)));
                requests.extend(self.check_panel(ui));
                ui.separator();
                ui.monospace(self.state.status_text());
                if self.state.has_dap_fields() {
                    let button = ui
                        .add_enabled(enabled, egui::Button::new(READ_LABEL))
                        .on_hover_text(
                            "Claims the USB interface: the start of a debugger can fail during the read",
                        );
                    if button.clicked() {
                        requests.extend(self.state.refresh());
                    }
                }
                requests.extend(self.action_groups(ui));
                ui.separator();
                requests.extend(self.firmware_panel(ui));
            });
        });
        for request in requests {
            self.worker.send(request);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeServices;
    use crate::state::{CLOSE_NOTE, RULES_TEXT};
    use crate::test_data::{
        DAP_IDENTITY_REPLY, TempDir, cmsis_dap, cmsis_dap_with, dap_replies, image_file, v1_image,
    };
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use openmupp::update::fake::{SERIAL, State, V1_VERSION, World, WorldPorts};
    use openmupp::usb::UsbError;
    use openmupp::usb::fake::{Call, FakeDevice, FakeUsb};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// High enough for all panels: a click needs the button in view.
    const WINDOW_SIZE: egui::Vec2 = egui::vec2(720.0, 1400.0);

    fn window(devices: &[FakeDevice]) -> Harness<'static, App> {
        let usb = FakeUsb::new(devices);
        Harness::builder()
            .with_size(WINDOW_SIZE)
            // The frame time of a real window: the default of 0.25 s is long against CONFIRM_DELAY
            .with_step_dt(1.0 / 60.0)
            .build_eframe(move |cc| App::new(&cc.egui_ctx, usb, FakeServices::new()))
    }

    /// The window on the probe of the world, with the services. Returns the hold of the services and the state of the
    /// world.
    fn update_window(
        world: World,
        services: FakeServices<WorldPorts>,
    ) -> (
        Harness<'static, App>,
        Arc<AtomicBool>,
        Arc<std::sync::Mutex<State>>,
    ) {
        let (hold, state) = (services.hold.clone(), world.state.clone());
        let harness = Harness::builder()
            .with_size(WINDOW_SIZE)
            .build_eframe(move |cc| App::new(&cc.egui_ctx, world, services));
        (harness, hold, state)
    }

    /// Selects the probe of the world and types the path of the image.
    fn select_for_update(harness: &mut Harness<App>, path: &str) {
        wait_for(harness, |harness| harness.query_by_label(SERIAL).is_some());
        harness.get_by_label(SERIAL).click();
        wait_for(harness, |harness| status_has(harness, "Board:"));
        harness.state_mut().image_path = path.to_owned();
        harness.run();
    }

    fn enabled(harness: &Harness<App>, label: &str) -> bool {
        !harness.get_by_label(label).accesskit_node().is_disabled()
    }

    /// True for the button of the active setting and for a selected checkbox.
    fn marked(harness: &Harness<App>, label: &str) -> bool {
        harness.get_by_label(label).accesskit_node().toggled()
            == Some(egui::accesskit::Toggled::True)
    }

    fn result(harness: &Harness<App>) -> String {
        harness.state().state().result().to_owned()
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

    /// The window with the probes A and B, and the name of their rows for a screen reader.
    fn two_probes() -> (Harness<'static, App>, [String; 2]) {
        let mut harness = window(&[cmsis_dap("A"), cmsis_dap("B")]);
        wait_for(&mut harness, |harness| {
            harness.query_by_label("B").is_some()
        });
        harness.run_steps(2);
        let names = ["A", "B"].map(|serial| format!("{serial}, openmuppv1, cmsis-dap, v0.16.0"));
        (harness, names)
    }

    /// The filled rectangles of the last frame with this color.
    fn filled(harness: &Harness<App>, color: egui::Color32) -> Vec<egui::Rect> {
        harness
            .output()
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == color => Some(rect.rect),
                _ => None,
            })
            .collect()
    }

    fn click_at(harness: &mut Harness<App>, pos: egui::Pos2) {
        harness.event(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            });
        }
        harness.run_steps(2);
    }

    #[test]
    fn click_between_the_columns_selects_the_row() {
        let (mut harness, [a, b]) = two_probes();
        let serial = harness.get_by_label("B").rect();
        let board = harness
            .get_all_by_label("openmuppv1")
            .last()
            .unwrap()
            .rect();
        let gap = egui::pos2((serial.right() + board.left()) / 2.0, serial.center().y);
        click_at(&mut harness, gap);
        assert_eq!(harness.state().state().selected(), Some("B"));
        let toggled = |name: &str| harness.get_by_label(name).accesskit_node().toggled();
        assert_eq!(toggled(&a), Some(egui::accesskit::Toggled::False));
        assert_eq!(toggled(&b), Some(egui::accesskit::Toggled::True));
        // One highlight on the full row, and the rows touch
        let row = harness.get_by_label(&b).rect();
        let color = harness.ctx.global_style().visuals.selection.bg_fill;
        // The buttons of the active settings, below the table, have the same color
        let table_end = harness.get_by_label(CHECK_LABEL).rect().top();
        let mut highlights = filled(&harness, color);
        highlights.retain(|rect| rect.top() < table_end);
        assert_eq!(highlights, [row]);
        assert_eq!(harness.get_by_label(&a).rect().bottom(), row.top());
        for text in harness.get_all_by_label("v0.16.0") {
            assert!(row.x_range().contains(text.rect().right()));
        }
    }

    #[test]
    fn hover_highlights_the_full_row() {
        let (mut harness, [a, _]) = two_probes();
        let color = harness
            .ctx
            .global_style()
            .visuals
            .widgets
            .hovered
            .weak_bg_fill;
        assert_eq!(filled(&harness, color), []);
        harness.get_by_label("A").hover();
        harness.run_steps(2);
        assert_eq!(filled(&harness, color), [harness.get_by_label(&a).rect()]);
    }

    #[test]
    fn keyboard_and_screen_reader_select_a_row() {
        let (mut harness, [a, b]) = two_probes();
        harness.key_press(egui::Key::Tab);
        harness.run_steps(2);
        assert!(harness.get_by_label(&a).is_focused());
        harness.key_press(egui::Key::Tab);
        harness.run_steps(2);
        assert!(harness.get_by_label(&b).is_focused());
        harness.key_press(egui::Key::Space);
        harness.run_steps(2);
        assert_eq!(harness.state().state().selected(), Some("B"));
        harness.get_by_label(&a).click_accesskit();
        harness.run_steps(2);
        assert_eq!(harness.state().state().selected(), Some("A"));
    }

    #[test]
    fn probe_without_a_serial_cannot_be_selected() {
        let device = FakeDevice::new(0x1209, 0x0001)
            .product("OpenMUPP CMSIS-DAP")
            .serial_error(UsbError::NotSupported)
            .control_reply(DAP_IDENTITY_REPLY);
        let mut harness = window(&[device]);
        wait_for(&mut harness, |harness| {
            harness.query_by_label("openmuppv1").is_some()
        });
        harness.run_steps(2);
        let shapes = |harness: &Harness<App>| {
            let visuals = &harness.ctx.global_style().visuals;
            [
                visuals.widgets.hovered.weak_bg_fill,
                visuals.widgets.active.weak_bg_fill,
                visuals.selection.bg_fill,
            ]
            .map(|color| filled(harness, color))
        };
        let before = shapes(&harness);
        harness.get_by_label("openmuppv1").click();
        harness.run_steps(2);
        assert_eq!(harness.state().state().selected(), None);
        assert_eq!(shapes(&harness), before);
        // No button for a screen reader
        assert!(
            harness
                .query_by_label("-, openmuppv1, cmsis-dap, v0.16.0")
                .is_none()
        );
    }

    #[test]
    fn status_panel_and_action() {
        let mut replies = dap_replies();
        replies.insert(vec![0x86, 0x00], vec![0x86, 0, 0]);
        let device = cmsis_dap_with("A", replies.clone());
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        assert!(marked(&harness, "UART: Single wire") && !marked(&harness, "UART: Normal"));
        replies.insert(vec![0x86, 0x02], vec![0x86, 0, 0]);
        let _ = device.clone().replies(replies);
        harness.get_by_label("UART: Normal").click();
        wait_for(&mut harness, |harness| {
            harness.state().state().result() == "UART mode: normal (two wires)"
        });
        assert!(device.writes().contains(&vec![0x86, 0x00]));
        assert!(!harness.state().state().busy());
        wait_for(&mut harness, |harness| {
            harness.query_by_label("Now: Normal").is_some()
        });
        assert!(marked(&harness, "UART: Normal") && !marked(&harness, "UART: Single wire"));
    }

    /// The texts that the last frame draws, for a text that a screen reader does not get.
    fn drawn(harness: &Harness<App>) -> Vec<String> {
        let shapes = harness.output().shapes.iter();
        shapes
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn buttons_do_not_repeat_the_title() {
        let mut harness = window(&[cmsis_dap("A")]);
        select(&mut harness);
        let texts = drawn(&harness);
        for (text, count) in [
            ("3.3 V", 1),
            ("5 V", 1),
            ("Off", 2),
            ("On", 1),
            ("Auto", 2),
            ("Normal", 1),
            ("Single wire", 1),
            ("4-wire", 1),
            ("cJTAG", 1),
            (STORE_LABEL, 2),
        ] {
            assert_eq!(texts.iter().filter(|t| *t == text).count(), count, "{text}");
        }
        assert!(!texts.iter().any(|text| text.contains(": Off")));
    }

    #[test]
    fn store_checkbox_explains_itself_in_its_tooltip() {
        let mut harness = window(&[cmsis_dap("A")]);
        select(&mut harness);
        let shown = |harness: &Harness<App>| drawn(harness).iter().any(|text| text == STORE_TEXT);
        assert!(!shown(&harness));
        let checkbox = harness.get_by_label("RISC-V bridge: Store as default");
        let description = checkbox.accesskit_node().description();
        assert_eq!(description.as_deref(), Some(STORE_TEXT));
        checkbox.hover();
        wait_for(&mut harness, shown);
    }

    #[test]
    fn groups_show_a_title_a_text_and_the_value() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        for label in [
            "Now: cmsis-dap",
            "Target power",
            "Supplies the target with 3.3 V or 5 V from the probe.",
            "Now: 3.3V",
            "RISC-V bridge",
            "Now: auto, stored auto",
            "UART",
            "Now: Single wire",
        ] {
            assert!(harness.query_by_label(label).is_some(), "{label}");
        }
        // The value and the buttons of a group are together, the next group is below them
        let y = |label: &str| harness.get_by_label(label).rect().center().y;
        assert!(
            y("Target power") < y("Target power: 3.3 V")
                && y("Target power: Off") < y("RISC-V bridge")
        );
        assert!(
            y("RISC-V bridge") < y("RISC-V bridge: Auto") && y("RISC-V bridge: Auto") < y("UART")
        );
        // The value follows an action
        let mut replies = dap_replies();
        for operation in [0x00, 0x02] {
            replies.insert(vec![0x82, operation], vec![0x82, 0, 0, 0, 0]);
        }
        let _ = device.clone().replies(replies);
        assert!(marked(&harness, "Target power: 3.3 V"));
        assert!(!marked(&harness, "Target power: Off"));
        harness.get_by_label("Target power: Off").click();
        wait_for(&mut harness, |harness| {
            harness.query_by_label("Now: off").is_some()
        });
        assert!(harness.query_by_label("Now: 3.3V").is_none());
        assert!(!marked(&harness, "Target power: 3.3 V"));
        assert!(marked(&harness, "Target power: Off"));
    }

    #[test]
    fn bridge_mode_with_and_without_the_store() {
        let mut replies = dap_replies();
        // The state after each click: on now with auto stored, then off and stored
        let after = |mode: u8, stored: u8| vec![0x81, 0, mode, stored, 0];
        replies.insert(vec![0x81, 0x01], vec![0x81, 0]);
        replies.insert(vec![0x81, 0x80], vec![0x81, 0]);
        let device = cmsis_dap_with("A", replies.clone());
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        replies.insert(vec![0x81, 0x04], after(1, 2));
        let _ = device.clone().replies(replies.clone());
        harness.get_by_label("RISC-V bridge: On").click();
        wait_for(&mut harness, |harness| {
            harness.query_by_label("Now: on, stored auto").is_some()
        });
        assert_eq!(result(&harness), "The RISC-V bridge is on");
        assert!(device.writes().contains(&vec![0x81, 0x01]));
        assert!(status_has(&harness, "RISC-V bridge: on, stored auto"));
        // The checkbox alone sends nothing
        let written = device.writes();
        harness
            .get_by_label("RISC-V bridge: Store as default")
            .click();
        wait_for(&mut harness, |harness| {
            marked(harness, "RISC-V bridge: Store as default")
        });
        assert!(!marked(&harness, "JTAG wire: Store as default"));
        assert_eq!(device.writes(), written);
        replies.insert(vec![0x81, 0x04], after(0, 0));
        let _ = device.clone().replies(replies);
        harness.get_by_label("RISC-V bridge: Off").click();
        wait_for(&mut harness, |harness| {
            harness.query_by_label("Now: off, stored off").is_some()
        });
        assert_eq!(result(&harness), "The RISC-V bridge is off, stored");
        assert!(device.writes().contains(&vec![0x81, 0x80]));
        // The checkbox stays selected
        assert!(marked(&harness, "RISC-V bridge: Store as default"));
    }

    #[test]
    fn jtag_wire_mode_with_and_without_the_store() {
        let mut replies = dap_replies();
        replies.insert(vec![0x87, 0x01], vec![0x87, 0, 1, 1]);
        replies.insert(vec![0x87, 0x82], vec![0x87, 0, 2, 0xFF]);
        let device = cmsis_dap_with("A", replies.clone());
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        assert!(harness.query_by_label("Now: 4-wire").is_some());
        assert!(status_has(&harness, "JTAG wire:     4-wire"));
        replies.insert(vec![0x87, 0x7F], vec![0x87, 0, 1, 1]);
        let _ = device.clone().replies(replies.clone());
        harness.get_by_label("JTAG wire: cJTAG").click();
        wait_for(&mut harness, |harness| {
            harness.query_by_label("Now: cJTAG").is_some()
        });
        assert_eq!(result(&harness), "JTAG wire mode: cJTAG");
        harness.get_by_label("JTAG wire: Store as default").click();
        wait_for(&mut harness, |harness| {
            marked(harness, "JTAG wire: Store as default")
        });
        replies.insert(vec![0x87, 0x7F], vec![0x87, 0, 2, 0]);
        let _ = device.clone().replies(replies);
        harness.get_by_label("JTAG wire: Auto").click();
        wait_for(&mut harness, |harness| {
            harness
                .query_by_label("Now: auto (4-wire at the last port start)")
                .is_some()
        });
        assert_eq!(
            result(&harness),
            "JTAG wire mode: auto (no port start yet), stored"
        );
        // Only the reads and the two clicks. Never mode 3: it sets the stored mode.
        let mut sent: Vec<_> = device.writes();
        sent.retain(|request| request[0] == 0x87 && request[1] != 0x7F);
        assert_eq!(sent, [[0x87, 0x01], [0x87, 0x82]]);
    }

    #[test]
    fn no_jtag_wire_group_without_the_command() {
        let mut replies = dap_replies();
        replies.insert(vec![0x87, 0x7F], vec![0xFF]);
        let mut harness = window(&[cmsis_dap_with("A", replies)]);
        select(&mut harness);
        assert!(status_has(&harness, "JTAG wire:     -"));
        assert!(harness.query_by_label("JTAG wire").is_none());
        // The other groups stay, and the read did not fail
        assert!(harness.query_by_label("UART").is_some());
        assert!(!status_has(&harness, "The last read failed"));
    }

    #[test]
    fn cancelled_5v_sends_nothing() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let written = device.writes();
        let cancel: [fn(&mut Harness<App>); 3] = [
            |harness| harness.get_by_label("Cancel").click(),
            |harness| harness.key_press(egui::Key::Escape),
            // Outside of the dialog
            |harness| click_at(harness, egui::pos2(5.0, 5.0)),
        ];
        for cancel in cancel {
            harness.get_by_label("Target power: 5 V").click();
            wait_for(&mut harness, |harness| {
                harness.query_by_label(WARNING_5V).is_some()
            });
            wait_for(&mut harness, |harness| enabled(harness, "Switch to 5 V"));
            cancel(&mut harness);
            wait_for(&mut harness, |harness| {
                harness.query_by_label(WARNING_5V).is_none()
            });
            assert!(!harness.state().state().busy());
            // Two polls later, the worker had the time to send a request
            let read = identities(&device);
            wait_for(&mut harness, |_| identities(&device) >= read + 2);
            assert_eq!(device.writes(), written);
        }
    }

    #[test]
    fn double_click_does_not_confirm_5v() {
        // In a window of 490 points, "Switch to 5 V" opens on top of "5 V"
        for (width, on_top) in [(490.0, true), (720.0, false)] {
            let device = cmsis_dap("A");
            let mut harness = window(std::slice::from_ref(&device));
            harness.set_size(egui::vec2(width, 840.0));
            select(&mut harness);
            harness.run_steps(2);
            let written = device.writes();
            let power = harness.get_by_label("Target power: 5 V").rect();
            // The dialog is in the center of the window, with its buttons 10 points below: at the height of "5 V"
            harness.set_size(egui::vec2(width, 2.0 * (power.center().y - 10.0)));
            harness.run_steps(2);
            let pos = power.lerp_inside(egui::vec2(0.7, 0.5));
            click_at(&mut harness, pos);
            wait_for(&mut harness, |harness| {
                harness.query_by_label("Switch to 5 V").is_some()
            });
            let confirm = harness.get_by_label("Switch to 5 V").rect();
            assert_eq!(confirm.contains(pos), on_top, "{pos:?} {confirm:?}");
            click_at(&mut harness, pos);
            // Directly on each button and outside of the dialog, so the test does not need the overlap
            let cancel = harness.get_by_label("Cancel").rect();
            for pos in [confirm.center(), cancel.center(), egui::pos2(5.0, 5.0)] {
                click_at(&mut harness, pos);
            }
            // The warning stays, and the worker had the time to send a request
            assert!(harness.query_by_label(WARNING_5V).is_some());
            let read = identities(&device);
            wait_for(&mut harness, |_| identities(&device) >= read + 2);
            assert_eq!(device.writes(), written);
            assert!(enabled(&harness, "Switch to 5 V"));
        }
    }

    #[test]
    fn held_or_repeated_key_does_not_confirm_5v() {
        for key in [egui::Key::Enter, egui::Key::Space] {
            for held in [true, false] {
                let device = cmsis_dap("A");
                let mut harness = window(std::slice::from_ref(&device));
                select(&mut harness);
                let written = device.writes();
                // egui clicks the focused button at each key press, also at the repeats of a held key
                let press = |harness: &mut Harness<App>, repeat: bool| {
                    harness.event(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat,
                        modifiers: egui::Modifiers::default(),
                    });
                    if !held {
                        harness.key_up(key);
                    }
                    harness.step();
                };
                harness.get_by_label("Target power: 5 V").focus();
                harness.run_steps(2);
                press(&mut harness, false);
                wait_for(&mut harness, |harness| {
                    harness.query_by_label(WARNING_5V).is_some()
                });
                // Until the warning takes a click, and then some more
                let time = |harness: &Harness<App>| harness.ctx.input(|input| input.time);
                let end = time(&harness) + 2.0 * CONFIRM_DELAY;
                while time(&harness) < end {
                    press(&mut harness, held);
                }
                // The warning stays, and the worker had the time to send a request
                let read = identities(&device);
                wait_for(&mut harness, |_| identities(&device) >= read + 2);
                assert!(
                    harness.query_by_label(WARNING_5V).is_some(),
                    "{key:?} {held}"
                );
                assert!(enabled(&harness, "Switch to 5 V"));
                assert_eq!(device.writes(), written, "{key:?} {held}");
            }
        }
    }

    #[test]
    fn confirmed_5v_switches_the_supply() {
        let mut replies = dap_replies();
        let device = cmsis_dap_with("A", replies.clone());
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let request = vec![0x82, 0x03, 0x88, 0x13];
        for read in [request.clone(), vec![0x82, 0x02]] {
            replies.insert(read, vec![0x82, 0, 0x88, 0x13, 2]);
        }
        let _ = device.clone().replies(replies);
        harness.get_by_label("Target power: 5 V").click();
        wait_for(&mut harness, |harness| {
            harness.query_by_label(WARNING_5V).is_some()
        });
        assert!(!device.writes().contains(&request));
        wait_for(&mut harness, |harness| enabled(harness, "Switch to 5 V"));
        harness.get_by_label("Switch to 5 V").click();
        wait_for(&mut harness, |harness| {
            harness.query_by_label("Now: 5V").is_some()
        });
        assert_eq!(
            result(&harness),
            "The target power is 5V\nTarget voltage: 5000 mV"
        );
        let switches = device
            .writes()
            .into_iter()
            .filter(|w| *w == request)
            .count();
        assert_eq!(switches, 1);
        assert!(harness.query_by_label(WARNING_5V).is_none());
    }

    #[test]
    fn result_stays_in_view_in_a_small_window() {
        let mut harness = window(&[cmsis_dap("A")]);
        harness.set_size(egui::vec2(720.0, 400.0));
        select(&mut harness);
        let arguments = vec!["uart".to_owned(), "status".to_owned()];
        let request = harness
            .state_mut()
            .state
            .start_action("UART", Some(arguments));
        harness.state().worker.send(request.unwrap());
        wait_for(&mut harness, |harness| {
            harness.query_by_label("UART mode: single wire").is_some()
        });
        let result = harness.get_by_label("UART mode: single wire").rect();
        assert!(result.bottom() < 400.0, "{result:?}");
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
    fn read_button_reads_the_fields_again() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let claimed = claims(&device);
        harness.get_by_label(READ_LABEL).click();
        wait_for(&mut harness, |_| claims(&device) == claimed + 1);
    }

    #[test]
    fn failed_claim_keeps_the_old_values() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let _ = device.clone().claim_error(UsbError::Busy);
        harness.get_by_label(READ_LABEL).click();
        wait_for(&mut harness, |harness| {
            status_has(harness, "The last read failed")
        });
        assert!(status_has(&harness, "Resource busy"));
        assert!(status_has(&harness, "Supply:        3.3V"));
        assert!(harness.query_by_label("Target power: 3.3 V").is_some());
        // No retry until the next request
        let (claimed, read) = (claims(&device), identities(&device));
        wait_for(&mut harness, |_| identities(&device) >= read + 2);
        assert_eq!(claims(&device), claimed);
    }

    #[test]
    fn switch_on_into_a_short_keeps_the_fault() {
        // The supply switch trips during the switch-on: the reply of the switch-on takes the fault report, the poll does not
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
            harness.query_by_label("Target power: 3.3 V").is_some()
        });
        harness.get_by_label("Target power: 3.3 V").click();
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

    #[test]
    fn update_from_a_file() {
        let world = World::new("openmuppv1");
        let services = FakeServices::with_ports(world.ports());
        let (mut harness, _hold, _state) = update_window(world, services);
        let (_dir, path) = image_file(&v1_image());
        select_for_update(&mut harness, &path);
        harness.get_by_label("Update from file").click();
        harness.step();
        wait_for(&mut harness, |harness| {
            result(harness).ends_with(&format!("The probe runs firmware {V1_VERSION}"))
        });
        assert!(!harness.state().state().busy());
        assert_eq!(harness.state().state().progress(), None);
        // The poll after the update shows the new version
        wait_for(&mut harness, |harness| {
            harness.query_by_label(V1_VERSION).is_some()
        });
    }

    #[test]
    fn failed_update_shows_the_recovery_command() {
        let world = World::new("openmuppv1");
        world.dfu.as_ref().unwrap().boot().refuse = true;
        let services = FakeServices::with_ports(world.ports());
        let (mut harness, _hold, _state) = update_window(world, services);
        let (_dir, path) = image_file(&v1_image());
        select_for_update(&mut harness, &path);
        harness.get_by_label("Update from file").click();
        wait_for(&mut harness, |harness| {
            result(harness).starts_with("Failed: ")
        });
        let text = result(&harness);
        assert!(
            text.contains("The probe stays in the bootloader. Run the same command again"),
            "{text}"
        );
        // The path has a space: the command quotes it
        let command = format!(
            "To complete the update in a terminal: mupp --serial {SERIAL} update --file {} --board openmuppv1",
            mupp::quote_word(&path)
        );
        assert!(text.ends_with(&command), "{text}");
        // The probe in the bootloader cannot tell its personalities: only the update from a file stays
        wait_for(&mut harness, |harness| {
            harness.query_by_label("bootloader").is_some()
        });
        assert!(enabled(&harness, "Update from file"));
        assert!(!enabled(&harness, "Check latest"));
    }

    #[test]
    fn update_latest_and_check() {
        let world = World::new("openmuppv1");
        let data = v1_image();
        let image = openmupp::releases::fake::entry("openmuppv1", &["cmsis-dap"], &data);
        let manifest = serde_json::json!({
            "format": 1, "version": openmupp::releases::fake::VERSION, "images": [image]
        });
        let files = vec![(openmupp::releases::fake::file_name(&image), data)];
        let cache = TempDir::new("cache");
        let mut services = FakeServices::with_ports(world.ports());
        services.github = openmupp::releases::fake::FakeGitHub::new(
            openmupp::releases::fake::VERSION,
            Some(manifest),
            Some(files),
            false,
        );
        services.cache = Some(cache.0.clone());
        let (mut harness, _hold, _state) = update_window(world, services);
        select_for_update(&mut harness, "");
        assert!(!enabled(&harness, "Update from file"));
        harness.get_by_label("Check latest").click();
        wait_for(&mut harness, |harness| {
            harness.state().state().firmware().contains("Latest: ")
        });
        harness.get_by_label("Update").click();
        wait_for(&mut harness, |harness| {
            result(harness).contains(&format!("The probe runs firmware {V1_VERSION}"))
        });
    }

    #[test]
    fn close_waits_for_the_update() {
        let world = World::new("openmuppv1");
        let services = FakeServices::with_ports(world.ports());
        let (mut harness, hold, _state) = update_window(world, services);
        let (_dir, path) = image_file(&v1_image());
        select_for_update(&mut harness, &path);
        // The DFU writer sleeps after each block: the hold stops it in the write
        hold.store(true, Ordering::SeqCst);
        harness.get_by_label("Update from file").click();
        wait_for(
            &mut harness,
            |harness| matches!(harness.state().state().progress(), Some((_, total)) if total > 0),
        );
        // The other actions wait for the end of the update
        for label in [
            CHECK_LABEL,
            READ_LABEL,
            "Check latest",
            "Update",
            "Update from file",
        ] {
            assert!(!enabled(&harness, label), "{label}");
        }
        request_close(&mut harness);
        assert!(harness.query_by_label(CLOSE_NOTE).is_some());
        harness.get_by_label("OK").click();
        harness.run_steps(2);
        assert!(harness.query_by_label(CLOSE_NOTE).is_none());
        hold.store(false, Ordering::SeqCst);
        wait_for(&mut harness, |harness| {
            result(harness).ends_with(&format!("The probe runs firmware {V1_VERSION}"))
        });
        assert!(harness.state_mut().state.close_requested());
    }

    /// Sends a close request of the window manager and checks that the frame cancels it.
    fn request_close(harness: &mut Harness<'static, App>) {
        harness
            .input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        harness.step();
        let commands = &harness.output().viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::CancelClose)),
            "{commands:?}"
        );
        harness.step();
    }

    /// The window on probe A, with the fake installation into an empty udev rule directory, and exit code code of
    /// pkexec. Returns the rule directory and the hold of the installation.
    fn setup_window(code: i32) -> (Harness<'static, App>, TempDir, Arc<AtomicBool>) {
        let rules = TempDir::new("rules");
        let mut services = FakeServices::new();
        services.install.rules_dir = Some(rules.0.clone());
        services.install.code = code;
        let hold = services.hold.clone();
        let usb = FakeUsb::new(&[cmsis_dap("A")]);
        let harness = Harness::builder()
            .with_size(WINDOW_SIZE)
            .build_eframe(move |cc| App::new(&cc.egui_ctx, usb, services));
        (harness, rules, hold)
    }

    fn check_text(harness: &Harness<App>) -> String {
        harness.state().state().check_text().unwrap_or_default()
    }

    /// Clicks "Check for probes", then waits for the missing rules and thus for the button of the installation.
    fn check_finds_missing_rules(harness: &mut Harness<App>) {
        harness.run_steps(2);
        harness.get_by_label(CHECK_LABEL).click();
        wait_for(harness, |harness| {
            harness.query_by_label(INSTALL_LABEL).is_some()
        });
        // The new button moved: a click needs its last place
        harness.run_steps(2);
    }

    #[test]
    fn check_for_probes_shows_the_result_at_the_list() {
        let (mut harness, _rules, _hold) = setup_window(0);
        wait_for(&mut harness, |harness| {
            harness.query_by_label("A").is_some()
        });
        // No check at the start of the window
        harness.run_steps(2);
        assert_eq!(check_text(&harness), "");
        assert!(harness.query_by_label(INSTALL_LABEL).is_none());
        check_finds_missing_rules(&mut harness);
        let text = check_text(&harness);
        assert!(text.contains("\nProbes found: 1\n"), "{text}");
        // One line for the five rule files
        assert!(text.ends_with(&format!("\n{RULES_TEXT}")), "{text}");
        assert_eq!(text.lines().count(), 3, "{text}");
        // Between the list and the status panel
        let list = harness.get_by_label("A").rect();
        let button = harness.get_by_label(CHECK_LABEL).rect();
        let result = harness.get_by_label_contains("Probes found: 1").rect();
        let status = harness.get_by_label("Select a probe").rect();
        assert!(list.bottom() <= button.top() && button.bottom() <= result.top());
        assert!(result.bottom() <= status.top());
        // Problems are the result of the check, not a failure
        assert_eq!(self::result(&harness), "");
        assert!(enabled(&harness, CHECK_LABEL));
    }

    #[test]
    fn check_for_probes_does_not_claim() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let claimed = claims(&device);
        harness.get_by_label(CHECK_LABEL).click();
        wait_for(&mut harness, |harness| {
            check_text(harness).ends_with("Probes found: 1\nNo problems found")
        });
        // Also not in the polls after the check
        let read = identities(&device);
        wait_for(&mut harness, |_| identities(&device) >= read + 2);
        assert_eq!(claims(&device), claimed);
        assert!(harness.query_by_label(INSTALL_LABEL).is_none());
    }

    #[test]
    fn read_button_is_only_there_for_cmsis_dap() {
        let versaloon = FakeDevice::new(0x0483, 0xA038)
            .serial("V")
            .control_reply(crate::test_data::IDENTITY_REPLY);
        let mut harness = window(&[cmsis_dap("A"), versaloon]);
        wait_for(&mut harness, |harness| {
            harness.query_by_label("V").is_some()
        });
        assert!(harness.query_by_label(READ_LABEL).is_none());
        harness.get_by_label("V").click();
        wait_for(&mut harness, |harness| status_has(harness, "Board:"));
        assert!(harness.query_by_label(READ_LABEL).is_none());
        select(&mut harness);
        assert!(harness.query_by_label(READ_LABEL).is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn setup_installs_the_rules_and_checks_again() {
        let (mut harness, _rules, _hold) = setup_window(0);
        check_finds_missing_rules(&mut harness);
        harness.get_by_label(INSTALL_LABEL).click();
        wait_for(&mut harness, |harness| {
            check_text(harness).contains("No problems found")
        });
        assert!(
            result(&harness).starts_with("The udev rules are installed in /etc/udev/rules.d"),
            "{}",
            result(&harness)
        );
        assert!(!harness.state().state().busy());
        assert!(enabled(&harness, CHECK_LABEL));
        harness.run_steps(2);
        assert!(harness.query_by_label(INSTALL_LABEL).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cancelled_setup_names_the_command_for_a_terminal() {
        let (mut harness, _rules, _hold) = setup_window(126);
        check_finds_missing_rules(&mut harness);
        harness.get_by_label(INSTALL_LABEL).click();
        let text = "The installation was cancelled. To install in a terminal, run: mupp setup";
        wait_for(&mut harness, |harness| result(harness) == text);
        assert!(check_text(&harness).contains(RULES_TEXT));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn close_waits_for_the_password_dialog() {
        use crate::state::SETUP_CLOSE_NOTE;
        let (mut harness, _rules, hold) = setup_window(0);
        wait_for(&mut harness, |harness| {
            harness.query_by_label("A").is_some()
        });
        harness.get_by_label("A").click();
        wait_for(&mut harness, |harness| status_has(harness, "Board:"));
        check_finds_missing_rules(&mut harness);
        hold.store(true, Ordering::SeqCst);
        harness.get_by_label(INSTALL_LABEL).click();
        harness.run_steps(2);
        assert!(harness.state().state().setting_up());
        // The other actions wait for the end of the setup
        for label in [
            READ_LABEL,
            "Reset probe",
            CHECK_LABEL,
            INSTALL_LABEL,
            "Check latest",
        ] {
            assert!(!enabled(&harness, label), "{label}");
        }
        request_close(&mut harness);
        assert!(harness.query_by_label(SETUP_CLOSE_NOTE).is_some());
        harness.get_by_label("OK").click();
        harness.run_steps(2);
        assert!(harness.query_by_label(SETUP_CLOSE_NOTE).is_none());
        hold.store(false, Ordering::SeqCst);
        wait_for(&mut harness, |harness| {
            check_text(harness).contains("No problems found")
        });
        assert!(harness.state_mut().state.close_requested());
    }
}
