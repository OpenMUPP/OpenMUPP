// SPDX-License-Identifier: GPL-3.0-or-later
// The cJTAG OScan1 engine on mock pins with a mock TAP.7.

#include "jtag/OScan1Port.h"

#include "MockBackground.h"
#include "MockCJtagPins.h"

#include <doctest/doctest.h>

#include <cstdint>
#include <utility>
#include <vector>

namespace {

using jtag::OScan1Port;
using jtag::oscan1::Startup;
using Pins = mupptest::MockCJtagPins;
using Format = Pins::Format;

constexpr uint32_t idcode = 0x0B9B'E02Fu;

// A TI ICEPick part: dormant after power-on, then online in 2-pin mode,
// with the command window
Pins tiTarget() {
   Pins pins(Format::Dormant);
   pins.resetFormat = Format::Standard;
   pins.acceptsCommands = true;
   return pins;
}

// The commands of the command window method
const std::vector<std::pair<unsigned, unsigned>> tiCommands{ { 1, 1 }, { 3, 9 }, { 4, 4 }, { 7, 0 }, { 0, 1 } };

bool bitOf(const std::vector<uint8_t> &bytes, std::size_t index) {
   return ((bytes[index / 8] >> (index % 8)) & 1u) != 0;
}

void setBit(std::vector<uint8_t> &bytes, std::size_t index) {
   bytes[index / 8] = static_cast<uint8_t>(bytes[index / 8] | 1u << (index % 8));
}

std::vector<uint8_t>
shift(OScan1Port<Pins> &port, uint32_t bitCount, const std::vector<uint8_t> &tdi, const std::vector<uint8_t> &tms) {
   std::vector<uint8_t> tdo(tdi.size(), 0);
   REQUIRE(port.shift(bitCount, art::span<const uint8_t>(tdi.data(), tdi.size()),
                      art::span<const uint8_t>(tms.data(), tms.size()), art::span<uint8_t>(tdo.data(), tdo.size())));
   return tdo;
}

// Test-Logic-Reset, then Shift-DR: `length` bits of data in, the last one
// to Exit1-DR, then Update-DR and Run-Test/Idle. Returns the bits out.
uint64_t drScan(OScan1Port<Pins> &port, uint64_t data, unsigned length) {
   constexpr unsigned first = 9;
   const unsigned bitCount = first + length + 2;
   std::vector<uint8_t> tdi(protocol::jtagRaw::byteCount(bitCount), 0);
   std::vector<uint8_t> tms(tdi.size(), 0);
   for(unsigned bit = 0; bit < 5; ++bit) {
      setBit(tms, bit);
   }
   setBit(tms, 6);
   setBit(tms, first + length - 1);
   setBit(tms, first + length);
   for(unsigned i = 0; i < length; ++i) {
      if(((data >> i) & 1u) != 0) {
         setBit(tdi, first + i);
      }
   }
   const auto tdo = shift(port, bitCount, tdi, tms);
   uint64_t out = 0;
   for(unsigned i = 0; i < length; ++i) {
      out |= static_cast<uint64_t>(bitOf(tdo, first + i)) << i;
   }
   return out;
}

uint32_t drScan32(OScan1Port<Pins> &port, uint32_t data) {
   return static_cast<uint32_t>(drScan(port, data, 32));
}

// Run-Test/Idle, then Shift-DR: `length` bits of data in, the last one to
// Exit1-DR, then Update-DR and Run-Test/Idle. No Test-Logic-Reset.
uint32_t idleDrScan32(OScan1Port<Pins> &port, uint32_t data) {
   constexpr unsigned first = 3;
   constexpr unsigned bitCount = first + 32 + 2;
   std::vector<uint8_t> tdi(protocol::jtagRaw::byteCount(bitCount), 0);
   std::vector<uint8_t> tms(tdi.size(), 0);
   setBit(tms, 0);
   setBit(tms, first + 31);
   setBit(tms, first + 32);
   for(unsigned i = 0; i < 32; ++i) {
      if(((data >> i) & 1u) != 0) {
         setBit(tdi, first + i);
      }
   }
   const auto tdo = shift(port, bitCount, tdi, tms);
   uint32_t out = 0;
   for(unsigned i = 0; i < 32; ++i) {
      out |= static_cast<uint32_t>(bitOf(tdo, first + i)) << i;
   }
   return out;
}

// A Nuclei core: offline, with online activation
Pins nucleiTarget() {
   Pins pins(Format::Offline);
   pins.acceptsActivation = true;
   return pins;
}

} // namespace

