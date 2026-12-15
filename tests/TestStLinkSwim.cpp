// SPDX-License-Identifier: GPL-3.0-or-later
// The ST-Link processor in SWIM mode on the SWIM engine and a mock STM8
// target: the replies, the status model, the read buffer, the write
// stream, the target pins and the errors. Then the replay of the USB traces
// tests/replay/stlink-swim-*.trace: the host sequences of OpenOCD and
// stm8flash, and the USB captures of a real ST-Link/V2
// (docs/swim-captures/).

#include "protocol/stlink/StLinkSwimProcessor.h"
#include "swim/SwimEngine.h"

#include "MockSwimTarget.h"
#include "ReplayTrace.h"

#include <doctest/doctest.h>

#include <cstdint>
#include <string>
#include <vector>

namespace {

using mupptest::MockSwimTarget;
using stlink::StLinkSwimProcessor;
using Bytes = std::vector<uint8_t>;

constexpr uint16_t testVid = 0x1209;
constexpr uint16_t testPid = 0x0002;
constexpr uint16_t stVid = 0x0483;
constexpr uint16_t stPid = 0x3748;
constexpr std::size_t usbPacketSize = 64;

Bytes command(std::initializer_list<uint8_t> head) {
   Bytes packet(StLinkSwimProcessor::commandSize, 0);
   std::copy(head.begin(), head.end(), packet.begin());
   return packet;
}

Bytes memCommand(uint8_t sub, uint32_t length, uint32_t address) {
   return command({ 0xf4, sub, static_cast<uint8_t>(length >> 8), static_cast<uint8_t>(length),
                    static_cast<uint8_t>(address >> 24), static_cast<uint8_t>(address >> 16),
                    static_cast<uint8_t>(address >> 8), static_cast<uint8_t>(address) });
}

const Bytes readStatus = command({ 0xf4, 0x09 });

struct Fixture {
   explicit Fixture(uint16_t vid = testVid, uint16_t pid = testPid)
      : engine(target)
      , port(engine)
      , processor(port, vid, pid) {
   }

   // Submits an OUT packet and runs it. A packet longer than a command
   // goes in USB packets of 64 bytes. With run, each one runs: the data of
   // WRITEMEM can start a frame.
   void send(const Bytes &packet, bool run = true) {
      for(std::size_t offset = 0; offset < packet.size(); offset += usbPacketSize) {
         REQUIRE(processor.canSubmit());
         const std::size_t size = std::min(usbPacketSize, packet.size() - offset);
         processor.submit({ packet.data() + offset, size });
         if(run) {
            processor.runNext();
         }
      }
   }

   // Runs the frames of the running command
   void drain() {
      while(processor.runNext()) {
      }
   }

   Bytes take() {
      REQUIRE(processor.hasReply());
      const auto r = processor.reply();
      Bytes bytes(r.begin(), r.end());
      processor.popReply();
      return bytes;
   }

   Bytes transact(const Bytes &packet) {
      send(packet);
      return take();
   }

   // The status after the command and its frames
   Bytes status() {
      drain();
      return transact(readStatus);
   }

   // ENTER and ENTER_SEQ, then SWIM_CSR as OpenOCD, and SPEED
   void connect(bool high = false) {
      send(command({ 0xf4, 0x00 }));
      send(command({ 0xf4, 0x04 }));
      REQUIRE(status() == Bytes{ 0, 0, 0, 0 });
      Bytes write = memCommand(0x0a, 1, MockSwimTarget::csrAddress);
      write[8] = high ? 0xb0 : 0xa0;
      send(write);
      REQUIRE(status() == Bytes{ 0, 1, 0, 0 });
      send(command({ 0xf4, 0x03, static_cast<uint8_t>(high ? 1 : 0) }));
      REQUIRE(status() == Bytes{ 0, 0, 0, 0 });
   }

   MockSwimTarget target;
   swim::SwimEngine<MockSwimTarget> engine;
   stlink::EngineSwimPort<MockSwimTarget> port;
   StLinkSwimProcessor processor;
};

Bytes pattern(uint32_t length, uint8_t seed) {
   Bytes data(length);
   for(uint32_t i = 0; i < length; ++i) {
      data[i] = static_cast<uint8_t>(i * 13u + seed);
   }
   return data;
}

} // namespace

