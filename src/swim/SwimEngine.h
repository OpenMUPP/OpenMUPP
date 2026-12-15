// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// SWIM (single wire interface module, the debug interface of the STM8): the
// wire protocol of ST UM0470, with the entry sequence and the timing of the
// real ST-Link/V2 (docs/swim.md).
//
// - The line is open drain with a pull-up. Idle is high.
// - Activation: the entry sequence (a long low, then pulses at 750 Hz and
//   1500 Hz). The target replies with a sync frame: 128 periods of its
//   SWIM clock low. The engine measures the SWIM clock from it.
// - Communication reset: the probe holds the line low for 16.6 us. The
//   target sets HS = 0 and replies with a sync frame.
// - Bits are "return to zero": each bit starts low. The low time gives the
//   value. The probe sends with the measured SWIM clock. It decodes the
//   bits of the target from their low time, because the target sends with
//   its own clock.
// - Frames: a command (header 0, 3 bits, parity, ACK of the target), then
//   bytes (header, 8 bits MSB first, parity, ACK of the receiver). The
//   parity is the XOR of the data bits. A NACK makes the sender send the
//   frame again.
//
// Hardware-independent: a Wire type gives the access, so the host unit
// tests run the engine on a mock target (tests/MockSwimTarget.h). On
// target, a board class gives it. Times are in cycles of coreHz(). The Wire
// type has these members:
//
//   void init();              the line and NRST released, ready for
//                             transfer() and releaseAndMeasure()
//   void fini();              the line and NRST released, the pins inputs
//   uint32_t now();           free-running cycle counter
//   uint32_t coreHz();        the frequency of now()
//   void drive(bool low);     true pulls the line low, false releases it.
//                             For the entry sequence and the
//                             communication reset only.
//   void nrst(bool low);      true pulls NRST low, false releases it
//   uint32_t releaseAndMeasure(uint32_t timeout);
//                             releases the line and returns the low time
//                             of the first low pulse after the release
//                             (the sync frame). 0 when no pulse starts
//                             within timeout, or the pulse does not end
//                             within timeout.
//   void setFormat(uint32_t bit, uint32_t zeroLow, uint32_t oneLow);
//                             the bit format of transfer(): the length of
//                             a bit, and the low time of a 0 and of a 1
//   uint32_t transfer(uint32_t txBits, uint32_t txCount, uint32_t *rxLow,
//                     uint32_t rxCount, uint32_t timeout);
//                             sends txCount bits (1 to 10) of txBits, MSB
//                             first, then measures rxCount bits (0 to 11)
//                             of the target: rxLow[i] is the low time of
//                             bit i. Each target bit must start within
//                             timeout after the end of the bit before it.
//                             Returns the count of measured bits: less
//                             than rxCount on the time limit. There is no
//                             gap between the sent bits and the measured
//                             bits: the target starts its ACK about 0.5 us
//                             after the rising edge of a last sent 0 (about
//                             3 us after its falling edge at low speed),
//                             and its next byte
//                             about 1.9 us after an ACK (capture). Thus the
//                             board measures with hardware, armed before
//                             the first sent bit, not with a poll. The
//                             engine never expects target bits at the
//                             start of a call: each call sends bits first.
//
// With a protocol::Background, the engine calls Background::service() in
// the waits of the entry sequence and before each frame, at most once per
// backgroundIntervalMs (protocol/Background.h). Not inside a frame: the
// target sends its bits on its own time.

#include <algorithm>
#include <bit>
#include <cstdint>
#include <initializer_list>

#include "protocol/Background.h"

