# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of openmupp.rig.protocol. The cases and the frame vectors are the ones of tests/TestRigProtocol.cpp."""

import unittest

from openmupp.rig.protocol import (MAX_FRAME_SIZE, MAX_PAYLOAD, REPLY_FLAG, SYNC, Decoder, Endpoint, Frame,
                                   Status, crc16, encode, make_reply)

# Code 0x10 (SetPin) 13 high, from the rig to the DUT, sequence 7
SET_PIN = bytes.fromhex("a5120710020d01baeb")
# Ping from the host to the rig, sequence 5
PING = bytes.fromhex("a5010500008419")


def frame(to, source, sequence, code, data=b""):
    return Frame(to, source, sequence, code, bytes(data))


def decode_all(decoder, data):
    # One byte at a time, as the serial port can deliver
    return [f for byte in data for f in decoder.feed(bytes([byte]))]


class RigProtocolTest(unittest.TestCase):
    def test_crc_check_value(self):
        self.assertEqual(crc16(b"123456789"), 0x29B1)

    def test_encode_gives_the_documented_layout(self):
        self.assertEqual(encode(frame(Endpoint.DUT, Endpoint.RIG, 7, 0x10, [13, 1])), SET_PIN)
        self.assertEqual(encode(frame(Endpoint.RIG, Endpoint.HOST, 5, 0x00)), PING)

    def test_encode_refuses_a_long_payload(self):
        with self.assertRaises(ValueError):
            encode(frame(Endpoint.HOST, Endpoint.RIG, 0, 0x01, bytes(MAX_PAYLOAD + 1)))

    def test_full_frame_fits_one_packet_and_decodes(self):
        data = bytes(range(MAX_PAYLOAD))
        encoded = encode(frame(Endpoint.RIG, Endpoint.DUT, 255, 0x17, data))
        self.assertEqual(len(encoded), MAX_FRAME_SIZE)
        frames = decode_all(Decoder(), encoded)
        self.assertEqual(frames, [frame(Endpoint.RIG, Endpoint.DUT, 255, 0x17, data)])

    def test_decoder_skips_noise_and_resyncs_after_a_bad_crc(self):
        good1 = encode(frame(Endpoint.DUT, Endpoint.RIG, 1, 0x12, [4]))
        bad = bytearray(encode(frame(Endpoint.DUT, Endpoint.RIG, 2, 0x12, [6])))
        bad[-1] ^= 0xFF
        good2 = encode(frame(Endpoint.HOST, Endpoint.RIG, 3, 0x03, [1]))
        stream = bytes([0x00, 0x13, SYNC, 0x07]) + good1 + bytes(bad) + good2
        frames = decode_all(Decoder(), stream)
        self.assertEqual([f.sequence for f in frames], [1, 3])
        self.assertEqual(frames[1].destination, Endpoint.HOST)

    def test_sync_with_a_length_above_the_maximum_does_not_block_the_stream(self):
        good = encode(frame(Endpoint.RIG, Endpoint.HOST, 9, 0x00))
        frames = decode_all(Decoder(), bytes([SYNC, 1, 0, 0, MAX_PAYLOAD + 1]) + good)
        self.assertEqual([f.sequence for f in frames], [9])

    def test_reply_keeps_the_sequence_and_carries_the_status_first(self):
        request = frame(Endpoint.DUT, Endpoint.RIG, 42, 0x13, [0])
        reply = make_reply(request, Endpoint.DUT, Status.OK, bytes([0xE4, 0x0C]))  # 3300 mV
        self.assertTrue(reply.is_reply)
        self.assertFalse(request.is_reply)
        self.assertEqual((reply.destination, reply.source, reply.sequence), (Endpoint.RIG, Endpoint.DUT, 42))
        self.assertEqual(reply.code, 0x13 | REPLY_FLAG)
        self.assertEqual(reply.payload, bytes([0, 0xE4, 0x0C]))
        with self.assertRaises(ValueError):
            make_reply(request, Endpoint.DUT, Status.OK, bytes(MAX_PAYLOAD))

    def test_frame_with_a_bad_route_and_a_correct_crc_is_dropped(self):
        # Route 0x32: source 3. Route 0x13: destination 3. Neither endpoint exists.
        for route in (0x32, 0x13):
            data = bytearray(encode(frame(Endpoint.DUT, Endpoint.RIG, 5, 0x00)))
            data[1] = route
            data[5:7] = crc16(data[1:5]).to_bytes(2, "little")  # The CRC covers the bad route
            self.assertEqual(decode_all(Decoder(), bytes(data)), [], hex(route))

    def test_ping_reply_goes_to_the_source_of_the_ping(self):
        role = bytes([1, Endpoint.DUT])
        discovery = make_reply(frame(Endpoint.RIG, Endpoint.HOST, 1, 0), Endpoint.DUT, Status.OK, role)
        self.assertEqual((discovery.destination, discovery.source), (Endpoint.HOST, Endpoint.DUT))
        relayed = make_reply(frame(Endpoint.DUT, Endpoint.RIG, 1, 0), Endpoint.DUT, Status.OK, role)
        self.assertEqual((relayed.destination, relayed.source), (Endpoint.RIG, Endpoint.DUT))

    def test_all_complete_frames_come_out_after_a_resync(self):
        # A sync byte with a length of 20 holds back two short frames until the decoder knows the long frame is bad
        a = encode(frame(Endpoint.DUT, Endpoint.RIG, 1, 0x1A))
        b = encode(frame(Endpoint.DUT, Endpoint.RIG, 2, 0x1A))
        stream = bytes([SYNC, 0x12, 0, 0, 20]) + a + b
        stream += bytes(5 + 20 + 2 - len(stream))
        frames = decode_all(Decoder(), stream)
        self.assertEqual([f.sequence for f in frames], [1, 2])
        # The same in one call
        self.assertEqual([f.sequence for f in Decoder().feed(stream)], [1, 2])

    def test_decoder_keeps_a_partial_frame_between_calls(self):
        decoder = Decoder()
        self.assertEqual(decoder.feed(SET_PIN[:4]), [])
        self.assertEqual(len(decoder.feed(SET_PIN[4:])), 1)


if __name__ == "__main__":
    unittest.main()
