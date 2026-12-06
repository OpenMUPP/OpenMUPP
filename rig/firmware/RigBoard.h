// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The rig shield on the YD-CH32V307VCT6 board (docs/rig-firmware.md, "Pins"):
// the 470 Ohm open-drain drives on PE0 to PE6 and PE9 to PE12, the ADC reads
// of the J4 lines, VTREF (PA5) and VPP (PA7), and the safe state of the LDO
// and the loads. Target only.

#include "firmware/RigHardware.h"

namespace rig {

class RigBoard final : public RigHardware {
   public:
   // Puts the shield into the safe state (all lines released, LDO, LDO switch
   // and loads off) and starts the ADC. Call it first in main().
   void init();

   void releaseAll() override;
   void pullLow(std::size_t line, bool low) override;
   std::optional<int32_t> lineMillivolts(std::size_t line) override;
   std::optional<int32_t> vtrefMillivolts() override;
   std::optional<int32_t> vppMillivolts() override;
   void settle() override;

   private:
   bool adcReady_ = false;
};

} // namespace rig
