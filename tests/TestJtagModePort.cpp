// SPDX-License-Identifier: GPL-3.0-or-later
// The JTAG wire mode (jtag/JtagModePort.h) on two fake ports, and auto on a
// mock 4-wire TAP and the OScan1 engine with a mock TAP.7.

#include "jtag/JtagModePort.h"
#include "jtag/OScan1Port.h"

#include "MockCJtagPins.h"

#include <doctest/doctest.h>

#include <array>
#include <cstdint>
#include <string>
#include <utility>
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

constexpr uint32_t idcode = 0x0B9B'E02Fu;

// A 4-wire TAP with IDCODE behind a JTAG port. Without a target, TDO stays
// at tdoLevel: high with the pull-up, or a TAP that does not drive it (a
// TI ICEPick part in 2-pin mode).
class MockFourWireTap final : public protocol::JtagPort {
   public:
   void init() override {
      ++inits;
      if(cJtagTarget != nullptr) {
         // TMS is TMSC: the target must not drive it in OScan1 now.
         CHECK(cJtagTarget->format() != mupptest::MockCJtagPins::Format::OScan1);
      }
   }
   void fini() override {
      ++finis;
   }
   bool setSpeed(uint32_t /*kHz*/) override {
      return true;
   }
   bool shift(uint32_t bitCount, art::span<const uint8_t> tdi, art::span<const uint8_t> tms, art::span<uint8_t> tdo) override {
      CHECK(inits == finis + 1);
      for(uint32_t bit = 0; bit < bitCount; ++bit) {
         const bool tmsBit = ((tms[bit / 8] >> (bit % 8)) & 1u) != 0;
         const bool tdiBit = ((tdi[bit / 8] >> (bit % 8)) & 1u) != 0;
         bool out = tdoLevel;
         if(present && state_ == Tap::ShiftDr) {
            out = (dr_ & 1u) != 0;
            dr_ = dr_ >> 1 | static_cast<uint32_t>(tdiBit) << 31;
         } else if(present && state_ == Tap::CaptureDr) {
            dr_ = idcode;
         }
         if(out) {
            tdo[bit / 8] = static_cast<uint8_t>(tdo[bit / 8] | 1u << (bit % 8));
         }
         state_ = jtag::oscan1::nextTap(state_, tmsBit);
      }
      return true;
   }

   bool present{ true };
   bool tdoLevel{ true };
   // The cJTAG target on the same TMS/TMSC pin, nullptr for none
   const mupptest::MockCJtagPins *cJtagTarget{ nullptr };
   int inits{ 0 };
   int finis{ 0 };

   private:
   using Tap = jtag::oscan1::Tap;
   Tap state_{ Tap::Idle };
   uint32_t dr_{ 0 };
};

using CJtagPins = mupptest::MockCJtagPins;
using CJtagFormat = CJtagPins::Format;

// A TI ICEPick part: dormant after power-on, then online in 2-pin mode,
// with the command window
CJtagPins tiTarget() {
   CJtagPins pins(CJtagFormat::Dormant);
   pins.resetFormat = CJtagFormat::Standard;
   pins.acceptsCommands = true;
   return pins;
}

// A Nuclei core: offline, with online activation
CJtagPins nucleiTarget() {
   CJtagPins pins(CJtagFormat::Offline);
   pins.acceptsActivation = true;
   return pins;
}

int noTargets = 0;
void countNoTarget() {
   ++noTargets;
}

jtag::OScan1Port<CJtagPins> *escapePort = nullptr;
void resetEscape() {
   escapePort->resetEscape();
}

// Auto on a mock 4-wire TAP and the OScan1 engine on mock pins
struct TapBench {
   explicit TapBench(CJtagPins targetPins)
      : pins(std::move(targetPins)) {
      noTargets = 0;
      escapePort = &oscan1;
      fourWire.cJtagTarget = &pins;
      REQUIRE(oscan1.setSpeed(1000));
   }

