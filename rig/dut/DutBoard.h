// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The DutHardware of OpenMUPP v1: the GPIO pins, ADC1 of the board power
// (board/BoardPower.h), the LEDs and the chip UID. Target only.

#include "dut/DutHardware.h"

#include "board/BoardPower.h"

namespace rig::dut {

class DutBoard final : public DutHardware {
   public:
   explicit DutBoard(const board::BoardPower &power)
      : power_(power) {
   }

   void setMode(board::Pin pin, protocol::PinMode mode) override;
   void write(board::Pin pin, bool level) override;
   [[nodiscard]] bool read(board::Pin pin) override;
   [[nodiscard]] std::optional<uint16_t> adcRaw(board::Pin pin) override;
   void setLed(protocol::Led led, bool on) override;
   void readUid(std::span<uint8_t, uidSize> uid) override;

   private:
   const board::BoardPower &power_;
};

} // namespace rig::dut
