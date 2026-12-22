// SPDX-License-Identifier: GPL-3.0-or-later
//! Firmware images for the updater: load a .bin or .hex file, and check it. Port of
//! `host/src/openmupp/image.py`.
//!
//! [`check`] accepts only an image that the bootloader of the board starts: an app-8k image with the application
//! image header of openmupp-bootloader, in the size limit of the board. The header is at offset 0x1C of the image:
//!
//! ```text
//! 0x1C  magic 0x314C5356 ("VSL1")
//! 0x20  image length in bytes, a multiple of 4, from the application start
//! 0x24  CRC32 of the image (STM32F1 CRC unit, header words count as zero)
//! 0x28  reserved, 0
//! ```
//!
//! The rules are the rules of "mupp-stamp-image.py --check" in dependencies/openmupp-bootloader/tools. The terms
//! (image type, start address, size) are the terms of the release manifest.json (docs/development.md, "Release").

use crate::probe::ascii_text;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

pub const FLASH_BASE: u64 = 0x0800_0000;
/// The start of the app-32k image (CMakeLists.txt, MUPP_APP_OFFSET_app-32k).
pub const APP_32K_START: u64 = FLASH_BASE + 0x8000;
pub const APP_8K: &str = "app-8k";

pub const MAGIC: u32 = 0x314C_5356;
pub const MAGIC_OFFSET: usize = 0x1C;
pub const LENGTH_OFFSET: usize = 0x20;
pub const CRC_OFFSET: usize = 0x24;
pub const RESERVED_OFFSET: usize = 0x28;
pub const HEADER_END: usize = RESERVED_OFFSET + 4;
pub const MIN_LENGTH: usize = 64;
/// The Cortex-M3 initial SP must point into the 20 KB RAM of the STM32F103x8.
pub const RAM_START: u32 = 0x2000_0000;
pub const RAM_SIZE: u32 = 20 * 1024;
pub const CRC_POLY: u32 = 0x04C1_1DB7;
/// A .hex file with data further apart is not one application image, for example an image with option bytes.
pub const MAX_HEX_SPAN: u64 = 16 * 1024 * 1024;

/// An image that the updater refuses, or a bad image file. The text is for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageError(pub String);

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImageError {}

/// An error of [`load`]: the file cannot be read, or it is not an image file.
#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    Image(ImageError),
}

impl From<std::io::Error> for LoadError {
    fn from(error: std::io::Error) -> LoadError {
        LoadError::Io(error)
    }
}

impl From<ImageError> for LoadError {
    fn from(error: ImageError) -> LoadError {
        LoadError::Image(error)
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(error) => error.fmt(f),
            LoadError::Image(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

/// The check of word 0 of an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    CortexM3,
    RiscV,
}

/// Where the bootloader of a board writes an image of one image type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub board: &'static str,
    pub image_type: &'static str,
    pub start_address: u64,
    pub max_size: usize,
    pub arch: Arch,
}

/// The flash behind the 8 KB bootloader, as the bootloader checks it. The build keeps an image with a settings page
/// out of that page itself.
const fn app_8k_limit(flash: usize) -> usize {
    flash - 8 * 1024
}

const STM32F1_LIMIT: usize = app_8k_limit(64 * 1024);

const fn app_8k(board: &'static str, max_size: usize, arch: Arch) -> Target {
    Target {
        board,
        image_type: APP_8K,
        start_address: FLASH_BASE + 0x2000,
        max_size,
        arch,
    }
}

/// The boards with openmupp-bootloader (cmake/Boards.cmake). The CH32V307 image links into the first 256 KB of the
/// flash.
pub const TARGETS: &[Target] = &[
    app_8k("mini", STM32F1_LIMIT, Arch::CortexM3),
    app_8k("otheruse", STM32F1_LIMIT, Arch::CortexM3),
    app_8k("stlinkv21", STM32F1_LIMIT, Arch::CortexM3),
    app_8k("stlinkv2miniclone", STM32F1_LIMIT, Arch::CortexM3),
    app_8k("openmuppv1", app_8k_limit(256 * 1024), Arch::RiscV),
];

/// The bytes of an image file, from its first address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub data: Vec<u8>,
    /// The first address of a .hex file in the 0x08000000 flash window, None for a .bin file.
    pub start_address: Option<u64>,
}

