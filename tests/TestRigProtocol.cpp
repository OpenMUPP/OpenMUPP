// SPDX-License-Identifier: GPL-3.0-or-later
// The frame codec of the factory test rig (rig/common/RigProtocol.h).

#include "common/RigProtocol.h"

#include <doctest/doctest.h>

#include <array>
#include <cstdint>
#include <optional>
#include <vector>

namespace {

using namespace rig::protocol;

Frame makeFrame(Endpoint to, Endpoint from, uint8_t sequence, Code code, std::vector<uint8_t> data) {
   Frame frame{ .destination = to,
                .source = from,
                .sequence = sequence,
                .code = static_cast<uint8_t>(code),
                .length = static_cast<uint8_t>(data.size()) };
   for(std::size_t i = 0; i < data.size(); ++i) {
      frame.payload[i] = data[i];
   }
   return frame;
}

std::vector<uint8_t> bytesOf(const Frame &frame) {
   std::array<uint8_t, maxFrameSize> out{};
   const std::size_t size = encode(frame, out);
   return { out.begin(), out.begin() + static_cast<std::ptrdiff_t>(size) };
}

std::vector<Frame> decodeAll(Decoder &decoder, const std::vector<uint8_t> &bytes) {
   std::vector<Frame> frames;
   for(uint8_t byte : bytes) {
      for(auto frame = decoder.push(byte); frame; frame = decoder.next()) {
         frames.push_back(*frame);
      }
   }
   return frames;
}

} // namespace

TEST_CASE("rig protocol: CRC-16/CCITT-FALSE check value") {
   const std::array<uint8_t, 9> text{ '1', '2', '3', '4', '5', '6', '7', '8', '9' };
   CHECK(crc16(text) == 0x29B1);
}

TEST_CASE("rig protocol: encode gives the documented layout") {
   const auto bytes = bytesOf(makeFrame(Endpoint::Dut, Endpoint::Rig, 7, Code::SetPin, { 13, 1 }));
   REQUIRE(bytes.size() == 9);
   CHECK(bytes[0] == sync);
   CHECK(bytes[1] == 0x12); // destination DUT, source rig
   CHECK(bytes[2] == 7);
   CHECK(bytes[3] == 0x10);
   CHECK(bytes[4] == 2);
   CHECK(bytes[5] == 13);
   CHECK(bytes[6] == 1);
   const uint16_t crc = crc16({ bytes.data() + 1, 6 });
   CHECK(bytes[7] == (crc & 0xFF));
   CHECK(bytes[8] == (crc >> 8));
   // The same frame as a literal, for the host program tests
   CHECK(bytes == std::vector<uint8_t>{ 0xA5, 0x12, 0x07, 0x10, 0x02, 0x0D, 0x01, 0xBA, 0xEB });
}

TEST_CASE("rig protocol: encode refuses a long payload and a short buffer") {
   Frame frame = makeFrame(Endpoint::Host, Endpoint::Rig, 0, Code::Log, {});
   frame.length = maxPayload + 1;
   std::array<uint8_t, maxFrameSize + 1> big{};
   CHECK(encode(frame, big) == 0);

   frame.length = 4;
   std::array<uint8_t, headerSize + 4 + crcSize - 1> small{};
   CHECK(encode(frame, small) == 0);
}

TEST_CASE("rig protocol: a frame with the full payload fits one packet and decodes") {
   std::vector<uint8_t> data(maxPayload);
   for(std::size_t i = 0; i < data.size(); ++i) {
      data[i] = static_cast<uint8_t>(i);
   }
   const auto bytes = bytesOf(makeFrame(Endpoint::Rig, Endpoint::Dut, 255, Code::UartSend, data));
   CHECK(bytes.size() == maxFrameSize);
   Decoder decoder;
   const auto frames = decodeAll(decoder, bytes);
   REQUIRE(frames.size() == 1);
   CHECK(frames[0].destination == Endpoint::Rig);
   CHECK(frames[0].source == Endpoint::Dut);
   CHECK(frames[0].sequence == 255);
   CHECK(frames[0].code == static_cast<uint8_t>(Code::UartSend));
   CHECK(std::vector<uint8_t>(frames[0].data().begin(), frames[0].data().end()) == data);
}

TEST_CASE("rig protocol: the decoder skips noise and resyncs after a bad CRC") {
   const auto good1 = bytesOf(makeFrame(Endpoint::Dut, Endpoint::Rig, 1, Code::ReadPin, { 4 }));
   auto bad = bytesOf(makeFrame(Endpoint::Dut, Endpoint::Rig, 2, Code::ReadPin, { 6 }));
   bad.back() ^= 0xFF;
   const auto good2 = bytesOf(makeFrame(Endpoint::Host, Endpoint::Rig, 3, Code::Result, { 1 }));

   std::vector<uint8_t> stream{ 0x00, 0x13, sync, 0x07 }; // noise, with a sync and a bad route
   stream.insert(stream.end(), good1.begin(), good1.end());
   stream.insert(stream.end(), bad.begin(), bad.end());
   stream.insert(stream.end(), good2.begin(), good2.end());

   Decoder decoder;
   const auto frames = decodeAll(decoder, stream);
   REQUIRE(frames.size() == 2);
   CHECK(frames[0].sequence == 1);
   CHECK(frames[1].sequence == 3);
   CHECK(frames[1].destination == Endpoint::Host);
}