TEST_CASE("ST-Link SWIM: version, mode, capabilities and buffer size") {
   Fixture f;
   CHECK(f.transact(command({ 0xf1 })) == Bytes{ 0x20, 0x07, 0x09, 0x12, 0x02, 0x00 });
   CHECK(f.transact(command({ 0xf5 })) == Bytes{ 0x00, 0x00 });
   // DFU_EXIT and DEBUG_EXIT: no reply, the mode stays idle.
   f.send(command({ 0xf3, 0x07 }));
   f.send(command({ 0xf2, 0x21 }));
   CHECK_FALSE(f.processor.hasReply());
   CHECK(f.transact(command({ 0xf5 })) == Bytes{ 0x00, 0x00 });
   CHECK(f.transact(command({ 0xf4, 0x0d })) == Bytes{ 0x00, 0x18 });
   CHECK(f.transact(command({ 0xf4, 0x02, 0x01 })) == Bytes{ 0x00, 0x01, 0x02, 0x07, 0x00, 0x00, 0x00, 0x00 });
   // GET_TARGET_VOLTAGE and unknown commands: no reply
   f.send(command({ 0xf7 }));
   f.send(command({ 0xf4, 0x42 }));
   CHECK_FALSE(f.processor.hasReply());

   f.send(command({ 0xf4, 0x00 }));
   CHECK_FALSE(f.processor.hasReply());
   CHECK(f.transact(command({ 0xf5 })) == Bytes{ 0x03, 0x00 });
   CHECK(f.target.initCalls == 1);
   f.send(command({ 0xf4, 0x01 }));
   CHECK(f.transact(command({ 0xf5 })) == Bytes{ 0x00, 0x00 });
   CHECK(f.target.finiCalls == 1);

   Fixture st(stVid, stPid);
   CHECK(st.transact(command({ 0xf1 })) == Bytes{ 0x20, 0x07, 0x83, 0x04, 0x48, 0x37 });
}

TEST_CASE("ST-Link SWIM: entry, speed, resets") {
   Fixture f;
   f.send(command({ 0xf4, 0x00 }));
   f.send(command({ 0xf4, 0x07 }));
   CHECK(f.target.nrstLow);
   CHECK(f.status() == Bytes{ 0, 0, 0, 0 });

   // ENTER_SEQ is busy until the entry sequence ran.
   f.send(command({ 0xf4, 0x04 }));
   CHECK(f.processor.busy());
   CHECK(f.transact(readStatus) == Bytes{ 1, 0, 0, 0 });
   CHECK(f.status() == Bytes{ 0, 0, 0, 0 });
   CHECK(f.target.active);
   CHECK(f.target.syncs == 1);

   f.send(command({ 0xf4, 0x08 }));
   CHECK_FALSE(f.target.nrstLow);
   CHECK(f.status() == Bytes{ 0, 0, 0, 0 });

   // SWIM_CSR = b0 (HS), then SPEED 01
   Bytes write = memCommand(0x0a, 1, MockSwimTarget::csrAddress);
   write[8] = 0xb0;
   f.send(write);
   CHECK(f.status() == Bytes{ 0, 1, 0, 0 });
   CHECK(f.target.highSpeed);
   f.send(command({ 0xf4, 0x03, 0x01 }));
   CHECK(f.status() == Bytes{ 0, 0, 0, 0 });
   CHECK(f.engine.highSpeed());

   // GEN_RST: the SRST frame, NRST does not change
   f.send(command({ 0xf4, 0x05 }));
   CHECK(f.status() == Bytes{ 0, 0, 0, 0 });
   CHECK(f.target.srsts == 1);
   CHECK_FALSE(f.target.nrstLow);

   // RESET: the communication reset, then low speed
   f.send(command({ 0xf4, 0x06 }));
   CHECK(f.status() == Bytes{ 0, 0, 0, 0 });
   CHECK(f.target.syncs == 2);
   CHECK_FALSE(f.engine.highSpeed());
   CHECK_FALSE(f.target.highSpeed);
   CHECK(f.target.bitErrors == 0);
   CHECK(f.target.protocolErrors == 0);
}

