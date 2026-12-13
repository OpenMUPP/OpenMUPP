// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// cJTAG (IEEE 1149.7) OScan1 engine: a JTAG port (protocol/JtagPort.h) on
// two pins, TCKC and TMSC. The host sends 4-wire JTAG, and each JTAG bit
// becomes one OScan1 packet on the wire. Hardware-independent: a Pins type
// gives the pin access, so the host unit tests run the protocol on mock
// pins with a mock TAP.7. On target, board::SwdPins (board/BoardSwd.h)
// gives the pins: TCKC is SWCLK, TMSC is SWDIO. The JTAG fast path is not
// used: SPI MISO cannot release TMSC.
//
// The Pins type has the members of the SWD bit-bang engine
// (swd/SwdBitBang.h): init(), fini(), begin(), swclk(bool),
// swdioDrive(bool), swdioRelease(), swdioWrite(bool), swdio(), now() and
// coreHz(). TMSC must have a pull-up: it reads 1 when nobody drives it.
//
// One packet (one JTAG bit), TCKC low at the start and at the end:
//
//   slot 1  the probe drives nTDI (inverted TDI)
//   slot 2  the probe drives TMS
//   slot 3  the target drives TDO
//
// The target samples TMSC at the rising edge of TCKC. The probe changes
// TMSC only while TCKC is low: a change while TCKC is high is an escape
// edge. After the falling edge of slot 2, the probe releases TMSC at once,
// and the target drives TDO. The probe reads TDO before the rising edge of
// slot 3. The target releases TMSC at the falling edge of slot 3. The
// probe drives TMSC again after a gap of half a half period, so the two
// drivers do not overlap. Between shifts, TCKC is low and TMSC is
// released.
//
// Each TCKC edge comes at a deadline of a ClockPacer (ClockPacer.h). The
// CMSIS-DAP clock sets the TCKC frequency: the JTAG bit rate is one third
// of it. There is no adaptive clocking (no RTCK in cJTAG).
//
// With a protocol::Background, a shift calls Background::service() between
// bytes, at most once per backgroundIntervalMs. TCKC is then low and TMSC
// is released.
//
// Start-up (init()). A TAP.7 can start in one of two states, and each needs
// its own method:
//
// - Command window (TI ICEPick parts, for example the CC1310; TRM SWCU117I,
//   section 5.2). The TAP starts online in 2-pin mode: TMSC is the TMS of
//   a 1149.1 TAP, one bit for each TCKC cycle, and TDO is not available.
//   Two zero-bit DR scans and a 1-bit DR scan open the command window.
//   STC1 (CP0 = 1 Shift-DR clock, CP1 = 1) sets SEDGE: the target samples
//   TMSC at the rising edge of TCKC. STFMT (CP0 = 3, CP1 = 9) then selects
//   OScan1. The TI XDS110 sends the same commands (cjtag plan, test B). The
//   paths are the ones of the OpenOCD procedure ti_cjtag_to_4pin_jtag
//   (tcl/target/ti/cjtag.cfg), which sends STC2 instead of STFMT.
// - Escape and online activation (Nuclei cores, for example the
//   GD32VW553). The TAP starts offline. A reset escape (8 TMSC edges while
//   TCKC is high), 3 TCKC cycles, a selection escape (6 edges), then the
//   activation packet OAC 1100, EC 1000, CP 0000. This is the sequence of
//   cjtag_reset_online_activate() in the OpenOCD FTDI driver.
//
// init() first sends a reset escape: a TAP.7 that is still in OScan1 from
// an earlier session goes back to its power-on state, and does not drive
// TDO into the 2-pin clocks of the command window. Then it tries the
// command window and reads IDCODE in OScan1. Without a valid IDCODE, it
// tries the escape method and reads IDCODE again. The reset escape of the
// escape method possibly undoes the command window, so the command window
// is not followed by the escape method when it works. startup() tells the
// method that worked. The IDCODE read starts and ends in Test-Logic-Reset.
//
// The escapes toggle TMSC only while TCKC is high, so a 4-wire TAP ignores
// them. The other clocks of the start-up move the state of a 4-wire TAP.
//
// Assumptions that the hardware tests must confirm (cjtag plan, Q5 and Q6):
// the STFMT format change takes effect 2 TCKC cycles after Update-DR of CP1
// (seen in an XDS110 capture with a CC1310); Test-Logic-Reset keeps the
// scan format; in the 2-pin mode of the command window, TDI reads
// high, so the IR scan loads BYPASS.

