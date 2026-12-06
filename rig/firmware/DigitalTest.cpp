// SPDX-License-Identifier: GPL-3.0-or-later

#include "firmware/DigitalTest.h"

#include <array>

namespace rig {

using protocol::Code;
using protocol::Endpoint;
using protocol::PinMode;
using protocol::Signal;
using protocol::Status;
using protocol::Supply;

namespace {

// One log line, cut at the maximum payload. No printf: the image has no
// stdio.
class Text {
   public:
   Text &operator<<(std::string_view text) {
      for(const char c : text) {
         if(length_ < buffer_.size()) {
            buffer_[length_++] = c;
         }
      }
      return *this;
   }

   Text &operator<<(int32_t value) {
      std::array<char, 12> digits{};
      std::size_t count = 0;
      const bool negative = value < 0;
      // In int64_t, so that the negative minimum does not overflow
      int64_t rest = negative ? -static_cast<int64_t>(value) : value;
      do {
         digits[count++] = static_cast<char>('0' + rest % 10);
         rest /= 10;
      } while(rest != 0);
      if(negative) {
         *this << "-";
      }
      while(count > 0) {
         const char c = digits[--count];
         *this << std::string_view(&c, 1);
      }
      return *this;
   }

   [[nodiscard]] std::string_view view() const {
      return { buffer_.data(), length_ };
   }

