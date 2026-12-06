// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The message format and the command set of the factory test rig: the rig
// firmware, the host program and the DUT test image use it. The host program
// relays a frame by its destination only. docs/rig-protocol.md describes the
// format; keep the two in step.

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <span>

namespace rig::protocol {

inline constexpr uint8_t version = 1;

// Frame: sync, route (destination | source << 4), sequence, code, length,
// payload, CRC (LE)
inline constexpr uint8_t sync = 0xA5;
inline constexpr std::size_t headerSize = 5;
inline constexpr std::size_t crcSize = 2;
// One full-speed bulk packet
inline constexpr std::size_t maxFrameSize = 64;
inline constexpr std::size_t maxPayload = maxFrameSize - headerSize - crcSize;

// The destination and the source of a frame
enum class Endpoint : uint8_t {
   Host = 0,
   Rig = 1,
   Dut = 2,
};

// A reply has the code of its request with this bit set
inline constexpr uint8_t replyFlag = 0x80;

enum class Code : uint8_t {
   // All endpoints, with any destination. Reply: version, role (Endpoint).
   Ping = 0x00,

   // Endpoint Host
   Log = 0x01,    // UTF-8 text, no terminator
   Prompt = 0x02, // UTF-8 text. Reply: answer (0 no, 1 yes).
   Result = 0x03, // 0 FAIL, 1 PASS

   // Endpoint Dut
   SetPin = 0x10,      // signal, level (0 low, 1 high)
   SetPinMode = 0x11,  // signal, PinMode
   ReadPin = 0x12,     // signal. Reply: level.
   ReadAdc = 0x13,     // AdcChannel. Reply: u16 mV at the signal (divider corrected).
   SetSupply = 0x14,   // Supply
   SetVpp = 0x15,      // u16 mV, 0 is off
   SetUartMode = 0x16, // UartMode, u32 baud rate
   UartSend = 0x17,    // bytes
   UartRead = 0x18,    // u8 maximum count (up to maxPayload - 1). Reply: the received bytes.
   SetLed = 0x19,      // Led, state (0 off, 1 on)
   ReadUid = 0x1A,     // Reply: 12 bytes, the chip UID
};

// The first payload byte of each reply
enum class Status : uint8_t {
   Ok = 0,
   UnknownCode = 1,
   BadLength = 2,
   BadArgument = 3,
   // A safety rule of the board refuses the command (VPP gate, supply order)
   Refused = 4,
   Failed = 5,
};

// Signals of the DUT. 1 to 20 are the J4 pin numbers: the DUT maps each to
// its MCU pin. The others are board signals of OpenMUPP v1.
enum class Signal : uint8_t {
   J4First = 1,
   J4Last = 20,
   DirOut = 0x40,
   DirSwdio = 0x41,
   UartTxDir = 0x42,
   TckReadBack = 0x43,
   TdiReadBack = 0x44,
   Aux1ReadBack = 0x45,
   SrstSense = 0x46, // nRESET read-back
   SrstDrive = 0x47, // Q1 gate: high pulls nRESET low
   Fault3v3 = 0x48,
   Fault5v = 0x49,
   Key = 0x4A, // SW1
};

enum class PinMode : uint8_t {
   Input = 0,
   PushPull = 1,
   OpenDrain = 2,
};

enum class AdcChannel : uint8_t {
   Vtref = 0,
   V5 = 1,
   VppSense = 2,
   VppSense2 = 3,
   AdapterId = 4, // mV at the pin, no divider
   BoardId = 5,   // mV at the pin, no divider
};

enum class Supply : uint8_t {
   Off = 0,
   V3v3 = 1,
   V5 = 2,
};

enum class UartMode : uint8_t {
   Off = 0,
   TwoWire = 1,
   // U6 reversed: the DUT reads pin 13
   SingleWire = 2,
};

enum class Led : uint8_t {
   Power = 0,
   State = 1,
   Usb = 2,
};

// CRC-16/CCITT-FALSE (poly 0x1021, init 0xFFFF)
constexpr uint16_t crc16(std::span<const uint8_t> data) {
   uint16_t crc = 0xFFFF;
   for(uint8_t byte : data) {
      crc ^= static_cast<uint16_t>(byte << 8);
      for(int bit = 0; bit < 8; ++bit) {
         crc = (crc & 0x8000) ? static_cast<uint16_t>((crc << 1) ^ 0x1021) : static_cast<uint16_t>(crc << 1);
      }
   }
   return crc;
}

struct Frame {
   Endpoint destination{};
   Endpoint source{};
   uint8_t sequence = 0;
   uint8_t code = 0;
   uint8_t length = 0;
   std::array<uint8_t, maxPayload> payload{};

