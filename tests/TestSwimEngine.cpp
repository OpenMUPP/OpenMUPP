// SPDX-License-Identifier: GPL-3.0-or-later
// The SWIM engine on a mock STM8 target: the entry sequence, the sync
// frame, the communication reset, ROTF, WOTF and SRST frames, the speed
// switch, NACK and parity retries, the errors, the time of a 6144-byte
// read, and the Background calls.

#include "swim/SwimEngine.h"

#include "MockBackground.h"
#include "MockSwimTarget.h"

#include <doctest/doctest.h>

#include <array>
#include <cstdint>
#include <vector>

namespace {

using swim::SwimStatus;
using Engine = swim::SwimEngine<mupptest::MockSwimTarget>;
using mupptest::MockSwimTarget;

constexpr double clockHz = MockSwimTarget::clockHz;

double us(uint64_t cycles) {
   return static_cast<double>(cycles) * 1e6 / clockHz;
}

struct Fixture {
   explicit Fixture(double targetHz = 7'940'000.0, protocol::Background *background = nullptr)
      : target(targetHz)
      , engine(target, background) {
      engine.connect();
   }

   // Entry and SWIM_CSR = SAFE_MASK | SWIM_DM (| HS), as OpenOCD
   void connect(bool high = false) {
      REQUIRE(engine.enter() == SwimStatus::Ok);
      const uint8_t csr = high ? 0xB0 : 0xA0;
      REQUIRE(engine.write(MockSwimTarget::csrAddress, &csr, 1) == SwimStatus::Ok);
      engine.setSpeed(high);
   }

   MockSwimTarget target;
   Engine engine;
};

std::vector<uint8_t> pattern(uint32_t length, uint8_t seed) {
   std::vector<uint8_t> data(length);
   for(uint32_t i = 0; i < length; ++i) {
      data[i] = static_cast<uint8_t>(i * 13u + seed);
   }
   return data;
}

} // namespace

TEST_CASE("SWIM: the entry sequence has the timing of the real probe") {
   Fixture f;
   CHECK(f.target.initCalls == 1);
   CHECK_FALSE(f.engine.synced());
   REQUIRE(f.engine.enter() == SwimStatus::Ok);
   CHECK(f.engine.synced());
   CHECK(f.target.active);
   CHECK(f.target.syncs == 1);

   // 9 lows and 8 highs, then the release
   const auto &e = f.target.lastEdges;
   REQUIRE(e.size() == 18);
   CHECK(e.front().low);
   CHECK(us(e[1].time - e[0].time) == doctest::Approx(1316.7).epsilon(0.002));
   for(std::size_t i = 1; i < 17; ++i) {
      CAPTURE(i);
      const double expected = i <= 8 ? 666.667 : 333.333;
      CHECK(us(e[i + 1].time - e[i].time) == doctest::Approx(expected).epsilon(0.002));
   }
   CHECK_FALSE(e.back().low);

   // The sync frame: 128 periods of the target clock. The wire is at low
   // speed.
   CHECK(static_cast<double>(f.engine.syncCycles()) == doctest::Approx(128.0 * f.target.periodCycles).epsilon(0.01));
   CHECK_FALSE(f.engine.highSpeed());
}

TEST_CASE("SWIM: write and read at both speeds and at target clocks from 4.5 to 20 MHz") {
   for(const double targetHz : { 4'500'000.0, 7'940'000.0, 8'000'000.0, 10'000'000.0, 16'000'000.0, 20'000'000.0 }) {
      for(const bool high : { false, true }) {
         CAPTURE(targetHz);
         CAPTURE(high);
         Fixture f{ targetHz };
         f.connect(high);
         CHECK(f.target.highSpeed == high);
         CHECK(f.engine.highSpeed() == high);

         const auto data = pattern(40, 0x31);
         REQUIRE(f.engine.write(0x0100, data.data(), 40) == SwimStatus::Ok);
         std::array<uint8_t, 40> back{};
         REQUIRE(f.engine.read(0x0100, back.data(), 40) == SwimStatus::Ok);
         CHECK(std::vector<uint8_t>(back.begin(), back.end()) == data);

         // Each probe bit decodes to its value, and the frames after the
         // switch have the bit length of the speed.
         CHECK(f.target.bitErrors == 0);
         CHECK(f.target.protocolErrors == 0);
         CHECK(f.target.probeNacks == 0);
         REQUIRE(f.target.frames.size() == 3);
         CHECK(f.target.frames[0].bitPeriods == doctest::Approx(22.0).epsilon(0.03));
         for(std::size_t i = 1; i < 3; ++i) {
            CHECK(f.target.frames[i].highSpeed == high);
            CHECK(f.target.frames[i].bitPeriods == doctest::Approx(high ? 10.0 : 22.0).epsilon(0.03));
         }
      }
   }
}

