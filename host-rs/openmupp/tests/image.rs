// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of openmupp::image with the real images of host/tests/data and damaged copies of them. Port of
//! host/tests/test_image.py. The expected texts are the texts of the Python image.check for the same images.

use flate2::read::GzDecoder;
use openmupp::image::{
    self, APP_8K, CRC_OFFSET, FLASH_BASE, HEADER_END, Header, Image, LENGTH_OFFSET, MAGIC_OFFSET,
};
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../host/tests/data");

/// Load the real image host/tests/data/<name>.gz: unpack it into a temporary file, load it, remove the file.
fn load_real(name: &str) -> Image {
    let mut data = Vec::new();
    GzDecoder::new(std::fs::File::open(Path::new(DATA).join(format!("{name}.gz"))).unwrap())
        .read_to_end(&mut data)
        .unwrap();
    let path =
        std::env::temp_dir().join(format!("openmupp-image-test-{}-{name}", std::process::id()));
    std::fs::write(&path, data).unwrap();
    let loaded = image::load(&path);
    std::fs::remove_file(&path).unwrap();
    loaded.unwrap()
}

static MINI: LazyLock<Image> = LazyLock::new(|| load_real("mini-cmsis-dap-app-8k.hex"));
static V1: LazyLock<Image> = LazyLock::new(|| load_real("openmuppv1-cmsis-dap-app-8k.bin"));
static CLONE: LazyLock<Image> =
    LazyLock::new(|| load_real("stlinkv2miniclone-cmsis-dap-app-8k.bin"));

/// Intel HEX text of data at start, as objcopy writes it.
fn to_hex(data: &[u8], start: u64) -> String {
    fn record(record_type: u8, address: u16, payload: &[u8]) -> String {
        let mut body = vec![payload.len() as u8];
        body.extend(address.to_be_bytes());
        body.push(record_type);
        body.extend(payload);
        let sum = body.iter().fold(0u8, |s, &b| s.wrapping_add(b));
        body.push(sum.wrapping_neg());
        format!(":{}", openmupp::probe::hex(&body).to_uppercase())
    }
    let mut lines = Vec::new();
    let mut upper = None;
    for (index, chunk) in data.chunks(16).enumerate() {
        let address = start + 16 * index as u64;
        if Some(address >> 16) != upper {
            upper = Some(address >> 16);
            lines.push(record(0x04, 0, &((address >> 16) as u16).to_be_bytes()));
        }
        lines.push(record(0x00, address as u16, chunk));
    }
    lines.push(record(0x01, 0, &[]));
    lines.join("\n") + "\n"
}

fn with_word(data: &[u8], offset: usize, value: u32) -> Vec<u8> {
    let mut data = data.to_vec();
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    data
}

/// data with a correct length and CRC in the header.
fn restamp(data: &[u8]) -> Vec<u8> {
    let data = with_word(data, LENGTH_OFFSET, data.len() as u32);
    with_word(&data, CRC_OFFSET, image::image_crc(&data))
}

fn bin(data: Vec<u8>) -> Image {
    Image {
        data,
        start_address: None,
    }
}

fn check(image: &Image, board: &str) -> Result<Header, String> {
    image::check(image, board, APP_8K).map_err(|e| e.0)
}

fn read_hex(text: &str) -> Result<Image, String> {
    image::read_hex(text, "<hex>").map_err(|e| e.0)
}

#[test]
fn mini_hex() {
    assert_eq!(MINI.start_address, Some(0x0800_2000));
    assert_eq!(
        check(&MINI, "mini"),
        Ok(Header {
            length: 45488,
            crc: 2699917891
        })
    );
    assert_eq!(MINI.data.len(), 45488);
}

#[test]
fn openmuppv1_bin() {
    assert_eq!(V1.start_address, None);
    assert_eq!(
        check(&V1, "openmuppv1"),
        Ok(Header {
            length: 135204,
            crc: 1434881345
        })
    );
    assert_eq!(V1.data.len(), 135204);
}

