// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The measure and pull functions of the rig shield: the interface of the
// rig board (RigBoard.h). The test sequence uses it, and the host tests use a
// fake one.

#include <cstddef>
#include <cstdint>
#include <optional>

namespace rig {

class RigHardware {
   public:
   // Releases all J4 lines: all drive pins are high-impedance
   virtual void releaseAll() = 0;
   // line: index in rig::lines. True pulls the line low through 470 Ohm,
   // false releases it.
   virtual void pullLow(std::size_t line, bool low) = 0;
   // The voltage of the line at J4 in mV (divider corrected). No value when
   // the ADC fails.
   [[nodiscard]] virtual std::optional<int32_t> lineMillivolts(std::size_t line) = 0;
   // VTREF (J4 pin 1) in mV
   [[nodiscard]] virtual std::optional<int32_t> vtrefMillivolts() = 0;
   // VPP (J4 pin 19) in mV
   [[nodiscard]] virtual std::optional<int32_t> vppMillivolts() = 0;
   // Waits for the RC filters of the ADC inputs after a change
   virtual void settle() = 0;

   protected:
   ~RigHardware() = default;
};

} // namespace rig
