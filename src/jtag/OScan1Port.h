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
//   First many TCKC cycles with TMSC high wake the target (wakeClocks).
//   Two zero-bit DR scans and a 1-bit DR scan open the command window and
//   decouple the device TAP. STC1 (CP0 = 1 Shift-DR clock, CP1 = 1) sets
//   SEDGE: the target samples TMSC at the rising edge of TCKC. STFMT (CP0 =
//   3, CP1 = 9) then selects OScan1. In OScan1 packets, MSS (4, 4) and CCE
//   (7, 0) select the TAP, and ECL (0, 1) closes the command window and
//   couples the device TAP again. Each of these three commands ends with
//   Run-Test/Idle and 7 TCKC cycles with TMSC low. The start-up ends in
//   Run-Test/Idle with IDCODE in the IR. This is the sequence of the TI
//   XDS110 (cjtag plan, test B and the OpenMUPP hardware tests).
// - Escape and online activation (Nuclei cores, for example the
//   GD32VW553). The TAP starts offline. A reset escape (8 TMSC edges while
//   TCKC is high), 3 TCKC cycles, a selection escape (6 edges), then the
//   activation packet OAC 1100, EC 1000, CP 0000. This is the sequence of
//   cjtag_reset_online_activate() in the OpenOCD FTDI driver.
//
// init() first sends a reset escape: a TAP.7 that is still in OScan1 from
// an earlier session goes back to its power-on state, and does not drive
// TDO into the 2-pin clocks of the command window. Then it tries the
// command window and reads IDCODE in OScan1, from Run-Test/Idle. Without a
// valid IDCODE, it tries the escape method and reads IDCODE again, through
// Test-Logic-Reset. The reset escape of the escape method possibly undoes
// the command window, so the command window is not followed by the escape
// method when it works. startup() tells the method that worked.
//
// Test-Logic-Reset with the command window method: in OScan1, the CC1310
// stops to answer when its TAP goes through Test-Logic-Reset. Test-Logic-
// Reset turns off the JTAG power domain (TRM SWCU117I, section 5.6). The
// wake-up clocks and the start-up sequence bring it back. So shift() follows the
// TAP state of the host bits. At the bit that goes into Test-Logic-Reset,
// it sends the start-up sequence again: the TAP is then in Run-Test/Idle
// with IDCODE in the IR, as after Test-Logic-Reset and one clock with TMS
// low. The host bits that stay in Test-Logic-Reset, and the bit to
// Run-Test/Idle, are not sent (TDO reads 1).
//
// The escapes toggle TMSC only while TCKC is high, so a 4-wire TAP ignores
// them. The other clocks of the start-up move the state of a 4-wire TAP.
//
// Not known: the meaning of the 7 low TCKC cycles after each command, and
// the shortest wake-up. The engine copies the XDS110 there.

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

// TCKC cycles with TMSC high before the command window. TCKC activity powers
// up the JTAG power domain, which needs at least 200 us (TRM SWCU117I,
// section 5.4). The CC1310 does not answer after 10 cycles; 25 000 work at
// 500 kHz and 1.5 MHz. The TI XDS110 sends about 231 000. The wake-up runs
// at wakeMinKHz or faster: at the requested rate, 25 000 cycles at a few
// kHz take longer than the USB timeout of the host (about 6 s in OpenOCD).
inline constexpr unsigned wakeClocks = 25'000;
inline constexpr uint32_t wakeMinKHz = 500;
// Run-Test/Idle clocks before the command window (runtest 20 in
// ti/cjtag.cfg)
inline constexpr unsigned idleClocks = 20;
// The commands (TRM SWCU117I, section 5.2), as Shift-DR clock counts of
// CP0 and CP1. STC1 with operand 1: SEDGE = 1, sample TMSC at the rising
// TCKC edge. STFMT with OScan1. MSS (Make Scan Selection), CCE (Conditional
// Command Enable) and ECL (STMC Exit Command Level) with the operands of
// the XDS110.
inline constexpr unsigned stc1Opcode = 1;
inline constexpr unsigned stc1RisingEdge = 1;
inline constexpr unsigned stfmtOpcode = 3;
inline constexpr unsigned oscan1Format = 9;
inline constexpr unsigned mssOpcode = 4;
inline constexpr unsigned mssOperand = 4;
inline constexpr unsigned cceOpcode = 7;
inline constexpr unsigned cceOperand = 0;
inline constexpr unsigned eclOpcode = 0;
inline constexpr unsigned eclOperand = 1;
// After Update-DR of STFMT CP1, 5 TCKC cycles in the 2-pin mode, TMS 1 0 0
// 0 0 (LSB first): Select-DR, Capture-DR and 3 cycles to Shift-DR, as the
// XDS110. Then the OScan1 packets start. The last 2 cycles count for CP0 of
// MSS.
inline constexpr unsigned formatChangeClocks = 5;
inline constexpr uint32_t formatChangeTms = 0b00001;
inline constexpr unsigned mssFirstShiftClocks = 2;
// TCKC cycles with TMSC low after each command in OScan1, from
// Run-Test/Idle, as the XDS110
inline constexpr unsigned commandGapClocks = 7;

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