#[test]
fn stlinkv2miniclone_bin() {
    // A data byte 0x07 is directly before the board name (issue #309)
    let has = |text: &[u8]| CLONE.data.windows(text.len()).any(|w| w == text);
    assert!(has(b"\x07stlinkv2miniclone\0"));
    assert!(!has(b"\0stlinkv2miniclone\0"));
    let header = check(&CLONE, "stlinkv2miniclone").unwrap();
    assert_eq!(header.length as usize, CLONE.data.len());
}

#[test]
fn ch32_hex_at_the_flash_alias() {
    // The CH32 images link at 0x00002000, the alias of 0x08002000
    let loaded = read_hex(&to_hex(&V1.data, 0x0000_2000)).unwrap();
    assert_eq!(
        loaded,
        Image {
            data: V1.data.clone(),
            start_address: Some(0x0800_2000)
        }
    );
    check(&loaded, "openmuppv1").unwrap();
}

#[test]
fn bad_crc() {
    let mut data = MINI.data.clone();
    data[0x1000] ^= 0x01;
    assert_eq!(
        check(&bin(data), "mini"),
        Err("not a valid app-8k image for mini: the CRC is 0xA0ED7A43, expected 0xDE625430".into())
    );
}

#[test]
fn bad_length() {
    let length = MINI.data.len() as u32;
    let too_long = with_word(&MINI.data, LENGTH_OFFSET, length + 4);
    assert_eq!(
        check(&bin(too_long), "mini"),
        Err("not a valid app-8k image for mini: the length 45492 in the header is not between 64 and 45488 bytes".into())
    );
    let odd = with_word(&MINI.data, LENGTH_OFFSET, length - 2);
    assert_eq!(
        check(&bin(odd), "mini"),
        Err(
            "not a valid app-8k image for mini: the length 45486 in the header is not a multiple of 4"
                .into()
        )
    );
    // A shorter length gives another CRC range
    let shorter = with_word(&V1.data, LENGTH_OFFSET, V1.data.len() as u32 - 4);
    assert_eq!(
        check(&bin(shorter), "openmuppv1"),
        Err(
            "not a valid app-8k image for openmuppv1: the CRC is 0x55868D41, expected 0xA6B0D319"
                .into()
        )
    );
}

#[test]
fn no_header() {
    let mut data = MINI.data.clone();
    data[MAGIC_OFFSET..HEADER_END].fill(0);
    assert_eq!(
        check(&bin(data), "mini"),
        Err("not a valid app-8k image for mini: no application image header: the magic is 0x00000000, not 0x314C5356 (a standalone image?)".into())
    );
}

#[test]
fn short_image() {
    assert_eq!(
        check(&bin(vec![0; 60]), "mini"),
        Err("not a valid app-8k image for mini: the image is shorter than 64 bytes".into())
    );
}

#[test]
fn standalone_hex() {
    let standalone = read_hex(&to_hex(&MINI.data, FLASH_BASE)).unwrap();
    assert_eq!(
        check(&standalone, "mini"),
        Err("the image starts at 0x08000000, the app-8k image of mini starts at 0x08002000 (a standalone image?)".into())
    );
}

#[test]
fn standalone_image_type() {
    assert_eq!(
        image::check(&MINI, "mini", "standalone").map_err(|e| e.0),
        Err("the updater writes only app-8k images, not standalone images. Write a standalone image with a debug probe".into())
    );
}

#[test]
fn image_of_another_board() {
    assert_eq!(
        check(&V1, "mini"),
        Err(
            "the image is 135204 bytes, the limit of the app-8k image of mini is 57344 bytes"
                .into()
        )
    );
    assert_eq!(
        check(&bin(MINI.data.clone()), "openmuppv1"),
        Err("not a valid app-8k image for openmuppv1: word 0 (0x20005000) is not a jump into the image behind the header".into())
    );
}