TEST_CASE("SWIM: an active target sees the entry sequence as a communication reset") {
   Fixture f;
   f.connect(true);
   REQUIRE(f.engine.enter() == SwimStatus::Ok);
   CHECK(f.target.syncs == 2);
   CHECK_FALSE(f.target.highSpeed);
   CHECK_FALSE(f.engine.highSpeed());
   uint8_t csr = 0;
   REQUIRE(f.engine.rotf(MockSwimTarget::csrAddress, &csr, 1) == SwimStatus::Ok);
   CHECK(csr == 0xA0);
}

TEST_CASE("SWIM: the communication reset sets the low speed") {
   Fixture f;
   f.connect(true);
   REQUIRE(f.engine.commReset() == SwimStatus::Ok);
   CHECK(f.target.syncs == 2);
   // 16.6 us low
   REQUIRE(f.target.lastEdges.size() == 2);
   CHECK(us(f.target.lastEdges[1].time - f.target.lastEdges[0].time) == doctest::Approx(16.6).epsilon(0.01));
   CHECK_FALSE(f.target.highSpeed);
   CHECK_FALSE(f.engine.highSpeed());

   uint8_t value = 0;
   REQUIRE(f.engine.rotf(MockSwimTarget::csrAddress, &value, 1) == SwimStatus::Ok);
   CHECK(value == 0xA0);
   CHECK_FALSE(f.target.frames.back().highSpeed);
   CHECK(f.target.bitErrors == 0);

   // setSpeed() again after the reset
   const uint8_t hs = 0xB0;
   REQUIRE(f.engine.wotf(MockSwimTarget::csrAddress, &hs, 1) == SwimStatus::Ok);
   f.engine.setSpeed(true);
   REQUIRE(f.engine.rotf(0x0000, &value, 1) == SwimStatus::Ok);
   CHECK(f.target.frames.back().highSpeed);
   CHECK(f.target.frames.back().bitPeriods == doctest::Approx(10.0).epsilon(0.03));
}

TEST_CASE("SWIM: no sync frame") {
   SUBCASE("no target") {
      Fixture f;
      f.target.present = false;
      CHECK(f.engine.enter() == SwimStatus::NoSync);
      CHECK_FALSE(f.engine.synced());
   }
   SUBCASE("a SWIM clock below 4 MHz") {
      Fixture f{ 3'000'000.0 };
      CHECK(f.engine.enter() == SwimStatus::NoSync);
      CHECK_FALSE(f.engine.synced());
   }
   SUBCASE("a communication reset of an inactive target") {
      Fixture f;
      CHECK(f.engine.commReset() == SwimStatus::NoSync);
   }
   SUBCASE("frames before a sync, and after a failed sync") {
      Fixture f;
      uint8_t value = 0;
      CHECK(f.engine.rotf(0, &value, 1) == SwimStatus::NoSync);
      CHECK(f.engine.wotf(0, &value, 1) == SwimStatus::NoSync);
      CHECK(f.engine.srst() == SwimStatus::NoSync);
      f.connect();
      f.target.mute = true;
      CHECK(f.engine.commReset() == SwimStatus::NoSync);
      CHECK(f.engine.read(0, &value, 1) == SwimStatus::NoSync);
      // Only the WOTF of SWIM_CSR in connect()
      CHECK(f.target.transfers == 6);
   }
}

TEST_CASE("SWIM: SRST and NRST") {
   Fixture f;
   f.engine.setReset(true);
   CHECK(f.target.nrstLow);
   f.connect();
   f.engine.setReset(false);
   CHECK_FALSE(f.target.nrstLow);
   REQUIRE(f.engine.srst() == SwimStatus::Ok);
   CHECK(f.target.srsts == 1);
   CHECK(f.target.frames.back().command == 0);
   f.engine.disconnect();
   CHECK(f.target.finiCalls == 1);
   CHECK_FALSE(f.engine.synced());
}

