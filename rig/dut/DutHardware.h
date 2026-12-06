// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The pins, the ADC, the LEDs and the UID of the DUT (OpenMUPP v1): the
// interface of the DUT board (DutBoard.h). The command handler
// (DutCommands.h) uses it, and the host tests use a fake one.

#include "board/BoardDefinition.h"
#include "common/RigProtocol.h"

#include <cstddef>
#include <cstdint>
#include <optional>
#include <span>

namespace rig::dut {

inline constexpr std::size_t uidSize = 12;

class DutHardware {
   public:
   // Input (floating), push-pull or open-drain output
   virtual void setMode(board::Pin pin, protocol::PinMode mode) = 0;
   // The output level. It has no effect on a floating input.
   virtual void write(board::Pin pin, bool level) = 0;
   // The level at the pin, also for an output
   [[nodiscard]] virtual bool read(board::Pin pin) = 0;
   // The mean ADC reading of an analog pin, 0 to board::adcMaxRaw. No value
   // when the ADC fails.
   [[nodiscard]] virtual std::optional<uint16_t> adcRaw(board::Pin pin) = 0;
   virtual void setLed(protocol::Led led, bool on) = 0;
   virtual void readUid(std::span<uint8_t, uidSize> uid) = 0;

   protected:
   ~DutHardware() = default;
};

} // namespace rig::dut
