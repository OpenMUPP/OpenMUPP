// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of openmupp::update::an3155 with the fake serial port of openmupp::update::an3155::fake. Port of
//! host/tests/test_an3155.py.

use flate2::read::GzDecoder;
use openmupp::image;
use openmupp::update::an3155::fake::{BOOTLOADER_SIZE, FLASH_SIZE, FakeBootloaderPort};
use openmupp::update::an3155::{self, *};
use std::io::Read;
use std::time::Duration;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../host/tests/data");

fn mini_image() -> Vec<u8> {
    let mut text = String::new();
    GzDecoder::new(std::fs::File::open(format!("{DATA}/mini-cmsis-dap-app-8k.hex.gz")).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    image::read_hex(&text, "mini-cmsis-dap-app-8k.hex")
        .unwrap()
        .data
}

/// Runs download with a fake sleep. Returns the result and the sleeps.
fn download(port: &mut FakeBootloaderPort, data: &[u8]) -> (Result<(), Error>, Vec<Duration>) {
    let mut sleeps = Vec::new();
    let result = an3155::download(port, data, |_, _| {}, |time| sleeps.push(time));
    (result, sleeps)
}

/// The error text of a failed download.
fn error_of(port: &mut FakeBootloaderPort, data: &[u8]) -> String {
    match download(port, data).0 {
        Err(Error::An3155(error)) => error.0,
        other => panic!("expected an An3155Error, got {other:?}"),
    }
}

#[test]
fn real_image() {
    let mut port = FakeBootloaderPort::new();
    let data = mini_image();
    let mut progress = Vec::new();
    an3155::download(
        &mut port,
        &data,
        |done, total| progress.push((done, total)),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        &port.flash[BOOTLOADER_SIZE..BOOTLOADER_SIZE + data.len()],
        &data[..]
    );
    assert!(port.started);
    assert_eq!(progress.last(), Some(&(2 * data.len(), 2 * data.len())));
    assert_eq!(progress.len(), 2 * data.len().div_ceil(256));
    // Only the pages under the image: not the bootloader, not the settings page
    assert_eq!(
        port.erased_pages,
        (8..8 + data.len().div_ceil(1024)).collect::<Vec<_>>()
    );
    assert!(
        port.flash[..BOOTLOADER_SIZE]
            .iter()
            .all(|&byte| byte == 0xAA)
    );
    assert!(
        port.flash[FLASH_SIZE - 1024..]
            .iter()
            .all(|&byte| byte == 0x55)
    );
    assert!(port.timeouts.contains(&ERASE_TIMEOUT));
}

#[test]
fn legacy_erase() {
    let mut port = FakeBootloaderPort::new().commands(&[0x00, 0x11, 0x21, 0x31, 0x43]);
    download(&mut port, &mini_image()).0.unwrap();
    assert!(port.started);
}

#[test]
fn legacy_erase_page_limit() {
    // An image above page 255 does not fit in the page bytes of the legacy erase
    let mut port = FakeBootloaderPort::new().commands(&[0x00, 0x11, 0x21, 0x31, 0x43]);
    let error = error_of(&mut port, &vec![0; 256 * 1024]);
    assert_eq!(
        error,
        "erase of pages 8-263: the legacy erase takes only pages 0-255"
    );
    assert!(port.erased_pages.is_empty());
}

#[test]
fn padding_to_words() {
    let mut port = FakeBootloaderPort::new();
    let error = error_of(&mut port, b"\x01\x02\x03\x04\x05");
    assert!(
        error.starts_with("Go: the bootloader refused it"),
        "{error}"
    );
    assert!(error.contains("header or the CRC"), "{error}");
    assert_eq!(
        &port.flash[BOOTLOADER_SIZE..BOOTLOADER_SIZE + 8],
        b"\x01\x02\x03\x04\x05\xff\xff\xff"
    );
}

#[test]
fn bad_crc_is_refused_by_go() {
    let mut port = FakeBootloaderPort::new();
    let mut data = mini_image();
    data[0x1000] ^= 1;
    let error = error_of(&mut port, &data);
    assert!(
        error.starts_with("Go: the bootloader refused it"),
        "{error}"
    );
    assert!(!port.started);
}

#[test]
fn write_protected_page() {
    let mut port = FakeBootloaderPort::new();
    port.protected_pages = vec![20];
    let error = error_of(&mut port, &mini_image());
    assert!(error.starts_with("erase of pages 8-52: "), "{error}");
    assert!(error.contains("write-protected"), "{error}");
    assert!(port.erased_pages.is_empty());
}

#[test]
fn read_back_differs() {
    let mut port = FakeBootloaderPort::new();
    port.corrupt_reads = true;
    let error = error_of(&mut port, &mini_image());
    assert!(error.contains("read-back at 0x08002000"), "{error}");
    assert!(!port.started);
}

#[test]
fn no_reply() {
    let mut port = FakeBootloaderPort::new();
    port.silent = true;
    let (result, sleeps) = download(&mut port, &mini_image());
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("no ACK to the synchronisation byte"),
        "{error}"
    );
    // It waits for the bootloader to drop a half command between the tries
    assert_eq!(sleeps, vec![COMMAND_TIMEOUT; SYNC_TRIES]);
}

#[test]
fn missing_commands() {
    let mut port = FakeBootloaderPort::new().commands(&[0x00, 0x11, 0x31, 0x44]);
    let error = error_of(&mut port, &mini_image());
    assert!(error.contains("does not have the commands"), "{error}");
}

#[test]
fn empty_image() {
    let error = error_of(&mut FakeBootloaderPort::new(), b"");
    assert!(error.contains("empty"), "{error}");
}

fn port_info(device: &str, serial_number: &str) -> PortInfo {
    PortInfo {
        device: device.to_owned(),
        vid: 0x0483,
        pid: 0x5740,
        serial_number: Some(serial_number.to_owned()),
        product: Some("Bootloader".to_owned()),
    }
}

#[test]
fn find_port_by_serial_number() {
    let ports = [
        port_info("/dev/ttyACM0", "A"),
        port_info("/dev/ttyACM1", "B"),
    ];
    assert_eq!(find_port(Some("B"), &ports).unwrap(), "/dev/ttyACM1");
}

#[test]
fn find_port_other_product_on_the_st_id() {
    let ports = [
        PortInfo {
            product: Some("STM32 Virtual ComPort".to_owned()),
            ..port_info("COM3", "SN1")
        },
        PortInfo {
            product: None,
            ..port_info("COM4", "SN1")
        },
    ];
    assert_eq!(find_port(None, &ports).unwrap(), "COM4");
}

#[test]
fn find_port_two_ports_need_the_serial_number() {
    let ports = [
        port_info("/dev/ttyACM0", "A"),
        port_info("/dev/ttyACM1", "B"),
    ];
    let error = find_port(None, &ports).unwrap_err().0;
    assert!(error.contains("give the serial number"), "{error}");
}

#[test]
fn find_port_no_port() {
    let ports = [PortInfo {
        vid: 0x1A86,
        pid: 0x7523,
        ..port_info("/dev/ttyUSB0", "SN1")
    }];
    assert_eq!(
        find_port(Some("X"), &ports).unwrap_err().0,
        "no openmupp-bootloader serial port (0483:5740, serial number X)"
    );
}