namespace swim {

enum class SwimStatus : uint8_t {
   Ok,
   // No sync frame, a sync frame outside swimSyncMinNs to swimSyncMaxNs,
   // or a frame before a sync
   NoSync,
   // The target did not send a bit (an ACK or a data bit) in time.
   NoResponse,
   // The target sent NACK, or sent bytes with a wrong parity, for
   // swimNackTimeoutUs.
   Nack,
   // A count of 0 or more than 255 bytes, or an address above 24 bits
   InvalidArgument,
};

// The SWIM commands (3 bits)
enum class SwimCommand : uint8_t {
   // System reset. Only when SWIM_DM is 1.
   Srst = 0b000,
   // Read on the fly: count, address, then the data from the target
   Rotf = 0b001,
   // Write on the fly: count, address, then the data from the probe
   Wotf = 0b010,
};

// The entry sequence of the real ST-Link/V2 (docs/swim.md, "Activation"):
// a low of 1316.7 us, then four periods at 750 Hz and four periods at
// 1500 Hz. Each period is a high half, then a low half. The target
// detects the ratio of the two frequencies.
inline constexpr uint32_t swimEntryLowNs = 1'316'700;
inline constexpr uint32_t swimEntrySlowHalfNs = 666'667;
inline constexpr uint32_t swimEntryFastHalfNs = 333'333;
inline constexpr uint32_t swimEntryPeriods = 4;

// The communication reset of the real probe. The target needs more than 64
// periods of its SWIM clock: 16.6 us is enough down to 3.9 MHz.
inline constexpr uint32_t swimResetLowNs = 16'600;

// The wait for the sync frame after the release. The real target starts it
// 31.4 us after the entry sequence, 0.5 us after a communication reset.
inline constexpr uint32_t swimSyncTimeoutUs = 1'000;

// The valid low time of the sync frame: 128 periods of a SWIM clock of 4
// MHz to 21 MHz. The nominal clock is HSI / 2 = 8 MHz (16 us). With
// SWIMCLK = 1 in CLK_SWIMCCR it is 16 MHz (8 us).
inline constexpr uint32_t swimSyncMinNs = 6'000;
inline constexpr uint32_t swimSyncMaxNs = 32'000;
inline constexpr uint32_t swimSyncPeriods = 128;

// The probe bit format in SWIM clock periods. The length is that of
// UM0470. The low times are those of the real probe (docs/swim-captures):
// 3 periods for a 1, 19 (low speed) or 7 (high speed) for a 0. The target
// decodes a 1 from up to 8 (4) samples low, a 0 from 9 (5) or more.
inline constexpr uint32_t swimLowSpeedBitPeriods = 22;
inline constexpr uint32_t swimHighSpeedBitPeriods = 10;
inline constexpr uint32_t swimLowSpeedZeroPeriods = 19;
inline constexpr uint32_t swimHighSpeedZeroPeriods = 7;
inline constexpr uint32_t swimOnePeriods = 3;

// A target bit with a low time of less than this count of periods is a 1:
// the middle between the 2 periods of a 1 and the 20 (8) periods of a 0.
inline constexpr uint32_t swimLowSpeedOneLimitPeriods = 11;
inline constexpr uint32_t swimHighSpeedOneLimitPeriods = 5;

// The time limit for each bit of the target. The target reads or writes the
// bus between two bytes, which takes some cycles.
inline constexpr uint32_t swimBitTimeoutUs = 1'000;

// The time to send a frame again after a NACK. A WOTF byte gets a NACK
// while the target writes the byte before it. 10 ms is more than the 6 ms
// of an EEPROM or a flash byte write.
inline constexpr uint32_t swimNackTimeoutUs = 10'000;

// The largest count of one ROTF or WOTF frame
inline constexpr uint32_t swimMaxFrameBytes = 255;
// read() sends ROTF frames of this size, as the real probe.
inline constexpr uint32_t swimReadFrameBytes = 128;

// The highest address (24 bits)
inline constexpr uint32_t swimMaxAddress = 0xFF'FFFF;

template <typename Wire>
class SwimEngine {
   public:
   // background: serviced in the waits and before each frame, nullptr for
   // none.
   explicit SwimEngine(Wire &wire, protocol::Background *background = nullptr)
      : wire_(wire)
      , background_(background) {
   }

   // The line and NRST released. Call enter() next.
   void connect() {
      syncCycles_ = 0;
      highSpeed_ = false;
      wire_.init();
   }

   void disconnect() {
      syncCycles_ = 0;
      highSpeed_ = false;
      wire_.fini();
   }

   // NRST: true pulls it low. The entry sequence can run while NRST is low.
   void setReset(bool low) {
      wire_.nrst(low);
   }

   // Sends the entry sequence and measures the sync frame. The wire is then
   // at low speed. The engine does not write SWIM_CSR: the hosts do. An
   // active target sees each long low as a communication reset and replies
   // with a sync frame. Only the sync frame after the last low counts.
   [[nodiscard]] SwimStatus enter() {
      begin();
      syncCycles_ = 0;
      wire_.drive(true);
      waitNs(swimEntryLowNs);
      for(const uint32_t half : { swimEntrySlowHalfNs, swimEntryFastHalfNs }) {
         for(uint32_t i = 0; i < swimEntryPeriods; ++i) {
            wire_.drive(false);
            waitNs(half);
            wire_.drive(true);
            waitNs(half);
         }
      }
      return sync();
   }

   // The communication reset: the line low for swimResetLowNs, then the
   // sync frame. The target sets HS = 0, so the wire is then at low speed.
   [[nodiscard]] SwimStatus commReset() {
      begin();
      syncCycles_ = 0;
      wire_.drive(true);
      waitNs(swimResetLowNs);
      return sync();
   }

