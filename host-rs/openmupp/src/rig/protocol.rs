// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame codec of the factory test rig. Port of `host/src/openmupp/rig/protocol.py`. It matches
//! rig/common/RigProtocol.h and docs/rig-protocol.md: keep the three in step.

use std::fmt;

pub const VERSION: u8 = 1;
pub const SYNC: u8 = 0xA5;
pub const HEADER_SIZE: usize = 5;
pub const CRC_SIZE: usize = 2;
pub const MAX_FRAME_SIZE: usize = 64;
pub const MAX_PAYLOAD: usize = MAX_FRAME_SIZE - HEADER_SIZE - CRC_SIZE;
pub const REPLY_FLAG: u8 = 0x80;

/// The endpoints of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    Host = 0,
    Rig = 1,
    Dut = 2,
}

impl Endpoint {
    fn from_nibble(value: u8) -> Option<Endpoint> {
        match value {
            0 => Some(Endpoint::Host),
            1 => Some(Endpoint::Rig),
            2 => Some(Endpoint::Dut),
            _ => None,
        }
    }

    /// The lower-case name, for the messages.
    pub fn name(self) -> &'static str {
        match self {
            Endpoint::Host => "host",
            Endpoint::Rig => "rig",
            Endpoint::Dut => "dut",
        }
    }
}

/// The codes that the host program uses. The DUT commands (0x10 to 0x1A) are relayed without decoding.
pub mod code {
    pub const PING: u8 = 0x00;
    pub const LOG: u8 = 0x01;
    pub const PROMPT: u8 = 0x02;
    pub const RESULT: u8 = 0x03;
}

/// The status byte of a reply.
pub mod status {
    pub const OK: u8 = 0;
    pub const UNKNOWN_CODE: u8 = 1;
    pub const BAD_LENGTH: u8 = 2;
    pub const BAD_ARGUMENT: u8 = 3;
}

/// A payload that does not fit in a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooLong(pub String);

impl fmt::Display for TooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TooLong {}

/// CRC-16/CCITT-FALSE (polynomial 0x1021, initial value 0xFFFF).
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub destination: Endpoint,
    pub source: Endpoint,
    pub sequence: u8,
    pub code: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(
        destination: Endpoint,
        source: Endpoint,
        sequence: u8,
        code: u8,
        payload: &[u8],
    ) -> Frame {
        Frame {
            destination,
            source,
            sequence,
            code,
            payload: payload.to_vec(),
        }
    }

    pub fn is_reply(&self) -> bool {
        self.code & REPLY_FLAG != 0
    }
}

/// The bytes of the frame. An error for a payload that is too long.
pub fn encode(frame: &Frame) -> Result<Vec<u8>, TooLong> {
    if frame.payload.len() > MAX_PAYLOAD {
        return Err(TooLong(format!(
            "payload of {} bytes: the maximum is {MAX_PAYLOAD}",
            frame.payload.len()
        )));
    }
    let mut body = vec![
        frame.destination as u8 | (frame.source as u8) << 4,
        frame.sequence,
        frame.code,
        frame.payload.len() as u8,
    ];
    body.extend(&frame.payload);
    let mut bytes = vec![SYNC];
    bytes.extend(&body);
    bytes.extend(crc16(&body).to_le_bytes());
    Ok(bytes)
}

/// The reply to request from the endpoint `own`: to the source of the request, with the same sequence, the reply
/// code and the status first. An error when status and data do not fit.
pub fn make_reply(
    request: &Frame,
    own: Endpoint,
    status: u8,
    data: &[u8],
) -> Result<Frame, TooLong> {
    if 1 + data.len() > MAX_PAYLOAD {
        return Err(TooLong(format!(
            "reply data of {} bytes: the maximum is {}",
            data.len(),
            MAX_PAYLOAD - 1
        )));
    }
    let mut payload = vec![status];
    payload.extend(data);
    Ok(Frame {
        destination: request.source,
        source: own,
        sequence: request.sequence,
        code: request.code | REPLY_FLAG,
        payload,
    })
}