TEST_CASE("OScan1: the IDCODE check") {
   using jtag::oscan1::validIdcode;
   CHECK(validIdcode(idcode));
   CHECK(validIdcode(1));
   CHECK_FALSE(validIdcode(0));
   CHECK_FALSE(validIdcode(0xFFFF'FFFFu));
   CHECK_FALSE(validIdcode(0x0B9B'E02Eu));
}

TEST_CASE("OScan1: speed sets the TCKC half period, no adaptive clocking") {
   Pins pins = nucleiTarget();
   OScan1Port<Pins> port(pins);
   CHECK_FALSE(port.setSpeed(0));
   REQUIRE(port.setSpeed(1000));
   port.init();
   REQUIRE(port.startup() == Startup::Escape);
   const std::size_t start = pins.risingEdges.size();
   static_cast<void>(drScan32(port, 0));
   // 144 MHz / 1 MHz: 144 cycles from one rising edge to the next
   for(std::size_t i = start + 1; i < pins.risingEdges.size(); ++i) {
      const uint32_t period = pins.risingEdges[i].time - pins.risingEdges[i - 1].time;
      CHECK(period >= 144);
      CHECK(period <= 146);
   }
}

TEST_CASE("OScan1: a TI target starts with the command window") {
   Pins pins = tiTarget();
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   CHECK(port.startup() == Startup::CommandWindow);
   CHECK(pins.format() == Format::OScan1);
   // STC1, STFMT OSCAN1, MSS, CCE, ECL, and only the first reset escape
   CHECK(pins.commands == tiCommands);
   CHECK(pins.escapes == std::vector<unsigned>{ 8 });
   CHECK(pins.highChanges == 8);
   CHECK(pins.activations.empty());
   CHECK(pins.highGapClocks == 0);
   CHECK(pins.contentions == 0);
   CHECK(idleDrScan32(port, 0) == idcode);
}

TEST_CASE("OScan1: a TI target that is not woken up does not start") {
   Pins pins = tiTarget();
   pins.resetFormat = Format::Dormant;
   pins.wakeClocks = jtag::oscan1::wakeClocks + 1;
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   CHECK(port.startup() == Startup::None);
   CHECK(pins.commands.empty());
}

TEST_CASE("OScan1: Test-Logic-Reset starts a TI target again") {
   Pins pins = tiTarget();
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   REQUIRE(port.startup() == Startup::CommandWindow);
   SUBCASE("the host stays in Test-Logic-Reset, then Run-Test/Idle") {
      // 8 bits of TMS high, then 1 bit of TMS low
      const auto tdo = shift(port, 9, std::vector<uint8_t>(2, 0), std::vector<uint8_t>{ 0xFF, 0x00 });
      // TDO is high outside the shift states, and for the bits that are not
      // sent.
      CHECK(tdo == std::vector<uint8_t>{ 0xFF, 0x01 });
   }
   SUBCASE("the IDCODE read through Test-Logic-Reset") {
      CHECK(drScan32(port, 0) == idcode);
   }
   const auto twice = [] {
      auto commands = tiCommands;
      commands.insert(commands.end(), tiCommands.begin(), tiCommands.end());
      return commands;
   }();
   CHECK(pins.commands == twice);
   CHECK(pins.format() == Format::OScan1);
   CHECK(pins.highGapClocks == 0);
   CHECK(pins.contentions == 0);
   CHECK(idleDrScan32(port, 0) == idcode);
   // A second reset starts it again too.
   CHECK(drScan32(port, 0) == idcode);
   CHECK(pins.commands.size() == 3 * tiCommands.size());
}

TEST_CASE("OScan1: a Nuclei target starts with the escapes and the online activation") {
   Pins pins = nucleiTarget();
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   CHECK(port.startup() == Startup::Escape);
   CHECK(pins.format() == Format::OScan1);
   CHECK(pins.escapes == std::vector<unsigned>{ 8, 8, 6 });
   CHECK(pins.highChanges == 22);
   // OAC 1100, EC 1000, CP 0000, LSB first
   CHECK(pins.activations == std::vector<uint32_t>{ 0x08C });
   CHECK(pins.commands.empty());
   CHECK(pins.contentions == 0);
   CHECK(drScan32(port, 0) == idcode);
}

TEST_CASE("OScan1: a TI target that goes offline at a reset escape starts with the escapes") {
   Pins pins = tiTarget();
   pins.resetFormat = Format::Offline;
   pins.acceptsActivation = true;
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   CHECK(port.startup() == Startup::Escape);
   CHECK(pins.commands.empty());
   CHECK(pins.contentions == 0);
   CHECK(drScan32(port, 0) == idcode);
}

TEST_CASE("OScan1: no cJTAG target, no start-up") {
   Pins pins(Format::Offline);
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   CHECK(port.startup() == Startup::None);
   CHECK(pins.format() == Format::Offline);
   CHECK(pins.contentions == 0);
}

TEST_CASE("OScan1: a target that is still in OScan1 starts again without contention") {
   SUBCASE("Nuclei") {
      Pins pins = nucleiTarget();
      OScan1Port<Pins> port(pins);
      REQUIRE(port.setSpeed(1000));
      port.init();
      REQUIRE(port.startup() == Startup::Escape);
      port.fini();
      port.init();
      CHECK(port.startup() == Startup::Escape);
      CHECK(pins.contentions == 0);
      CHECK(drScan32(port, 0) == idcode);
   }
   SUBCASE("TI") {
      Pins pins = tiTarget();
      OScan1Port<Pins> port(pins);
      REQUIRE(port.setSpeed(1000));
      port.init();
      REQUIRE(port.startup() == Startup::CommandWindow);
      port.fini();
      port.init();
      CHECK(port.startup() == Startup::CommandWindow);
      CHECK(pins.contentions == 0);
      CHECK(idleDrScan32(port, 0) == idcode);
   }
}

TEST_CASE("OScan1: three slots for each bit, TDI inverted, TDO from the target") {
   Pins pins = nucleiTarget();
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   REQUIRE(port.startup() == Startup::Escape);
   const std::size_t start = pins.risingEdges.size();
   pins.highChanges = 0;
   pins.escapes.clear();

   // 64 bits through the 32-bit IDCODE register: IDCODE, then the TDI data
   const uint64_t data = 0x3C5A'0FF0'A5C3'0F96u;
   CHECK(drScan(port, data, 64) == (data << 32 | idcode));

   std::vector<uint8_t> tdi(1, 0x5A);
   std::vector<uint8_t> tms(1, 0x33);
   const std::size_t bitsStart = pins.risingEdges.size();
   static_cast<void>(shift(port, 8, tdi, tms));
   const auto bits =
   std::vector<Pins::RisingEdge>(pins.risingEdges.begin() + static_cast<std::ptrdiff_t>(bitsStart), pins.risingEdges.end());
   REQUIRE(bits.size() == 3 * 8);
   for(std::size_t bit = 0; bit < 8; ++bit) {
      CAPTURE(bit);
      const auto &nTdi = bits[3 * bit];
      const auto &tmsSlot = bits[3 * bit + 1];
      const auto &tdo = bits[3 * bit + 2];
      CHECK(nTdi.slot == 0);
      CHECK(nTdi.hostDrives);
      CHECK_FALSE(nTdi.targetDrives);
      CHECK(nTdi.level == !bitOf(tdi, bit));
      CHECK(tmsSlot.slot == 1);
      CHECK(tmsSlot.hostDrives);
      CHECK(tmsSlot.level == bitOf(tms, bit));
      CHECK(tdo.slot == 2);
      CHECK_FALSE(tdo.hostDrives);
      CHECK(tdo.targetDrives);
   }
   CHECK((pins.risingEdges.size() - start) % 3 == 0);
   // No TMSC change while TCKC is high: no escape edge.
   CHECK(pins.highChanges == 0);
   CHECK(pins.escapes.empty());
   CHECK(pins.contentions == 0);
}

TEST_CASE("OScan1: the probe drives TMSC again half a half period after the falling edge") {
   Pins pins = nucleiTarget();
   OScan1Port<Pins> port(pins);
   // 144 MHz / 100 kHz: a half period of 720 cycles
   REQUIRE(port.setSpeed(100));
   port.init();
   REQUIRE(port.startup() == Startup::Escape);
   pins.driveTimes.clear();
   pins.fallingTimes.clear();
   static_cast<void>(shift(port, 8, std::vector<uint8_t>(1, 0x0F), std::vector<uint8_t>(1, 0)));
   REQUIRE(pins.driveTimes.size() == 8);
   REQUIRE(pins.fallingTimes.size() == 3 * 8);
   // Each drive is in slot 1 of a bit, after the falling edge of slot 3 of
   // the last bit (or of the last shift).
   for(std::size_t bit = 1; bit < 8; ++bit) {
      CAPTURE(bit);
      const uint32_t gap = pins.driveTimes[bit] - pins.fallingTimes[3 * bit - 1];
      CHECK(gap >= 360);
      CHECK(gap <= 364);
   }
   // Between shifts, TCKC is low and TMSC released.
   CHECK_FALSE(pins.tckcLevel());
   CHECK_FALSE(pins.hostDrives());
}

TEST_CASE("OScan1: FINI leaves TCKC low and TMSC released") {
   Pins pins = tiTarget();
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   CHECK(pins.inits == 1);
   port.fini();
   CHECK(pins.finis == 1);
   CHECK_FALSE(pins.tckcLevel());
   CHECK_FALSE(pins.hostDrives());
}

TEST_CASE("OScan1: a long shift services the background between bytes, with TCKC low") {
   Pins pins = nucleiTarget();
   mupptest::MockBackground background(
   [&pins] { return mupptest::MockBackground::Call{ pins.time, pins.tckcLevel(), pins.risingEdges.size() }; });
   OScan1Port<Pins> port(pins, &background);
   // 3 slots at 10 kHz: 43200 cycles for each bit
   REQUIRE(port.setSpeed(10));
   port.init();
   REQUIRE(port.startup() == Startup::Escape);
   // The IDCODE reads of init() also service the background.
   background.calls.clear();
   const std::size_t start = pins.risingEdges.size();
   static_cast<void>(shift(port, 64, std::vector<uint8_t>(8, 0x5A), std::vector<uint8_t>(8, 0)));
   // 64 bits of 43200 cycles: 19 ms
   CHECK(background.calls.size() >= 7);
   for(const auto &call : background.calls) {
      CHECK_FALSE(call.clock);
      // At a byte boundary: 8 bits of 3 slots
      CHECK((call.count - start) % 24 == 0);
   }
   CHECK(pins.contentions == 0);
}

TEST_CASE("OScan1: the TAP state table follows IEEE 1149.1") {
   using jtag::oscan1::nextTap;
   using T = jtag::oscan1::Tap;
   // Each state: the next state for TMS low, then for TMS high
   const std::vector<std::pair<T, std::pair<T, T>>> diagram{
      { T::Reset, { T::Idle, T::Reset } },
      { T::Idle, { T::Idle, T::SelectDr } },
      { T::SelectDr, { T::CaptureDr, T::SelectIr } },
      { T::CaptureDr, { T::ShiftDr, T::Exit1Dr } },
      { T::ShiftDr, { T::ShiftDr, T::Exit1Dr } },
      { T::Exit1Dr, { T::PauseDr, T::UpdateDr } },
      { T::PauseDr, { T::PauseDr, T::Exit2Dr } },
      { T::Exit2Dr, { T::ShiftDr, T::UpdateDr } },
      { T::UpdateDr, { T::Idle, T::SelectDr } },
      { T::SelectIr, { T::CaptureIr, T::Reset } },
      { T::CaptureIr, { T::ShiftIr, T::Exit1Ir } },
      { T::ShiftIr, { T::ShiftIr, T::Exit1Ir } },
      { T::Exit1Ir, { T::PauseIr, T::UpdateIr } },
      { T::PauseIr, { T::PauseIr, T::Exit2Ir } },
      { T::Exit2Ir, { T::ShiftIr, T::UpdateIr } },
      { T::UpdateIr, { T::Idle, T::SelectDr } },
   };
   REQUIRE(diagram.size() == 16);
   for(const auto &[state, next] : diagram) {
      CAPTURE(static_cast<unsigned>(state));
      CHECK(nextTap(state, false) == next.first);
      CHECK(nextTap(state, true) == next.second);
   }
}

TEST_CASE("OScan1: IR and DR scans through the pause states do not start a TI target again") {
   Pins pins = tiTarget();
   OScan1Port<Pins> port(pins);
   REQUIRE(port.setSpeed(1000));
   port.init();
   REQUIRE(port.startup() == Startup::CommandWindow);
   std::vector<bool> tdiBits;
   std::vector<bool> tmsBits;
   std::vector<std::size_t> dataBits;
   const auto add = [&](bool tdi, bool tms) {
      tdiBits.push_back(tdi);
      tmsBits.push_back(tms);
   };
   // IR scan of IDCODE (mock IR: 4 bits, 0b0001) through Pause-IR, then
   // Update-IR straight to Select-DR
   for(const bool tms : { true, true, false, false }) {
      add(false, tms);
   }
   for(unsigned i = 0; i < 4; ++i) {
      add(i == 0, i == 3);
   }
   for(const bool tms : { false, true, true, true }) {
      add(false, tms);
   }
   // DR scan of 32 bits, with Pause-DR and Exit2-DR in the middle
   add(false, false);
   add(false, false);
   for(unsigned half = 0; half < 2; ++half) {
      for(unsigned i = 0; i < 16; ++i) {
         dataBits.push_back(tdiBits.size());
         add(false, i == 15);
      }
      if(half == 0) {
         for(const bool tms : { false, true, false }) {
            add(false, tms);
         }
      }
   }
   add(false, true);
   add(false, false);
   // A zero-length IR scan: Capture-IR straight to Exit1-IR, Update-IR
   for(const bool tms : { true, true, false, true, true, false }) {
      add(false, tms);
   }
   const auto bitCount = static_cast<uint32_t>(tdiBits.size());
   std::vector<uint8_t> tdi(protocol::jtagRaw::byteCount(bitCount), 0);
   std::vector<uint8_t> tms(tdi.size(), 0);
   for(std::size_t i = 0; i < tdiBits.size(); ++i) {
      if(tdiBits[i]) {
         setBit(tdi, i);
      }
      if(tmsBits[i]) {
         setBit(tms, i);
      }
   }
   const auto tdo = shift(port, bitCount, tdi, tms);
   uint32_t read = 0;
   for(std::size_t i = 0; i < dataBits.size(); ++i) {
      read |= static_cast<uint32_t>(bitOf(tdo, dataBits[i])) << i;
   }
   CHECK(read == idcode);
   // No start-up sequence again, no contention
   CHECK(pins.commands == tiCommands);
   CHECK(pins.contentions == 0);
   CHECK(idleDrScan32(port, 0) == idcode);
}

TEST_CASE("OScan1: the wake-up of a TI target services the background, with TCKC low") {
   Pins pins = tiTarget();
   mupptest::MockBackground background(
   [&pins] { return mupptest::MockBackground::Call{ pins.time, pins.tckcLevel(), pins.risingEdges.size() }; });
   OScan1Port<Pins> port(pins, &background);
   REQUIRE(port.setSpeed(1000));
   // 25 000 cycles at 1 MHz: 25 ms
   port.init();
   REQUIRE(port.startup() == Startup::CommandWindow);
   CHECK(background.calls.size() >= 20);
   // The start-up again, at Test-Logic-Reset
   background.calls.clear();
   CHECK(drScan32(port, 0) == idcode);
   CHECK(background.calls.size() >= 20);
   for(const auto &call : background.calls) {
      CHECK_FALSE(call.clock);
   }
   CHECK(pins.contentions == 0);
}

TEST_CASE("OScan1: the wake-up runs at 500 kHz when the speed is slower") {
   Pins pins = tiTarget();
   OScan1Port<Pins> port(pins);
   // 144 MHz / 10 kHz: 14400 cycles from one rising edge to the next
   REQUIRE(port.setSpeed(10));
   port.init();
   REQUIRE(port.startup() == Startup::CommandWindow);
   // 144 MHz / 500 kHz: 288 cycles
   unsigned fast = 0;
   unsigned slow = 0;
   for(std::size_t i = 1; i < pins.risingEdges.size(); ++i) {
      const uint32_t period = pins.risingEdges[i].time - pins.risingEdges[i - 1].time;
      if(period <= 290) {
         ++fast;
      } else if(period >= 14400) {
         ++slow;
      }
   }
   CHECK(fast >= jtag::oscan1::wakeClocks - 1);
   CHECK(fast < jtag::oscan1::wakeClocks + 2);
   // The rest of the start-up runs at the requested rate.
   CHECK(slow > 100);
   CHECK(idleDrScan32(port, 0) == idcode);
}
