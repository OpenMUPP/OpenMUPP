// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The rig end of the test rig protocol (common/RigProtocol.h) on the USB
// serial port to the host program. call() sends a request to the host or,
// through the host program, to the DUT, and waits for its reply. While it
// waits, and in service(), the link answers the requests to the rig (Ping).
// Hardware-independent: the host tests use a fake transport.

#include "common/RigProtocol.h"

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <span>
#include <string_view>

namespace rig {

class Transport {
   public:
   // Takes all bytes or none. False when the port is not open or full.
   virtual bool write(std::span<const uint8_t> data) = 0;
   // Copies received bytes into buffer. Returns the count, 0 when none.
   virtual std::size_t read(std::span<uint8_t> buffer) = 0;
   // Runs the USB device. Called in each wait loop iteration.
   virtual void poll() = 0;
   // Milliseconds since the start
   [[nodiscard]] virtual uint32_t nowMs() = 0;

   protected:
   ~Transport() = default;
};

class RigLink {
   public:
   // The time for one request and its reply. The DUT requests go through the
   // host program and two USB links.
   static constexpr uint32_t replyTimeoutMs = 500;

   explicit RigLink(Transport &transport)
      : transport_(transport) {
   }

   // Sends the request and returns the data of its reply (after the status
   // byte), or the status of the failure. Status::Failed when no reply came
   // within replyTimeoutMs or the request did not fit.
   struct Reply {
      protocol::Status status = protocol::Status::Failed;
      uint8_t length = 0;
      std::array<uint8_t, protocol::maxPayload> data{};

      [[nodiscard]] bool ok() const {
         return status == protocol::Status::Ok;
      }
   };
   Reply call(protocol::Endpoint to, protocol::Code code, std::span<const uint8_t> payload = {});

   // Sends a log line to the host program (cut to the maximum payload)
   bool log(std::string_view text);

   // Answers the requests to the rig that are waiting. Call it in the main
   // loop.
   void service();

   private:
   // Reads the transport. Returns a reply to sequence, if one came; answers
   // the requests to the rig.
   std::optional<protocol::Frame> receive(std::optional<uint8_t> sequence, protocol::Endpoint from);
   void answer(const protocol::Frame &request);
   bool send(const protocol::Frame &frame);

   Transport &transport_;
   protocol::Decoder decoder_;
   uint8_t sequence_ = 0;
};

} // namespace rig
