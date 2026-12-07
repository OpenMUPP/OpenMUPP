// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// A fake rig, a fake host program and a fake DUT for the rig firmware tests
// (rig/firmware/). The bench is the rig hardware and the USB transport of the
// rig. It decodes each frame that the rig sends: the host program takes the
// frames to the host, and a simulated DUT test image takes the frames to the
// DUT. A simple model of the J4 lines gives the voltages: pull-ups, the
// 470 Ohm rig pull-downs, the DUT drivers, and faults (shorts, open lines,
// dead drivers, stuck read-backs).

#include "common/RigProtocol.h"
#include "firmware/RigHardware.h"
#include "firmware/RigLines.h"
#include "firmware/RigLink.h"

#include <array>
#include <cstddef>
#include <cstdint>
#include <deque>
#include <map>
#include <optional>
#include <set>
#include <string>
#include <utility>
#include <vector>

class FakeRigBench final : public rig::RigHardware, public rig::Transport {
   public:
   using Endpoint = rig::protocol::Endpoint;
   using Code = rig::protocol::Code;
   using Signal = rig::protocol::Signal;
   using Status = rig::protocol::Status;

   // --- Configuration and faults -------------------------------------------
   int32_t supplyMv = 3300;
   bool dutPresent = true;
   // Pairs of line indexes (rig::lines) that are shorted at J4
   std::vector<std::pair<std::size_t, std::size_t>> shorts;
   // Line indexes with a broken connection between the rig and the DUT
   std::set<std::size_t> open;
   // Line indexes that are shorted to GND at J4
   std::set<std::size_t> grounded;
   // Line indexes whose DUT driver does not drive
   std::set<std::size_t> deadDriver;
   // DUT read signals that always read this level
   std::map<Signal, bool> stuckRead;

   // --- What the bench saw ---------------------------------------------------
   std::vector<std::string> logs;
   std::optional<bool> result;
   // Times that a DUT MCU pin was an output against its shifter (the
   // direction low and the line at the other level)
   int contentions = 0;
   uint32_t nowMsValue = 0;

   // --- DUT state --------------------------------------------------------------
   bool supplyOn = false;
   bool dirOut = false;
   bool dirSwdio = false;
   bool uartTxDir = false;
   bool srstDrive = false;
   std::array<bool, 21> pinOutput{};
   std::array<bool, 21> pinLevel{};
   std::array<bool, rig::lineCount> rigPull{};

   [[nodiscard]] bool hasFailLog() const {
      for(const auto &line : logs) {
         if(line.find("FAIL") != std::string::npos) {
            return true;
         }
      }
      return false;
   }

   // --- RigHardware --------------------------------------------------------------
   void releaseAll() override {
      rigPull.fill(false);
   }
   void pullLow(std::size_t line, bool low) override {
      rigPull.at(line) = low;
   }
   std::optional<int32_t> lineMillivolts(std::size_t line) override {
      return voltage(rigSide(line));
   }
   std::optional<int32_t> vtrefMillivolts() override {
      return vtref();
   }
   std::optional<int32_t> vppMillivolts() override {
      return 0;
   }
   void settle() override {
      nowMsValue += 5;
   }

   // --- Transport -----------------------------------------------------------------
   bool write(std::span<const uint8_t> data) override {
      for(const uint8_t byte : data) {
         for(auto frame = decoder_.push(byte); frame; frame = decoder_.next()) {
            handle(*frame);
         }
      }
      return true;
   }
   std::size_t read(std::span<uint8_t> buffer) override {
      std::size_t count = 0;
      while(count < buffer.size() && !toRig_.empty()) {
         buffer[count++] = toRig_.front();
         toRig_.pop_front();
      }
      return count;
   }
   void poll() override {
      ++nowMsValue;
   }
   uint32_t nowMs() override {
      return nowMsValue;
   }

   // Puts a frame from the host program to the rig into the receive queue
   void sendToRig(const rig::protocol::Frame &frame) {
      std::array<uint8_t, rig::protocol::maxFrameSize> bytes{};
      const std::size_t size = rig::protocol::encode(frame, bytes);
      toRig_.insert(toRig_.end(), bytes.begin(), bytes.begin() + static_cast<std::ptrdiff_t>(size));
   }
   // Frames that the rig sent with the destination host and a reply code
   std::vector<rig::protocol::Frame> repliesToHost;

   private:
   // Node indexes: the rig side of line i is i, the DUT side is lineCount + i
   static std::size_t rigSide(std::size_t line) {
      return line;
   }
   static std::size_t dutSide(std::size_t line) {
      return rig::lineCount + line;
   }

   [[nodiscard]] int32_t vtref() const {
      return supplyOn ? supplyMv : 0;
   }

