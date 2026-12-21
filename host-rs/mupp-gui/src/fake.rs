// SPDX-License-Identifier: GPL-3.0-or-later
//! Fake [`Services`] for the tests: the fake release API, fake serial ports, no sleep, and a hold that stops an
//! update in its write.
// Without the tests, the feature builds the fakes for nothing but a check
#![cfg_attr(not(test), allow(dead_code))]

use crate::services::{Progress, Services};
use mupp::UpdateHost;
use openmupp::releases::fake::FakeGitHub;
use openmupp::update::SerialPorts;
use openmupp::update::an3155::PortInfo;
use openmupp::update::an3155::fake::FakeBootloaderPort;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// No serial ports.
#[derive(Clone)]
pub struct NoPorts;

impl SerialPorts for NoPorts {
    type Port = FakeBootloaderPort;

    fn ports(&mut self) -> Vec<PortInfo> {
        Vec::new()
    }

    fn open(&mut self, _device: &str) -> io::Result<FakeBootloaderPort> {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// The fake services. Each update gets a clone of the ports.
pub struct FakeServices<P> {
    pub github: FakeGitHub,
    /// The cache directory of the release images. None: the standard directory, so give one for "update latest".
    pub cache: Option<PathBuf>,
    pub ports: P,
    /// While true, each sleep of the update waits: the DFU writer sleeps after each block.
    pub hold: Arc<AtomicBool>,
}

impl<P> FakeServices<P> {
    pub fn with_ports(ports: P) -> FakeServices<P> {
        FakeServices {
            github: FakeGitHub::standard(),
            cache: None,
            ports,
            hold: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl FakeServices<NoPorts> {
    pub fn new() -> FakeServices<NoPorts> {
        FakeServices::with_ports(NoPorts)
    }
}

impl<P: SerialPorts + Clone + Send + 'static> Services for FakeServices<P> {
    type Ports = P;

    fn with_host<R>(
        &mut self,
        progress: Progress<'_>,
        f: impl FnOnce(UpdateHost<'_, P>) -> R,
    ) -> R {
        let hold = self.hold.clone();
        let mut sleep = move |_| {
            while hold.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        f(UpdateHost {
            releases: &self.github,
            cache: self.cache.clone(),
            ports: self.ports.clone(),
            sleep: &mut sleep,
            tty: false,
            progress: Some(progress),
        })
    }

    fn timeout(&self) -> Duration {
        Duration::from_millis(100)
    }
}