/// The length and the CRC of the header of a valid image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub length: u32,
    pub crc: u32,
}

/// The text as Python `repr()` shows it. Limit: other control characters stay as they are, Python shows them as
/// escapes. That is sufficient for a board name; write a full port if a message needs exact escapes.
pub(crate) fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// The Target of a board and an image type.
pub fn target(board: &str, image_type: &str) -> Result<&'static Target, ImageError> {
    if image_type != APP_8K {
        return Err(ImageError(format!(
            "the updater writes only {APP_8K} images, not {image_type} images. Write a standalone image with a debug probe"
        )));
    }
    TARGETS.iter().find(|t| t.board == board).ok_or_else(|| {
        let boards: Vec<&str> = TARGETS.iter().map(|t| t.board).collect();
        ImageError(format!(
            "the updater does not know the board {}. Boards: {}",
            py_repr(board),
            boards.join(", ")
        ))
    })
}

/// Read a .bin or a .hex file.
pub fn load(path: &Path) -> Result<Image, LoadError> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if extension.eq_ignore_ascii_case("bin") {
        return Ok(Image {
            data: std::fs::read(path)?,
            start_address: None,
        });
    }
    if extension.eq_ignore_ascii_case("hex") {
        // As Python reads it: ASCII, with U+FFFD for each other byte
        let text = ascii_text(&std::fs::read(path)?);
        return Ok(read_hex(&text, &path.display().to_string())?);
    }
    Err(ImageError(format!("{}: use a .bin or a .hex file", path.display())).into())
}

/// The address in the flash window at 0x08000000.
///
/// The CH32 images link at the flash alias 0x00002000, the bootloader and the manifest use 0x08002000
/// (tools/make_release_manifest.py).
pub fn flash_address(address: u64) -> u64 {
    if address >= FLASH_BASE {
        address
    } else {
        FLASH_BASE + address
    }
}

/// The lines of the text, as Python `str.splitlines()` splits them.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some(end) = rest.find(|c| {
            matches!(
                c,
                '\n' | '\r'
                    | '\x0b'
                    | '\x0c'
                    | '\x1c'
                    | '\x1d'
                    | '\x1e'
                    | '\u{85}'
                    | '\u{2028}'
                    | '\u{2029}'
            )
        }) else {
            lines.push(rest);
            break;
        };
        lines.push(&rest[..end]);
        let separator = if rest[end..].starts_with("\r\n") {
            2
        } else {
            rest[end..].chars().next().map_or(1, char::len_utf8)
        };
        rest = &rest[end + separator..];
    }
    lines
}

/// The bytes of the hexadecimal digits, as Python `bytes.fromhex()`: ASCII whitespace between the bytes is allowed.
fn from_hex(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c') {
            continue;
        }
        let high = c.to_digit(16)?;
        let low = chars.next()?.to_digit(16)?;
        bytes.push((high << 4 | low) as u8);
    }
    Some(bytes)
}

/// The value of the big-endian bytes shifted left, or None when it does not fit in a u64.
fn shifted_value(bytes: &[u8], shift: u32) -> Option<u64> {
    let value = bytes.iter().try_fold(0u64, |value, &b| {
        value.checked_mul(256)?.checked_add(u64::from(b))
    })?;
    value.checked_shl(shift).filter(|v| v >> shift == value)
}

