// SPDX-License-Identifier: GPL-3.0-or-later
//! `mupp-gui`: graphical tool for OpenMUPP probes. Port of `host/src/openmupp/gui/`.

mod actions;
mod app;
#[cfg(any(test, feature = "fake"))]
mod fake;
mod poll;
mod services;
mod state;
#[cfg(test)]
mod test_data;
mod worker;

use eframe::egui;
use openmupp::usb::LibUsb;
use std::process::ExitCode;

fn main() -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OpenMUPP")
            .with_inner_size([720.0, 560.0])
            // The name of the .desktop file of the Linux packages: the desktop shows its icon for the window
            .with_app_id("openmupp"),
        ..Default::default()
    };
    let result = eframe::run_native(
        "OpenMUPP",
        options,
        Box::new(|cc| {
            Ok(Box::new(app::App::new(
                &cc.egui_ctx,
                LibUsb::new(),
                services::System::new(),
            )))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Cannot open the window: {error}");
            ExitCode::FAILURE
        }
    }
}