TEST_CASE("ST-Link SWIM: READMEM of 6144 bytes in ROTF frames of 128 bytes, busy with the bytes done") {
   Fixture f;
   f.connect(true);
   const std::size_t framesBefore = f.target.frames.size();
   constexpr uint32_t address = 0x8000;
   f.send(memCommand(0x0b, StLinkSwimProcessor::bufferSize, address));
   uint32_t last = 0;
   for(uint32_t frame = 0; frame < StLinkSwimProcessor::bufferSize / 128; ++frame) {
      const Bytes s = f.transact(readStatus);
      CAPTURE(frame);
      REQUIRE(s[0] == 1);
      const uint32_t done = s[1] | (s[2] << 8) | (s[3] << 16);
      CHECK(done == frame * 128);
      CHECK((frame == 0 || done > last));
      last = done;
      REQUIRE(f.processor.runNext());
   }
   CHECK(f.transact(readStatus) == Bytes{ 0x00, 0x00, 0x18, 0x00 });
   CHECK(f.target.frames.size() - framesBefore == 48);
   for(std::size_t i = framesBefore; i < f.target.frames.size(); ++i) {
      CHECK(f.target.frames[i].command == 1);
      CHECK(f.target.frames[i].count == 128);
   }
   const Bytes data = f.transact(command({ 0xf4, 0x0c }));
   REQUIRE(data.size() == StLinkSwimProcessor::bufferSize);
   for(uint32_t i = 0; i < data.size(); ++i) {
      if(data[i] != f.target.read(address + i)) {
         FAIL("byte ", i);
      }
   }
   CHECK(f.target.protocolErrors == 0);
}

TEST_CASE("ST-Link SWIM: WRITEMEM streams WOTF frames while the data comes in") {
   Fixture f;
   f.connect();
   const std::size_t framesBefore = f.target.frames.size();
   constexpr uint32_t address = 0x1000;
   constexpr uint32_t length = 600;
   const Bytes data = pattern(length, 5);
   Bytes cmd = memCommand(0x0a, length, address);
   std::copy_n(data.begin(), 8, cmd.begin() + 8);
   f.send(cmd);
   CHECK(f.processor.canSubmit());

   // 8 + 4 * 64 = 264 bytes: the first frame of 255 bytes goes out before
   // the rest of the data.
   for(std::size_t offset = 8; offset < 8 + 4 * usbPacketSize; offset += usbPacketSize) {
      f.send(Bytes(data.begin() + static_cast<std::ptrdiff_t>(offset),
                   data.begin() + static_cast<std::ptrdiff_t>(offset + usbPacketSize)));
   }
   CHECK(f.target.frames.size() - framesBefore == 1);
   f.send(Bytes(data.begin() + 8 + 4 * usbPacketSize, data.end()));
   CHECK(f.status() == Bytes{ 0x00, 0x58, 0x02, 0x00 });
   REQUIRE(f.target.frames.size() - framesBefore == 3);
   CHECK(f.target.frames[framesBefore].count == 255);
   CHECK(f.target.frames[framesBefore + 1].count == 255);
   CHECK(f.target.frames[framesBefore + 2].count == 90);
   for(uint32_t i = 0; i < length; ++i) {
      CHECK(f.target.read(address + i) == data[i]);
   }

   // 64 bytes: one WOTF, as the real probe (capture stm8flash-write-block)
   const Bytes block = pattern(64, 9);
   cmd = memCommand(0x0a, 64, 0x9fc0);
   std::copy_n(block.begin(), 8, cmd.begin() + 8);
   f.send(cmd);
   f.send(Bytes(block.begin() + 8, block.end()));
   CHECK(f.status() == Bytes{ 0x00, 0x40, 0x00, 0x00 });
   CHECK(f.target.frames.size() - framesBefore == 4);
   CHECK(f.target.frames.back().count == 64);
   CHECK(f.target.protocolErrors == 0);
}