   static std::optional<std::size_t> lineOfPin(uint8_t j4Pin) {
      for(std::size_t i = 0; i < rig::lineCount; ++i) {
         if(rig::lines[i].j4Pin == j4Pin) {
            return i;
         }
      }
      return std::nullopt;
   }

   [[nodiscard]] std::size_t root(std::size_t node) const {
      // Connected nodes: rig and DUT side unless open; both sides of shorted lines
      std::array<std::size_t, 2 * rig::lineCount> parent{};
      for(std::size_t i = 0; i < parent.size(); ++i) {
         parent[i] = i;
      }
      const auto find = [&parent](std::size_t n) {
         while(parent[n] != n) {
            n = parent[n];
         }
         return n;
      };
      const auto join = [&](std::size_t a, std::size_t b) { parent[find(a)] = find(b); };
      for(std::size_t i = 0; i < rig::lineCount; ++i) {
         if(!open.contains(i)) {
            join(rigSide(i), dutSide(i));
         }
      }
      for(const auto &[a, b] : shorts) {
         join(dutSide(a), dutSide(b));
         join(rigSide(a), rigSide(b));
      }
      return find(node);
   }

   // The DUT driver of line i: 1 high, 0 low, nullopt none
   [[nodiscard]] std::optional<bool> dutDrive(std::size_t i) const {
      const rig::Line &line = rig::lines[i];
      if(deadDriver.contains(i)) {
         return std::nullopt;
      }
      const uint8_t pin = line.j4Pin;
      switch(line.dutDrive) {
      case rig::DutDrive::DirOut:
         return dirOut && pinOutput[pin] ? std::optional<bool>(pinLevel[pin]) : std::nullopt;
      case rig::DutDrive::DirSwdio:
         return dirSwdio && pinOutput[pin] ? std::optional<bool>(pinLevel[pin]) : std::nullopt;
      case rig::DutDrive::UartTxDir:
         return uartTxDir && pinOutput[pin] ? std::optional<bool>(pinLevel[pin]) : std::nullopt;
      case rig::DutDrive::Srst:
         return srstDrive ? std::optional<bool>(false) : std::nullopt;
      case rig::DutDrive::None:
         break;
      }
      return std::nullopt;
   }

   static bool hasRigPullUp(uint8_t pin) {
      return pin == 6 || pin == 10 || pin == 13 || pin == 15 || pin == 17 || pin == 18;
   }
   static bool hasDutPullUp(uint8_t pin) {
      return pin == 4 || pin == 8 || pin == 11 || pin == 12 || pin == 14;
   }

   [[nodiscard]] int32_t voltage(std::size_t node) const {
      const int32_t v = vtref();
      const std::size_t r = root(node);
      bool high = false;
      bool dutLow = false;
      bool rigLow = false;
      bool pullUp = false;
      bool strongPullUp = false;
      for(std::size_t i = 0; i < rig::lineCount; ++i) {
         if(grounded.contains(i) && (root(rigSide(i)) == r || root(dutSide(i)) == r)) {
            return 0;
         }
      }
      for(std::size_t i = 0; i < rig::lineCount; ++i) {
         const uint8_t pin = rig::lines[i].j4Pin;
         if(root(rigSide(i)) == r) {
            rigLow = rigLow || rigPull[i];
            pullUp = pullUp || hasRigPullUp(pin);
         }
         if(root(dutSide(i)) == r) {
            if(const auto drive = dutDrive(i)) {
               (*drive ? high : dutLow) = true;
            }
            pullUp = pullUp || hasDutPullUp(pin);
            strongPullUp = strongPullUp || pin == 4;
         }
      }
      if(high && dutLow) {
         return v / 2;
      }
      if(dutLow) {
         return 100 * v / 3300;
      }
      if(high && rigLow) {
         return v * 9 / 10;
      }
      if(high) {
         return v;
      }
      if(rigLow) {
         // 470 Ohm against 2.2 kOhm or 10 kOhm
         return strongPullUp ? v * 470 / 2670 : v * 470 / 10470;
      }
      // The 250 kOhm rig divider against a 10 kOhm pull-up
      return pullUp ? v * 250 / 260 : 0;
   }

   [[nodiscard]] bool dutLevel(std::size_t line) const {
      return voltage(dutSide(line)) * 2 > vtref() && vtref() > 0;
   }