#include <algorithm>
#include <array>
#include <cstdint>

#include "ClockPacer.h"

#include "jtag/JtagBitBang.h"
#include "protocol/Background.h"
#include "protocol/JtagPort.h"

namespace jtag {

namespace oscan1 {

// TMSC edges while TCKC is high (IEEE 1149.7 escapes)
inline constexpr unsigned resetEscapeEdges = 8;
inline constexpr unsigned selectionEscapeEdges = 6;
// TCKC cycles between the reset escape and the selection escape
inline constexpr unsigned escapePadClocks = 3;
// The online activation packet, LSB first: OAC 1100, EC 1000, CP 0000
inline constexpr unsigned activationBits = 12;
inline constexpr uint32_t activationPacket = 0xCu | 0x8u << 4 | 0x0u << 8;

// The command window (TRM SWCU117I, section 5.2), as Shift-DR clock counts:
// STC1 with operand 1 (SEDGE = 1, sample TMSC at the rising TCKC edge),
// then STFMT and its OScan1 operand
inline constexpr unsigned stc1Opcode = 1;
inline constexpr unsigned stc1RisingEdge = 1;
inline constexpr unsigned stfmtOpcode = 3;
inline constexpr unsigned oscan1Format = 9;
// The ICEPick IR length: the IR scan of BYPASS (0x3f in ti/cjtag.cfg)
inline constexpr unsigned bypassIrClocks = 6;
// Run-Test/Idle clocks before the command window (runtest 20 in
// ti/cjtag.cfg)
inline constexpr unsigned idleClocks = 20;

// The IDCODE read: 5 bits of TMS high (Test-Logic-Reset), Run-Test/Idle,
// Select-DR, Capture-DR, Shift-DR, 32 bits of Shift-DR (the last one to
// Exit1-DR), then Update-DR and back to Test-Logic-Reset.
inline constexpr unsigned idcodeReadBits = 45;
inline constexpr unsigned idcodeFirstBit = 9;
inline constexpr std::array<uint8_t, 6> idcodeReadTms = [] {
   std::array<uint8_t, 6> tms{};
   const auto set = [&tms](unsigned bit) { tms[bit / 8] = static_cast<uint8_t>(tms[bit / 8] | 1u << (bit % 8)); };
   for(unsigned bit = 0; bit < 5; ++bit) {
      set(bit);
   }
   set(6);
   for(unsigned bit = idcodeFirstBit + 31; bit < idcodeReadBits; ++bit) {
      set(bit);
   }
   return tms;
}();

// A TAP with IDCODE: bit 0 is 1, and a TMSC that nobody drives reads all
// ones.
constexpr bool validIdcode(uint32_t value) {
   return (value & 1u) != 0 && value != 0xFFFF'FFFFu;
}

// The start-up method that gave a valid IDCODE
enum class Startup : uint8_t { None, CommandWindow, Escape };

} // namespace oscan1

template <typename Pins>
class OScan1Port final : public protocol::JtagPort {
   public:
   // background: serviced during a shift, nullptr for none.
   explicit OScan1Port(Pins &pins, protocol::Background *background = nullptr)
      : pins_(pins)
      , background_(background) {
   }

   void init() override {
      // TCKC high and TMSC driven high: no TMSC edge while TCKC is high.
      pins_.init();
      begin();
      fall();
      escape(oscan1::resetEscapeEdges);
      commandWindow();
      if(readsIdcode()) {
         startup_ = oscan1::Startup::CommandWindow;
         return;
      }
      escapeActivation();
      startup_ = readsIdcode() ? oscan1::Startup::Escape : oscan1::Startup::None;
   }

