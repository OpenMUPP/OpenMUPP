// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// A mock STM8 SWIM target with the Wire interface of the SWIM engine
// (swim/SwimEngine.h).
//
// Time is a cycle counter at clockHz. Each now() call is one time step.
// transfer() adds the time of its bits and overheadCycles, the gap of the
// board and the software between two transfers. The target sends each bit
// at its own time: a transfer() that starts after the start of a pending
// target bit misses the bits, and counts in protocolErrors.
//
// The target:
// - is off until the probe sends a valid entry sequence: a low of 16 us or
//   more, then four periods and four periods of half the length (the ratio
//   2 within 10 %). It then sends the sync frame.
// - when active, sees a low of more than 64 periods as a communication
//   reset: HS = 0, the frame state is reset, and it sends the sync frame.
// - decodes each probe bit from the count of its samples low at its own
//   clock (UM0470): a 1 is up to 8 samples (4 at high speed), a 0 is 9 (5)
//   or more. A low time that gives a different value for the floor and the
//   ceiling of the sample count counts in bitErrors.
// - executes SRST, ROTF and WOTF on a sparse memory. SWIM_CSR (0x7f80) is
//   memory too: a WOTF that writes HS switches the speed at the end of the
//   frame.
// - sends ACK and its data bits with its speed: a 1 is 2 periods low, a 0
//   is 20 (8) periods low.
//
// Faults for the tests: no target, a mute target, NACK on commands and on
// WOTF bytes, ROTF bytes with a wrong parity.

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <deque>
#include <map>
#include <vector>

namespace mupptest {

class MockSwimTarget {
   public:
   static constexpr uint32_t clockHz = 144'000'000;

   struct Edge {
      uint64_t time;
      bool low;
   };

   struct Frame {
      uint8_t command;
      uint32_t count;
      uint32_t address;
      bool highSpeed;
      // The bit length of the probe, in periods of the target
      double bitPeriods;
   };

   explicit MockSwimTarget(double targetHz = 7'940'000.0)
      : periodCycles(clockHz / targetHz) {
   }

   // The Wire interface

   void init() {
      ++initCalls;
      lineLow_ = false;
      nrstLow = false;
   }

   void fini() {
      ++finiCalls;
      lineLow_ = false;
      nrstLow = false;
   }

   uint32_t now() {
      time += timeStep;
      return static_cast<uint32_t>(time);
   }

   [[nodiscard]] uint32_t coreHz() const {
      return clockHz;
   }

   void drive(bool low) {
      if(low == lineLow_) {
         return;
      }
      lineLow_ = low;
      edges_.push_back({ time, low });
   }

   void nrst(bool low) {
      nrstLow = low;
   }

   uint32_t releaseAndMeasure(uint32_t timeout) {
      drive(false);
      lastEdges = edges_;
      edges_.clear();
      double delay = 0;
      bool reply = false;
      if(present && !mute) {
         if(active) {
            const std::size_t n = lastEdges.size();
            reply = n >= 2 && lastEdges[n - 2].low &&
                    static_cast<double>(lastEdges[n - 1].time - lastEdges[n - 2].time) > 64.0 * periodCycles;
            delay = 0.5e-6 * clockHz;
         } else if(entryPattern()) {
            active = true;
            reply = true;
            delay = 31.4e-6 * clockHz;
         }
      }
      if(!reply) {
         time += timeout;
         return 0;
      }
      ++syncs;
      highSpeed = false;
      memory[csrAddress] &= static_cast<uint8_t>(~csrHs);
      state_ = State::Idle;
      in_ = 0;
      inCount_ = 0;
      out_.clear();
      const auto low = static_cast<uint32_t>(std::lround(128.0 * periodCycles));
      time += static_cast<uint64_t>(delay) + low;
      return low;
   }

   void setFormat(uint32_t bit, uint32_t zeroLow, uint32_t oneLow) {
      bit_ = bit;
      zeroLow_ = zeroLow;
      oneLow_ = oneLow;
   }