TEST_CASE("SWIM: a READMEM of 6144 bytes in ROTF frames of 128 bytes, in less than 250 ms at low speed") {
   Fixture f;
   f.connect();
   // A gap of 2 us between two transfers (board and software)
   f.target.overheadCycles = 2 * MockSwimTarget::clockHz / 1'000'000;
   for(uint32_t i = 0; i < 6144; ++i) {
      f.target.memory[0x8000 + i] = static_cast<uint8_t>(i ^ (i >> 8));
   }
   f.target.frames.clear();
   std::vector<uint8_t> data(6144);
   const uint64_t start = f.target.time;
   REQUIRE(f.engine.read(0x8000, data.data(), 6144) == SwimStatus::Ok);
   const double ms = us(f.target.time - start) / 1000.0;
   MESSAGE("6144 bytes at low speed: ", ms, " ms");
   CHECK(ms < 250.0);
   CHECK(f.engine.bytesDone() == 6144);
   // No target bit lost in the gaps between the transfers
   CHECK(f.target.protocolErrors == 0);

   REQUIRE(f.target.frames.size() == 48);
   for(std::size_t i = 0; i < 48; ++i) {
      CHECK(f.target.frames[i].command == 1);
      CHECK(f.target.frames[i].count == 128);
      CHECK(f.target.frames[i].address == 0x8000 + 128 * i);
   }
   for(uint32_t i = 0; i < 6144; ++i) {
      if(data[i] != f.target.read(0x8000 + i)) {
         FAIL_CHECK("byte ", i);
         break;
      }
   }
}

TEST_CASE("SWIM: a long write in WOTF frames of up to 255 bytes") {
   Fixture f;
   f.connect();
   f.target.frames.clear();
   const auto data = pattern(300, 7);
   REQUIRE(f.engine.write(0x00FFF0, data.data(), 300) == SwimStatus::Ok);
   CHECK(f.engine.bytesDone() == 300);
   REQUIRE(f.target.frames.size() == 2);
   CHECK(f.target.frames[0].command == 2);
   CHECK(f.target.frames[0].count == 255);
   CHECK(f.target.frames[0].address == 0x00FFF0);
   CHECK(f.target.frames[1].count == 45);
   CHECK(f.target.frames[1].address == 0x00FFF0 + 255);
   for(uint32_t i = 0; i < 300; ++i) {
      CHECK(f.target.read(0x00FFF0 + i) == data[i]);
   }
}

TEST_CASE("SWIM: NACK and parity errors are retried") {
   Fixture f;
   f.connect();
   const auto data = pattern(8, 0x55);

   SUBCASE("a command") {
      f.target.nackCommands = 3;
      REQUIRE(f.engine.wotf(0x0200, data.data(), 8) == SwimStatus::Ok);
      CHECK(f.target.nackCommands == 0);
   }
   SUBCASE("WOTF data bytes") {
      f.target.nackBytes = 5;
      REQUIRE(f.engine.wotf(0x0200, data.data(), 8) == SwimStatus::Ok);
      CHECK(f.target.nackBytes == 0);
   }
   SUBCASE("ROTF bytes with a wrong parity") {
      REQUIRE(f.engine.wotf(0x0200, data.data(), 8) == SwimStatus::Ok);
      f.target.parityErrors = 2;
      std::array<uint8_t, 8> back{};
      REQUIRE(f.engine.rotf(0x0200, back.data(), 8) == SwimStatus::Ok);
      CHECK(f.target.probeNacks == 2);
      CHECK(std::vector<uint8_t>(back.begin(), back.end()) == data);
   }
   for(uint32_t i = 0; i < 8; ++i) {
      CHECK(f.target.read(0x0200 + i) == data[i]);
   }
   CHECK(f.target.protocolErrors == 0);
}

