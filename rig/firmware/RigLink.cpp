// SPDX-License-Identifier: GPL-3.0-or-later

#include "firmware/RigLink.h"

#include <algorithm>
#include <array>

namespace rig {

using protocol::Code;
using protocol::Endpoint;
using protocol::Frame;
using protocol::Status;

RigLink::Reply RigLink::call(Endpoint to, Code code, std::span<const uint8_t> payload) {
   Reply result;
   if(payload.size() > protocol::maxPayload) {
      return result;
   }
   Frame request{ .destination = to,
                  .source = Endpoint::Rig,
                  .sequence = ++sequence_,
                  .code = static_cast<uint8_t>(code),
                  .length = static_cast<uint8_t>(payload.size()) };
   std::copy(payload.begin(), payload.end(), request.payload.begin());
   const uint32_t start = transport_.nowMs();
   // The USB TX queue can be full for a moment
   while(!send(request)) {
      transport_.poll();
      if(transport_.nowMs() - start > replyTimeoutMs) {
         return result;
      }
   }
   for(;;) {
      transport_.poll();
      if(const auto reply = receive(request.sequence, to)) {
         if(reply->length == 0 || reply->code != (request.code | protocol::replyFlag)) {
            return result;
         }
         result.status = static_cast<Status>(reply->payload[0]);
         result.length = static_cast<uint8_t>(reply->length - 1);
         std::copy_n(reply->payload.begin() + 1, result.length, result.data.begin());
         return result;
      }
      if(transport_.nowMs() - start > replyTimeoutMs) {
         return result;
      }
   }
}

bool RigLink::log(std::string_view text) {
   const std::size_t length = std::min(text.size(), protocol::maxPayload);
   const auto *bytes = reinterpret_cast<const uint8_t *>(text.data());
   return call(Endpoint::Host, Code::Log, { bytes, length }).ok();
}

void RigLink::service() {
   static_cast<void>(receive(std::nullopt, Endpoint::Host));
}

std::optional<Frame> RigLink::receive(std::optional<uint8_t> sequence, Endpoint from) {
   std::array<uint8_t, protocol::maxFrameSize> chunk{};
   std::optional<Frame> found;
   for(std::size_t count = transport_.read(chunk); count != 0; count = transport_.read(chunk)) {
      for(std::size_t i = 0; i < count; ++i) {
         for(auto frame = decoder_.push(chunk[i]); frame; frame = decoder_.next()) {
            if(frame->isReply()) {
               // A late reply to an earlier request is dropped
               if(!found && sequence && frame->sequence == *sequence && frame->source == from && frame->destination == Endpoint::Rig) {
                  found = frame;
               }
            } else if(frame->destination == Endpoint::Rig || frame->code == static_cast<uint8_t>(Code::Ping)) {
               answer(*frame);
            }
         }
      }
      if(found) {
         // The rest stays in the transport for the next call
         break;
      }
   }
   return found;
}

void RigLink::answer(const Frame &request) {
   if(request.code == static_cast<uint8_t>(Code::Ping)) {
      const std::array<uint8_t, 2> data{ protocol::version, static_cast<uint8_t>(Endpoint::Rig) };
      if(const auto reply = protocol::makeReply(request, Endpoint::Rig, Status::Ok, data)) {
         send(*reply);
      }
      return;
   }
   if(const auto reply = protocol::makeReply(request, Endpoint::Rig, Status::UnknownCode)) {
      send(*reply);
   }
}

bool RigLink::send(const Frame &frame) {
   std::array<uint8_t, protocol::maxFrameSize> bytes{};
   const std::size_t size = protocol::encode(frame, bytes);
   return size != 0 && transport_.write({ bytes.data(), size });
}

} // namespace rig