TEST_CASE("ST-Link SWIM: target pins") {
   protocol::TargetPinOwner owner;
   Fixture f;
   f.processor.sharePins(owner, protocol::PinClient::StLinkSwim);
   REQUIRE(owner.acquire(protocol::PinClient::CmsisDapBulk));

   // ENTER while CMSIS-DAP owns the pins: mode 03, but each status command
   // gets 05 and the probe does not drive the pins.
   f.send(command({ 0xf4, 0x00 }));
   CHECK(f.transact(command({ 0xf5 })) == Bytes{ 0x03, 0x00 });
   f.send(command({ 0xf4, 0x04 }));
   CHECK(f.status() == Bytes{ 0x05, 0, 0, 0 });
   f.send(memCommand(0x0b, 2, 0x7f98));
   CHECK(f.status() == Bytes{ 0x05, 0, 0, 0 });
   CHECK(f.target.initCalls == 0);
   CHECK_FALSE(f.target.active);

   // The owner gives the pins back: the next command takes them.
   owner.release(protocol::PinClient::CmsisDapBulk);
   f.send(command({ 0xf4, 0x04 }));
   CHECK(f.status() == Bytes{ 0, 0, 0, 0 });
   CHECK(owner.owner() == protocol::PinClient::StLinkSwim);
   CHECK(f.target.initCalls == 1);

   f.send(command({ 0xf4, 0x01 }));
   CHECK(owner.owner() == protocol::PinClient::None);
   CHECK(f.target.finiCalls == 1);

   // USB reset: the pins go back, the mode is idle.
   f.send(command({ 0xf4, 0x00 }));
   CHECK(owner.owner() == protocol::PinClient::StLinkSwim);
   f.send(command({ 0xf5 }));
   f.processor.hostGone();
   CHECK_FALSE(f.processor.hasReply());
   CHECK(owner.owner() == protocol::PinClient::None);
   CHECK(f.processor.mode() == stlink::mode::idle);
   CHECK(f.target.finiCalls == 2);
}

TEST_CASE("ST-Link SWIM: errors") {
   SUBCASE("a status command before ENTER") {
      Fixture f;
      f.send(command({ 0xf4, 0x04 }));
      CHECK(f.status() == Bytes{ 0x05, 0, 0, 0 });
      CHECK(f.target.initCalls == 0);
   }
   SUBCASE("no target") {
      Fixture f;
      f.target.present = false;
      f.send(command({ 0xf4, 0x00 }));
      f.send(command({ 0xf4, 0x04 }));
      CHECK(f.status() == Bytes{ 0x04, 0, 0, 0 });
      f.send(memCommand(0x0b, 1, 0x7f80));
      CHECK(f.status() == Bytes{ 0x04, 0, 0, 0 });
   }
   SUBCASE("lengths of more than 6144 bytes") {
      Fixture f;
      f.connect();
      f.send(memCommand(0x0b, 6145, 0x8000));
      CHECK(f.status() == Bytes{ 0x05, 0, 0, 0 });
      // No data for READBUF
      f.send(command({ 0xf4, 0x0c }));
      CHECK_FALSE(f.processor.hasReply());
      // The data phase of a refused WRITEMEM is dropped: the next packet
      // after it is a command again.
      f.send(memCommand(0x0a, 6145, 0x0000));
      f.send(Bytes(6145 - 8, 0x55));
      CHECK(f.status() == Bytes{ 0x05, 0, 0, 0 });
      CHECK(f.target.read(0x0000) != 0x55);
      CHECK(f.transact(command({ 0xf5 })) == Bytes{ 0x03, 0x00 });
   }
   SUBCASE("the target stops in a write") {
      Fixture f;
      f.connect();
      const Bytes data = pattern(300, 1);
      Bytes cmd = memCommand(0x0a, 300, 0x1000);
      std::copy_n(data.begin(), 8, cmd.begin() + 8);
      f.send(cmd);
      f.send(Bytes(data.begin() + 8, data.begin() + 8 + 4 * usbPacketSize));
      f.target.mute = true;
      f.send(Bytes(data.begin() + 8 + 4 * usbPacketSize, data.end()));
      // The first frame of 255 bytes is done.
      CHECK(f.status() == Bytes{ 0x04, 0xff, 0x00, 0x00 });
      CHECK(f.transact(command({ 0xf5 })) == Bytes{ 0x03, 0x00 });
   }
   SUBCASE("a new command stops a read") {
      Fixture f;
      f.connect();
      f.send(memCommand(0x0b, 1024, 0x8000));
      REQUIRE(f.processor.runNext());
      CHECK(f.processor.busy());
      CHECK(f.transact(command({ 0xf5 })) == Bytes{ 0x03, 0x00 });
      CHECK_FALSE(f.processor.busy());
      CHECK_FALSE(f.processor.runNext());
      CHECK(f.target.idle());
   }
}