/// Stream decoder, like rig::protocol::Decoder. It drops bytes until a sync byte. After a bad length, a bad route
/// or a bad CRC, it searches for the next sync byte after the start of the bad frame.
#[derive(Default)]
pub struct Decoder {
    buffer: Vec<u8>,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder::default()
    }

    /// Takes bytes. Returns the complete valid frames.
    pub fn feed(&mut self, data: &[u8]) -> Vec<Frame> {
        self.buffer.extend(data);
        let buf = &mut self.buffer;
        let mut frames = Vec::new();
        let mut start = 0;
        while start < buf.len() {
            let rest = &buf[start..];
            if rest[0] != SYNC {
                start += 1;
                continue;
            }
            if rest.len() >= HEADER_SIZE
                && (Endpoint::from_nibble(rest[1] & 0x0F).is_none()
                    || Endpoint::from_nibble(rest[1] >> 4).is_none()
                    || usize::from(rest[4]) > MAX_PAYLOAD)
            {
                start += 1;
                continue;
            }
            if rest.len() < HEADER_SIZE
                || rest.len() < HEADER_SIZE + usize::from(rest[4]) + CRC_SIZE
            {
                break;
            }
            let size = HEADER_SIZE + usize::from(rest[4]) + CRC_SIZE;
            let crc = u16::from_le_bytes([rest[size - 2], rest[size - 1]]);
            if crc != crc16(&rest[1..size - 2]) {
                start += 1;
                continue;
            }
            frames.push(Frame {
                destination: Endpoint::from_nibble(rest[1] & 0x0F).expect("checked"),
                source: Endpoint::from_nibble(rest[1] >> 4).expect("checked"),
                sequence: rest[2],
                code: rest[3],
                payload: rest[HEADER_SIZE..size - 2].to_vec(),
            });
            start += size;
        }
        buf.drain(..start);
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::Endpoint::{Dut, Host, Rig};
    use super::*;

    /// Code 0x10 (SetPin) 13 high, from the rig to the DUT, sequence 7.
    const SET_PIN: [u8; 9] = [0xa5, 0x12, 0x07, 0x10, 0x02, 0x0d, 0x01, 0xba, 0xeb];
    /// Ping from the host to the rig, sequence 5.
    const PING: [u8; 7] = [0xa5, 0x01, 0x05, 0x00, 0x00, 0x84, 0x19];

    fn frame(to: Endpoint, source: Endpoint, sequence: u8, code: u8, data: &[u8]) -> Frame {
        Frame::new(to, source, sequence, code, data)
    }

    /// One byte at a time, as the serial port can deliver.
    fn decode_all(decoder: &mut Decoder, data: &[u8]) -> Vec<Frame> {
        data.iter().flat_map(|&b| decoder.feed(&[b])).collect()
    }

    #[test]
    fn crc_check_value() {
        assert_eq!(crc16(b"123456789"), 0x29B1);
    }

    #[test]
    fn encode_gives_the_documented_layout() {
        assert_eq!(
            encode(&frame(Dut, Rig, 7, 0x10, &[13, 1])).unwrap(),
            SET_PIN
        );
        assert_eq!(encode(&frame(Rig, Host, 5, 0, &[])).unwrap(), PING);
    }

    #[test]
    fn encode_refuses_a_long_payload() {
        let payload = vec![0; MAX_PAYLOAD + 1];
        assert!(encode(&frame(Host, Rig, 0, 1, &payload)).is_err());
    }

    #[test]
    fn full_frame_fits_one_packet_and_decodes() {
        let data: Vec<u8> = (0..MAX_PAYLOAD as u8).collect();
        let sent = frame(Rig, Dut, 255, 0x17, &data);
        let encoded = encode(&sent).unwrap();
        assert_eq!(encoded.len(), MAX_FRAME_SIZE);
        assert_eq!(decode_all(&mut Decoder::new(), &encoded), [sent]);
    }

    #[test]
    fn decoder_skips_noise_and_resyncs_after_a_bad_crc() {
        let good1 = encode(&frame(Dut, Rig, 1, 0x12, &[4])).unwrap();
        let mut bad = encode(&frame(Dut, Rig, 2, 0x12, &[6])).unwrap();
        *bad.last_mut().unwrap() ^= 0xFF;
        let good2 = encode(&frame(Host, Rig, 3, 0x03, &[1])).unwrap();
        let mut stream = vec![0x00, 0x13, SYNC, 0x07];
        stream.extend(good1);
        stream.extend(bad);
        stream.extend(good2);
        let frames = decode_all(&mut Decoder::new(), &stream);
        let sequences: Vec<u8> = frames.iter().map(|f| f.sequence).collect();
        assert_eq!(sequences, [1, 3]);
        assert_eq!(frames[1].destination, Host);
    }

    #[test]
    fn sync_with_a_length_above_the_maximum_does_not_block_the_stream() {
        let good = encode(&frame(Rig, Host, 9, 0, &[])).unwrap();
        let mut stream = vec![SYNC, 1, 0, 0, MAX_PAYLOAD as u8 + 1];
        stream.extend(good);
        let frames = decode_all(&mut Decoder::new(), &stream);
        assert_eq!(frames.iter().map(|f| f.sequence).collect::<Vec<_>>(), [9]);
    }

    #[test]
    fn reply_keeps_the_sequence_and_carries_the_status_first() {
        let request = frame(Dut, Rig, 42, 0x13, &[0]);
        let reply = make_reply(&request, Dut, status::OK, &[0xE4, 0x0C]).unwrap();
        assert!(reply.is_reply());
        assert!(!request.is_reply());
        assert_eq!(
            (reply.destination, reply.source, reply.sequence),
            (Rig, Dut, 42)
        );
        assert_eq!(reply.code, 0x13 | REPLY_FLAG);
        assert_eq!(reply.payload, [0, 0xE4, 0x0C]);
        assert!(make_reply(&request, Dut, status::OK, &[0; MAX_PAYLOAD]).is_err());
    }

    #[test]
    fn frame_with_a_bad_route_and_a_correct_crc_is_dropped() {
        // Route 0x32: source 3. Route 0x13: destination 3. Neither endpoint exists.
        for route in [0x32, 0x13] {
            let mut data = encode(&frame(Dut, Rig, 5, 0, &[])).unwrap();
            data[1] = route;
            let crc = crc16(&data[1..5]).to_le_bytes();
            data[5..7].copy_from_slice(&crc);
            assert_eq!(decode_all(&mut Decoder::new(), &data), [], "{route:#x}");
        }
    }

    #[test]
    fn ping_reply_goes_to_the_source_of_the_ping() {
        let role = [1, Endpoint::Dut as u8];
        let discovery = make_reply(&frame(Rig, Host, 1, 0, &[]), Dut, status::OK, &role).unwrap();
        assert_eq!((discovery.destination, discovery.source), (Host, Dut));
        let relayed = make_reply(&frame(Dut, Rig, 1, 0, &[]), Dut, status::OK, &role).unwrap();
        assert_eq!((relayed.destination, relayed.source), (Rig, Dut));
    }

    #[test]
    fn all_complete_frames_come_out_after_a_resync() {
        // A sync byte with a length of 20 holds back two short frames until the decoder knows the long frame is bad
        let a = encode(&frame(Dut, Rig, 1, 0x1A, &[])).unwrap();
        let b = encode(&frame(Dut, Rig, 2, 0x1A, &[])).unwrap();
        let mut stream = vec![SYNC, 0x12, 0, 0, 20];
        stream.extend(a);
        stream.extend(b);
        stream.resize(5 + 20 + 2, 0);
        let sequences = |frames: Vec<Frame>| frames.iter().map(|f| f.sequence).collect::<Vec<_>>();
        assert_eq!(sequences(decode_all(&mut Decoder::new(), &stream)), [1, 2]);
        // The same in one call
        assert_eq!(sequences(Decoder::new().feed(&stream)), [1, 2]);
    }

    #[test]
    fn decoder_keeps_a_partial_frame_between_calls() {
        let mut decoder = Decoder::new();
        assert_eq!(decoder.feed(&SET_PIN[..4]), []);
        assert_eq!(decoder.feed(&SET_PIN[4..]).len(), 1);
    }
}
