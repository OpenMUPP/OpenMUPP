// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The limits of the digital-path tests at VTREF 3.3 V, as one table.
// docs/rig-firmware.md explains each value. Hardware-independent.

#include <array>
#include <cstdint>
#include <string_view>

namespace rig {

enum class Check : uint8_t {
   // VTREF with the DUT supply off
   VtrefOff,
   // A J4 line or VPP (pin 19) with the DUT supply off
   StaticLow,
   // VTREF from the 3.3 V DUT supply (±5 %)
   Vtref,
   // A released line: only a 10 kOhm or 2.2 kOhm pull-up holds it high. The
   // 250 kOhm rig divider takes about 3.8 % from a 10 kOhm pull-up.
   ReleasedHigh,
   // A line that a DUT output drives high
   DrivenHigh,
   // A line that a DUT output (or Q1) pulls low
   DutLow,
   // A line that the rig pulls low through 470 Ohm: about 0.6 V against the
   // 2.2 kOhm SWDIO pull-up at 3.3 V, 0.15 V against 10 kOhm.
   RigLow,
};

// A limit in mV, or in per mille of the measured VTREF
struct Limit {
   Check check;
   std::string_view name;
   bool relativeToVtref;
   int32_t min;
   int32_t max;
};

inline constexpr std::array<Limit, 7> limits{ {
{ Check::VtrefOff, "vtref-off", false, 0, 200 },
{ Check::StaticLow, "static-low", false, 0, 200 },
{ Check::Vtref, "vtref", false, 3135, 3465 },
{ Check::ReleasedHigh, "released-high", true, 900, 1050 },
{ Check::DrivenHigh, "driven-high", true, 950, 1050 },
{ Check::DutLow, "dut-low", false, 0, 250 },
{ Check::RigLow, "rig-low", false, 0, 700 },
} };

constexpr const Limit &limitOf(Check check) {
   for(const Limit &limit : limits) {
      if(limit.check == check) {
         return limit;
      }
   }
   return limits[0];
}

// The limit in mV at the measured VTREF
struct Window {
   int32_t minMv;
   int32_t maxMv;

   [[nodiscard]] constexpr bool contains(int32_t mv) const {
      return mv >= minMv && mv <= maxMv;
   }
};

constexpr Window windowOf(Check check, int32_t vtrefMv) {
   const Limit &limit = limitOf(check);
   if(!limit.relativeToVtref) {
      return { limit.min, limit.max };
   }
   return { vtrefMv * limit.min / 1000, vtrefMv * limit.max / 1000 };
}

static_assert(
[] {
   for(const Limit &limit : limits) {
      if(&limitOf(limit.check) != &limit || limit.min > limit.max) {
         return false;
      }
   }
   return true;
}(),
"each check has one limit, with min <= max");

} // namespace rig
