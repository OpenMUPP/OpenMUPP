// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// Mock pins for the OScan1 engine (jtag/OScan1Port.h), with a mock TAP.7
// target behind TCKC and TMSC. The pins have the members of the SWD pins
// (swd/SwdBitBang.h): TCKC is SWCLK, TMSC is SWDIO.
//
// TMSC has a pull-up: it reads 1 when nobody drives it. The target samples
// TMSC at the rising edge of TCKC. It counts the TMSC edges while TCKC is
// high, and handles an escape at the falling edge: 8 or more edges are a
// reset escape (back to the reset format), 6 or 7 a selection escape (the
// next 12 bits are the activation packet).
//
// The target has four formats:
//
// - Offline: it ignores the bits.
// - Dormant: a TI TAP.7 after power-on, or after Test-Logic-Reset in
//   OScan1 (as the CC1310 in the OpenMUPP hardware tests, cjtag plan). It
//   ignores the bits until wakeClocks rising edges in sequence see TMSC
//   high. Then it goes to the standard format, in Test-Logic-Reset.
// - Standard: the 2-pin mode of a TI TAP.7. Each bit is the TMS of the
//   1149.1 TAP, TDI is high.
// - OScan1: 3 slots for each bit: nTDI, TMS, TDO. The target drives TDO
//   from the first time step after the falling edge of slot 2, and
//   releases TMSC at the first time step after the falling edge of slot 3:
//   the output delay. The TAP clocks at the rising edge of slot 3.
//
// With commands (a TI target), the target opens the command window (two
// zero-bit scans, then a scan of at least 1 clock) and decodes the pairs of
// DR scans, in the standard format and in OScan1. It records all pairs (for
// example STC1, CP0 1, CP1 1). The second zero-bit scan decouples the
// device TAP: a DR scan then reads all ones. STFMT with OSCAN1 (CP0 3,
// CP1 9) changes the format to OScan1 6 clocks after the Update-DR of CP1:
// the XDS110 sends 5 clocks in the standard format there. In OScan1, the
// Run-Test/Idle packet after a command is followed by 7 clocks that are
// not packets (TMSC must be low). MSS (4, 4) and CCE (7, 0) select the
// TAP; ECL (0, 1) then closes the command window and couples the device
// TAP. Test-Logic-Reset and Capture-IR close the command window too. After
// STFMT, Test-Logic-Reset in OScan1 makes the target dormant. This is the
// behavior of the CC1310 with the XDS110 and in the OpenMUPP hardware
// tests.
//
// The 1149.1 TAP has a 4-bit IR. Test-Logic-Reset selects IDCODE.
//
// The mock counts contentions: the host and the target drive TMSC at the
// same time.

#include <doctest/doctest.h>

#include <cstdint>
#include <utility>
#include <vector>

namespace mupptest {

class MockCJtagPins {
   public:
   enum class Format : uint8_t { Offline, Dormant, Standard, OScan1 };

   struct RisingEdge {
      uint32_t time;
      Format format;
      // The slot of an OScan1 bit (0-2)
      uint8_t slot;
      bool hostDrives;
      bool targetDrives;
      bool level;
   };

   // format: at power-on, and after a reset escape
   explicit MockCJtagPins(Format format)
      : resetFormat(format)
      , format_(format) {
   }

   void init() {
      ++inits;
      hostDrives_ = true;
      hostLevel_ = true;
      track();
      swclk(true);
   }
   void fini() {
      ++finis;
      hostDrives_ = false;
      track();
   }
   void begin() {
      ++begins;
   }

   void swclk(bool level) {
      if(level == tckc_) {
         return;
      }
      tckc_ = level;
      if(level) {
         highEdges_ = 0;
         rising();
      } else {
         falling();
      }
   }
   void swdioDrive(bool level) {
      if(targetDrives_) {
         ++contentions;
      }
      hostDrives_ = true;
      hostLevel_ = level;
      driveTimes.push_back(time);
      track();
   }
   void swdioRelease() {
      hostDrives_ = false;
      track();
   }
   void swdioWrite(bool level) {
      REQUIRE(hostDrives_);
      hostLevel_ = level;
      track();
   }
   [[nodiscard]] bool swdio() const {
      return line();
   }