/// The Image of the Intel HEX text. Gaps are 0xFF, as erased flash.
pub fn read_hex(text: &str, name: &str) -> Result<Image, ImageError> {
    let mut upper = 0u64;
    let mut chunks: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
    let mut ended = false;
    for (index, line) in split_lines(text).into_iter().enumerate() {
        // Python str.strip(): Unicode whitespace and the separators 0x1C to 0x1F
        let line = line.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c));
        if line.is_empty() {
            continue;
        }
        let at = format!("{name} line {}", index + 1);
        let record = line
            .strip_prefix(':')
            .and_then(from_hex)
            .ok_or_else(|| ImageError(format!("{at}: not an Intel HEX record")))?;
        if record.len() < 5 || record.len() != usize::from(record[0]) + 5 {
            return Err(ImageError(format!("{at}: the record length is wrong")));
        }
        if record.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)) != 0 {
            return Err(ImageError(format!("{at}: bad checksum")));
        }
        let (record_type, payload) = (record[3], &record[4..record.len() - 1]);
        // Limit: Python takes addresses of any size; an address above 64 bits is an error here.
        let too_large = || ImageError(format!("{at}: the address is too large"));
        match record_type {
            0x00 => {
                let address = upper
                    .checked_add(u64::from(u16::from_be_bytes([record[1], record[2]])))
                    .ok_or_else(too_large)?;
                // The end of the record must fit too: the span and the copy below add the length.
                address
                    .checked_add(payload.len() as u64)
                    .ok_or_else(too_large)?;
                if chunks.contains_key(&address) {
                    return Err(ImageError(format!(
                        "{at}: the address 0x{address:08X} has data two times"
                    )));
                }
                chunks.insert(address, payload.to_vec());
            }
            0x01 => {
                ended = true;
                break;
            }
            0x02 => upper = shifted_value(payload, 4).ok_or_else(too_large)?,
            0x04 => upper = shifted_value(payload, 16).ok_or_else(too_large)?,
            0x03 | 0x05 => {} // start address records: not used
            _ => {
                return Err(ImageError(format!(
                    "{at}: unknown record type 0x{record_type:02X}"
                )));
            }
        }
    }
    if !ended {
        // A file without the end record can be cut off, for example by a failed download.
        return Err(ImageError(format!("{name}: no end-of-file record")));
    }
    chunks.retain(|_, payload| !payload.is_empty());
    let (Some(&start), Some(end)) = (
        chunks.keys().next(),
        chunks.iter().map(|(a, p)| a + p.len() as u64).max(),
    ) else {
        return Err(ImageError(format!("{name}: no data")));
    };
    if end - start > MAX_HEX_SPAN {
        return Err(ImageError(format!(
            "{name}: the data is from 0x{start:08X} to 0x{end:08X}, too far apart for one image"
        )));
    }
    let mut data = vec![0xFF; (end - start) as usize];
    // The chunks are in address order: a chunk overlaps when it starts before the end of the data so far.
    let mut filled_end = start;
    for (address, payload) in &chunks {
        if *address < filled_end {
            return Err(ImageError(format!(
                "{name}: the data at 0x{address:08X} overlaps other data"
            )));
        }
        let offset = (address - start) as usize;
        data[offset..offset + payload.len()].copy_from_slice(payload);
        filled_end = address + payload.len() as u64;
    }
    Ok(Image {
        data,
        start_address: Some(flash_address(start)),
    })
}

const fn make_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ CRC_POLY
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = make_crc_table();

/// CRC of the STM32F1 CRC unit (CRC-32/MPEG-2 on 32-bit little-endian words), from 0xFFFFFFFF. The length must be a
/// multiple of 4.
pub fn crc32_stm32(data: &[u8]) -> u32 {
    assert!(
        data.len().is_multiple_of(4),
        "the length must be a multiple of 4"
    );
    let mut crc = 0xFFFF_FFFFu32;
    for chunk in data.as_chunks::<4>().0 {
        let word = u32::from_le_bytes(*chunk);
        for shift in [24, 16, 8, 0] {
            crc = (crc << 8) ^ CRC_TABLE[((crc >> 24) ^ (word >> shift)) as usize & 0xFF];
        }
    }
    crc
}

/// CRC of an image with the magic, length and CRC words as zero.
pub fn image_crc(image: &[u8]) -> u32 {
    let mut data = image.to_vec();
    data[MAGIC_OFFSET..CRC_OFFSET + 4].fill(0);
    crc32_stm32(&data)
}