   MockFourWireTap fourWire;
   CJtagPins pins;
   jtag::OScan1Port<CJtagPins> oscan1{ pins };
   JtagModePort port{ fourWire, oscan1, WireMode::Auto, resetEscape, countNoTarget };
};

// From Run-Test/Idle or Test-Logic-Reset: 32 bits of DR, then Run-Test/Idle
uint32_t readDr(JtagModePort &port) {
   constexpr unsigned first = 4;
   std::array<uint8_t, 5> tdi{};
   std::array<uint8_t, 5> tms{};
   std::array<uint8_t, 5> tdo{};
   tms[0] = 0x02;
   tms[4] = 0x18;
   REQUIRE(port.shift(38, tdi, tms, tdo));
   uint32_t value = 0;
   for(unsigned i = 0; i < 32; ++i) {
      const unsigned bit = first + i;
      value |= static_cast<uint32_t>((tdo[bit / 8] >> (bit % 8)) & 1u) << i;
   }
   return value;
}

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
   // A valid IDCODE on the 4-wire port: the cJTAG port does not start
   bench.fourWire.tdoFill = 0xAA;
   bench.port.init();
   CHECK(bench.port.wire() == WireMode::FourWire);
   bench.port.fini();
   // The result stays until the next mode change
   CHECK(bench.port.wire() == WireMode::FourWire);
   CHECK(bench.fourWire.calls == Calls{ "init", "shift 43", "fini" });
   CHECK(bench.cJtag.calls.empty());
   bench.port.setMode(WireMode::CJtag);
   bench.port.setMode(WireMode::Auto);
   CHECK_FALSE(bench.port.wire().has_value());
}

TEST_CASE("JtagModePort: auto tries 4-wire, then cJTAG from Run-Test/Idle") {
   Bench bench;
   bench.cJtag.tdoFill = 0x55;
   bench.port.setMode(WireMode::Auto);
   bench.port.init();
   CHECK(bench.port.wire() == WireMode::CJtag);
   CHECK(bench.fourWire.calls == Calls{ "init", "shift 43", "fini" });
   // No Test-Logic-Reset in the cJTAG scan: 5 bits less
   CHECK(bench.cJtag.calls == Calls{ "init", "shift 38" });
   // The host bits go to the cJTAG port
   CHECK(shiftByte(bench.port) == 0x55);
}