TEST_CASE("SWIM: a NACK that does not end gives Nack after swimNackTimeoutUs") {
   Fixture f;
   f.connect();
   uint8_t value = 0;

   SUBCASE("WOTF") {
      f.target.nackBytes = 1'000'000;
      const uint64_t start = f.target.time;
      CHECK(f.engine.wotf(0x0200, &value, 1) == SwimStatus::Nack);
      const double elapsed = us(f.target.time - start);
      CHECK(elapsed >= swim::swimNackTimeoutUs);
      // Plus the command, the count and the address before the byte
      CHECK(elapsed < swim::swimNackTimeoutUs + 300.0);
   }
   SUBCASE("ROTF") {
      f.target.parityErrors = 1'000'000;
      CHECK(f.engine.rotf(0x0200, &value, 1) == SwimStatus::Nack);
   }
}

TEST_CASE("SWIM: a target that stops to answer gives NoResponse") {
   Fixture f;
   f.connect();
   std::vector<uint8_t> data(300);
   f.target.mute = true;
   CHECK(f.engine.read(0x8000, data.data(), 300) == SwimStatus::NoResponse);
   CHECK(f.engine.bytesDone() == 0);
   CHECK(f.engine.srst() == SwimStatus::NoResponse);

   // The bytes done count the frames that ended.
   f.target.mute = false;
   REQUIRE(f.engine.commReset() == SwimStatus::Ok);
   f.target.frames.clear();
   // Mute after the first frame of 128 bytes
   // The command, 3 address bytes, the last with data byte 0, 127 ACKs with
   // the next byte, the last ACK
   const int transfersPerFrame = 1 + 3 + 1 + 127 + 1;
   const int start = f.target.transfers;
   struct Mute final : protocol::Background {
      MockSwimTarget *target;
      int limit;
      void service() override {
         if(target->transfers >= limit) {
            target->mute = true;
         }
      }
   } mute;
   mute.target = &f.target;
   mute.limit = start + transfersPerFrame;
   Engine engine{ f.target, &mute };
   REQUIRE(engine.commReset() == SwimStatus::Ok);
   CHECK(engine.read(0x8000, data.data(), 300) == SwimStatus::NoResponse);
   CHECK(engine.bytesDone() == 128);
}

TEST_CASE("SWIM: invalid counts and addresses") {
   Fixture f;
   f.connect();
   const int transfers = f.target.transfers;
   std::array<uint8_t, 256> data{};
   CHECK(f.engine.rotf(0, data.data(), 0) == SwimStatus::InvalidArgument);
   CHECK(f.engine.rotf(0, data.data(), 256) == SwimStatus::InvalidArgument);
   CHECK(f.engine.wotf(0x1000000, data.data(), 1) == SwimStatus::InvalidArgument);
   CHECK(f.engine.wotf(0xFFFFFF, data.data(), 2) == SwimStatus::InvalidArgument);
   CHECK(f.engine.read(0xFFFF00, data.data(), 257) == SwimStatus::InvalidArgument);
   CHECK(f.engine.read(0x1000000, data.data(), 1) == SwimStatus::InvalidArgument);
   CHECK(f.target.transfers == transfers);
   // The last byte of the address space
   CHECK(f.engine.wotf(0xFFFFFF, data.data(), 1) == SwimStatus::Ok);
   CHECK(f.engine.read(0xFFFF00, data.data(), 256) == SwimStatus::Ok);
   uint8_t none = 0;
   CHECK(f.engine.read(0, &none, 0) == SwimStatus::Ok);
}

TEST_CASE("SWIM: the Background runs in the entry waits and between frames, not inside a frame") {
   MockSwimTarget *target = nullptr;
   mupptest::MockBackground background{ [&] {
      return mupptest::MockBackground::Call{ static_cast<uint32_t>(target->time), target->idle(), 0 };
   } };
   Fixture f{ 7'940'000.0, &background };
   target = &f.target;

   REQUIRE(f.engine.enter() == SwimStatus::Ok);
   // The entry sequence takes 9.35 ms: a call each ms
   CHECK(background.calls.size() >= 8);
   CHECK(background.calls.size() <= 10);

   background.calls.clear();
   std::vector<uint8_t> data(6144);
   REQUIRE(f.engine.read(0x8000, data.data(), 6144) == SwimStatus::Ok);
   // A frame of 128 bytes takes 4 ms: a call before each frame after the
   // first
   CHECK(background.calls.size() >= 47);
   for(const auto &call : background.calls) {
      CHECK(call.clock);
   }
}