   // Each call is one time step. The target output changes here.
   uint32_t now() {
      if(pendingDrive_) {
         pendingDrive_ = false;
         if(hostDrives_) {
            ++contentions;
         }
         targetDrives_ = true;
         targetLevel_ = pendingLevel_;
         track();
      }
      if(pendingRelease_) {
         pendingRelease_ = false;
         targetDrives_ = false;
         track();
      }
      return time++;
   }
   [[nodiscard]] uint32_t coreHz() const {
      return coreClockHz;
   }

   [[nodiscard]] bool tckcLevel() const {
      return tckc_;
   }
   [[nodiscard]] bool hostDrives() const {
      return hostDrives_;
   }
   [[nodiscard]] Format format() const {
      return format_;
   }
   void setFormat(Format format) {
      format_ = format;
      slot_ = 0;
   }

   // The target
   Format resetFormat;
   bool acceptsActivation{ false };
   bool acceptsCommands{ false };
   // Dormant: the rising edges with TMSC high that wake the target
   unsigned wakeClocks{ 20'000 };
   uint32_t idcode{ 0x0B9B'E02Fu };

   // The edge counts of the escapes
   std::vector<unsigned> escapes;
   // The activation packets (12 bits, LSB first)
   std::vector<uint32_t> activations;
   // The commands: Shift-DR clocks of CP0 and CP1
   std::vector<std::pair<unsigned, unsigned>> commands;
   std::vector<RisingEdge> risingEdges;
   std::vector<uint32_t> fallingTimes;
   std::vector<uint32_t> driveTimes;
   // All TMSC changes while TCKC is high
   unsigned highChanges{ 0 };
   // Gap clocks after a command in OScan1 with TMSC high
   int highGapClocks{ 0 };
   int contentions{ 0 };
   int inits{ 0 };
   int finis{ 0 };
   int begins{ 0 };
   // Starts near the wrap of the counter.
   uint32_t time{ 0xFFFF'FF00u };
   // The core clock: the CH32V307 of OpenMUPP v1
   uint32_t coreClockHz{ 144'000'000 };

   private:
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

   static constexpr uint8_t idcodeInstruction = 0b0001;

   static Tap next(Tap state, bool tms) {
      switch(state) {
      case Tap::Reset:
         return tms ? Tap::Reset : Tap::Idle;
      case Tap::Idle:
         return tms ? Tap::SelectDr : Tap::Idle;
      case Tap::SelectDr:
         return tms ? Tap::SelectIr : Tap::CaptureDr;
      case Tap::CaptureDr:
         return tms ? Tap::Exit1Dr : Tap::ShiftDr;
      case Tap::ShiftDr:
         return tms ? Tap::Exit1Dr : Tap::ShiftDr;
      case Tap::Exit1Dr:
         return tms ? Tap::UpdateDr : Tap::PauseDr;
      case Tap::PauseDr:
         return tms ? Tap::Exit2Dr : Tap::PauseDr;
      case Tap::Exit2Dr:
         return tms ? Tap::UpdateDr : Tap::ShiftDr;
      case Tap::UpdateDr:
         return tms ? Tap::SelectDr : Tap::Idle;
      case Tap::SelectIr:
         return tms ? Tap::Reset : Tap::CaptureIr;
      case Tap::CaptureIr:
         return tms ? Tap::Exit1Ir : Tap::ShiftIr;
      case Tap::ShiftIr:
         return tms ? Tap::Exit1Ir : Tap::ShiftIr;
      case Tap::Exit1Ir:
         return tms ? Tap::UpdateIr : Tap::PauseIr;
      case Tap::PauseIr:
         return tms ? Tap::Exit2Ir : Tap::PauseIr;
      case Tap::Exit2Ir:
         return tms ? Tap::UpdateIr : Tap::ShiftIr;
      case Tap::UpdateIr:
         return tms ? Tap::SelectDr : Tap::Idle;
      }
      return Tap::Reset;
   }

   [[nodiscard]] bool line() const {
      if(hostDrives_) {
         return hostLevel_;
      }
      if(targetDrives_) {
         return targetLevel_;
      }
      return true;
   }

   void track() {
      const bool level = line();
      if(tckc_ && level != lastLine_) {
         ++highEdges_;
         ++highChanges;
      }
      lastLine_ = level;
   }

   void rising() {
      const bool level = line();
      risingEdges.push_back({ time, format_, slot_, hostDrives_, targetDrives_, level });
      if(activationBits_ < 12) {
         activation_ |= static_cast<uint32_t>(level) << activationBits_;
         if(++activationBits_ == 12) {
            activations.push_back(activation_);
            if(activation_ == 0x08C) {
               setFormat(Format::OScan1);
            }
         }
         return;
      }
      if(gapClocks_ != 0) {
         --gapClocks_;
         if(level) {
            ++highGapClocks;
         }
         return;
      }
      switch(format_) {
      case Format::Offline:
         break;
      case Format::Dormant:
         highRun_ = level ? highRun_ + 1 : 0;
         if(highRun_ >= wakeClocks) {
            highRun_ = 0;
            setFormat(Format::Standard);
            tap_ = Tap::Reset;
            ir_ = idcodeInstruction;
            closeWindow();
         }
         break;
      case Format::Standard:
         clockTap(true, level);
         if(formatChangeClocks_ != 0 && --formatChangeClocks_ == 0) {
            setFormat(Format::OScan1);
            viaStfmt_ = true;
         }
         break;
      case Format::OScan1:
         if(slot_ == 0) {
            nTdi_ = level;
         } else if(slot_ == 1) {
            tms_ = level;
            tdo_ = tapTdo();
         } else {
            clockTap(!nTdi_, tms_);
         }
         slot_ = static_cast<uint8_t>((slot_ + 1) % 3);
         break;
      }
   }

   void falling() {
      fallingTimes.push_back(time);
      if(highEdges_ >= 2) {
         escape(highEdges_);
         return;
      }
      if(format_ != Format::OScan1) {
         // Dormant after Test-Logic-Reset in slot 3: release TDO.
         pendingRelease_ = targetDrives_;
         return;
      }
      if(slot_ == 2 && gapClocks_ == 0) {
         pendingDrive_ = true;
         pendingLevel_ = tdo_;
      } else if(slot_ == 0 && targetDrives_) {
         pendingRelease_ = true;
      }
   }

   void escape(unsigned edges) {
      escapes.push_back(edges);
      targetDrives_ = false;
      pendingDrive_ = false;
      pendingRelease_ = false;
      track();
      if(edges >= 8) {
         setFormat(resetFormat);
         zbs_ = 0;
         locked_ = false;
         parts_.clear();
         formatChangeClocks_ = 0;
         gapClocks_ = 0;
         decoupled_ = false;
         viaStfmt_ = false;
      } else if(edges >= 6 && acceptsActivation) {
         activation_ = 0;
         activationBits_ = 0;
      }
   }

   [[nodiscard]] bool tapTdo() const {
      if(tap_ == Tap::ShiftDr) {
         return decoupled_ || (dr_ & 1u) != 0;
      }
      if(tap_ == Tap::ShiftIr) {
         return (irShift_ & 1u) != 0;
      }
      return true;
   }

   void clockTap(bool tdi, bool tms) {
      if(tap_ == Tap::ShiftDr) {
         dr_ = dr_ >> 1 | static_cast<uint64_t>(tdi) << (drLength_ - 1);
         ++shiftClocks_;
      } else if(tap_ == Tap::ShiftIr) {
         irShift_ = static_cast<uint8_t>(irShift_ >> 1 | static_cast<unsigned>(tdi) << 3);
      }
      tap_ = next(tap_, tms);
      switch(tap_) {
      case Tap::Idle:
         if(gapPending_) {
            gapPending_ = false;
            gapClocks_ = commandGapClocks;
         }
         break;
      case Tap::Reset:
         ir_ = idcodeInstruction;
         closeWindow();
         if(viaStfmt_ && format_ == Format::OScan1) {
            setFormat(Format::Dormant);
            viaStfmt_ = false;
         }
         break;
      case Tap::CaptureDr:
         dr_ = ir_ == idcodeInstruction ? idcode : 0;
         drLength_ = ir_ == idcodeInstruction ? 32 : 1;
         shiftClocks_ = 0;
         break;
      case Tap::CaptureIr:
         irShift_ = 0b0001;
         closeWindow();
         break;
      case Tap::UpdateIr:
         ir_ = irShift_ & 0xF;
         break;
      case Tap::UpdateDr:
         command(shiftClocks_);
         break;
      default:
         break;
      }
   }

   void closeWindow() {
      zbs_ = 0;
      locked_ = false;
      parts_.clear();
      decoupled_ = false;
      selected_ = false;
      enabled_ = false;
   }

   void command(unsigned clocks) {
      if(!acceptsCommands) {
         return;
      }
      if(!locked_) {
         if(clocks == 0) {
            if(++zbs_ == 2) {
               decoupled_ = true;
            }
         } else if(zbs_ >= 2) {
            locked_ = true;
         } else {
            zbs_ = 0;
         }
         return;
      }
      parts_.push_back(clocks);
      if(parts_.size() == 2) {
         const std::pair<unsigned, unsigned> pair{ parts_[0], parts_[1] };
         commands.push_back(pair);
         parts_.clear();
         if(format_ == Format::OScan1) {
            gapPending_ = true;
         }
         if(pair == std::pair<unsigned, unsigned>{ 3, 9 }) {
            // The Update-DR clock and 5 more clocks
            formatChangeClocks_ = 6;
         } else if(pair == std::pair<unsigned, unsigned>{ 4, 4 }) {
            selected_ = true;
         } else if(pair == std::pair<unsigned, unsigned>{ 7, 0 }) {
            enabled_ = true;
         } else if(pair == std::pair<unsigned, unsigned>{ 0, 1 }) {
            const bool couple = selected_ && enabled_;
            closeWindow();
            decoupled_ = !couple;
         }
      }
   }

   Format format_;
   uint8_t slot_{ 0 };
   bool tckc_{ false };
   bool hostDrives_{ false };
   bool hostLevel_{ false };
   bool targetDrives_{ false };
   bool targetLevel_{ false };
   bool pendingDrive_{ false };
   bool pendingLevel_{ false };
   bool pendingRelease_{ false };
   bool lastLine_{ true };
   unsigned highEdges_{ 0 };
   uint32_t activation_{ 0 };
   unsigned activationBits_{ 12 };
   bool nTdi_{ true };
   bool tms_{ true };
   bool tdo_{ true };
   Tap tap_{ Tap::Reset };
   uint8_t ir_{ idcodeInstruction };
   uint8_t irShift_{ 0 };
   uint64_t dr_{ 0 };
   unsigned drLength_{ 32 };
   unsigned shiftClocks_{ 0 };
   unsigned zbs_{ 0 };
   bool locked_{ false };
   std::vector<unsigned> parts_;
   uint8_t formatChangeClocks_{ 0 };
   static constexpr unsigned commandGapClocks = 7;
   bool gapPending_{ false };
   unsigned gapClocks_{ 0 };
   unsigned highRun_{ 0 };
   bool decoupled_{ false };
   bool selected_{ false };
   bool enabled_{ false };
   // OScan1 from STFMT: Test-Logic-Reset makes the target dormant.
   bool viaStfmt_{ false };
};

} // namespace mupptest
