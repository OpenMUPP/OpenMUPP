// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The SWIM wire access of the ST-Link processor (StLinkSwimProcessor.h).
// EngineSwimPort gives it with the SWIM engine (swim/SwimEngine.h) on a Wire
// type of the board, or of the host unit tests. The processor is thus
// compiled once, for all Wire types.

#include <cstdint>

#include "swim/SwimEngine.h"

namespace stlink {

class SwimPort {
   public:
   // The pins of the line and of NRST: released, ready for enter()
   virtual void connect() = 0;
   // The pins inputs
   virtual void disconnect() = 0;
   // NRST: true pulls it low.
   virtual void setReset(bool low) = 0;
   // The entry sequence and the sync frame
   virtual swim::SwimStatus enter() = 0;
   // The communication reset and the sync frame
   virtual swim::SwimStatus commReset() = 0;
   // The bit format of the next frames: true for high speed
   virtual void setSpeed(bool high) = 0;
   virtual swim::SwimStatus srst() = 0;
   // One ROTF frame of 1 to 255 bytes
   virtual swim::SwimStatus read(uint32_t address, uint8_t *data, uint32_t count) = 0;
   // One WOTF frame of 1 to 255 bytes
   virtual swim::SwimStatus write(uint32_t address, const uint8_t *data, uint32_t count) = 0;

   protected:
   ~SwimPort() = default;
};

template <typename Wire>
class EngineSwimPort final : public SwimPort {
   public:
   explicit EngineSwimPort(swim::SwimEngine<Wire> &engine)
      : engine_(engine) {
   }

   void connect() override {
      engine_.connect();
   }
   void disconnect() override {
      engine_.disconnect();
   }
   void setReset(bool low) override {
      engine_.setReset(low);
   }
   swim::SwimStatus enter() override {
      return engine_.enter();
   }
   swim::SwimStatus commReset() override {
      return engine_.commReset();
   }
   void setSpeed(bool high) override {
      engine_.setSpeed(high);
   }
   swim::SwimStatus srst() override {
      return engine_.srst();
   }
   swim::SwimStatus read(uint32_t address, uint8_t *data, uint32_t count) override {
      return engine_.rotf(address, data, count);
   }
   swim::SwimStatus write(uint32_t address, const uint8_t *data, uint32_t count) override {
      return engine_.wotf(address, data, count);
   }

   private:
   swim::SwimEngine<Wire> &engine_;
};

} // namespace stlink
