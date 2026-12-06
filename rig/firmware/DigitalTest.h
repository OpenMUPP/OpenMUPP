// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The digital-path and level tests of the J4 lines at VTREF 3.3 V from the
// DUT supply (docs/rig-firmware.md, "Test sequence"). The rig measures each
// line with its ADC and pulls lines low; the DUT test image drives and reads
// the lines on request. Each measured value goes to the host program as a log
// line. Hardware-independent: the host tests run it on a fake rig and a fake
// DUT.

#include "common/RigProtocol.h"
#include "firmware/RigHardware.h"
#include "firmware/RigLimits.h"
#include "firmware/RigLines.h"
#include "firmware/RigLink.h"

#include <cstddef>
#include <cstdint>
#include <optional>
#include <string_view>

namespace rig {

class DigitalTest {
   public:
   DigitalTest(RigHardware &rig, RigLink &link)
      : rig_(rig)
      , link_(link) {
   }

   // Runs all steps, sends the result to the host program and leaves the rig
   // and the DUT in the safe state. True is PASS.
   bool run();

   // The number of failed checks of the last run
   [[nodiscard]] uint32_t failures() const {
      return failures_;
   }

   private:
   // A step returns false when it cannot continue (no DUT reply, ADC fault)
   bool checkDut();
   bool staticChecks();
   bool supplyOn();
   bool idleHigh();
   bool rigPulls();
   bool dutDrives();
   void makeSafe();

   // Expected level of each line, for the line checks of one pattern
   enum class Expect : uint8_t { ReleasedHigh, DrivenHigh, DutLow, RigLow };
   bool checkLines(std::string_view step, const std::array<Expect, lineCount> &expect);
   bool checkLine(std::string_view step, std::size_t line, Check check);
   bool checkValue(std::string_view step, std::string_view what, std::optional<int32_t> mv, Check check);
   bool checkDutReads(std::string_view step, std::size_t pulled);

   // DUT requests. False (and a log line) when the DUT does not reply Ok.
   bool dutCall(protocol::Code code, std::span<const uint8_t> payload, RigLink::Reply *reply = nullptr);
   bool dutSet(protocol::Signal signal, bool level);
   bool dutMode(protocol::Signal signal, protocol::PinMode mode);
   std::optional<bool> dutRead(protocol::Signal signal);
   bool dutSupply(protocol::Supply supply);
   // Drives line low (true) or to its idle level (false) through its DUT
   // driver: the MCU pin, or Q1 for nRESET
   bool dutDriveLow(const Line &line, bool low);
   bool dutDirections(bool on);

   void fail();

   RigHardware &rig_;
   RigLink &link_;
   int32_t vtrefMv_ = 0;
   // The DUT replied to the Ping of this run
   bool dutAnswered_ = false;
   uint32_t failures_ = 0;
};

} // namespace rig
