// SPDX-License-Identifier: GPL-3.0-or-later
// The rig firmware (rig/firmware/): the J4 line table and the limits.

#include "firmware/RigLimits.h"
#include "firmware/RigLines.h"

#include <doctest/doctest.h>

#include <array>
#include <cstdint>

namespace {

std::size_t lineOf(uint8_t j4Pin) {
   for(std::size_t i = 0; i < rig::lineCount; ++i) {
      if(rig::lines[i].j4Pin == j4Pin) {
         return i;
      }
   }
   FAIL("no such J4 line");
   return 0;
}

} // namespace

TEST_CASE("rig limits: each window at 3.3 V") {
   CHECK(rig::windowOf(rig::Check::Vtref, 0).contains(3300));
   CHECK_FALSE(rig::windowOf(rig::Check::Vtref, 0).contains(3000));
   const auto released = rig::windowOf(rig::Check::ReleasedHigh, 3300);
   CHECK(released.minMv == 2970);
   CHECK(released.contains(3300 * 97 / 100));
   CHECK_FALSE(rig::windowOf(rig::Check::DrivenHigh, 3300).contains(3300 * 9 / 10));
   // 470 Ohm against the 2.2 kOhm SWDIO pull-up
   CHECK(rig::windowOf(rig::Check::RigLow, 3300).contains(3300 * 470 / 2670));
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