   // The bit format of the next frames: true for high speed. The engine
   // does not write HS in SWIM_CSR: the hosts do. enter() and commReset() set
   // the low speed.
   void setSpeed(bool high) {
      highSpeed_ = high;
      if(synced()) {
         applyFormat();
      }
   }

   // The SWIM SRST command
   [[nodiscard]] SwimStatus srst() {
      if(!synced()) {
         return SwimStatus::NoSync;
      }
      begin();
      return command(SwimCommand::Srst);
   }

   // One ROTF frame: count (1 to 255) bytes from address
   [[nodiscard]] SwimStatus rotf(uint32_t address, uint8_t *data, uint32_t count) {
      // The ACK of an address byte or of a data byte and the next target
      // byte are in one transfer(): the target does not wait.
      uint32_t low[11];
      const SwimStatus status = start(SwimCommand::Rotf, address, count, low);
      if(status != SwimStatus::Ok) {
         return status;
      }
      const uint32_t *byte = low + 1;
      uint32_t retry = wire_.now();
      for(uint32_t i = 0;;) {
         // A wrong header or parity gets a NACK, and the target sends the
         // byte again.
         uint32_t bits = 0;
         for(uint32_t b = 0; b < 10; ++b) {
            bits = (bits << 1) | (isOne(byte[b]) ? 1u : 0u);
         }
         const uint32_t value = (bits >> 1) & 0xFFu;
         const bool ok = (bits >> 9) == 1u && (bits & 1u) == parity(value);
         if(ok) {
            data[i++] = static_cast<uint8_t>(value);
            retry = wire_.now();
         } else if(wire_.now() - retry >= usCycles(swimNackTimeoutUs)) {
            return SwimStatus::Nack;
         }
         if(i == count) {
            wire_.transfer(1, 1, nullptr, 0, 0);
            return SwimStatus::Ok;
         }
         if(wire_.transfer(ok ? 1u : 0u, 1, low, 10, usCycles(swimBitTimeoutUs)) != 10) {
            return SwimStatus::NoResponse;
         }
         byte = low;
      }
   }

   // One WOTF frame: count (1 to 255) bytes to address
   [[nodiscard]] SwimStatus wotf(uint32_t address, const uint8_t *data, uint32_t count) {
      SwimStatus status = start(SwimCommand::Wotf, address, count);
      for(uint32_t i = 0; i < count && status == SwimStatus::Ok; ++i) {
         status = sendByte(data[i]);
      }
      return status;
   }

   // Reads length bytes in ROTF frames of swimReadFrameBytes. bytesDone()
   // counts the bytes of the frames that ended. After an error, send a
   // communication reset: the target can be inside a frame.
   [[nodiscard]] SwimStatus read(uint32_t address, uint8_t *data, uint32_t length) {
      return blocks(address, length, swimReadFrameBytes,
                    [&](uint32_t offset, uint32_t count) { return rotf(address + offset, data + offset, count); });
   }

   // Writes length bytes in WOTF frames of up to swimMaxFrameBytes.
   // bytesDone() as read().
   [[nodiscard]] SwimStatus write(uint32_t address, const uint8_t *data, uint32_t length) {
      return blocks(address, length, swimMaxFrameBytes,
                    [&](uint32_t offset, uint32_t count) { return wotf(address + offset, data + offset, count); });
   }

   // The bytes done of the last read() or write()
   [[nodiscard]] uint32_t bytesDone() const {
      return bytesDone_;
   }

   // True after a valid sync frame
   [[nodiscard]] bool synced() const {
      return syncCycles_ != 0;
   }

   [[nodiscard]] bool highSpeed() const {
      return highSpeed_;
   }

   // The low time of the last sync frame (cycles), 0 before a sync
   [[nodiscard]] uint32_t syncCycles() const {
      return syncCycles_;
   }

   private:
   // The core clock can change after the constructor (clock setup).
   void begin() {
      background_.begin(wire_);
   }