#[test]
fn riscv_word_0_is_not_a_jump() {
    let mut data = V1.data.clone();
    data[..4].fill(0);
    assert_eq!(
        check(&bin(restamp(&data)), "openmuppv1"),
        Err("not a valid app-8k image for openmuppv1: word 0 (0x00000000) is not a jump into the image behind the header".into())
    );
}

#[test]
fn bad_vectors() {
    let data = with_word(&MINI.data, 0, 0x3000_0000);
    let data = with_word(&data, 4, 0x0800_2000);
    assert_eq!(
        check(&bin(restamp(&data)), "mini"),
        Err("not a valid app-8k image for mini: the initial SP 0x30000000 is not in RAM; the reset vector 0x08002000 is not odd or not inside the image".into())
    );
}

#[test]
fn size_limit() {
    let limit = image::target("mini", APP_8K).unwrap().max_size;
    let mut padded = MINI.data.clone();
    padded.resize(limit, 0xFF);
    let padded = restamp(&padded);
    assert_eq!(
        check(&bin(padded.clone()), "mini"),
        Ok(Header {
            length: 57344,
            crc: 2112448131
        })
    );
    let mut longer = padded;
    longer.extend([0xFF; 4]);
    assert_eq!(
        check(&bin(restamp(&longer)), "mini"),
        Err(
            "the image is 57348 bytes, the limit of the app-8k image of mini is 57344 bytes".into()
        )
    );
}

#[test]
fn app_32k_link() {
    // The flash vectors of an app-32k link point 0x6000 further
    let mut data = MINI.data.clone();
    for offset in (4..0x130).step_by(4) {
        let vector = u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
        if (0x0800_0000..0x0801_0000).contains(&vector) {
            data = with_word(&data, offset, vector + 0x6000);
        }
    }
    assert_eq!(
        check(&bin(restamp(&data)), "mini"),
        Err("not a valid app-8k image for mini: the reset vector 0x08008C8D points into the app-32k area (an app-32k image?)".into())
    );
}

#[test]
fn image_of_another_stm32f1_board() {
    // The STM32F1 boards have the same start address and size limit
    assert_eq!(
        check(&MINI, "stlinkv21"),
        Err("the image is not for stlinkv21: it does not have the board name 'stlinkv21'".into())
    );
    let mut data = MINI.data.clone();
    // The C string and the copy in the identity reply
    for _ in 0..2 {
        let at = data.windows(4).position(|w| w == b"mini").unwrap();
        data[at..at + 4].copy_from_slice(b"xxxx");
    }
    let renamed = Image {
        data: restamp(&data),
        start_address: Some(0x0800_2000),
    };
    assert_eq!(
        check(&renamed, "mini"),
        Err("the image is not for mini: it does not have the board name 'mini'".into())
    );
}

#[test]
fn board_name_in_a_longer_text() {
    assert_eq!(
        check(&CLONE, "stlinkv21"),
        Err("the image is not for stlinkv21: it does not have the board name 'stlinkv21'".into())
    );
    // "mini" is a part of "stlinkv2miniclone"
    let refused =
        Err("the image is not for mini: it does not have the board name 'mini'".to_string());
    assert_eq!(check(&CLONE, "mini"), refused);
    for text in [b"xmini\0\0\0", b"\0minix\0\0"] {
        let data = [&CLONE.data[..], text].concat();
        assert_eq!(check(&bin(restamp(&data)), "mini"), refused);
    }
}

#[test]
fn unknown_board() {
    assert_eq!(
        check(&MINI, "weacth523"),
        Err("the updater does not know the board 'weacth523'. Boards: mini, otheruse, stlinkv21, stlinkv2miniclone, openmuppv1".into())
    );
    assert_eq!(
        check(&MINI, "it's"),
        Err("the updater does not know the board \"it's\". Boards: mini, otheruse, stlinkv21, stlinkv2miniclone, openmuppv1".into())
    );
}

#[test]
fn limits_of_cmake() {
    // The app-8k area of the bootloader: flash - 8 KB bootloader
    assert_eq!(
        image::target("openmuppv1", APP_8K).unwrap().max_size,
        248 * 1024
    );
    assert_eq!(
        image::target("stlinkv21", APP_8K).unwrap().max_size,
        56 * 1024
    );
}

