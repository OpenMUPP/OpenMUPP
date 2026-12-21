// SPDX-License-Identifier: GPL-3.0-or-later
//! The services of an update besides USB: the release API, the image cache, the serial ports and the sleep. The
//! tests give fakes, see [`crate::fake`].

use mupp::UpdateHost;
use openmupp::releases::GitHub;
use openmupp::update::{SerialPorts, Step, SystemPorts};
use openmupp::usb::ENUMERATION_TIMEOUT;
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
}