   uint32_t transfer(uint32_t txBits, uint32_t txCount, uint32_t *rxLow, uint32_t rxCount, uint32_t timeout) {
      ++transfers;
      time += overheadCycles;
      if(!out_.empty() && (txCount != 0 || time > out_.front().start)) {
         // The probe sends while the target sends, or the call starts after
         // the target bit started: the board misses the bits.
         ++protocolErrors;
         out_.clear();
      }
      for(uint32_t i = 0; i < txCount; ++i) {
         const bool bit = ((txBits >> (txCount - 1u - i)) & 1u) != 0;
         time += bit_;
         const int decoded = decode(bit);
         if(decoded != (bit ? 1 : 0)) {
            ++bitErrors;
         }
         if(active && !mute) {
            hostBit(decoded == 1);
         }
      }
      uint32_t got = 0;
      while(got < rxCount && !out_.empty() && !mute) {
         const TargetBit bit = out_.front();
         out_.pop_front();
         rxLow[got++] = static_cast<uint32_t>(std::lround((bit.value ? 2.0 : (highSpeed ? 8.0 : 20.0)) * periodCycles));
         time = std::max(time, bit.start) + targetBitCycles();
      }
      if(got < rxCount) {
         time += timeout;
      }
      return got;
   }

   // True between frames
   [[nodiscard]] bool idle() const {
      return state_ == State::Idle && inCount_ == 0 && out_.empty();
   }

   // The memory of the target. A byte that is not in the map reads a
   // pattern of its address.
   [[nodiscard]] uint8_t read(uint32_t address) const {
      const auto it = memory.find(address);
      return it != memory.end() ? it->second : static_cast<uint8_t>(address * 7u + 3u);
   }

   static constexpr uint32_t csrAddress = 0x7F80;
   static constexpr uint8_t csrHs = 0x10;

   // The SWIM clock period of the target, in cycles
   double periodCycles;
   uint64_t time{ 0 };
   uint64_t timeStep{ 10 };
   uint64_t overheadCycles{ 0 };
   // The target starts its ACK this time after the last probe bit, and a
   // ROTF byte this time after the ACK before it (capture
   // openocd-connect-warm). The target does not wait for the probe.
   uint64_t ackGapCycles{ static_cast<uint64_t>(0.6e-6 * clockHz) };
   uint64_t byteGapCycles{ static_cast<uint64_t>(1.9e-6 * clockHz) };

   bool present{ true };
   bool active{ false };
   // Stops all replies
   bool mute{ false };
   bool highSpeed{ false };
   bool nrstLow{ false };
   std::map<uint32_t, uint8_t> memory;

   // Faults: the next commands or WOTF data bytes that get a NACK, the
   // next ROTF bytes with a wrong parity
   int nackCommands{ 0 };
   int nackBytes{ 0 };
   int parityErrors{ 0 };

   // Statistics
   int initCalls{ 0 };
   int finiCalls{ 0 };
   int syncs{ 0 };
   int srsts{ 0 };
   int transfers{ 0 };
   int bitErrors{ 0 };
   int protocolErrors{ 0 };
   // NACKs of the probe on ROTF bytes
   int probeNacks{ 0 };
   std::vector<Frame> frames;
   // The probe edges before the last releaseAndMeasure()
   std::vector<Edge> lastEdges;

   private:
   enum class State : uint8_t { Idle, Fields, WotfData, RotfAck };

   [[nodiscard]] static uint32_t parity(uint32_t value) {
      uint32_t p = 0;
      for(; value != 0; value >>= 1) {
         p ^= value & 1u;
      }
      return p;
   }

   // The bit that the target decodes, -1 when it depends on the sample
   // phase or the bit has no high time
   [[nodiscard]] int decode(bool bit) const {
      const double low = (bit ? oneLow_ : zeroLow_) / periodCycles;
      const double limit = highSpeed ? 4.0 : 8.0;
      const bool one = std::floor(low) <= limit;
      if(one != (std::ceil(low) <= limit) || bit_ <= (bit ? oneLow_ : zeroLow_)) {
         return -1;
      }
      return one ? 1 : 0;
   }

   // 9 lows with 8 highs between them: the long low, then the high and the
   // low half of 4 slow and 4 fast periods
   [[nodiscard]] bool entryPattern() const {
      if(lastEdges.size() < 18) {
         return false;
      }
      const Edge *e = &lastEdges[lastEdges.size() - 18];
      if(!e[0].low) {
         return false;
      }
      auto span = [&](int i) { return static_cast<double>(e[i + 1].time - e[i].time); };
      if(span(0) < 16e-6 * clockHz) {
         return false;
      }
      double periods[8];
      for(int i = 0; i < 8; ++i) {
         periods[i] = span(2 * i + 1) + span(2 * i + 2);
      }
      auto within = [](const double *p, double mean) {
         for(int i = 0; i < 4; ++i) {
            if(std::fabs(p[i] - mean) > 0.1 * mean) {
               return false;
            }
         }
         return true;
      };
      const double slow = (periods[0] + periods[1] + periods[2] + periods[3]) / 4.0;
      const double fast = (periods[4] + periods[5] + periods[6] + periods[7]) / 4.0;
      return within(periods, slow) && within(periods + 4, fast) && slow / fast > 1.8 && slow / fast < 2.2;
   }