#[test]
fn crc_vectors_of_the_bootloader() {
    // openmupp-bootloader/tests/vectors/crc32-stm32.txt
    for (crc, data) in [
        (0xffffffff, &[][..]),
        (0xdf8a8a2b, &[0x78, 0x56, 0x34, 0x12][..]),
        (0xc704dd7b, &[0, 0, 0, 0][..]),
        (
            0x7d24a31b,
            &[0x78, 0x56, 0x34, 0x12, 0xf0, 0xde, 0xbc, 0x9a][..],
        ),
        (0xfefc54f9, &b"12345678"[..]),
    ] {
        assert_eq!(image::crc32_stm32(data), crc, "{data:02x?}");
    }
}

/// The hex text without its end record.
fn without_end(text: String) -> String {
    text.replace(":00000001FF\n", "")
}

#[test]
fn hex_gap_is_erased_flash() {
    let text = without_end(to_hex(&[1, 2, 3, 4], 0x0800_2000)) + &to_hex(&[5], 0x0800_2008);
    assert_eq!(
        read_hex(&text),
        Ok(Image {
            data: vec![1, 2, 3, 4, 0xFF, 0xFF, 0xFF, 0xFF, 5],
            start_address: Some(0x0800_2000)
        })
    );
}

#[test]
fn hex_errors() {
    let small = to_hex(&[1, 2, 3, 4], 0x0800_2000);
    for (text, error) in [
        (
            "hello\n".to_string(),
            "<hex> line 1: not an Intel HEX record",
        ),
        (
            small.replace("01020304", "01020305"),
            "<hex> line 2: bad checksum",
        ),
        (without_end(small.clone()), "<hex>: no end-of-file record"),
        (
            without_end(small.clone()) + &to_hex(&[5], 0x0800_2002),
            "<hex>: the data at 0x08002002 overlaps other data",
        ),
        (":00000001FF\n".into(), "<hex>: no data"),
        (
            ":0100000001FE\n:0100000001FE\n:00000001FF\n".into(),
            "<hex> line 2: the address 0x00000000 has data two times",
        ),
        (
            ":00000006FA\n:00000001FF\n".into(),
            "<hex> line 1: unknown record type 0x06",
        ),
        (":0000\n".into(), "<hex> line 1: the record length is wrong"),
        (
            ":020000040000FA\n:0100000001FE\n:020000040200F8\n:0100000001FE\n:00000001FF\n".into(),
            "<hex>: the data is from 0x00000000 to 0x02000001, too far apart for one image",
        ),
        (
            ":06000004FFFFFFFFFFFFFC\n:01FFFF000100\n:00000001FF\n".into(),
            "<hex> line 2: the address is too large",
        ),
        (
            format!(
                ":06000004FFFFFFFFFFFFFC\n:10FF0000{ones}E1\n:10FFF000{ones}F1\n:00000001FF\n",
                ones = "01".repeat(16)
            ),
            "<hex> line 3: the address is too large",
        ),
    ] {
        assert_eq!(read_hex(&text), Err(error.to_string()), "{text}");
    }
}

#[test]
fn hex_lines_as_python() {
    // Python bytes.fromhex() allows whitespace between the bytes, str.splitlines() splits also at \x0c, and the
    // lines after the end record are not read.
    let text = ":01 0000 00 01 FE\x0c\r\n  \n:00000001FF\ngarbage\n";
    assert_eq!(
        read_hex(text),
        Ok(Image {
            data: vec![1],
            start_address: Some(FLASH_BASE)
        })
    );
    assert_eq!(
        read_hex("\n\x1c:0\n"),
        Err("<hex> line 3: not an Intel HEX record".into())
    );
}

#[test]
fn other_extension() {
    assert_eq!(
        image::load(Path::new("firmware.elf"))
            .unwrap_err()
            .to_string(),
        "firmware.elf: use a .bin or a .hex file"
    );
}
