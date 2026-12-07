// SPDX-License-Identifier: GPL-3.0-or-later
// The rig firmware (rig/firmware/): the link to the host program and the
// digital-path tests, on a fake rig, a fake host program and a fake DUT.

#include "FakeRigBench.h"
#include "firmware/DigitalTest.h"
#include "firmware/RigLimits.h"
#include "firmware/RigLink.h"
#include "firmware/RigScale.h"

#include <doctest/doctest.h>

#include <algorithm>
#include <array>
#include <cstdint>
#include <string>

namespace {

using rig::protocol::Code;
using rig::protocol::Endpoint;
using rig::protocol::Frame;
using rig::protocol::Signal;
using rig::protocol::Status;

std::size_t lineOf(uint8_t j4Pin) {
   for(std::size_t i = 0; i < rig::lineCount; ++i) {
      if(rig::lines[i].j4Pin == j4Pin) {
         return i;
      }
   }
   FAIL("no such J4 line");
   return 0;
}

struct Run {
   FakeRigBench bench;
   rig::RigLink link{ bench };
   rig::DigitalTest test{ bench, link };

   bool run() {
      return test.run();
   }
};

void checkSafeEnd(const FakeRigBench &bench) {
   CHECK_FALSE(bench.supplyOn);
   CHECK_FALSE(bench.dirOut);
   CHECK_FALSE(bench.dirSwdio);
   CHECK_FALSE(bench.uartTxDir);
   CHECK_FALSE(bench.srstDrive);
   CHECK(std::none_of(bench.rigPull.begin(), bench.rigPull.end(), [](bool b) { return b; }));
   CHECK(std::none_of(bench.pinOutput.begin(), bench.pinOutput.end(), [](bool b) { return b; }));
}

} // namespace

TEST_CASE("rig limits: each window at 3.3 V") {
   CHECK(rig::windowOf(rig::Check::Vtref, 0).contains(3300));
   CHECK_FALSE(rig::windowOf(rig::Check::Vtref, 0).contains(3000));
   const auto released = rig::windowOf(rig::Check::ReleasedHigh, 3300);
   CHECK(released.minMv == 2970);
   // 10 kOhm pull-up against the 250 kOhm rig divider
   CHECK(released.contains(3300 * 250 / 260));
   CHECK_FALSE(rig::windowOf(rig::Check::DrivenHigh, 3300).contains(3300 * 9 / 10));
   // 470 Ohm against the 2.2 kOhm SWDIO pull-up
   CHECK(rig::windowOf(rig::Check::RigLow, 3300).contains(3300 * 470 / 2670));
}

TEST_CASE("rig scale: a raw line ADC value gives the J4 voltage (100k / 150k divider)") {
   // 3.3 V on the line gives 1.98 V at the pin: raw 2457 of 4095 at 3.3 V
   CHECK(rig::toMillivolts(8 * 2457, 8, rig::lineDivider) == 3300);
   // 5.5 V on the line gives full scale
   CHECK(rig::toMillivolts(4095, 1, rig::lineDivider) == 5500);
}

TEST_CASE("rig lines: 11 lines, each J4 pin once, the DUT reads each line") {
   std::array<int, 21> seen{};
   for(const auto &line : rig::lines) {
      REQUIRE(line.j4Pin <= 20);
      ++seen[line.j4Pin];
   }
   for(const uint8_t pin : { 4, 6, 8, 10, 11, 12, 13, 14, 15, 17, 18 }) {
      CHECK(seen[pin] == 1);
   }
   CHECK_FALSE(rig::hasDutPin(rig::lines[lineOf(12)]));
   CHECK(rig::isDutDriven(rig::lines[lineOf(12)]));
   CHECK_FALSE(rig::isDutDriven(rig::lines[lineOf(8)]));
}

TEST_CASE("rig link: answers a discovery Ping from the host program") {
   FakeRigBench bench;
   rig::RigLink link{ bench };
   // The host program does not know the role of the port: any destination
   bench.sendToRig(Frame{ .destination = Endpoint::Dut, .source = Endpoint::Host, .sequence = 7, .code = 0 });
   link.service();
   REQUIRE(bench.repliesToHost.size() == 1);
   const Frame &reply = bench.repliesToHost[0];
   CHECK(reply.sequence == 7);
   CHECK(reply.source == Endpoint::Rig);
   REQUIRE(reply.length == 3);
   CHECK(reply.payload[0] == static_cast<uint8_t>(Status::Ok));
   CHECK(reply.payload[1] == rig::protocol::version);
   CHECK(reply.payload[2] == static_cast<uint8_t>(Endpoint::Rig));
}

