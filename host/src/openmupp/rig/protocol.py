# SPDX-License-Identifier: GPL-3.0-or-later
"""The frame codec of the factory test rig. It matches
rig/common/RigProtocol.h and docs/rig-protocol.md: keep the three in step."""

import binascii
import enum
from dataclasses import dataclass

VERSION = 1
SYNC = 0xA5
HEADER_SIZE = 5
CRC_SIZE = 2
MAX_FRAME_SIZE = 64
MAX_PAYLOAD = MAX_FRAME_SIZE - HEADER_SIZE - CRC_SIZE
REPLY_FLAG = 0x80


class Endpoint(enum.IntEnum):
    HOST = 0
    RIG = 1
    DUT = 2


class Code(enum.IntEnum):
    """The codes that the host program uses. The DUT commands (0x10 to 0x1A) are relayed without decoding."""
    PING = 0x00
    LOG = 0x01
    PROMPT = 0x02
    RESULT = 0x03


class Status(enum.IntEnum):
    OK = 0
    UNKNOWN_CODE = 1
    BAD_LENGTH = 2
    BAD_ARGUMENT = 3
    REFUSED = 4
    FAILED = 5


def crc16(data):
    """CRC-16/CCITT-FALSE (polynomial 0x1021, initial value 0xFFFF)."""
    return binascii.crc_hqx(bytes(data), 0xFFFF)


@dataclass
class Frame:
    destination: Endpoint
    source: Endpoint
    sequence: int
    code: int
    payload: bytes = b""

    @property
    def is_reply(self):
        return bool(self.code & REPLY_FLAG)


def encode(frame):
    """The bytes of the frame. Raises ValueError for a payload that is too long."""
    if len(frame.payload) > MAX_PAYLOAD:
        raise ValueError("payload of %d bytes: the maximum is %d" % (len(frame.payload), MAX_PAYLOAD))
    body = bytes([int(frame.destination) | (int(frame.source) << 4), frame.sequence, frame.code, len(frame.payload)]) + bytes(frame.payload)
    return bytes([SYNC]) + body + crc16(body).to_bytes(2, "little")


def make_reply(request, self_endpoint, status, data=b""):
    """The reply to request from the endpoint self_endpoint: to the source of the request, with the same
    sequence, the reply code and the status first. Raises ValueError when status and data do not fit."""
    payload = bytes([int(status)]) + bytes(data)
    if len(payload) > MAX_PAYLOAD:
        raise ValueError("reply data of %d bytes: the maximum is %d" % (len(data), MAX_PAYLOAD - 1))
    return Frame(request.source, self_endpoint, request.sequence, request.code | REPLY_FLAG, payload)


class Decoder:
    """Stream decoder, like rig::protocol::Decoder. It drops bytes until a sync byte. After a bad length, a bad
    route or a bad CRC, it searches for the next sync byte after the start of the bad frame."""

    def __init__(self):
        self._buffer = bytearray()

    def feed(self, data):
        """Takes bytes. Returns the list of the complete valid frames."""
        self._buffer += data
        frames = []
        buf = self._buffer
        while buf:
            if buf[0] != SYNC:
                del buf[0]
                continue
            if len(buf) >= HEADER_SIZE and ((buf[1] & 0x0F) > Endpoint.DUT or (buf[1] >> 4) > Endpoint.DUT or buf[4] > MAX_PAYLOAD):
                del buf[0]
                continue
            if len(buf) < HEADER_SIZE or len(buf) < HEADER_SIZE + buf[4] + CRC_SIZE:
                break
            size = HEADER_SIZE + buf[4] + CRC_SIZE
            if int.from_bytes(buf[size - 2:size], "little") != crc16(buf[1:size - 2]):
                del buf[0]
                continue
            frames.append(Frame(Endpoint(buf[1] & 0x0F), Endpoint(buf[1] >> 4), buf[2], buf[3], bytes(buf[HEADER_SIZE:size - 2])))
            del buf[:size]
        return frames