   [[nodiscard]] uint32_t nsCycles(uint32_t ns) const {
      return static_cast<uint32_t>(uint64_t{ wire_.coreHz() } * ns / 1'000'000'000u);
   }

   [[nodiscard]] uint32_t usCycles(uint32_t us) const {
      return wire_.coreHz() / 1'000'000u * us;
   }

   // periods of the SWIM clock of the last sync frame, rounded
   [[nodiscard]] uint32_t periodCycles(uint32_t periods) const {
      return (syncCycles_ * periods + swimSyncPeriods / 2u) / swimSyncPeriods;
   }

   void waitNs(uint32_t ns) {
      const uint32_t cycles = nsCycles(ns);
      const uint32_t start = wire_.now();
      while(wire_.now() - start < cycles) {
         static_cast<void>(background_.poll(wire_));
      }
   }

   SwimStatus sync() {
      const uint32_t low = wire_.releaseAndMeasure(usCycles(swimSyncTimeoutUs));
      if(low < nsCycles(swimSyncMinNs) || low > nsCycles(swimSyncMaxNs)) {
         return SwimStatus::NoSync;
      }
      syncCycles_ = low;
      highSpeed_ = false;
      applyFormat();
      return SwimStatus::Ok;
   }

   void applyFormat() {
      if(highSpeed_) {
         wire_.setFormat(periodCycles(swimHighSpeedBitPeriods), periodCycles(swimHighSpeedZeroPeriods), periodCycles(swimOnePeriods));
         oneLimit_ = periodCycles(swimHighSpeedOneLimitPeriods);
      } else {
         wire_.setFormat(periodCycles(swimLowSpeedBitPeriods), periodCycles(swimLowSpeedZeroPeriods), periodCycles(swimOnePeriods));
         oneLimit_ = periodCycles(swimLowSpeedOneLimitPeriods);
      }
   }

   [[nodiscard]] static uint32_t parity(uint32_t value) {
      return static_cast<uint32_t>(std::popcount(value) & 1);
   }

   [[nodiscard]] bool isOne(uint32_t low) const {
      return low < oneLimit_;
   }

   template <typename Frame>
   SwimStatus blocks(uint32_t address, uint32_t length, uint32_t frameBytes, Frame frame) {
      bytesDone_ = 0;
      if(length > swimMaxAddress + 1u - address) {
         return SwimStatus::InvalidArgument;
      }
      while(bytesDone_ < length) {
         const uint32_t count = std::min(length - bytesDone_, frameBytes);
         const SwimStatus status = frame(bytesDone_, count);
         if(status != SwimStatus::Ok) {
            return status;
         }
         bytesDone_ += count;
      }
      return SwimStatus::Ok;
   }

   // The command, the count and the address of a ROTF or WOTF frame. With
   // rxLow (ROTF), the transfer of the last address byte also measures the
   // first data byte: rxLow[1] to rxLow[10].
   SwimStatus start(SwimCommand cmd, uint32_t address, uint32_t count, uint32_t *rxLow = nullptr) {
      if(count == 0 || count > swimMaxFrameBytes || address > swimMaxAddress || count - 1u > swimMaxAddress - address) {
         return SwimStatus::InvalidArgument;
      }
      if(!synced()) {
         return SwimStatus::NoSync;
      }
      begin();
      SwimStatus status = command(cmd);
      for(const uint32_t value : { count, address >> 16, address >> 8 }) {
         if(status != SwimStatus::Ok) {
            return status;
         }
         status = sendByte(static_cast<uint8_t>(value));
      }
      if(status != SwimStatus::Ok) {
         return status;
      }
      const auto low = static_cast<uint8_t>(address);
      return rxLow == nullptr ? sendByte(low) : sendFrame((uint32_t{ low } << 1) | parity(low), 10, rxLow, 10);
   }

   SwimStatus command(SwimCommand cmd) {
      static_cast<void>(background_.poll(wire_));
      const uint32_t bits = static_cast<uint32_t>(cmd);
      // Header 0, 3 command bits, parity. A NACK: the target ignored the
      // command (a WOTF byte not written yet).
      return sendFrame((bits << 1) | parity(bits), 5);
   }

   SwimStatus sendByte(uint8_t value) {
      // Header 0, 8 data bits, parity
      return sendFrame((uint32_t{ value } << 1) | parity(value), 10);
   }

   // Sends a frame until the target sends ACK. With rxLow, the same
   // transfer also measures `after` target bits behind the ACK, into
   // rxLow[1] and up.
   SwimStatus sendFrame(uint32_t bits, uint32_t count, uint32_t *rxLow = nullptr, uint32_t after = 0) {
      const uint32_t start = wire_.now();
      uint32_t ack = 0;
      uint32_t *low = rxLow == nullptr ? &ack : rxLow;
      for(;;) {
         const uint32_t got = wire_.transfer(bits, count, low, 1 + after, usCycles(swimBitTimeoutUs));
         if(got == 0) {
            return SwimStatus::NoResponse;
         }
         if(isOne(low[0])) {
            // A target that sends ACK but not its data byte
            return got == 1 + after ? SwimStatus::Ok : SwimStatus::NoResponse;
         }
         if(wire_.now() - start >= usCycles(swimNackTimeoutUs)) {
            return SwimStatus::Nack;
         }
      }
   }

   Wire &wire_;
   protocol::BackgroundTimer background_;
   uint32_t syncCycles_{ 0 };
   uint32_t oneLimit_{ 0 };
   uint32_t bytesDone_{ 0 };
   bool highSpeed_{ false };
};

} // namespace swim
