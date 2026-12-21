// SPDX-License-Identifier: GPL-3.0-or-later
//! The services of an update besides USB: the release API, the image cache, the serial ports and the sleep. Also the
//! host of the setup: the installation of the udev rules and the directories of the check. The tests give fakes, see
//! [`crate::fake`].

use mupp::UpdateHost;
use openmupp::releases::GitHub;
use openmupp::setup::{self, InstallHost, SystemHost};
use openmupp::update::{SerialPorts, Step, SystemPorts};
use openmupp::usb::ENUMERATION_TIMEOUT;
use std::path::Path;
use std::time::Duration;

/// The progress callback of an update: (step, bytes done, bytes total), as [`openmupp::update::Context::progress`].
pub type Progress<'a> = &'a mut dyn FnMut(Step, usize, usize);

/// The host services of "mupp update" for the worker thread.
pub trait Services: Send + 'static {
    type Ports: SerialPorts;

    /// Runs f with the host services and the progress callback.
    fn with_host<R>(
        &mut self,
        progress: Progress<'_>,
        f: impl FnOnce(UpdateHost<'_, Self::Ports>) -> R,
    ) -> R;

    /// How long each wait for the probe can take.
    fn timeout(&self) -> Duration;

    /// Runs f with the host of "mupp setup": the installation and the udev rule directories of the check (None: a
    /// system without udev).
    fn with_setup<R>(&mut self, f: impl FnOnce(&dyn InstallHost, Option<&[&Path]>) -> R) -> R;
}

/// The services of the operating system: GitHub, the standard cache directory and the serial ports.
pub struct System {
    github: GitHub,
}

impl System {
    pub fn new() -> System {
        System {
            github: GitHub::new(),
        }
    }
}

impl Services for System {
    type Ports = SystemPorts;

    fn with_host<R>(
        &mut self,
        progress: Progress<'_>,
        f: impl FnOnce(UpdateHost<'_, SystemPorts>) -> R,
    ) -> R {
        let mut sleep = std::thread::sleep;
        f(UpdateHost {
            releases: &self.github,
            cache: None,
            ports: SystemPorts,
            sleep: &mut sleep,
            tty: false,
            progress: Some(progress),
        })
    }

    fn timeout(&self) -> Duration {
        ENUMERATION_TIMEOUT
    }

    fn with_setup<R>(&mut self, f: impl FnOnce(&dyn InstallHost, Option<&[&Path]>) -> R) -> R {
        let dirs: Vec<&Path> = setup::RULES_SEARCH_DIRS.iter().map(Path::new).collect();
        f(&SystemHost, setup::is_linux().then_some(&dirs[..]))
    }
}