   private:
   std::array<char, protocol::maxPayload> buffer_{};
   std::size_t length_ = 0;
};

uint8_t byteOf(Signal signal) {
   return static_cast<uint8_t>(signal);
}

} // namespace

bool DigitalTest::run() {
   failures_ = 0;
   vtrefMv_ = 0;
   link_.log("test: start");
   dutAnswered_ = false;
   // The DUT drive steps make the DUT pins outputs while their shifters still
   // drive them from the lines. They run only when all lines were correct.
   const bool complete = checkDut() && staticChecks() && supplyOn() && idleHigh() && rigPulls() && failures_ == 0 && dutDrives();
   makeSafe();
   if(!complete && failures_ == 0) {
      fail();
   }
   const bool pass = failures_ == 0;
   if(pass) {
      link_.log("test: PASS");
   } else {
      link_.log((Text{} << "test: FAIL, " << static_cast<int32_t>(failures_) << " checks").view());
   }
   const std::array<uint8_t, 1> result{ static_cast<uint8_t>(pass ? 1 : 0) };
   link_.call(Endpoint::Host, Code::Result, result);
   return pass;
}

bool DigitalTest::checkDut() {
   const auto reply = link_.call(Endpoint::Dut, Code::Ping);
   if(!reply.ok() || reply.length < 2 || reply.data[0] != protocol::version || reply.data[1] != static_cast<uint8_t>(Endpoint::Dut)) {
      link_.log("dut: no ping reply or wrong version");
      fail();
      return false;
   }
   dutAnswered_ = true;
   return true;
}

bool DigitalTest::staticChecks() {
   // The DUT supply and all DUT outputs off, all rig lines released. The
   // pins become inputs before the directions go low (see makeSafe()).
   rig_.releaseAll();
   if(!dutSupply(Supply::Off)) {
      return false;
   }
   for(const Line &line : lines) {
      if(hasDutPin(line) && !dutMode(line.dutRead, PinMode::Input)) {
         return false;
      }
   }
   if(!dutDirections(false) || !dutSet(Signal::SrstDrive, false)) {
      return false;
   }
   rig_.settle();
   bool measured = checkValue("off", "vtref", rig_.vtrefMillivolts(), Check::VtrefOff);
   measured = checkValue("off", "J4.19", rig_.vppMillivolts(), Check::StaticLow) && measured;
   for(std::size_t i = 0; i < lineCount; ++i) {
      measured = checkLine("off", i, Check::StaticLow) && measured;
   }
   return measured;
}

bool DigitalTest::supplyOn() {
   if(!dutSupply(Supply::V3v3)) {
      return false;
   }
   rig_.settle();
   const auto vtref = rig_.vtrefMillivolts();
   if(!checkValue("3v3", "vtref", vtref, Check::Vtref) || !windowOf(Check::Vtref, 0).contains(*vtref)) {
      // The level checks need a correct VTREF
      return false;
   }
   vtrefMv_ = *vtref;
   return true;
}

bool DigitalTest::idleHigh() {
   std::array<Expect, lineCount> expect{};
   expect.fill(Expect::ReleasedHigh);
   return checkLines("idle", expect);
}

bool DigitalTest::rigPulls() {
   // All DUT outputs are off (staticChecks()): the read-back test with the DUT
   // drivers off. Each rig pull-down in turn, the DUT reads all lines.
   for(std::size_t i = 0; i < lineCount; ++i) {
      rig_.pullLow(i, true);
      rig_.settle();
      std::array<Expect, lineCount> expect{};
      expect.fill(Expect::ReleasedHigh);
      expect[i] = Expect::RigLow;
      const bool ok = checkLines("rig-low", expect) && checkDutReads("rig-low", i);
      rig_.pullLow(i, false);
      if(!ok) {
         return false;
      }
   }
   return true;
}

bool DigitalTest::dutDrives() {
   // The DUT pins first, high, then the directions: all DUT outputs drive high
   for(const Line &line : lines) {
      if(hasDutPin(line) && (!dutSet(line.dutRead, true) || !dutMode(line.dutRead, PinMode::PushPull))) {
         return false;
      }
   }
   if(!dutDirections(true)) {
      return false;
   }
   rig_.settle();
   std::array<Expect, lineCount> high{};
   for(std::size_t i = 0; i < lineCount; ++i) {
      high[i] = hasDutPin(lines[i]) ? Expect::DrivenHigh : Expect::ReleasedHigh;
   }
   if(!checkLines("dut-high", high)) {
      return false;
   }

   // Walking 0: one DUT output low, all other lines stay high
   for(std::size_t i = 0; i < lineCount; ++i) {
      if(!isDutDriven(lines[i])) {
         continue;
      }
      if(!dutDriveLow(lines[i], true)) {
         return false;
      }
      rig_.settle();
      std::array<Expect, lineCount> expect = high;
      expect[i] = Expect::DutLow;
      const bool ok = checkLines("walk0", expect);
      if(!dutDriveLow(lines[i], false) || !ok) {
         return false;
      }
   }

   // Walking 1: the rig pulls the DUT inputs low and the DUT drives its
   // outputs low. Then one DUT output high, all other lines stay low.
   std::array<Expect, lineCount> low{};
   for(std::size_t i = 0; i < lineCount; ++i) {
      if(isDutDriven(lines[i])) {
         if(!dutDriveLow(lines[i], true)) {
            return false;
         }
         low[i] = Expect::DutLow;
      } else {
         rig_.pullLow(i, true);
         low[i] = Expect::RigLow;
      }
   }
   rig_.settle();
   bool ok = checkLines("dut-low", low);
   for(std::size_t i = 0; ok && i < lineCount; ++i) {
      if(!hasDutPin(lines[i])) {
         continue;
      }
      ok = dutDriveLow(lines[i], false);
      rig_.settle();
      std::array<Expect, lineCount> expect = low;
      expect[i] = Expect::DrivenHigh;
      ok = ok && checkLines("walk1", expect);
      ok = dutDriveLow(lines[i], true) && ok;
   }
   rig_.releaseAll();
   return ok;
}

void DigitalTest::makeSafe() {
   rig_.releaseAll();
   // Without a DUT, each request only waits for its timeout
   if(!dutAnswered_) {
      return;
   }
   // Each request on its own: one failure does not skip the others. The DUT
   // pins become inputs before the directions go low: then no MCU pin drives
   // against its shifter, at any line level.
   for(const Line &line : lines) {
      if(hasDutPin(line)) {
         static_cast<void>(dutMode(line.dutRead, PinMode::Input));
      }
   }
   static_cast<void>(dutDirections(false));
   static_cast<void>(dutSet(Signal::SrstDrive, false));
   static_cast<void>(dutSupply(Supply::Off));
}

bool DigitalTest::checkLines(std::string_view step, const std::array<Expect, lineCount> &expect) {
   bool measured = true;
   for(std::size_t i = 0; i < lineCount; ++i) {
      Check check = Check::ReleasedHigh;
      switch(expect[i]) {
      case Expect::ReleasedHigh:
         check = Check::ReleasedHigh;
         break;
      case Expect::DrivenHigh:
         check = Check::DrivenHigh;
         break;
      case Expect::DutLow:
         check = Check::DutLow;
         break;
      case Expect::RigLow:
         check = Check::RigLow;
         break;
      }
      measured = checkLine(step, i, check) && measured;
   }
   return measured;
}

bool DigitalTest::checkLine(std::string_view step, std::size_t line, Check check) {
   Text what;
   what << "J4." << static_cast<int32_t>(lines[line].j4Pin);
   return checkValue(step, what.view(), rig_.lineMillivolts(line), check);
}

bool DigitalTest::checkValue(std::string_view step, std::string_view what, std::optional<int32_t> mv, Check check) {
   if(!mv) {
      link_.log((Text{} << step << " " << what << " ADC FAIL").view());
      fail();
      return false;
   }
   const Window window = windowOf(check, vtrefMv_);
   const bool ok = window.contains(*mv);
   Text text;
   text << step << " " << what << " " << *mv << "mV " << limitOf(check).name;
   if(ok) {
      text << " ok";
   } else {
      text << " FAIL " << window.minMv << ".." << window.maxMv;
      fail();
   }
   link_.log(text.view());
   return true;
}

bool DigitalTest::checkDutReads(std::string_view step, std::size_t pulled) {
   for(std::size_t i = 0; i < lineCount; ++i) {
      const bool expected = i != pulled;
      for(const auto signal : { std::optional<Signal>(lines[i].dutRead), lines[i].dutReadBack }) {
         if(!signal) {
            continue;
         }
         const auto level = dutRead(*signal);
         if(!level) {
            return false;
         }
         Text text;
         text << step << " J4." << static_cast<int32_t>(lines[pulled].j4Pin) << " dut ";
         text << (signal == lines[i].dutReadBack ? "rb" : "J4.") << static_cast<int32_t>(lines[i].j4Pin) << "=";
         text << static_cast<int32_t>(*level ? 1 : 0);
         if(*level == expected) {
            text << " ok";
         } else {
            text << " FAIL";
            fail();
         }
         link_.log(text.view());
      }
   }
   return true;
}

bool DigitalTest::dutCall(Code code, std::span<const uint8_t> payload, RigLink::Reply *reply) {
   const auto result = link_.call(Endpoint::Dut, code, payload);
   if(reply != nullptr) {
      *reply = result;
   }
   if(result.ok()) {
      return true;
   }
   link_.log((Text{} << "dut: code " << static_cast<int32_t>(code) << " status " << static_cast<int32_t>(result.status)).view());
   fail();
   return false;
}

bool DigitalTest::dutSet(Signal signal, bool level) {
   const std::array<uint8_t, 2> payload{ byteOf(signal), static_cast<uint8_t>(level ? 1 : 0) };
   return dutCall(Code::SetPin, payload);
}

bool DigitalTest::dutMode(Signal signal, PinMode mode) {
   const std::array<uint8_t, 2> payload{ byteOf(signal), static_cast<uint8_t>(mode) };
   return dutCall(Code::SetPinMode, payload);
}

std::optional<bool> DigitalTest::dutRead(Signal signal) {
   const std::array<uint8_t, 1> payload{ byteOf(signal) };
   RigLink::Reply reply;
   if(!dutCall(Code::ReadPin, payload, &reply)) {
      return std::nullopt;
   }
   if(reply.length < 1) {
      link_.log("dut: ReadPin reply without level");
      fail();
      return std::nullopt;
   }
   return reply.data[0] != 0;
}

bool DigitalTest::dutSupply(Supply supply) {
   const std::array<uint8_t, 1> payload{ static_cast<uint8_t>(supply) };
   return dutCall(Code::SetSupply, payload);
}

bool DigitalTest::dutDriveLow(const Line &line, bool low) {
   if(line.dutDrive == DutDrive::Srst) {
      return dutSet(Signal::SrstDrive, low);
   }
   return dutSet(line.dutRead, !low);
}

bool DigitalTest::dutDirections(bool on) {
   return dutSet(Signal::DirOut, on) && dutSet(Signal::DirSwdio, on) && dutSet(Signal::UartTxDir, on);
}

void DigitalTest::fail() {
   ++failures_;
}

} // namespace rig