TEST_CASE("rig link: an unknown request to the rig gets UnknownCode") {
   FakeRigBench bench;
   rig::RigLink link{ bench };
   bench.sendToRig(Frame{ .destination = Endpoint::Rig, .source = Endpoint::Host, .sequence = 1, .code = 0x55 });
   link.service();
   REQUIRE(bench.repliesToHost.size() == 1);
   CHECK(bench.repliesToHost[0].payload[0] == static_cast<uint8_t>(Status::UnknownCode));
}

TEST_CASE("rig link: a call times out without a reply, and a late reply is dropped") {
   FakeRigBench bench;
   bench.dutPresent = false;
   rig::RigLink link{ bench };
   const auto first = link.call(Endpoint::Dut, Code::Ping);
   CHECK(first.status == Status::Failed);
   CHECK(bench.nowMsValue > rig::RigLink::replyTimeoutMs);

   // The DUT is back. A stale reply to the first request comes before the
   // reply to the second one.
   bench.dutPresent = true;
   bench.sendToRig(Frame{ .destination = Endpoint::Rig,
                          .source = Endpoint::Dut,
                          .sequence = 1,
                          .code = static_cast<uint8_t>(Code::ReadPin) | rig::protocol::replyFlag,
                          .length = 2,
                          .payload = { 0, 1 } });
   const auto second = link.call(Endpoint::Dut, Code::Ping);
   CHECK(second.ok());
   REQUIRE(second.length == 2);
   CHECK(second.data[1] == static_cast<uint8_t>(Endpoint::Dut));
}

TEST_CASE("rig link: a Ping from the host during a call gets its reply") {
   FakeRigBench bench;
   rig::RigLink link{ bench };
   bench.sendToRig(Frame{ .destination = Endpoint::Rig, .source = Endpoint::Host, .sequence = 9, .code = 0 });
   CHECK(link.call(Endpoint::Dut, Code::Ping).ok());
   REQUIRE(bench.repliesToHost.size() == 1);
   CHECK(bench.repliesToHost[0].sequence == 9);
}

TEST_CASE("rig test: a good DUT passes, with no shifter contention, and ends safe") {
   Run r;
   CHECK(r.run());
   CHECK(r.test.failures() == 0);
   CHECK_FALSE(r.bench.hasFailLog());
   REQUIRE(r.bench.result.has_value());
   CHECK(*r.bench.result);
   CHECK(r.bench.contentions == 0);
   checkSafeEnd(r.bench);
   // Each line has a value in each step
   const auto count = std::count_if(r.bench.logs.begin(), r.bench.logs.end(),
                                    [](const std::string &s) { return s.rfind("walk0 J4.6 ", 0) == 0; });
   CHECK(count == 8); // one per DUT output
}

TEST_CASE("rig test: faults fail the test") {
   Run r;
   SUBCASE("short between TCK and TDI") {
      r.bench.shorts.emplace_back(lineOf(6), lineOf(10));
   }
   SUBCASE("short between UART RX and RTCK (two DUT inputs)") {
      r.bench.shorts.emplace_back(lineOf(14), lineOf(11));
   }
   SUBCASE("open TDO") {
      r.bench.open.insert(lineOf(8));
   }
   SUBCASE("open TCK") {
      r.bench.open.insert(lineOf(6));
   }
   SUBCASE("TCK shorted to GND") {
      r.bench.grounded.insert(lineOf(6));
   }
   SUBCASE("open AUX2") {
      r.bench.open.insert(lineOf(18));
   }
   SUBCASE("dead TRST driver") {
      r.bench.deadDriver.insert(lineOf(15));
   }
   SUBCASE("Q1 does not pull nRESET") {
      r.bench.deadDriver.insert(lineOf(12));
   }
   SUBCASE("TCK read-back stuck high") {
      r.bench.stuckRead[Signal::TckReadBack] = true;
   }
   SUBCASE("UART RX input stuck low") {
      r.bench.stuckRead[static_cast<Signal>(14)] = false;
   }
   SUBCASE("target supply low") {
      r.bench.supplyMv = 3000;
   }
   CHECK_FALSE(r.run());
   CHECK(r.test.failures() > 0);
   CHECK(r.bench.hasFailLog());
   REQUIRE(r.bench.result.has_value());
   CHECK_FALSE(*r.bench.result);
   // A faulty board must not get a DUT MCU pin that drives against its shifter
   CHECK(r.bench.contentions == 0);
   checkSafeEnd(r.bench);
}

TEST_CASE("rig test: no DUT reply fails fast and still sends the result") {
   Run r;
   r.bench.dutPresent = false;
   CHECK_FALSE(r.run());
   REQUIRE(r.bench.result.has_value());
   CHECK_FALSE(*r.bench.result);
   // Only the Ping waits for its timeout: no DUT requests in the safe end
   CHECK(r.test.failures() == 1);
   CHECK(r.bench.nowMsValue < 2 * rig::RigLink::replyTimeoutMs);
}
