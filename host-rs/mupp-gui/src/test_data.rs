// SPDX-License-Identifier: GPL-3.0-or-later
//! The fake probes of the tests, with the replies of the Python tests in `host/tests/test_mupp.py`, and the test
//! images.

use flate2::read::GzDecoder;
use openmupp::usb::fake::FakeDevice;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;

/// Format 1: app-8k, active CMSIS-DAP, Versaloon and CMSIS-DAP in the image. The USB ID of the device gives the
/// personality.
pub const IDENTITY_REPLY: &[u8] = b"\x01\x01\x01\x03\x09stlinkv21\x07v0.13.0";
/// Format 1: app-8k, active CMSIS-DAP, Versaloon, CMSIS-DAP and WCH-Link in the image.
pub const DAP_IDENTITY_REPLY: &[u8] = b"\x01\x01\x01\x07\x0aopenmuppv1\x07v0.16.0";

/// The replies of CMSIS-DAP firmware with all status commands: supply 3.3V, VTREF 3300 mV, UART single wire.
pub fn dap_replies() -> HashMap<Vec<u8>, Vec<u8>> {
    HashMap::from([
        (vec![0x00, 0x09], b"\x00\x08v0.12.0\x00".to_vec()),
        (vec![0x84], vec![0x84, 0, 1, 2, 1, 6, 1]),
        (vec![0x82, 0x02], vec![0x82, 0, 0xE4, 0x0C, 1]),
        (vec![0x81, 0x04], vec![0x81, 0, 2, 2, 1]),
        (vec![0x86, 0x02], vec![0x86, 0, 1]),
    ])
}

/// An OpenMUPP v1 with CMSIS-DAP firmware and the replies.
pub fn cmsis_dap_with(serial: &str, replies: HashMap<Vec<u8>, Vec<u8>>) -> FakeDevice {
    FakeDevice::new(0x1209, 0x0001)
        .product("OpenMUPP CMSIS-DAP")
        .serial(serial)
        .control_reply(DAP_IDENTITY_REPLY)
        .replies(replies)
}

/// An OpenMUPP v1 with CMSIS-DAP firmware and the [`dap_replies`].
pub fn cmsis_dap(serial: &str) -> FakeDevice {
    cmsis_dap_with(serial, dap_replies())
}

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../openmupp/tests/data");

/// The CMSIS-DAP app-8k image of OpenMUPP v1, for the [`openmupp::update::fake::World`] of "openmuppv1".
pub fn v1_image() -> Vec<u8> {
    let mut data = Vec::new();
    let file = std::fs::File::open(format!("{DATA}/openmuppv1-cmsis-dap-app-8k.bin.gz")).unwrap();
    GzDecoder::new(file).read_to_end(&mut data).unwrap();
    data
}

/// A temporary directory, removed at the end of the test.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(name: &str) -> TempDir {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir()
            .join(format!(
                "openmupp-gui-test-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ))
            .join(name);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

/// The image in a temporary directory with a space in its path, so that the recovery command must quote it.
pub fn image_file(data: &[u8]) -> (TempDir, String) {
    let dir = TempDir::new("image dir");
    let path = dir.0.join("openmupp-app-8k.bin");
    std::fs::write(&path, data).unwrap();
    let text = path.to_str().unwrap().to_owned();
    (dir, text)
}
