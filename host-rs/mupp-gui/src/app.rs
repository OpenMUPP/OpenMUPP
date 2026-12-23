// SPDX-License-Identifier: GPL-3.0-or-later
//! The window of mupp-gui: it shows the [`GuiState`] and sends the requests to the [`Worker`].

use crate::actions::{Button, Group, WARNING_5V};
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

/// The size of the window at the start. An OpenMUPP v1 and a list of three probes need no scrollbar. A 1366x768 screen has
/// space for it.
pub const DEFAULT_SIZE: egui::Vec2 = egui::vec2(760.0, 480.0);
/// The smallest width of a group: a wider window has more columns.
const GROUP_WIDTH: f32 = 220.0;
const MAX_COLUMNS: usize = 3;
/// The smallest width of the status panel at the right of the probe list. A smaller window has it below the list.
const DETAILS_WIDTH: f32 = 230.0;
/// The smallest width of the result of the check below the probe list.
const LIST_WIDTH: f32 = 300.0;
/// The smallest width of a firmware panel with one row. A smaller window has two rows.
const FIRMWARE_WIDTH: f32 = 560.0;
/// The width of the button to the right of the text field for the image file.
const IMAGE_BUTTON_WIDTH: f32 = 120.0;
/// The width for the names in the status panel. The rest is for the values.
const DETAILS_NAME_WIDTH: f32 = 70.0;
/// The space between the parts of the window.
const GAP: f32 = 8.0;

/// Gives a button its tooltip. A screen reader reads no title of the group and no tooltip, so it gets the name and the
/// tooltip as the description.
fn explain(response: egui::Response, name: &str, tooltip: &str) -> egui::Response {
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_label(name);
        node.set_description(tooltip);
    });
    // egui opens a tooltip only for the pointer. A click also gives the focus, but no direction.
    let keyboard = response
        .focused_via()
        .is_some_and(|via| via != egui::FocusDirection::None);
    if keyboard && !response.hovered() {
        response.show_tooltip_text(tooltip);
    }
    response.on_hover_text(tooltip)
}

pub struct App {
    state: GuiState,
    worker: Worker,
    /// The path in the image field of the firmware panel.
    image_path: String,
    /// The egui time of the opening of the 5 V warning. None: it is not open.
    warned_at: Option<f64>,
    /// The last frame needed a scrollbar: (horizontal, vertical).
    #[cfg(test)]
    scrolls: egui::Vec2b,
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
            #[cfg(test)]
            scrolls: egui::Vec2b::FALSE,
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> &GuiState {
        &self.state
    }

    /// The probe list. Returns its width and the request of a new selection.
    fn probe_list(&mut self, ui: &mut egui::Ui) -> (f32, Option<Request>) {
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
        let request = clicked.and_then(|serial| self.state.select(Some(serial)));
        (width.span(), request)
    }