   [[nodiscard]] bool isReply() const {
      return (code & replyFlag) != 0;
   }
   [[nodiscard]] std::span<const uint8_t> data() const {
      return { payload.data(), length };
   }
};

// Writes the frame into out. Returns the frame size, or 0 when the payload
// is too long or out is too small.
inline std::size_t encode(const Frame &frame, std::span<uint8_t> out) {
   const std::size_t size = headerSize + frame.length + crcSize;
   if(frame.length > maxPayload || out.size() < size) {
      return 0;
   }
   out[0] = sync;
   out[1] = static_cast<uint8_t>(static_cast<uint8_t>(frame.destination) | (static_cast<uint8_t>(frame.source) << 4));
   out[2] = frame.sequence;
   out[3] = frame.code;
   out[4] = frame.length;
   for(std::size_t i = 0; i < frame.length; ++i) {
      out[headerSize + i] = frame.payload[i];
   }
   // The CRC covers all bytes after sync
   const uint16_t crc = crc16(out.subspan(1, headerSize - 1 + frame.length));
   out[size - 2] = static_cast<uint8_t>(crc);
   out[size - 1] = static_cast<uint8_t>(crc >> 8);
   return size;
}

// The reply to request from the endpoint self, to the source of the request:
// the same sequence, the reply code, and the status as first payload byte.
// self is the role of the replier, not the request destination: a discovery
// Ping can have any destination. Returns nothing when the status and data do
// not fit.
inline std::optional<Frame> makeReply(const Frame &request, Endpoint self, Status status, std::span<const uint8_t> data = {}) {
   if(data.size() + 1 > maxPayload) {
      return std::nullopt;
   }
   Frame reply{ .destination = request.source,
                .source = self,
                .sequence = request.sequence,
                .code = static_cast<uint8_t>(request.code | replyFlag),
                .length = static_cast<uint8_t>(data.size() + 1) };
   reply.payload[0] = static_cast<uint8_t>(status);
   for(std::size_t i = 0; i < data.size(); ++i) {
      reply.payload[1 + i] = data[i];
   }
   return reply;
}

// Stream decoder for a byte stream (CDC-ACM). It drops bytes until a sync
// byte. After a bad length, a bad route or a bad CRC, it searches for the
// next sync byte after the start of the bad frame. After a resync, the buffer
// can hold more than one complete frame: call next() after each push until
// it returns nothing.
class Decoder {
   public:
   // Takes one byte. Returns the next complete valid frame, if any.
   std::optional<Frame> push(uint8_t byte) {
      buffer_[count_++] = byte;
      return next();
   }

   // Returns the next complete valid frame in the buffer, if any
   std::optional<Frame> next() {
      while(count_ > 0) {
         if(buffer_[0] != sync) {
            drop(1);
            continue;
         }
         if(count_ >= headerSize && (!isEndpoint(buffer_[1] & 0x0F) || !isEndpoint(buffer_[1] >> 4) || buffer_[4] > maxPayload)) {
            drop(1);
            continue;
         }
         if(count_ < headerSize || count_ < headerSize + buffer_[4] + crcSize) {
            return std::nullopt;
         }
         const std::size_t length = buffer_[4];
         const std::size_t size = headerSize + length + crcSize;
         const uint16_t crc = static_cast<uint16_t>(buffer_[size - 2] | (buffer_[size - 1] << 8));
         if(crc != crc16({ buffer_.data() + 1, headerSize - 1 + length })) {
            drop(1);
            continue;
         }
         Frame frame{ .destination = static_cast<Endpoint>(buffer_[1] & 0x0F),
                      .source = static_cast<Endpoint>(buffer_[1] >> 4),
                      .sequence = buffer_[2],
                      .code = buffer_[3],
                      .length = static_cast<uint8_t>(length) };
         for(std::size_t i = 0; i < length; ++i) {
            frame.payload[i] = buffer_[headerSize + i];
         }
         drop(size);
         return frame;
      }
      return std::nullopt;
   }

   private:
   static bool isEndpoint(uint8_t value) {
      return value <= static_cast<uint8_t>(Endpoint::Dut);
   }

   void drop(std::size_t n) {
      for(std::size_t i = n; i < count_; ++i) {
         buffer_[i - n] = buffer_[i];
      }
      count_ -= n;
   }

   std::array<uint8_t, maxFrameSize> buffer_{};
   std::size_t count_ = 0;
};

} // namespace rig::protocol