fn word(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

/// The forward offset of a RISC-V "j" (JAL x0), else None.
fn riscv_jump_offset(instruction: u32) -> Option<u32> {
    if instruction & 0xFFF != 0x06F {
        return None;
    }
    let offset = ((instruction >> 31) & 0x1) << 20
        | ((instruction >> 12) & 0xFF) << 12
        | ((instruction >> 20) & 0x1) << 11
        | ((instruction >> 21) & 0x3FF) << 1;
    (offset & (1 << 20) == 0).then_some(offset)
}

/// The rules of the header that the data breaks, as mupp-stamp-image.py --check. Empty means valid.
pub fn header_errors(data: &[u8], base: u64, max_length: usize, arch: Arch) -> Vec<String> {
    if data.len() < MIN_LENGTH {
        return vec![format!("the image is shorter than {MIN_LENGTH} bytes")];
    }
    let magic = word(data, MAGIC_OFFSET);
    if magic != MAGIC {
        return vec![format!(
            "no application image header: the magic is 0x{magic:08X}, not 0x{MAGIC:08X} (a standalone image?)"
        )];
    }
    let length = word(data, LENGTH_OFFSET);
    let limit = data.len().min(max_length);
    if !length.is_multiple_of(4) {
        return vec![format!(
            "the length {length} in the header is not a multiple of 4"
        )];
    }
    let length = length as usize;
    if !(MIN_LENGTH..=limit).contains(&length) {
        return vec![format!(
            "the length {length} in the header is not between {MIN_LENGTH} and {limit} bytes"
        )];
    }
    let mut errors = Vec::new();
    let crc = word(data, CRC_OFFSET);
    let expected = image_crc(&data[..length]);
    if crc != expected {
        errors.push(format!("the CRC is 0x{crc:08X}, expected 0x{expected:08X}"));
    }
    let word0 = word(data, 0);
    if arch == Arch::RiscV {
        let inside = riscv_jump_offset(word0)
            .is_some_and(|jump| (HEADER_END..length).contains(&(jump as usize)));
        if !inside {
            errors.push(format!(
                "word 0 (0x{word0:08X}) is not a jump into the image behind the header"
            ));
        }
        return errors;
    }
    if !(RAM_START..=RAM_START + RAM_SIZE).contains(&word0) {
        errors.push(format!("the initial SP 0x{word0:08X} is not in RAM"));
    }
    let reset = word(data, 4);
    let handler = u64::from(reset & !1);
    if reset & 1 == 0 || !(base..base + length as u64).contains(&handler) {
        errors.push(format!(
            "the reset vector 0x{reset:08X} is not odd or not inside the image"
        ));
    } else if base < APP_32K_START && APP_32K_START <= handler {
        // The start-up code follows the vector table (.after_vectors), so the reset handler of an app-8k image is
        // in its first few KB.
        errors.push(format!(
            "the reset vector 0x{reset:08X} points into the app-32k area (an app-32k image?)"
        ));
    }
    errors
}

/// Check that the bootloader of the board accepts the image. Returns its Header.
pub fn check(image: &Image, board: &str, image_type: &str) -> Result<Header, ImageError> {
    let target = target(board, image_type)?;
    if let Some(start) = image.start_address
        && start != target.start_address
    {
        let hint = if start == FLASH_BASE {
            " (a standalone image?)"
        } else {
            ""
        };
        return Err(ImageError(format!(
            "the image starts at 0x{start:08X}, the {} image of {} starts at 0x{:08X}{hint}",
            target.image_type, target.board, target.start_address
        )));
    }
    if image.data.len() > target.max_size {
        return Err(ImageError(format!(
            "the image is {} bytes, the limit of the {} image of {} is {} bytes",
            image.data.len(),
            target.image_type,
            target.board,
            target.max_size
        )));
    }
    let errors = header_errors(
        &image.data,
        target.start_address,
        target.max_size,
        target.arch,
    );
    if !errors.is_empty() {
        return Err(ImageError(format!(
            "not a valid {} image for {}: {}",
            target.image_type,
            target.board,
            errors.join("; ")
        )));
    }
    // The header has no board field, and the STM32F1 boards have the same target. The firmware has
    // board::current.name as a C string after any data byte, and in the identity reply between two length bytes
    // (1 to 29). Thus the name must stand between bytes that are not printable. Limit: a build with neither copy
    // needs a board field in the reserved header word.
    let length = word(&image.data, LENGTH_OFFSET);
    let name = target.board.as_bytes();
    let printable = |byte: u8| (b' '..=b'~').contains(&byte);
    if !image.data[..length as usize]
        .windows(name.len() + 2)
        .any(|w| &w[1..=name.len()] == name && !printable(w[0]) && !printable(w[name.len() + 1]))
    {
        return Err(ImageError(format!(
            "the image is not for {0}: it does not have the board name {1}",
            target.board,
            py_repr(target.board)
        )));
    }
    Ok(Header {
        length,
        crc: word(&image.data, CRC_OFFSET),
    })
}
