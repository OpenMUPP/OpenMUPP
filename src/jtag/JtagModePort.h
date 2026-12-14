// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The JTAG wire mode: a JTAG port (protocol/JtagPort.h) that forwards to the
// 4-wire port of the board or to the cJTAG OScan1 port (jtag/OScan1Port.h).
// The JTAG users (CMSIS-DAP, the RISC-V bridge, Versaloon JTAG_RAW, AVR
// JTAG) stay the same in both modes.
//
// A mode change while the port is active (after init(), before fini())
// restarts the port: fini() of the old port, then init() of the new one,
// as the mode change of the RISC-V bridge. Auto selects the port at each
// init(). The detection is not done yet: auto uses the 4-wire port.
// setSpeed() goes to both ports, so each has the clock of the host after a
// mode change. It returns the result of the port of the mode.

#include <cstdint>
#include <optional>
#include <utils/compat/span.h>

#include "protocol/JtagPort.h"

namespace jtag {

// The values of ID_DAP_Vendor7 and of the settings page
enum class WireMode : uint8_t { FourWire = 0, CJtag = 1, Auto = 2 };

class JtagModePort final : public protocol::JtagPort {
   public:
   // mode: the mode at the start, for example the stored mode
   JtagModePort(protocol::JtagPort &fourWire, protocol::JtagPort &cJtag, WireMode mode = WireMode::FourWire)
      : fourWire_(fourWire)
      , cJtag_(cJtag)
      , mode_(mode) {
   }

   void init() override {
      active_ = true;
      if(mode_ == WireMode::Auto) {
         detected_ = WireMode::FourWire;
      }
      port().init();
   }
   void fini() override {
      active_ = false;
      port().fini();
   }
   [[nodiscard]] bool setSpeed(uint32_t kHz) override {
      const bool fourWire = fourWire_.setSpeed(kHz);
      const bool cJtag = cJtag_.setSpeed(kHz);
      return wire() == WireMode::CJtag ? cJtag : fourWire;
   }
   [[nodiscard]] bool
   shift(uint32_t bitCount, art::span<const uint8_t> tdi, art::span<const uint8_t> tms, art::span<uint8_t> tdo) override {
      return port().shift(bitCount, tdi, tms, tdo);
   }

   // Restarts an active port in the new mode
   void setMode(WireMode mode) {
      if(mode == mode_) {
         return;
      }
      const bool restart = active_;
      if(restart) {
         fini();
      }
      mode_ = mode;
      detected_.reset();
      if(restart) {
         init();
      }
   }
   [[nodiscard]] WireMode mode() const {
      return mode_;
   }
   // The wire of the port: in auto, the result of the last init(), empty
   // before it.
   [[nodiscard]] std::optional<WireMode> wire() const {
      return mode_ == WireMode::Auto ? detected_ : mode_;
   }

   private:
   protocol::JtagPort &port() {
      return wire() == WireMode::CJtag ? cJtag_ : fourWire_;
   }

   protocol::JtagPort &fourWire_;
   protocol::JtagPort &cJtag_;
   WireMode mode_{ WireMode::FourWire };
   // The port of auto, after init()
   std::optional<WireMode> detected_;
   // init() without fini()
   bool active_{ false };
};

} // namespace jtag