TEST_CASE("rig protocol: a sync byte with a length above the maximum does not block the stream") {
   const auto good = bytesOf(makeFrame(Endpoint::Rig, Endpoint::Host, 9, Code::Ping, {}));
   std::vector<uint8_t> stream{ sync, 1, 0, 0, maxPayload + 1 };
   stream.insert(stream.end(), good.begin(), good.end());
   Decoder decoder;
   const auto frames = decodeAll(decoder, stream);
   REQUIRE(frames.size() == 1);
   CHECK(frames[0].sequence == 9);
}

TEST_CASE("rig protocol: a reply keeps the sequence and carries the status first") {
   const Frame request = makeFrame(Endpoint::Dut, Endpoint::Rig, 42, Code::ReadAdc, { static_cast<uint8_t>(AdcChannel::Vtref) });
   const std::array<uint8_t, 2> mv{ 0xE4, 0x0C }; // 3300 mV
   const auto reply = makeReply(request, Endpoint::Dut, Status::Ok, mv);
   REQUIRE(reply);
   CHECK(reply->isReply());
   CHECK_FALSE(request.isReply());
   CHECK(reply->destination == Endpoint::Rig);
   CHECK(reply->source == Endpoint::Dut);
   CHECK(reply->sequence == 42);
   CHECK(reply->code == (static_cast<uint8_t>(Code::ReadAdc) | replyFlag));
   REQUIRE(reply->length == 3);
   CHECK(reply->payload[0] == static_cast<uint8_t>(Status::Ok));
   CHECK(reply->payload[1] == 0xE4);
   CHECK(reply->payload[2] == 0x0C);

   const std::array<uint8_t, maxPayload> tooLong{};
   CHECK_FALSE(makeReply(request, Endpoint::Dut, Status::Ok, tooLong));
}

TEST_CASE("rig protocol: a frame with a bad route and a correct CRC is dropped") {
   // route 0x32: source 3; route 0x13: destination 3. Neither endpoint exists.
   for(uint8_t route : { uint8_t{ 0x32 }, uint8_t{ 0x13 } }) {
      CAPTURE(route);
      auto bytes = bytesOf(makeFrame(Endpoint::Dut, Endpoint::Rig, 5, Code::Ping, {}));
      bytes[1] = route;
      // The CRC covers the bad route, so only the route check can drop the frame
      const uint16_t crc = crc16({ bytes.data() + 1, headerSize - 1 });
      bytes[5] = static_cast<uint8_t>(crc);
      bytes[6] = static_cast<uint8_t>(crc >> 8);
      Decoder decoder;
      CHECK(decodeAll(decoder, bytes).empty());
   }
}

TEST_CASE("rig protocol: a Ping reply goes to the source of the Ping") {
   const std::array<uint8_t, 2> role{ version, static_cast<uint8_t>(Endpoint::Dut) };

   // Discovery: the host program does not know the role of the port yet
   const Frame discovery = makeFrame(Endpoint::Rig, Endpoint::Host, 1, Code::Ping, {});
   const auto toHost = makeReply(discovery, Endpoint::Dut, Status::Ok, role);
   REQUIRE(toHost);
   CHECK(toHost->destination == Endpoint::Host);
   CHECK(toHost->source == Endpoint::Dut);

   // The same Ping from the rig, relayed by the host program
   const Frame fromRig = makeFrame(Endpoint::Dut, Endpoint::Rig, 1, Code::Ping, {});
   const auto toRig = makeReply(fromRig, Endpoint::Dut, Status::Ok, role);
   REQUIRE(toRig);
   CHECK(toRig->destination == Endpoint::Rig);
   CHECK(toRig->source == Endpoint::Dut);
}

TEST_CASE("rig protocol: next() gives all frames that are complete after a resync") {
   // A sync byte with a large length holds back two short frames until the
   // decoder has enough bytes to find that the long frame is bad.
   const auto a = bytesOf(makeFrame(Endpoint::Dut, Endpoint::Rig, 1, Code::ReadUid, {}));
   const auto b = bytesOf(makeFrame(Endpoint::Dut, Endpoint::Rig, 2, Code::ReadUid, {}));
   std::vector<uint8_t> stream{ sync, 0x12, 0, 0, 20 };
   stream.insert(stream.end(), a.begin(), a.end());
   stream.insert(stream.end(), b.begin(), b.end());
   while(stream.size() < headerSize + 20 + crcSize) {
      stream.push_back(0);
   }
   Decoder decoder;
   const auto frames = decodeAll(decoder, stream);
   REQUIRE(frames.size() == 2);
   CHECK(frames[0].sequence == 1);
   CHECK(frames[1].sequence == 2);
}