TEST_CASE("JtagModePort: auto on an active port restarts it and finds the wire") {
   Bench bench;
   bench.fourWire.tdoFill = 0xAA;
   bench.port.setMode(WireMode::CJtag);
   bench.port.init();
   bench.port.setMode(WireMode::Auto);
   CHECK(bench.port.wire() == WireMode::FourWire);
   CHECK(bench.cJtag.calls == Calls{ "init", "fini" });
   CHECK(bench.fourWire.calls == Calls{ "init", "shift 43" });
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

TEST_CASE("JtagModePort: auto finds a 4-wire TAP, the cJTAG port does not start") {
   TapBench bench(nucleiTarget());
   bench.port.init();
   CHECK(bench.port.wire() == WireMode::FourWire);
   CHECK(bench.fourWire.inits == 1);
   CHECK(bench.fourWire.finis == 0);
   // Only the reset escape on the cJTAG pins, released again
   CHECK(bench.pins.escapes == std::vector<unsigned>{ jtag::oscan1::resetEscapeEdges });
   CHECK(bench.pins.inits == bench.pins.finis);
   CHECK(bench.pins.activations.empty());
   CHECK(noTargets == 0);
   CHECK(readDr(bench.port) == idcode);
}

TEST_CASE("JtagModePort: auto finds a cJTAG TAP with the escapes") {
   TapBench bench(nucleiTarget());
   bench.fourWire.present = false;
   bench.port.init();
   CHECK(bench.port.wire() == WireMode::CJtag);
   CHECK(bench.oscan1.startup() == jtag::oscan1::Startup::Escape);
   // The 4-wire port is released
   CHECK(bench.fourWire.inits == 1);
   CHECK(bench.fourWire.finis == 1);
   CHECK(bench.pins.contentions == 0);
   CHECK(noTargets == 0);
   CHECK(readDr(bench.port) == idcode);
}

TEST_CASE("JtagModePort: auto selects cJTAG for a TI ICEPick part with 4 wires") {
   // In 2-pin mode the TAP does not drive TDO: the 4-wire scan reads the
   // pull-up. The command window then starts OScan1.
   TapBench bench(tiTarget());
   bench.fourWire.present = false;
   bench.port.init();
   CHECK(bench.port.wire() == WireMode::CJtag);
   CHECK(bench.oscan1.startup() == jtag::oscan1::Startup::CommandWindow);
   CHECK(bench.pins.contentions == 0);
   CHECK(noTargets == 0);
   CHECK(readDr(bench.port) == idcode);
   // The command window and STFMT ran once: the IDCODE check of auto did
   // not go through Test-Logic-Reset.
   CHECK(bench.pins.commands.size() == 5);
}

TEST_CASE("JtagModePort: auto without a target falls back to 4-wire with a warning") {
   for(const bool tdoLevel : { true, false }) {
      CAPTURE(tdoLevel);
      TapBench bench(CJtagPins(CJtagFormat::Offline));
      bench.fourWire.present = false;
      bench.fourWire.tdoLevel = tdoLevel;
      bench.port.init();
      CHECK(bench.port.wire() == WireMode::FourWire);
      CHECK(noTargets == 1);
      // The cJTAG port is released, the 4-wire port is started
      CHECK(bench.pins.inits == bench.pins.finis);
      CHECK(bench.fourWire.inits == 2);
      CHECK(bench.fourWire.finis == 1);
      bench.port.fini();
      CHECK(bench.fourWire.finis == 2);
   }
}

TEST_CASE("JtagModePort: the result of auto stays until the next port start") {
   TapBench bench(nucleiTarget());
   bench.fourWire.present = false;
   bench.port.init();
   REQUIRE(bench.port.wire() == WireMode::CJtag);
   // A host reset sequence does not detect again
   static_cast<void>(readDr(bench.port));
   CHECK(bench.fourWire.inits == 1);
   bench.port.fini();
   CHECK(bench.port.wire() == WireMode::CJtag);
   // The next start finds the 4-wire TAP
   bench.fourWire.present = true;
   bench.port.init();
   CHECK(bench.port.wire() == WireMode::FourWire);
   CHECK(bench.pins.inits == bench.pins.finis);
}

TEST_CASE("JtagModePort: auto sends a reset escape before the 4-wire try") {
   // A Nuclei target that is still online in OScan1 from the last session
   TapBench bench(nucleiTarget());
   bench.fourWire.present = false;
   bench.port.init();
   REQUIRE(bench.port.wire() == WireMode::CJtag);
   bench.port.fini();
   REQUIRE(bench.pins.format() == CJtagFormat::OScan1);
   const auto escapes = bench.pins.escapes.size();
   // The 4-wire init() checks that the target is not in OScan1.
   bench.port.init();
   CHECK(bench.port.wire() == WireMode::CJtag);
   CHECK(bench.pins.escapes.size() > escapes);
   CHECK(bench.pins.escapes[escapes] == jtag::oscan1::resetEscapeEdges);
   CHECK(bench.pins.contentions == 0);
   CHECK(bench.pins.inits == bench.pins.finis + 1);
   CHECK(readDr(bench.port) == idcode);
}

TEST_CASE("JtagModePort: the fixed modes send no reset escape") {
   TapBench bench(nucleiTarget());
   bench.port.setMode(WireMode::FourWire);
   bench.port.init();
   bench.port.fini();
   CHECK(bench.pins.inits == 0);
   CHECK(bench.pins.escapes.empty());
}
