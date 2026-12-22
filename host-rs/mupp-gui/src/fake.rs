// SPDX-License-Identifier: GPL-3.0-or-later
//! Fake [`Services`] for the tests: the fake release API, fake serial ports, no sleep, a fake installation of the udev
//! rules, and a hold that stops an update in its write or the installation in its password dialog.
// Without the tests, the feature builds the fakes for nothing but a check
#![cfg_attr(not(test), allow(dead_code))]

use crate::services::{Progress, Services};
use mupp::UpdateHost;
use openmupp::releases::fake::FakeGitHub;
use openmupp::setup::{InstallHost, RULE_FILES};
use openmupp::update::SerialPorts;
use openmupp::update::an3155::PortInfo;
use openmupp::update::an3155::fake::FakeBootloaderPort;
use std::io;
use std::path::{Path, PathBuf};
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

/// The installation of a user with pkexec. The installation needs no root: it writes the rule files of the package to
/// the rule directory.
pub struct FakeInstall {
    /// The udev rule directory of the check. None: a system without udev.
    pub rules_dir: Option<PathBuf>,
    /// The exit code of pkexec: 0, or for example 126 for a cancelled password dialog.
    pub code: i32,
    /// While true, pkexec waits, as for the answer to its password dialog.
    hold: Arc<AtomicBool>,
}

impl InstallHost for FakeInstall {
    fn euid(&self) -> Option<u32> {
        Some(1000)
    }

    fn has_pkexec(&self) -> bool {
        true
    }

    fn run(&self, _argv: &[&str]) -> io::Result<Option<i32>> {
        while self.hold.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        if let (0, Some(directory)) = (self.code, &self.rules_dir) {
            for (name, content) in RULE_FILES {
                std::fs::write(directory.join(name), content)?;
            }
        }
        Ok(Some(self.code))
    }
}

/// The fake services. Each update gets a clone of the ports.
pub struct FakeServices<P> {
    pub github: FakeGitHub,
    /// The cache directory of the release images. None: the standard directory, so give one for "update latest".
    pub cache: Option<PathBuf>,
    pub ports: P,
    pub install: FakeInstall,
    /// While true, each sleep of the update waits (the DFU writer sleeps after each block), and the installation of
    /// the udev rules waits.
    pub hold: Arc<AtomicBool>,
}

impl<P> FakeServices<P> {
    pub fn with_ports(ports: P) -> FakeServices<P> {
        let hold = Arc::new(AtomicBool::new(false));
        FakeServices {
            github: FakeGitHub::standard(),
            cache: None,
            ports,
            install: FakeInstall {
                rules_dir: None,
                code: 0,
                hold: hold.clone(),
            },
            hold,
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

    fn with_setup<R>(&mut self, f: impl FnOnce(&dyn InstallHost, Option<&[&Path]>) -> R) -> R {
        let dirs: Option<Vec<&Path>> = self.install.rules_dir.as_deref().map(|dir| vec![dir]);
        f(&self.install, dirs.as_deref())
    }
}