   void fini() override {
      pins_.begin();
      pins_.swclk(false);
      pins_.swdioRelease();
      pins_.fini();
   }

   // kHz sets the TCKC frequency. No adaptive clocking.
   [[nodiscard]] bool setSpeed(uint32_t kHz) override {
      if(kHz == 0) {
         return false;
      }
      half_ = halfPeriodCycles(pins_.coreHz(), kHz);
      return true;
   }

   [[nodiscard]] bool
   shift(uint32_t bitCount, art::span<const uint8_t> tdi, art::span<const uint8_t> tms, art::span<uint8_t> tdo) override {
      begin();
      shiftPackets(bitCount, tdi.data(), tms.data(), tdo.data());
      return true;
   }

   // The method of the last init()
   [[nodiscard]] oscan1::Startup startup() const {
      return startup_;
   }

   private:
   void begin() {
      pins_.begin();
      background_.begin(pins_);
      pacer_.setHalfCycles(half_);
      pacer_.start(pins_);
   }

   // A wait of part of a half period, without an edge
   void waitPart(uint32_t cycles) {
      pacer_.setHalfCycles(cycles);
      pacer_.wait(pins_);
      pacer_.setHalfCycles(half_);
   }

   void rise() {
      pacer_.wait(pins_);
      pins_.swclk(true);
      pacer_.edge(pins_);
   }

   void fall() {
      pacer_.wait(pins_);
      pins_.swclk(false);
      pacer_.edge(pins_);
   }

   // The probe drives TMSC again: the target released it at the last
   // falling edge of TCKC.
   void driveAfterGap(bool level) {
      waitPart(half_ / 2);
      pins_.swdioDrive(level);
   }

   // One TCKC cycle with the probe driving TMSC at the level (2-pin mode,
   // escape packets). TCKC is low at the start and at the end.
   void clock(bool level) {
      pins_.swdioWrite(level);
      rise();
      fall();
   }

   // count clocks, TMSC levels LSB first
   void clocks(uint32_t levels, unsigned count) {
      for(unsigned i = 0; i < count; ++i) {
         clock(((levels >> i) & 1u) != 0);
      }
   }

   void repeat(bool level, unsigned count) {
      for(unsigned i = 0; i < count; ++i) {
         clock(level);
      }
   }

   // TMSC starts low, makes `edges` edges while TCKC is high and ends low
   // (an even count).
   void escape(unsigned edges) {
      pins_.swdioWrite(false);
      rise();
      bool level = false;
      for(unsigned i = 0; i < edges; ++i) {
         pacer_.wait(pins_);
         level = !level;
         pins_.swdioWrite(level);
         pacer_.edge(pins_);
      }
      fall();
   }

   // 2-pin mode: a DR scan with `shiftClocks` clocks in Shift-DR, from
   // Run-Test/Idle through Pause-DR to Update-DR.
   void drScan(unsigned shiftClocks) {
      // Select-DR, Capture-DR, Exit1-DR, Pause-DR
      clocks(0b0101, 4);
      if(shiftClocks == 0) {
         // Exit2-DR, Update-DR
         clocks(0b11, 2);
         return;
      }
      // Exit2-DR, Shift-DR
      clocks(0b01, 2);
      repeat(false, shiftClocks - 1);
      // The last Shift-DR clock to Exit1-DR, then Update-DR
      clocks(0b11, 2);
   }