// The IDCODE read from Run-Test/Idle (command window method, no
// Test-Logic-Reset): Select-DR, Capture-DR, Shift-DR, 32 bits of Shift-DR
// (the last one to Exit1-DR), Update-DR, Run-Test/Idle.
inline constexpr unsigned idleIdcodeReadBits = 37;
inline constexpr unsigned idleIdcodeFirstBit = 3;
inline constexpr std::array<uint8_t, 6> idleIdcodeReadTms = [] {
   std::array<uint8_t, 6> tms{};
   const auto set = [&tms](unsigned bit) { tms[bit / 8] = static_cast<uint8_t>(tms[bit / 8] | 1u << (bit % 8)); };
   set(0);
   set(idleIdcodeFirstBit + 31);
   set(idleIdcodeFirstBit + 32);
   return tms;
}();

// The 1149.1 TAP states, and the next state for TMS low and TMS high
enum class Tap : uint8_t {
   Reset,
   Idle,
   SelectDr,
   CaptureDr,
   ShiftDr,
   Exit1Dr,
   PauseDr,
   Exit2Dr,
   UpdateDr,
   SelectIr,
   CaptureIr,
   ShiftIr,
   Exit1Ir,
   PauseIr,
   Exit2Ir,
   UpdateIr,
};

constexpr Tap nextTap(Tap state, bool tms) {
   constexpr Tap next[16][2] = {
      /* Reset */ { Tap::Idle, Tap::Reset },
      /* Idle */ { Tap::Idle, Tap::SelectDr },
      /* SelectDr */ { Tap::CaptureDr, Tap::SelectIr },
      /* CaptureDr */ { Tap::ShiftDr, Tap::Exit1Dr },
      /* ShiftDr */ { Tap::ShiftDr, Tap::Exit1Dr },
      /* Exit1Dr */ { Tap::PauseDr, Tap::UpdateDr },
      /* PauseDr */ { Tap::PauseDr, Tap::Exit2Dr },
      /* Exit2Dr */ { Tap::ShiftDr, Tap::UpdateDr },
      /* UpdateDr */ { Tap::Idle, Tap::SelectDr },
      /* SelectIr */ { Tap::CaptureIr, Tap::Reset },
      /* CaptureIr */ { Tap::ShiftIr, Tap::Exit1Ir },
      /* ShiftIr */ { Tap::ShiftIr, Tap::Exit1Ir },
      /* Exit1Ir */ { Tap::PauseIr, Tap::UpdateIr },
      /* PauseIr */ { Tap::PauseIr, Tap::Exit2Ir },
      /* Exit2Ir */ { Tap::ShiftIr, Tap::UpdateIr },
      /* UpdateIr */ { Tap::Idle, Tap::SelectDr },
   };
   return next[static_cast<unsigned>(state)][tms ? 1 : 0];
}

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
      startup_ = oscan1::Startup::None;
      pins_.init();
      begin();
      fall();
      escape(oscan1::resetEscapeEdges);
      commandWindow();
      if(readsIdcode(oscan1::idleIdcodeReadBits, oscan1::idleIdcodeReadTms, oscan1::idleIdcodeFirstBit)) {
         startup_ = oscan1::Startup::CommandWindow;
         tap_ = oscan1::Tap::Idle;
         return;
      }
      escapeActivation();
      startup_ = readsIdcode(oscan1::idcodeReadBits, oscan1::idcodeReadTms, oscan1::idcodeFirstBit) ? oscan1::Startup::Escape :
                                                                                                      oscan1::Startup::None;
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

   // A reset escape alone, with the pins started and released again: a
   // TAP.7 goes back to its power-on state and stops to drive TMSC. A 4-wire
   // TAP ignores it (TMS changes only while TCK is high). Call it while the
   // port is not active.
   void resetEscape() {
      pins_.init();
      begin();
      fall();
      escape(oscan1::resetEscapeEdges);
      fini();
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

   // TMSC is driven. Ends in Run-Test/Idle, in OScan1, with the device TAP
   // coupled and TMSC released.
   void commandWindow() {
      // Wake-up, ends in Test-Logic-Reset. A long wait: the background is
      // serviced with TCKC low and TMSC high.
      pacer_.setHalfCycles(std::min(half_, halfPeriodCycles(pins_.coreHz(), oscan1::wakeMinKHz)));
      for(unsigned i = 0; i < oscan1::wakeClocks; ++i) {
         if(background_.poll(pins_)) {
            pacer_.start(pins_);
         }
         clock(true);
      }
      pacer_.setHalfCycles(half_);
      repeat(false, oscan1::idleClocks);
      // Two zero-bit scans, then a 1-bit scan locks control level 2. Then
      // STC1 and STFMT. Test-Logic-Reset loads IDCODE, an inert
      // instruction for the commands.
      for(const unsigned shiftClocks : { 0u, 0u, 1u, oscan1::stc1Opcode, oscan1::stc1RisingEdge, oscan1::stfmtOpcode }) {
         drScan(shiftClocks);
         clock(false);
      }
      drScan(oscan1::oscan1Format);
      clocks(oscan1::formatChangeTms, oscan1::formatChangeClocks);
      // OScan1. The rest of CP0 of MSS: Shift-DR, Exit1-DR, Pause-DR,
      // Exit2-DR, Update-DR
      for(unsigned i = oscan1::mssFirstShiftClocks + 1; i < oscan1::mssOpcode; ++i) {
         packet(true, false);
      }
      for(const bool tms : { true, false, true, true }) {
         packet(true, tms);
      }
      packetDrScan(oscan1::mssOperand);
      commandGap();
      packetDrScan(oscan1::cceOpcode);
      packetDrScan(oscan1::cceOperand);
      commandGap();
      packetDrScan(oscan1::eclOpcode);
      packetDrScan(oscan1::eclOperand);
      commandGap();
      pins_.swdioRelease();
   }

   // OScan1: a DR scan with `shiftClocks` clocks in Shift-DR, from
   // Update-DR or Run-Test/Idle through Pause-DR to Update-DR.
   void packetDrScan(unsigned shiftClocks) {
      // Select-DR, Capture-DR, Exit1-DR, Pause-DR, Exit2-DR
      for(const bool tms : { true, false, true, false, true }) {
         packet(true, tms);
      }
      if(shiftClocks != 0) {
         // Shift-DR, the shift clocks, the last one to Exit1-DR
         for(unsigned i = 0; i < shiftClocks; ++i) {
            packet(true, false);
         }
         packet(true, true);
      }
      // Update-DR
      packet(true, true);
   }

   // OScan1, after the Update-DR of a command: Run-Test/Idle, then TMSC low
   // without packets. TMSC is released after a packet, and clock() does not
   // drive it.
   void commandGap() {
      packet(true, false);
      driveAfterGap(false);
      repeat(false, oscan1::commandGapClocks);
   }

   // TMSC is released (after OScan1 packets).
   void escapeActivation() {
      driveAfterGap(false);
      escape(oscan1::resetEscapeEdges);
      repeat(false, oscan1::escapePadClocks);
      escape(oscan1::selectionEscapeEdges);
      clocks(oscan1::activationPacket, oscan1::activationBits);
   }

   // Reads IDCODE in OScan1. Through Test-Logic-Reset (escape method): with
   // TDI 0, each slot of the reset is 1 (the TDO slot with the pull-up), so
   // a target that is still in 2-pin mode also goes to Test-Logic-Reset.
   // init() calls it while startup_ is None: shiftPackets() sends all bits.
   bool readsIdcode(unsigned bitCount, const std::array<uint8_t, 6> &tms, unsigned firstBit) {
      constexpr std::array<uint8_t, 6> tdi{};
      std::array<uint8_t, 6> tdo{};
      shiftPackets(bitCount, tdi.data(), tms.data(), tdo.data());
      uint32_t idcode = 0;
      for(unsigned i = 0; i < 32; ++i) {
         const unsigned bit = firstBit + i;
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
            tdoByte |= static_cast<uint32_t>(hostBit((tdiByte & 1u) != 0, (tmsByte & 1u) != 0)) << bit;
            tdiByte >>= 1;
            tmsByte >>= 1;
         }
         *tdo++ = static_cast<uint8_t>(tdoByte);
      }
   }

   // One host bit. Command window method: follows the TAP state, and starts
   // the target again at Test-Logic-Reset (see the file comment).
   bool hostBit(bool tdi, bool tms) {
      if(startup_ != oscan1::Startup::CommandWindow) {
         return packet(tdi, tms);
      }
      if(tap_ == oscan1::Tap::Reset) {
         // The target is in Run-Test/Idle already.
         tap_ = oscan1::nextTap(tap_, tms);
         return true;
      }
      const bool tdo = packet(tdi, tms);
      tap_ = oscan1::nextTap(tap_, tms);
      if(tap_ == oscan1::Tap::Reset) {
         driveAfterGap(true);
         commandWindow();
      }
      return tdo;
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
   // The TAP state of the host bits (command window method)
   oscan1::Tap tap_{ oscan1::Tap::Idle };
};

} // namespace jtag