namespace {

bool isCommand(const mupptest::Transfer &t, uint8_t cmd, uint8_t sub) {
   return t.out.size() == StLinkSwimProcessor::commandSize && t.out[0] == cmd && t.out[1] == sub;
}

// Replays a trace through the processor on the mock target.
// - Before each READMEM, the mock target gets the data of the READBUF reply
//   after it. The trace thus gives the data of the target.
// - A READSTATUS with a busy reply (01) runs no frame before it, and only
//   byte 0 is checked: the bytes done of a busy reply depend on the time.
//   Before another READSTATUS, the running command ends. Thus the data of
//   WRITEMEM starts no frame.
// - GET_CURRENT_MODE: only the mode byte is checked, and 01 (mass storage
//   on the real probe after DFU_EXIT or EXIT) matches 00 (docs/swim.md,
//   "Firmware behaviour", idle mode).
void replay(const std::string &name, uint16_t vid, uint16_t pid) {
   Fixture f(vid, pid);
   const auto transfers = mupptest::loadTrace(name);
   REQUIRE_FALSE(transfers.empty());
   for(std::size_t i = 0; i < transfers.size(); ++i) {
      const mupptest::Transfer &t = transfers[i];
      CAPTURE(name);
      CAPTURE(t.line);
      const bool status = isCommand(t, 0xf4, 0x09);
      const bool busy = status && !t.in.empty() && t.in[0] == stlink::status::busy;
      if(status && !busy) {
         f.drain();
      }
      if(isCommand(t, 0xf4, 0x0b)) {
         const uint32_t length = (t.out[2] << 8) | t.out[3];
         const uint32_t address = (t.out[4] << 24) | (t.out[5] << 16) | (t.out[6] << 8) | t.out[7];
         for(std::size_t j = i + 1; j < transfers.size(); ++j) {
            if(isCommand(transfers[j], 0xf4, 0x0c)) {
               if(!transfers[j].prefix && transfers[j].in.size() == length) {
                  for(uint32_t k = 0; k < length; ++k) {
                     f.target.memory[address + k] = transfers[j].in[k];
                  }
               }
               break;
            }
         }
      }
      // The data phase of WRITEMEM
      const bool data = i > 0 && isCommand(transfers[i - 1], 0xf4, 0x0a) &&
                        static_cast<uint32_t>((transfers[i - 1].out[2] << 8) | transfers[i - 1].out[3]) >
                        StLinkSwimProcessor::commandDataSize;
      f.send(t.out, !data);
      if(t.in.empty() && !t.prefix) {
         CHECK_FALSE(f.processor.hasReply());
         continue;
      }
      const Bytes reply = f.take();
      if(busy) {
         CHECK(reply[0] == stlink::status::busy);
      } else if(isCommand(t, 0xf5, 0x00)) {
         REQUIRE(reply.size() == 2);
         CHECK(reply[0] == (t.in[0] == 0x01 ? 0x00 : t.in[0]));
      } else if(t.prefix) {
         REQUIRE(reply.size() >= t.in.size());
         CHECK(Bytes(reply.begin(), reply.begin() + static_cast<std::ptrdiff_t>(t.in.size())) == t.in);
      } else {
         CHECK(reply == t.in);
      }
   }
   CHECK_FALSE(f.processor.busy());
   CHECK(f.target.bitErrors == 0);
   CHECK(f.target.protocolErrors == 0);
}

} // namespace

TEST_CASE("Replay: ST-Link SWIM, OpenOCD connect") {
   replay("stlink-swim-openocd-connect.trace", testVid, testPid);
}

TEST_CASE("Replay: ST-Link SWIM, OpenOCD memory access") {
   replay("stlink-swim-openocd-memory.trace", testVid, testPid);
}

TEST_CASE("Replay: ST-Link SWIM, stm8flash write") {
   replay("stlink-swim-stm8flash-write.trace", testVid, testPid);
}

TEST_CASE("Replay: ST-Link SWIM, captures of a real ST-Link/V2") {
   for(const char *capture : { "openocd-connect-cold", "openocd-connect-warm", "stm8flash-read-flash",
                               "stm8flash-write-unchanged", "stm8flash-write-block" }) {
      replay(std::string("stlink-swim-capture-") + capture + ".trace", stVid, stPid);
   }
}
