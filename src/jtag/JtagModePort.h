// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The JTAG wire mode: a JTAG port (protocol/JtagPort.h) that forwards to the
// 4-wire port of the board or to the cJTAG OScan1 port (jtag/OScan1Port.h).
// The JTAG users (CMSIS-DAP, the RISC-V bridge, Versaloon JTAG_RAW, AVR
// JTAG) stay the same in both modes.
//
// A mode change is only possible while the port is not active (before
// init(), or after fini()): the active port keeps its pins until fini().
// setSpeed() goes to both ports, so each has the clock of the host after a
// mode change. It returns the result of the port of the mode.

#include <cstdint>
#include <utils/compat/span.h>

#include "protocol/JtagPort.h"

namespace jtag {

enum class WireMode : uint8_t { FourWire, CJtag };

class JtagModePort final : public protocol::JtagPort {
   public:
   // The mode at the start is 4-wire.
   JtagModePort(protocol::JtagPort &fourWire, protocol::JtagPort &cJtag)
      : fourWire_(fourWire)
      , cJtag_(cJtag) {
   }

   void init() override {
      active_ = true;
      port().init();
   }
   void fini() override {
      active_ = false;
      port().fini();
   }
   [[nodiscard]] bool setSpeed(uint32_t kHz) override {
      const bool fourWire = fourWire_.setSpeed(kHz);
      const bool cJtag = cJtag_.setSpeed(kHz);
      return mode_ == WireMode::CJtag ? cJtag : fourWire;
   }
   [[nodiscard]] bool
   shift(uint32_t bitCount, art::span<const uint8_t> tdi, art::span<const uint8_t> tms, art::span<uint8_t> tdo) override {
      return port().shift(bitCount, tdi, tms, tdo);
   }

   // False (no change) while the port is active
   bool setMode(WireMode mode) {
      if(active_) {
         return false;
      }
      mode_ = mode;
      return true;
   }
   [[nodiscard]] WireMode mode() const {
      return mode_;
   }

   private:
   protocol::JtagPort &port() {
      return mode_ == WireMode::CJtag ? cJtag_ : fourWire_;
   }

   protocol::JtagPort &fourWire_;
   protocol::JtagPort &cJtag_;
   WireMode mode_{ WireMode::FourWire };
   // init() without fini()
   bool active_{ false };
};

} // namespace jtag
