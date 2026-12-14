// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The JTAG wire mode: a JTAG port (protocol/JtagPort.h) that forwards to the
// 4-wire port of the board or to the cJTAG OScan1 port (jtag/OScan1Port.h).
// The JTAG users (CMSIS-DAP, the RISC-V bridge, Versaloon JTAG_RAW, AVR
// JTAG) stay the same in both modes.
//
// A mode change while the port is active (after init(), before fini())
// restarts the port: fini() of the old port, then init() of the new one,
// as the mode change of the RISC-V bridge.
//
// Auto finds the wire at each init() (a port start), and keeps the result
// until the next one:
// 0. beforeFourWire(): the OScan1 reset escape. A cJTAG target that is still
//    in OScan1 from an earlier session then does not drive TMSC against the
//    TMS output of the 4-wire port.
// 1. The 4-wire port: Test-Logic-Reset, then 32 bits of DR. A valid IDCODE
//    (bit 0 set, not all ones) selects 4-wire.
// 2. Else the cJTAG port: its init() runs the OScan1 start-up, then 32 bits
//    of DR from Run-Test/Idle (no Test-Logic-Reset: that starts a TI target
//    again). A valid IDCODE selects cJTAG.
// 3. Else 4-wire, and noTarget() (the debug log).
// The OScan1 escapes toggle TMS only while TCK is high, so a 4-wire TAP
// ignores them. A TI ICEPick part starts in 2-pin mode: with 4 wires
// connected, step 1 reads no IDCODE and auto selects cJTAG. Use the 4-wire
// mode for the OpenOCD ti_cjtag_to_4pin_jtag procedure.
// setSpeed() goes to both ports, so each has the clock of the host after a
// mode change. It returns the result of the port of the mode.

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <utils/compat/span.h>

#include "protocol/JtagPort.h"

namespace jtag {

// The values of ID_DAP_Vendor7 and of the settings page
enum class WireMode : uint8_t { FourWire = 0, CJtag = 1, Auto = 2 };

class JtagModePort final : public protocol::JtagPort {
   public:
   // mode: the mode at the start, for example the stored mode. In auto,
   // beforeFourWire is called before the 4-wire try, and noTarget when no
   // wire gives an IDCODE. nullptr for none.
   JtagModePort(protocol::JtagPort &fourWire,
                protocol::JtagPort &cJtag,
                WireMode mode = WireMode::FourWire,
                void (*beforeFourWire)() = nullptr,
                void (*noTarget)() = nullptr)
      : fourWire_(fourWire)
      , cJtag_(cJtag)
      , mode_(mode)
      , beforeFourWire_(beforeFourWire)
      , noTarget_(noTarget) {
   }

   void init() override {
      active_ = true;
      if(mode_ == WireMode::Auto) {
         detected_ = detect();
         return;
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
   // Starts the port of the wire that it finds
   WireMode detect() {
      if(beforeFourWire_ != nullptr) {
         beforeFourWire_();
      }
      fourWire_.init();
      if(readsIdcode(fourWire_, resetBits)) {
         return WireMode::FourWire;
      }
      fourWire_.fini();
      cJtag_.init();
      if(readsIdcode(cJtag_, 0)) {
         return WireMode::CJtag;
      }
      cJtag_.fini();
      fourWire_.init();
      if(noTarget_ != nullptr) {
         noTarget_();
      }
      return WireMode::FourWire;
   }

   // A DR scan with TDI low: `reset` bits with TMS high (Test-Logic-Reset),
   // Run-Test/Idle, Select-DR, Capture-DR, Shift-DR, 32 bits of Shift-DR
   // (the last one to Exit1-DR), Update-DR, Run-Test/Idle. True for a valid
   // IDCODE.
   static bool readsIdcode(protocol::JtagPort &port, unsigned reset) {
      const unsigned first = reset + 4;
      const unsigned bitCount = first + 32 + 2;
      const std::size_t bytes = protocol::jtagRaw::byteCount(bitCount);
      std::array<uint8_t, scanBytes> tdi{};
      std::array<uint8_t, scanBytes> tms{};
      std::array<uint8_t, scanBytes> tdo{};
      const auto set = [&tms](unsigned bit) { tms[bit / 8] = static_cast<uint8_t>(tms[bit / 8] | 1u << (bit % 8)); };
      for(unsigned bit = 0; bit < reset; ++bit) {
         set(bit);
      }
      set(reset + 1);
      set(first + 31);
      set(first + 32);
      if(!port.shift(bitCount, art::span<const uint8_t>(tdi.data(), bytes), art::span<const uint8_t>(tms.data(), bytes),
                     art::span<uint8_t>(tdo.data(), bytes))) {
         return false;
      }
      uint32_t idcode = 0;
      for(unsigned i = 0; i < 32; ++i) {
         const unsigned bit = first + i;
         idcode |= static_cast<uint32_t>((tdo[bit / 8] >> (bit % 8)) & 1u) << i;
      }
      return (idcode & 1u) != 0 && idcode != 0xFFFF'FFFFu;
   }

   static constexpr unsigned resetBits = 5;
   static constexpr std::size_t scanBytes = protocol::jtagRaw::byteCount(resetBits + 4 + 32 + 2);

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
   void (*beforeFourWire_)();
   void (*noTarget_)();
};

} // namespace jtag
