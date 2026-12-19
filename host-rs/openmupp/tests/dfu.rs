// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of openmupp::update::dfu with the fake DFU bootloader of openmupp::update::dfu::fake. Port of
//! host/tests/test_dfu.py.

use flate2::read::GzDecoder;
use openmupp::image::{self, CRC_OFFSET, LENGTH_OFFSET, MAGIC, MAGIC_OFFSET};
use openmupp::update::dfu::fake::{AREA, FakeDfuBootloader as Fake};
use openmupp::update::dfu::{self, *};
use openmupp::usb::UsbError;
use openmupp::usb::fake::{Call, FakeDevice};
use std::io::Read;
use std::time::Duration;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../host/tests/data");

fn real_image() -> Vec<u8> {
    let mut data = Vec::new();
    GzDecoder::new(
        std::fs::File::open(format!("{DATA}/openmuppv1-cmsis-dap-app-8k.bin.gz")).unwrap(),
    )
    .read_to_end(&mut data)
    .unwrap();
    data
}

/// A small valid RISC-V image: word 0 jumps behind the header.
fn stamped(size: usize) -> Vec<u8> {
    let mut data = vec![0; size];
    let mut put = |offset: usize, value: u32| {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    };
    put(0, 0x0000_006F | (0x40 >> 1) << 21); // j +0x40
    put(LENGTH_OFFSET, size as u32);
    put(MAGIC_OFFSET, MAGIC);
    let crc = image::image_crc(&data);
    data[CRC_OFFSET..CRC_OFFSET + 4].copy_from_slice(&crc.to_le_bytes());
    data
}

#[test]
fn real_image_is_written() {
    let fake = Fake::idle();
    let data = real_image();
    let mut progress = Vec::new();
    let mut sleeps = Vec::new();
    dfu::download(
        &mut fake.device.clone(),
        &data,
        |done, total| progress.push((done, total)),
        |d| sleeps.push(d),
    )
    .unwrap();
    assert_eq!(fake.boot().flash[..data.len()], data);
    assert!(fake.boot().start_pending);
    assert_eq!(progress.last(), Some(&(data.len(), data.len())));
    assert_eq!(progress.len(), data.len().div_ceil(TRANSFER_SIZE));
    // The DFU download claims interface 0, not the interface of OUT_ENDPOINT
    let claims: Vec<Call> = fake
        .device
        .calls()
        .into_iter()
        .filter(|call| matches!(call, Call::Claim(_) | Call::Release(_)))
        .collect();
    assert_eq!(claims, [Call::Claim(0), Call::Release(0)]);
    // bwPollTimeout of the device
    assert!(!sleeps.is_empty());
    assert!(sleeps.iter().all(|&d| d == Duration::from_millis(5)));
}

#[test]
fn blocks_and_the_end() {
    let fake = Fake::idle();
    fake.download(&stamped(2 * TRANSFER_SIZE)).0.unwrap();
    let dnloads: Vec<(u16, Option<usize>)> = fake
        .requests()
        .into_iter()
        .filter(|&(_, request, _, _)| request == DNLOAD)
        .map(|(_, _, value, length)| (value, length))
        .collect();
    assert_eq!(dnloads, [(0, Some(1024)), (1, Some(1024)), (2, Some(0))]);
}

#[test]
fn short_last_block() {
    let fake = Fake::idle();
    let data = stamped(TRANSFER_SIZE + 64);
    fake.download(&data).0.unwrap();
    assert_eq!(fake.boot().flash[..data.len()], data);
}

#[test]
fn errverify() {
    let fake = Fake::idle();
    let mut data = real_image();
    data[0x1000] ^= 1;
    let error = fake.dfu_error(&data);
    assert_eq!(error.status, Some(STATUS_VERIFY));
    assert_eq!(error.state, Some(STATE_ERROR));
    assert!(error.message.contains("the bootloader refused the image"));
    assert!(error.message.contains("errVERIFY"));
    assert!(!fake.boot().start_pending);
}

#[test]
fn image_larger_than_the_area() {
    let fake = Fake::idle();
    let error = fake.dfu_error(&vec![0; AREA + 4]);
    assert!(error.message.starts_with("block 248 (offset 0x3E000): "));
    assert!(error.message.contains("errADDRESS"));
}

#[test]
fn clears_an_old_error() {
    // For example the errVERIFY of the last download
    let fake = Fake::new(STATE_ERROR, STATUS_VERIFY);
    fake.download(&stamped(256)).0.unwrap();
    assert!(
        fake.requests()
            .contains(&(REQUEST_OUT, CLRSTATUS, 0, Some(0)))
    );
    assert!(fake.boot().start_pending);
}

#[test]
fn aborts_an_old_download() {
    let fake = Fake::new(STATE_DNLOAD_IDLE, 0);
    fake.download(&stamped(256)).0.unwrap();
    assert!(fake.requests().contains(&(REQUEST_OUT, ABORT, 0, Some(0))));
}

#[test]
fn no_getstatus_before_the_download() {
    // GETSTATUS in dfuIDLE after a valid manifestation starts the application
    let fake = Fake::idle();
    fake.download(&stamped(256)).0.unwrap();
    assert_eq!(fake.requests()[0].1, GETSTATE);
}

#[test]
fn sets_the_configuration() {
    let fake = Fake::on(
        FakeDevice::new(0x1209, 0x0001).unconfigured(),
        STATE_IDLE,
        0,
    );
    fake.download(&stamped(256)).0.unwrap();
    assert!(fake.device.calls().contains(&Call::SetConfiguration(1)));
    assert!(fake.boot().start_pending);
}

#[test]
fn keeps_the_configuration() {
    let fake = Fake::idle();
    fake.download(&stamped(256)).0.unwrap();
    assert!(!fake.device.calls().contains(&Call::SetConfiguration(1)));
}

#[test]
fn busy_device() {
    let fake = Fake::idle();
    fake.boot().stuck = true;
    let error = fake.dfu_error(&stamped(256));
    assert!(
        error
            .message
            .ends_with("still busy after 1000 status requests"),
        "{error}"
    );
}

#[test]
fn usb_error_is_returned() {
    let fake = Fake::idle();
    let device = fake.device.clone().control_error(UsbError::NoDevice);
    let result = dfu::download(&mut device.clone(), &stamped(256), |_, _| {}, |_| {});
    assert_eq!(result, Err(dfu::Error::Usb(UsbError::NoDevice)));
}

#[test]
fn image_with_too_many_blocks() {
    // wValue holds the block number: the writer refuses the image before the configuration and the claim
    let fake = Fake::idle();
    let error = fake.dfu_error(&vec![0; 65535 * TRANSFER_SIZE + 1]);
    assert!(error.message.contains("too large"), "{error}");
    assert!(fake.device.calls().is_empty());
    // The largest image that fits reaches the device, which refuses block 248
    let error = fake.dfu_error(&vec![0; 65535 * TRANSFER_SIZE]);
    assert!(error.message.contains("errADDRESS"), "{error}");
}

#[test]
fn empty_image() {
    let error = Fake::idle().dfu_error(&[]);
    assert!(error.message.contains("empty"));
}

#[test]
fn status_texts() {
    assert_eq!(
        status_text(0x08),
        "the image is larger than the application area (errADDRESS)"
    );
    assert_eq!(status_text(0x42), "unknown status (status 0x42)");
    assert_eq!(state_name(STATE_ERROR), "dfuERROR");
    assert_eq!(state_name(42), "state 42");
}