   std::optional<bool> readSignal(Signal signal) const {
      if(const auto stuck = stuckRead.find(signal); stuck != stuckRead.end()) {
         return stuck->second;
      }
      const auto value = static_cast<uint8_t>(signal);
      if(value >= 1 && value <= 20) {
         const auto line = lineOfPin(value);
         if(!line || rig::lines[*line].dutDrive == rig::DutDrive::Srst) {
            return std::nullopt;
         }
         return dutLevel(*line);
      }
      switch(signal) {
      case Signal::TckReadBack:
         return dutLevel(*lineOfPin(6));
      case Signal::TdiReadBack:
         return dutLevel(*lineOfPin(10));
      case Signal::Aux1ReadBack:
         return dutLevel(*lineOfPin(17));
      case Signal::SrstSense:
         return dutLevel(*lineOfPin(12));
      default:
         return std::nullopt;
      }
   }

   // An MCU pin that is an output while its shifter drives it from the line
   void countContentions() {
      for(std::size_t i = 0; i < rig::lineCount; ++i) {
         const rig::Line &line = rig::lines[i];
         const uint8_t pin = line.j4Pin;
         bool dirLow = false;
         switch(line.dutDrive) {
         case rig::DutDrive::DirOut:
            dirLow = !dirOut;
            break;
         case rig::DutDrive::DirSwdio:
            dirLow = !dirSwdio;
            break;
         case rig::DutDrive::UartTxDir:
            dirLow = !uartTxDir;
            break;
         default:
            continue;
         }
         if(dirLow && pinOutput[pin] && supplyOn && pinLevel[pin] != dutLevel(i)) {
            ++contentions;
         }
      }
   }

   Status setPin(uint8_t signal, uint8_t level) {
      const bool on = level != 0;
      switch(static_cast<Signal>(signal)) {
      case Signal::DirOut:
         dirOut = on;
         return Status::Ok;
      case Signal::DirSwdio:
         dirSwdio = on;
         return Status::Ok;
      case Signal::UartTxDir:
         uartTxDir = on;
         return Status::Ok;
      case Signal::SrstDrive:
         srstDrive = on;
         return Status::Ok;
      default:
         break;
      }
      if(signal >= 1 && signal <= 20 && lineOfPin(signal) && signal != 12) {
         pinLevel[signal] = on;
         return Status::Ok;
      }
      return Status::BadArgument;
   }

   Status setMode(uint8_t signal, uint8_t mode) {
      if(signal >= 1 && signal <= 20 && lineOfPin(signal) && signal != 12 && mode <= 2) {
         pinOutput[signal] = mode != 0;
         return Status::Ok;
      }
      return Status::BadArgument;
   }

   void reply(const rig::protocol::Frame &request, Endpoint self, Status status, std::span<const uint8_t> data = {}) {
      sendToRig(*rig::protocol::makeReply(request, self, status, data));
   }

   void handle(const rig::protocol::Frame &frame) {
      if(frame.isReply()) {
         if(frame.destination == Endpoint::Host) {
            repliesToHost.push_back(frame);
         }
         return;
      }
      if(frame.destination == Endpoint::Host) {
         if(frame.code == static_cast<uint8_t>(Code::Log)) {
            logs.emplace_back(reinterpret_cast<const char *>(frame.payload.data()), frame.length);
         } else if(frame.code == static_cast<uint8_t>(Code::Result) && frame.length == 1) {
            result = frame.payload[0] != 0;
         }
         reply(frame, Endpoint::Host, Status::Ok);
         return;
      }
      if(frame.destination != Endpoint::Dut || !dutPresent) {
         return;
      }
      const auto *p = frame.payload.data();
      switch(static_cast<Code>(frame.code)) {
      case Code::Ping: {
         const std::array<uint8_t, 2> data{ rig::protocol::version, static_cast<uint8_t>(Endpoint::Dut) };
         reply(frame, Endpoint::Dut, Status::Ok, data);
         break;
      }
      case Code::SetPin:
         reply(frame, Endpoint::Dut, frame.length == 2 ? setPin(p[0], p[1]) : Status::BadLength);
         break;
      case Code::SetPinMode:
         reply(frame, Endpoint::Dut, frame.length == 2 ? setMode(p[0], p[1]) : Status::BadLength);
         break;
      case Code::ReadPin: {
         const auto level = frame.length == 1 ? readSignal(static_cast<Signal>(p[0])) : std::nullopt;
         if(level) {
            const std::array<uint8_t, 1> data{ static_cast<uint8_t>(*level ? 1 : 0) };
            reply(frame, Endpoint::Dut, Status::Ok, data);
         } else {
            reply(frame, Endpoint::Dut, Status::BadArgument);
         }
         break;
      }
      case Code::SetSupply:
         supplyOn = frame.length == 1 && p[0] == 1;
         reply(frame, Endpoint::Dut, Status::Ok);
         break;
      default:
         reply(frame, Endpoint::Dut, Status::UnknownCode);
         break;
      }
      countContentions();
   }

   rig::protocol::Decoder decoder_;
   std::deque<uint8_t> toRig_;
};