   [[nodiscard]] uint64_t targetBitCycles() const {
      return static_cast<uint64_t>((highSpeed ? 10.0 : 22.0) * periodCycles);
   }

   // A target bit that starts gap after the end of the bit before it, or
   // after now when the target sends nothing
   void push(bool value, uint64_t gap) {
      const uint64_t start = (out_.empty() ? time : out_.back().start + targetBitCycles()) + gap;
      out_.push_back({ value, start });
   }

   // The ACK starts ackGap after the last probe bit.
   void ack(bool ok) {
      push(ok, ackGapCycles);
   }

   void queueByte() {
      const uint8_t value = read(frame_.address + index_);
      uint32_t p = parity(value);
      if(parityErrors > 0) {
         --parityErrors;
         p ^= 1u;
      }
      // The header starts byteGap after the ACK before it.
      push(true, byteGapCycles);
      for(int i = 7; i >= 0; --i) {
         push(((value >> i) & 1u) != 0, 0);
      }
      push(p != 0, 0);
   }

   void hostBit(bool bit) {
      in_ = (in_ << 1) | (bit ? 1u : 0u);
      ++inCount_;
      switch(state_) {
      case State::Idle: {
         if(inCount_ < 5) {
            return;
         }
         const uint32_t cmd = (in_ >> 1) & 7u;
         bool ok = (in_ >> 4) == 0 && (in_ & 1u) == parity(cmd) && cmd <= 2;
         in_ = 0;
         inCount_ = 0;
         if(ok && nackCommands > 0) {
            --nackCommands;
            ok = false;
         }
         ack(ok);
         if(!ok) {
            return;
         }
         frame_ = { static_cast<uint8_t>(cmd), 0, 0, highSpeed, bit_ / periodCycles };
         if(cmd == 0) {
            ++srsts;
            frames.push_back(frame_);
            return;
         }
         field_ = 0;
         state_ = State::Fields;
         return;
      }
      case State::Fields:
      case State::WotfData: {
         if(inCount_ < 10) {
            return;
         }
         const uint32_t data = (in_ >> 1) & 0xFFu;
         bool ok = (in_ >> 9) == 0 && (in_ & 1u) == parity(data);
         in_ = 0;
         inCount_ = 0;
         if(ok && state_ == State::WotfData && nackBytes > 0) {
            --nackBytes;
            ok = false;
         }
         ack(ok);
         if(!ok) {
            return;
         }
         if(state_ == State::Fields) {
            if(field_ == 0) {
               frame_.count = data;
            } else {
               frame_.address = (frame_.address << 8) | data;
            }
            if(++field_ < 4) {
               return;
            }
            frames.push_back(frame_);
            index_ = 0;
            if(frame_.command == 1) {
               state_ = State::RotfAck;
               queueByte();
            } else {
               state_ = State::WotfData;
            }
            return;
         }
         memory[frame_.address + index_] = static_cast<uint8_t>(data);
         if(++index_ == frame_.count) {
            state_ = State::Idle;
            // HS changes when the wire is idle.
            highSpeed = (read(csrAddress) & csrHs) != 0;
         }
         return;
      }
      case State::RotfAck:
         in_ = 0;
         inCount_ = 0;
         if(!bit) {
            ++probeNacks;
            queueByte();
         } else if(++index_ == frame_.count) {
            state_ = State::Idle;
         } else {
            queueByte();
         }
         return;
      }
   }

   bool lineLow_{ false };
   std::vector<Edge> edges_;
   uint32_t bit_{ 0 };
   uint32_t zeroLow_{ 0 };
   uint32_t oneLow_{ 0 };
   State state_{ State::Idle };
   uint32_t in_{ 0 };
   uint32_t inCount_{ 0 };
   struct TargetBit {
      bool value;
      uint64_t start;
   };
   std::deque<TargetBit> out_;
   Frame frame_{};
   uint32_t field_{ 0 };
   uint32_t index_{ 0 };
};

} // namespace mupptest
