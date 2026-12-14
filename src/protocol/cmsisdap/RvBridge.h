// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The JTAG port of the CMSIS-DAP processor in an image with the RISC-V
// bridge (MUPP_CMSIS_DAP_RV_BRIDGE): the real JTAG port of the board, or the
// emulated TAP (RvDtmTap.h). The vendor command ID_DAP_Vendor1
// (DapProcessor.h) sets the mode:
//
// - Off: the real port.
// - On: the TAP.
// - Auto: init() finds the port, see jtagChain(). The processor calls init() at
//   the first JTAG command after DAP_Connect to JTAG, not at DAP_Connect. A
//   change to auto keeps the port until then. In the JTAG wire mode cJTAG
//   (JtagWire), only the JTAG chain check runs: the pins are TCKC and TMSC
//   of a cJTAG target, which cannot answer SWD or WCH. The two TMSC edges of
//   the WCH try are a cJTAG escape.
//
// The stored mode is the mode at power-up and after hostGone() (a USB
// reset). storeMode() writes it to the BridgeModeStore: the settings page
// of the image in the firmware (personality/PersonalityStore.h). Auto
// when the page holds no mode.
//
// A mode change while the processor uses the port (after init(), before
// fini()) ends the old port with fini() and starts the new one with init().
// The change to the real port thus releases the pins of the wire.
// setSpeed() always goes to the real port, so it has the TCK of the host
// after the bridge. The TAP ignores the speed.

#include <cstdint>
#include <utils/compat/span.h>

#include "protocol/JtagPort.h"
#include "protocol/cmsisdap/DapProcessor.h"
#include "protocol/cmsisdap/DapSwd.h"
#include "protocol/cmsisdap/RvDtmTap.h"

namespace cmsisdap {

// The storage of the stored mode
class BridgeModeStore {
   public:
   // False when the store failed
   virtual bool store(BridgeMode mode) = 0;

   protected:
   ~BridgeModeStore() = default;
};

class RvBridge final : public protocol::JtagPort, public Bridge {
   public:
   // stored: the stored mode, the mode of the start. wire: the JTAG wire
   // mode of jtag, nullptr for a 4-wire port only.
   RvBridge(protocol::JtagPort &jtag, DapSwd &swd, RvDtmTap &tap, BridgeModeStore &store, BridgeMode stored, const JtagWire *wire = nullptr)
      : jtag_(jtag)
      , swd_(swd)
      , tap_(tap)
      , store_(store)
      , wire_(wire)
      , mode_(stored)
      , stored_(stored)
      , on_(stored == BridgeMode::On) {
   }

   void init() override {
      active_ = true;
      if(mode_ == BridgeMode::Auto) {
         // A chain keeps the real port started: no second start-up, for
         // example of cJTAG (jtag/JtagModePort.h).
         if(jtagChain()) {
            on_ = false;
            return;
         }
         // Wire mode auto after it selected cJTAG still runs the checks.
         const bool cJtag = wire_ != nullptr && wire_->mode() == JtagWireMode::CJtag;
         on_ = !cJtag && !swdTarget() && tap_.probe();
      }
      port().init();
   }
   void fini() override {
      active_ = false;
      port().fini();
   }
   // The TAP takes each speed: the wire has its own clock.
   [[nodiscard]] bool setSpeed(uint32_t kHz) override {
      const bool real = jtag_.setSpeed(kHz);
      return on_ || real;
   }
   [[nodiscard]] bool
   shift(uint32_t bitCount, art::span<const uint8_t> tdi, art::span<const uint8_t> tms, art::span<uint8_t> tdo) override {
      return port().shift(bitCount, tdi, tms, tdo);
   }

   void setMode(BridgeMode mode) override;
   bool storeMode(BridgeMode mode) override;
   [[nodiscard]] BridgeMode storedMode() const override {
      return stored_;
   }
   void pinsChanged() override {
      tap_.pinsChanged();
   }

   [[nodiscard]] BridgeMode mode() const override {
      return mode_;
   }
   [[nodiscard]] bool enabled() const override {
      return on_;
   }

   private:
   protocol::JtagPort &port() {
      return on_ ? static_cast<protocol::JtagPort &>(tap_) : jtag_;
   }
   // Auto, in init(): in order, a JTAG chain on the real port, an SWD
   // target, then a WCH target on one wire or two wires
   // (RvDtmTap::probe()). Only a WCH target selects the TAP. In the wire
   // mode cJTAG, only the JTAG chain.
   //
   // A JTAG chain: Test-Logic-Reset, then 64 bits of Shift-DR with TDI
   // high. TDO that stays high (the pull-up) or low is no chain. With a
   // chain, the real port stays started. Else it is released.
   bool jtagChain();
   // An SWD target: the JTAG-to-SWD switch and a read of DPIDR with ACK OK.
   // It then switches an SWJ-DP back to JTAG. It releases its pins.
   bool swdTarget();

   protocol::JtagPort &jtag_;
   DapSwd &swd_;
   RvDtmTap &tap_;
   BridgeModeStore &store_;
   const JtagWire *wire_;
   BridgeMode mode_;
   BridgeMode stored_;
   bool on_;
   // The processor uses the port: init() without fini().
   bool active_{ false };
};

} // namespace cmsisdap