   // TMSC is driven. Ends in Capture-DR, where the format changes to OScan1.
   void commandWindow() {
      // Test-Logic-Reset, then Run-Test/Idle
      repeat(true, 8);
      repeat(false, oscan1::idleClocks);
      // IR scan of BYPASS: Select-DR, Select-IR, Capture-IR, Shift-IR, the
      // shift clocks (the last one to Exit1-IR), Update-IR, Run-Test/Idle
      clocks(0b0011, 4);
      repeat(false, oscan1::bypassIrClocks - 1);
      clocks(0b011, 3);
      // Two zero-bit scans, then a 1-bit scan locks control level 2. Then
      // STC1 and CP0 of STFMT.
      for(const unsigned shiftClocks : { 0u, 0u, 1u, oscan1::stc1Opcode, oscan1::stc1RisingEdge, oscan1::stfmtOpcode }) {
         drScan(shiftClocks);
         clock(false);
      }
      drScan(oscan1::oscan1Format);
      // The CC1310 changes to OScan1 2 TCKC cycles after Update-DR of CP1.
      // The TI XDS110 sends Select-DR and Capture-DR there (cjtag plan,
      // test B). The OScan1 packets then start in Capture-DR.
      clock(true);
      clock(false);
   }

   // TMSC is released (after OScan1 packets).
   void escapeActivation() {
      driveAfterGap(false);
      escape(oscan1::resetEscapeEdges);
      repeat(false, oscan1::escapePadClocks);
      escape(oscan1::selectionEscapeEdges);
      clocks(oscan1::activationPacket, oscan1::activationBits);
   }

   // Reads IDCODE in OScan1. In Test-Logic-Reset with TDI 0, each slot of
   // the reset is 1 (the TDO slot with the pull-up), so a target that is
   // still in 2-pin mode also goes to Test-Logic-Reset.
   bool readsIdcode() {
      constexpr std::array<uint8_t, 6> tdi{};
      std::array<uint8_t, 6> tdo{};
      shiftPackets(oscan1::idcodeReadBits, tdi.data(), oscan1::idcodeReadTms.data(), tdo.data());
      uint32_t idcode = 0;
      for(unsigned i = 0; i < 32; ++i) {
         const unsigned bit = oscan1::idcodeFirstBit + i;
         idcode |= static_cast<uint32_t>((tdo[bit / 8] >> (bit % 8)) & 1u) << i;
      }
      return oscan1::validIdcode(idcode);
   }

   void shiftPackets(uint32_t bitCount, const uint8_t *tdi, const uint8_t *tms, uint8_t *tdo) {
      for(uint32_t done = 0; done < bitCount; done += 8) {
         // TCKC is low and TMSC released: the call makes the gap longer.
         if(background_.poll(pins_)) {
            pacer_.start(pins_);
         }
         const uint32_t bits = std::min<uint32_t>(8, bitCount - done);
         uint32_t tdiByte = *tdi++;
         uint32_t tmsByte = *tms++;
         uint32_t tdoByte = 0;
         for(uint32_t bit = 0; bit < bits; ++bit) {
            tdoByte |= static_cast<uint32_t>(packet((tdiByte & 1u) != 0, (tmsByte & 1u) != 0)) << bit;
            tdiByte >>= 1;
            tmsByte >>= 1;
         }
         *tdo++ = static_cast<uint8_t>(tdoByte);
      }
   }

   bool packet(bool tdi, bool tms) {
      // Slot 1: nTDI
      driveAfterGap(!tdi);
      waitPart(half_ - half_ / 2);
      pins_.swclk(true);
      pacer_.edge(pins_);
      fall();
      // Slot 2: TMS. Release at the falling edge: the target drives TDO.
      pins_.swdioWrite(tms);
      rise();
      pacer_.wait(pins_);
      pins_.swclk(false);
      pins_.swdioRelease();
      pacer_.edge(pins_);
      // Slot 3: TDO
      pacer_.wait(pins_);
      const bool tdo = pins_.swdio();
      pins_.swclk(true);
      pacer_.edge(pins_);
      fall();
      return tdo;
   }

   Pins &pins_;
   protocol::BackgroundTimer background_;
   pacing::ClockPacer pacer_;
   // Core cycles of a half TCKC period. Until setSpeed(): the fastest rate.
   uint32_t half_{ 0 };
   oscan1::Startup startup_{ oscan1::Startup::None };
};

} // namespace jtag