    /// The status panel: the fields that neither the list nor a group shows, and the buttons for the whole probe.
    /// Returns the request of a button.
    fn details_panel(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        if let Some(text) = self.state.placeholder() {
            // At the height of the column titles of the list
            ui.horizontal(|ui| ui.label(text));
            return None;
        }
        let width = ui.available_width() - DETAILS_NAME_WIDTH;
        let grid = egui::Grid::new("details").num_columns(2);
        grid.max_col_width(width).show(ui, |ui| {
            for (name, value) in self.state.details() {
                ui.label(name);
                let color = ui.visuals().widgets.inactive.text_color();
                // The names of some adapters are longer than the panel
                ui.add(egui::Label::new(egui::RichText::new(value).color(color)).wrap());
                ui.end_row();
            }
        });
        let mut request = None;
        ui.add_enabled_ui(!self.state.busy(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if self.state.has_dap_fields() {
                    let button = explain(ui.button(READ_LABEL), READ_LABEL,
                        "Claims the USB interface: the start of a debugger can fail during the read",
                    );
                    if button.clicked() {
                        request = self.state.refresh();
                    }
                }
                if let Some(button) = self.state.reset_button() {
                    request = request.take().or(self.action_button(ui, button));
                }
            });
        });
        // Below the buttons: egui makes their IDs from the order, and a new ID loses the keyboard focus
        if let Some(error) = self.state.read_error() {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        request
    }

    /// Returns the request of the button after a click.
    fn action_button(&mut self, ui: &mut egui::Ui, button: Button) -> Option<Request> {
        let mut widget = egui::Button::new(&button.label);
        // selected(false) would make each button a toggle for a screen reader
        if button.active {
            widget = widget.selected(true);
        }
        let response = explain(ui.add(widget), &button.name, button.tooltip);
        if response.clicked() {
            return self.state.click(button);
        }
        None
    }

    /// The groups of the action buttons, in columns of equal width. Returns the request of a button.
    fn action_groups(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        let mut request = None;
        let mut groups = self.state.groups().into_iter().peekable();
        ui.spacing_mut().item_spacing.x = GAP;
        let count = ((ui.available_width() + GAP) / (GROUP_WIDTH + GAP)) as usize;
        let count = count.clamp(1, MAX_COLUMNS);
        while groups.peek().is_some() {
            ui.add_space(GAP - ui.spacing().item_spacing.y);
            ui.columns(count, |columns| {
                let mut rects = Vec::new();
                for (ui, group) in columns.iter_mut().zip(groups.by_ref().take(count)) {
                    let frame = egui::Frame::new().inner_margin(GAP);
                    let shown = frame.show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.vertical(|ui| self.action_group(ui, group)).inner
                    });
                    request = request.take().or(shown.inner);
                    rects.push(shown.response.rect);
                }
                // The groups of a row have the same height
                let bottom = rects.iter().map(egui::Rect::bottom).fold(0.0, f32::max);
                for rect in rects {
                    let visuals = columns[0].visuals().widgets.noninteractive;
                    columns[0].painter().rect_stroke(
                        rect.with_max_y(bottom),
                        visuals.corner_radius,
                        visuals.bg_stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            });
        }
        request
    }

    fn action_group(&mut self, ui: &mut egui::Ui, group: Group) -> Option<Request> {
        let mut request = None;
        ui.horizontal_wrapped(|ui| {
            ui.strong(group.title);
            if let Some(note) = group.note {
                if group.fault {
                    ui.colored_label(ui.visuals().warn_fg_color, note);
                } else {
                    ui.label(note);
                }
            }
        });
        ui.label(group.text);
        // Only the buttons wait for the end of an action: the texts stay readable
        ui.add_enabled_ui(!self.state.busy(), |ui| {
            ui.horizontal_wrapped(|ui| {
                for button in group.buttons {
                    request = request.take().or(self.action_button(ui, button));
                }
            });
            if let Some(text) = group.store_text {
                let mut store = self.state.stores(group.title);
                let response = explain(
                    ui.checkbox(&mut store, STORE_LABEL),
                    &format!("{}: {STORE_LABEL}", group.title),
                    &format!("{STORE_TEXT}\n{text}"),
                );
                if response.changed() {
                    self.state.set_store(group.title, store);
                }
            }
        });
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

    /// The firmware panel. The installed version is in the probe list. Returns the request of a button.
    fn firmware_panel(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        let mut request = None;
        if ui.available_width() >= FIRMWARE_WIDTH {
            ui.horizontal(|ui| {
                request = self.release_buttons(ui);
                request = request.take().or(self.image_field(ui));
            });
        } else {
            ui.horizontal(|ui| request = self.release_buttons(ui));
            ui.horizontal(|ui| request = request.take().or(self.image_field(ui)));
        }
        if !self.state.firmware().is_empty() {
            ui.label(self.state.firmware());
        }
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

    /// The title of the firmware panel and the buttons for the latest release. Returns the request of a button.
    fn release_buttons(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        let release = self.state.can_use_release();
        ui.strong("Firmware");
        let check = ui.add_enabled(release, egui::Button::new("Check latest"));
        let update = explain(
            ui.add_enabled(release, egui::Button::new("Update")),
            "Update",
            "Update to the latest release",
        );
        if check.clicked() {
            return self.state.check_latest();
        }
        if update.clicked() {
            return self.state.start_update(None);
        }
        None
    }

    /// The path of an image file and its button. Returns the request of the button.
    fn image_field(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        // A text field, not a file dialog: egui has none, and a dialog crate brings many dependencies
        let label = ui.label("Image file:");
        ui.add_enabled(
            !self.state.busy(),
            egui::TextEdit::singleline(&mut self.image_path)
                .hint_text(".bin or .hex image")
                .desired_width(ui.available_width() - IMAGE_BUTTON_WIDTH),
        )
        .labelled_by(label.id);
        let path = self.image_path.trim();
        let button = ui.add_enabled(
            self.state.can_update_from_file() && !path.is_empty(),
            egui::Button::new("Update from file"),
        );
        if button.clicked() {
            return self.state.start_update(Some(path));
        }
        None
    }

    /// The check for probes, at the probe list: its buttons and its result. Returns the request of a button.
    fn check_panel(&mut self, ui: &mut egui::Ui) -> Option<Request> {
        let mut request = None;
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!self.state.busy(), |ui| {
                if ui.button(CHECK_LABEL).clicked() {
                    request = self.state.check_probes();
                }
                if self.state.can_install_rules() && ui.button(INSTALL_LABEL).clicked() {
                    request = self.state.install_rules();
                }
            });
        });
        if let Some((summary, problems)) = self.state.check_text() {
            ui.label(summary);
            for problem in problems {
                if problem.starts_with("Note: ") {
                    ui.label(problem);
                } else {
                    ui.colored_label(ui.visuals().warn_fg_color, problem);
                }
            }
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

impl App {
    /// All panels above the status bar. Returns the requests of the buttons.
    fn panels(&mut self, ui: &mut egui::Ui) -> Vec<Request> {
        let mut requests = Vec::new();
        let enabled = !self.state.busy();
        // The columns round their widths up: one point less keeps the horizontal scrollbar away
        let width = ui.available_width() - 1.0;
        let mut beside = false;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                // The worker does the action, so it also does no poll until the action ends
                let list = ui.add_enabled_ui(enabled, |ui| self.probe_list(ui)).inner;
                requests.extend(list.1);
                ui.add_space(GAP);
                // The result of the check is as wide as the list
                ui.set_max_width(list.0.max(LIST_WIDTH));
                requests.extend(self.check_panel(ui));
            });
            ui.add_space(2.0 * GAP);
            beside = ui.available_width() >= DETAILS_WIDTH;
            if beside {
                ui.vertical(|ui| requests.extend(self.details_panel(ui)));
            }
        });
        // A list that is wider than the window does not make the other panels wider
        ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
            if !beside {
                ui.separator();
                // One widget for the IDs of the groups, with or without an error in the panel
                ui.vertical(|ui| requests.extend(self.details_panel(ui)));
            }
            requests.extend(self.action_groups(ui));
            ui.add_space(GAP - ui.spacing().item_spacing.y);
            egui::Frame::group(ui.style())
                .inner_margin(GAP)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    requests.extend(self.firmware_panel(ui));
                });
        });
        requests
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
        // The highlight of the list is wider than its texts: the scroll area must not cut it
        let margin = 2.0;
        let frame = egui::Frame::central_panel(ui.style());
        let frame = frame.inner_margin(frame.inner_margin - egui::Margin::same(margin as i8));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            // The fallback for a small window
            let _area = egui::ScrollArea::both().show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(margin)
                    .show(ui, |ui| requests.extend(self.panels(ui)));
            });
            #[cfg(test)]
            {
                let (content, view) = (_area.content_size, _area.inner_rect.size());
                self.scrolls = egui::Vec2b::new(content.x > view.x, content.y > view.y);
            }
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
        wait_for(harness, |harness| status_has(harness, "USB ID:"));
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
            "timeout; status panel:\n{:?}\nresult: {}",
            harness.state().state().details(),
            harness.state().state().result()
        );
    }

    fn status_has(harness: &Harness<App>, text: &str) -> bool {
        let state = harness.state().state();
        let details = state.details().into_iter();
        details
            .map(|(name, value)| format!("{name}: {value}"))
            .chain(state.read_error())
            .any(|line| line.contains(text))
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
        wait_for(harness, |harness| status_has(harness, "VTREF: 3300 mV"));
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
        wait_for(&mut harness, |harness| marked(harness, "UART: Normal"));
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
            // The two texts are in the list and on the button
            ("cmsis-dap", 2),
            ("Reset probe", 1),
            ("Reset", 0),
            (STORE_LABEL, 2),
        ] {
            assert_eq!(texts.iter().filter(|t| *t == text).count(), count, "{text}");
        }
        assert!(!texts.iter().any(|text| text.contains(": Off")));
    }

    #[test]
    fn store_checkbox_explains_itself_in_its_tooltip() {
        const STORE_BRIDGE: &str = "Not selected: a click on a mode sets it only until the next USB reset or power-up. Then the stored mode is active again.\n\
            Selected: a click on a mode also stores it. It is then also the mode after a USB reset and at power-up.\n\
            The group shows the stored mode when another mode is active.";
        let mut harness = window(&[cmsis_dap("A")]);
        select(&mut harness);
        let shown = |harness: &Harness<App>| drawn(harness).iter().any(|text| text == STORE_BRIDGE);
        assert!(!shown(&harness));
        let checkbox = harness.get_by_label("RISC-V bridge: Store as default");
        let description = checkbox.accesskit_node().description();
        assert_eq!(description.as_deref(), Some(STORE_BRIDGE));
        checkbox.hover();
        wait_for(&mut harness, shown);
    }

    /// Presses Tab until the button with this name has the focus.
    fn tab_to(harness: &mut Harness<App>, name: &str) {
        for _ in 0..40 {
            harness.key_press(egui::Key::Tab);
            harness.run_steps(2);
            if harness.get_by_label(name).is_focused() {
                return;
            }
        }
        panic!("no focus on {name}");
    }

    #[test]
    fn keyboard_focus_shows_the_explanation() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        for (name, text) in [
            (READ_LABEL, "Claims the USB interface"),
            ("RISC-V bridge: On", "JTAG always goes to the bridge"),
            ("RISC-V bridge: Auto", "The probe finds the target"),
            ("RISC-V bridge: Store as default", "Not selected: "),
        ] {
            let shown = |harness: &Harness<App>| drawn(harness).iter().any(|t| t.starts_with(text));
            assert!(!shown(&harness), "{name}");
            tab_to(&mut harness, name);
            wait_for(&mut harness, shown);
        }
        // The focus of a click has no direction: it does not open the tooltip
        harness.get_by_label("RISC-V bridge: On").focus();
        harness.run_steps(3);
        assert!(!drawn(&harness).iter().any(|t| t.starts_with("JTAG always")));
    }

    #[test]
    fn failed_read_keeps_the_keyboard_focus() {
        for width in [460.0, 560.0, 760.0] {
            for name in [READ_LABEL, "Reset probe", "UART: Normal", "Check latest"] {
                let device = cmsis_dap("A");
                let mut harness = window(std::slice::from_ref(&device));
                harness.set_size(egui::vec2(width, 1000.0));
                select(&mut harness);
                tab_to(&mut harness, name);
                let read = |harness: &mut Harness<App>| {
                    let request = harness.state().state.refresh().unwrap();
                    harness.state().worker.send(request);
                };
                let failed = |harness: &Harness<App>| status_has(harness, "The last read failed");
                let _ = device.clone().claim_error(UsbError::Busy);
                read(&mut harness);
                wait_for(&mut harness, failed);
                harness.run_steps(3);
                assert!(harness.get_by_label(name).is_focused(), "{width} {name}");
            }
        }
    }

    #[test]
    fn mark_follows_an_action() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        let mut replies = dap_replies();
        for operation in [0x00, 0x02] {
            replies.insert(vec![0x82, operation], vec![0x82, 0, 0, 0, 0]);
        }
        let _ = device.clone().replies(replies);
        assert!(marked(&harness, "Target power: 3.3 V"));
        assert!(!marked(&harness, "Target power: Off"));
        harness.get_by_label("Target power: Off").click();
        wait_for(&mut harness, |harness| marked(harness, "Target power: Off"));
        assert!(!marked(&harness, "Target power: 3.3 V"));
    }

    #[test]
    fn active_personality_button_does_nothing() {
        let device = cmsis_dap("A");
        let mut harness = window(std::slice::from_ref(&device));
        select(&mut harness);
        assert!(marked(&harness, "Personality: cmsis-dap"));
        assert!(!marked(&harness, "Personality: wch-link"));
        let written = device.writes();
        harness.get_by_label("Personality: cmsis-dap").click();
        let read = identities(&device);
        wait_for(&mut harness, |_| identities(&device) >= read + 2);
        assert_eq!(result(&harness), "");
        assert_eq!(device.writes(), written);
    }

    /// Three probes with serial numbers and a board name of the usual length. The last one, an OpenMUPP v1, has all
    /// groups.
    fn full_window(size: egui::Vec2, replies: Replies) -> Harness<'static, App> {
        let serials = [
            "000000000000000000000000",
            "51FF6C064971504843131787",
            FULL_SERIAL,
        ];
        let mut devices = serials.map(|serial| cmsis_dap_with(serial, replies.clone()));
        devices[0] = devices[0]
            .clone()
            .control_reply(b"\x01\x01\x01\x07\x11stlinkv2miniclone\x07v0.16.0");
        let mut harness = window(&devices);
        harness.set_size(size);
        wait_for(&mut harness, |harness| {
            harness.query_by_label(FULL_SERIAL).is_some()
        });
        harness.get_by_label(FULL_SERIAL).click();
        wait_for(&mut harness, |harness| status_has(harness, "s ago"));
        harness.run_steps(3);
        harness
    }
    type Replies = std::collections::HashMap<Vec<u8>, Vec<u8>>;
    const FULL_SERIAL: &str = "DCC88CADF85060C739E339E3";

    #[test]
    fn default_window_needs_no_scrollbar() {
        // The longest texts: a fault, another stored mode, a found wire and a long adapter name
        let mut long = dap_replies();
        long.insert(vec![0x82, 0x02], vec![0x82, 0, 0, 0, 0x80]);
        long.insert(vec![0x81, 0x04], vec![0x81, 0, 2, 1, 1]);
        long.insert(vec![0x87, 0x7F], vec![0x87, 0, 2, 0]);
        long.insert(vec![0x84], vec![0x84, 0, 1, 2, 1, 1, 1]);
        for replies in [dap_replies(), long] {
            let harness = full_window(DEFAULT_SIZE, replies);
            assert_eq!(harness.state().scrolls, egui::Vec2b::FALSE);
            // Without a scrollbar, a panel can still be behind the edge
            let window = egui::Rect::from_min_size(egui::Pos2::ZERO, DEFAULT_SIZE);
            for label in ["Reset probe", "UART: Single wire", "Update from file"] {
                let rect = harness.get_by_label(label).rect();
                assert!(window.contains_rect(rect), "{label} {rect:?}");
            }
        }
    }

    #[test]
    fn each_group_has_one_line_of_text() {
        let mut harness = full_window(DEFAULT_SIZE, dap_replies());
        // Also in the smallest window with three columns, and in one column
        for width in [DEFAULT_SIZE.x, 693.0, 460.0] {
            harness.set_size(egui::vec2(width, 1000.0));
            harness.run_steps(3);
            let top = |name: &str| harness.get_by_label(name).rect().top();
            let three_columns = top("Personality: cmsis-dap") == top("UART: Normal");
            assert_eq!(three_columns, width > 460.0, "{width}");
            let groups = harness.state().state().groups();
            assert_eq!(groups.len(), 5);
            for group in groups {
                let rows = harness.output().shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == group.text => {
                        Some(t.galley.rows.len())
                    }
                    _ => None,
                });
                assert_eq!(rows, Some(1), "{width} {}", group.text);
            }
        }
    }

    #[test]
    fn columns_follow_the_window_width() {
        let mut harness = full_window(DEFAULT_SIZE, dap_replies());
        let mut check = |width: f32, columns: usize| {
            harness.set_size(egui::vec2(width, 1000.0));
            harness.run_steps(3);
            let titles = [
                "Personality: cmsis-dap",
                "Target power: 3.3 V",
                "UART: Normal",
                "RISC-V bridge: Off",
                "JTAG wire: 4-wire",
            ];
            let tops = titles.map(|label| harness.get_by_label(label).rect().top());
            let first = tops.iter().filter(|top| **top == tops[0]).count();
            assert_eq!(first, columns, "{width} {tops:?}");
            harness.state().scrolls
        };
        assert_eq!(check(460.0, 1), egui::Vec2b::FALSE);
        assert_eq!(check(560.0, 2), egui::Vec2b::FALSE);
        for width in 760..780 {
            assert_eq!(check(width as f32, 3), egui::Vec2b::FALSE);
        }
        assert_eq!(check(1200.0, 3), egui::Vec2b::FALSE);
        // The probe list does not fit
        assert_eq!(check(400.0, 1), egui::Vec2b::new(true, false));
    }

    #[test]
    fn small_window_has_a_scrollbar() {
        let harness = full_window(egui::vec2(760.0, 300.0), dap_replies());
        assert_eq!(harness.state().scrolls, egui::Vec2b::new(false, true));
    }

    #[test]
    fn details_are_beside_the_list_or_below_it() {
        let mut harness = full_window(DEFAULT_SIZE, dap_replies());
        let places = |harness: &Harness<App>| {
            let list = harness.get_by_label(FULL_SERIAL).rect();
            (list, harness.get_by_label("USB ID").rect())
        };
        let (list, details) = places(&harness);
        assert!(details.left() > list.right() && details.top() < list.top());
        harness.set_size(egui::vec2(560.0, 1000.0));
        harness.run_steps(3);
        let (list, details) = places(&harness);
        assert!(details.left() <= list.left() + 1.0 && details.top() > list.bottom());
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
            harness.query_by_label("Stored: Auto").is_some()
        });
        assert_eq!(result(&harness), "The RISC-V bridge is on");
        assert!(device.writes().contains(&vec![0x81, 0x01]));
        assert!(marked(&harness, "RISC-V bridge: On"));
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
            marked(harness, "RISC-V bridge: Off")
        });
        assert!(harness.query_by_label("Stored: Auto").is_none());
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
        assert!(marked(&harness, "JTAG wire: 4-wire"));
        replies.insert(vec![0x87, 0x7F], vec![0x87, 0, 1, 1]);
        let _ = device.clone().replies(replies.clone());
        harness.get_by_label("JTAG wire: cJTAG").click();
        wait_for(&mut harness, |harness| marked(harness, "JTAG wire: cJTAG"));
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
                .query_by_label("4-wire at the last port start")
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
        // In a window of 450 points, "Switch to 5 V" opens on top of "5 V"
        for (width, on_top) in [(450.0, true), (720.0, false)] {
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
        wait_for(&mut harness, |harness| marked(harness, "Target power: 5 V"));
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
        assert!(status_has(&harness, "VTREF: 3300 mV"));
        assert!(status_has(&harness, "Last read: "));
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
        assert!(status_has(&harness, "VTREF: 3300 mV"));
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
        let note = "A fault switched it off";
        assert!(harness.query_by_label(note).is_some());
        assert!(harness.query_by_label("Clear fault").is_some());
        harness.get_by_label("Clear fault").click();
        harness.run();
        assert!(harness.query_by_label(note).is_none());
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
        let (summary, lines) = harness.state().state().check_text().unwrap_or_default();
        format!("{summary}\n{}", lines.join("\n"))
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
        assert_eq!(harness.state().state().check_text(), None);
        assert!(harness.query_by_label(INSTALL_LABEL).is_none());
        check_finds_missing_rules(&mut harness);
        let text = check_text(&harness);
        assert!(text.starts_with("1 probe found, checked "), "{text}");
        // One line for the five rule files
        assert!(text.ends_with(&format!("\n{RULES_TEXT}")), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
        // Between the list and the firmware panel
        let list = harness.get_by_label("A").rect();
        let button = harness.get_by_label(CHECK_LABEL).rect();
        let result = harness.get_by_label_contains("1 probe found").rect();
        let firmware = harness.get_by_label("Firmware").rect();
        assert!(list.bottom() <= button.top() && button.bottom() <= result.top());
        assert!(result.bottom() <= firmware.top());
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
            check_text(harness).starts_with("1 probe found, no problems, checked ")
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
        wait_for(&mut harness, |harness| status_has(harness, "USB ID:"));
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
            check_text(harness).contains("no problems")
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
        wait_for(&mut harness, |harness| status_has(harness, "USB ID:"));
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
            check_text(harness).contains("no problems")
        });
        assert!(harness.state_mut().state.close_requested());
    }
}
