// SPDX-License-Identifier: GPL-3.0-or-later
// The JTAG wire mode (jtag/JtagModePort.h) on two fake ports.

#include "jtag/JtagModePort.h"

#include <doctest/doctest.h>

#include <array>
#include <cstdint>
#include <string>
#include <vector>

namespace {

using jtag::JtagModePort;
using jtag::WireMode;

// Records the calls. shift() fills TDO with tdoFill.
class FakePort final : public protocol::JtagPort {
   public:
   void init() override {
      calls.emplace_back("init");
   }
   void fini() override {
      calls.emplace_back("fini");
   }
   bool setSpeed(uint32_t kHz) override {
      calls.push_back("speed " + std::to_string(kHz));
      return kHz != 0 || adaptive;
   }
   bool shift(uint32_t bitCount, art::span<const uint8_t>, art::span<const uint8_t>, art::span<uint8_t> tdo) override {
      calls.push_back("shift " + std::to_string(bitCount));
      for(auto &byte : tdo) {
         byte = tdoFill;
      }
      return true;
   }

   std::vector<std::string> calls;
   uint8_t tdoFill{ 0 };
   bool adaptive{ false };
};

using Calls = std::vector<std::string>;

struct Bench {
   FakePort fourWire;
   FakePort cJtag;
   JtagModePort port{ fourWire, cJtag };
};

uint8_t shiftByte(JtagModePort &port) {
   const std::array<uint8_t, 1> tdi{ 0x5A };
   const std::array<uint8_t, 1> tms{ 0 };
   std::array<uint8_t, 1> tdo{};
   CHECK(port.shift(8, tdi, tms, tdo));
   return tdo[0];
}

} // namespace

TEST_CASE("JtagModePort: 4-wire is the mode at the start") {
   Bench bench;
   bench.fourWire.tdoFill = 0xA5;
   CHECK(bench.port.mode() == WireMode::FourWire);
   bench.port.init();
   CHECK(shiftByte(bench.port) == 0xA5);
   bench.port.fini();
   CHECK(bench.fourWire.calls == Calls{ "init", "shift 8", "fini" });
   CHECK(bench.cJtag.calls.empty());
}

TEST_CASE("JtagModePort: cJTAG forwards to the OScan1 port") {
   Bench bench;
   bench.cJtag.tdoFill = 0x3C;
   bench.port.setMode(WireMode::CJtag);
   CHECK(bench.port.mode() == WireMode::CJtag);
   bench.port.init();
   CHECK(shiftByte(bench.port) == 0x3C);
   bench.port.fini();
   CHECK(bench.cJtag.calls == Calls{ "init", "shift 8", "fini" });
   CHECK(bench.fourWire.calls.empty());
}

TEST_CASE("JtagModePort: a mode change restarts an active port") {
   Bench bench;
   bench.port.init();
   bench.port.setMode(WireMode::CJtag);
   CHECK(bench.port.mode() == WireMode::CJtag);
   CHECK(bench.fourWire.calls == Calls{ "init", "fini" });
   CHECK(bench.cJtag.calls == Calls{ "init" });
   // The same mode again: no restart
   bench.port.setMode(WireMode::CJtag);
   CHECK(bench.cJtag.calls == Calls{ "init" });
   bench.port.fini();
   CHECK(bench.cJtag.calls == Calls{ "init", "fini" });
   // A change while the port is not active starts nothing
   bench.port.setMode(WireMode::FourWire);
   CHECK(bench.fourWire.calls == Calls{ "init", "fini" });
   CHECK(bench.cJtag.calls == Calls{ "init", "fini" });
}

TEST_CASE("JtagModePort: the mode at the start can be cJTAG") {
   FakePort fourWire;
   FakePort cJtag;
   JtagModePort port{ fourWire, cJtag, WireMode::CJtag };
   CHECK(port.mode() == WireMode::CJtag);
   port.init();
   CHECK(cJtag.calls == Calls{ "init" });
   CHECK(fourWire.calls.empty());
}

TEST_CASE("JtagModePort: the wire is known in the fixed modes, and in auto after init()") {
   Bench bench;
   CHECK(bench.port.wire() == WireMode::FourWire);
   bench.port.setMode(WireMode::CJtag);
   CHECK(bench.port.wire() == WireMode::CJtag);
   bench.port.setMode(WireMode::Auto);
   CHECK_FALSE(bench.port.wire().has_value());
   // Auto without the detection: 4-wire
   bench.port.init();
   CHECK(bench.port.wire() == WireMode::FourWire);
   bench.port.fini();
   // The result stays until the next mode change
   CHECK(bench.port.wire() == WireMode::FourWire);
   CHECK(bench.fourWire.calls == Calls{ "init", "fini" });
   CHECK(bench.cJtag.calls.empty());
   bench.port.setMode(WireMode::CJtag);
   bench.port.setMode(WireMode::Auto);
   CHECK_FALSE(bench.port.wire().has_value());
}

TEST_CASE("JtagModePort: auto on an active port restarts it and finds the wire") {
   Bench bench;
   bench.port.setMode(WireMode::CJtag);
   bench.port.init();
   bench.port.setMode(WireMode::Auto);
   CHECK(bench.port.wire() == WireMode::FourWire);
   CHECK(bench.cJtag.calls == Calls{ "init", "fini" });
   CHECK(bench.fourWire.calls == Calls{ "init" });
}

TEST_CASE("JtagModePort: the speed goes to both ports, the result is of the mode") {
   Bench bench;
   bench.fourWire.adaptive = true;
   CHECK(bench.port.setSpeed(1000));
   CHECK(bench.port.setSpeed(0));
   CHECK(bench.fourWire.calls == Calls{ "speed 1000", "speed 0" });
   CHECK(bench.cJtag.calls == Calls{ "speed 1000", "speed 0" });
   bench.port.setMode(WireMode::CJtag);
   CHECK_FALSE(bench.port.setSpeed(0));
   CHECK(bench.port.setSpeed(500));
}
