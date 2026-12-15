// SPDX-License-Identifier: GPL-3.0-or-later

#include "protocol/stlink/StLinkSwimProcessor.h"

#include <algorithm>

namespace stlink {

namespace {

uint32_t be16(const uint8_t *p) {
   return (uint32_t{ p[0] } << 8) | p[1];
}

uint32_t be32(const uint8_t *p) {
   return (uint32_t{ p[0] } << 24) | (uint32_t{ p[1] } << 16) | (uint32_t{ p[2] } << 8) | p[3];
}

uint8_t statusOf(swim::SwimStatus result) {
   switch(result) {
   case swim::SwimStatus::Ok:
      return status::ok;
   case swim::SwimStatus::InvalidArgument:
      return status::badState;
   default:
      return status::noResponse;
   }
}

} // namespace

void StLinkSwimProcessor::submit(art::span<const uint8_t> packet) {
   if(dataRemaining_ != 0) {
      const auto count = static_cast<uint32_t>(std::min<std::size_t>(packet.size(), dataRemaining_));
      // After a failed frame, the rest of the data phase is dropped.
      if(op_ == Op::Write) {
         std::copy_n(packet.begin(), count, buffer_.begin() + received_);
         received_ += count;
      }
      dataRemaining_ -= count;
      return;
   }
   request_.fill(0);
   std::copy_n(packet.begin(), std::min(packet.size(), commandSize), request_.begin());
   hasRequest_ = true;
}

bool StLinkSwimProcessor::runNext() {
   if(hasRequest_) {
      hasRequest_ = false;
      execute();
      return true;
   }
   return step();
}

void StLinkSwimProcessor::hostGone() {
   exitSwim();
   hasRequest_ = false;
   replyLength_ = 0;
   dataRemaining_ = 0;
   status_ = status::ok;
   done_ = 0;
}

void StLinkSwimProcessor::execute() {
   const uint8_t cmd = request_[0];
   const uint8_t sub = request_[1];
   if(cmd != command::swim || sub != swimcmd::readStatus) {
      op_ = Op::None;
   }
   switch(cmd) {
   case command::getVersion: {
      const std::array<uint8_t, 6> version{
         static_cast<uint8_t>(versionWord >> 8), static_cast<uint8_t>(versionWord), static_cast<uint8_t>(vid_),
         static_cast<uint8_t>(vid_ >> 8),        static_cast<uint8_t>(pid_),        static_cast<uint8_t>(pid_ >> 8)
      };
      std::copy(version.begin(), version.end(), smallReply_.begin());
      setReply(smallReply_.data(), version.size());
      break;
   }
   case command::getCurrentMode:
      smallReply_[0] = mode_;
      smallReply_[1] = 0;
      setReply(smallReply_.data(), 2);
      break;
   case command::swim:
      swimCommand(sub);
      break;
   default:
      // DEBUG_EXIT and DFU_EXIT: the probe is idle already.
      break;
   }
}

void StLinkSwimProcessor::swimCommand(uint8_t sub) {
   switch(sub) {
   case swimcmd::enter:
      mode_ = mode::swim;
      static_cast<void>(takePins());
      break;
   case swimcmd::exit:
      exitSwim();
      break;
   case swimcmd::readCap:
      setReply(readCapReply.data(), readCapReply.size());
      break;
   case swimcmd::readStatus:
      smallReply_[0] = op_ != Op::None ? status::busy : status_;
      smallReply_[1] = static_cast<uint8_t>(done_);
      smallReply_[2] = static_cast<uint8_t>(done_ >> 8);
      smallReply_[3] = static_cast<uint8_t>(done_ >> 16);
      setReply(smallReply_.data(), 4);
      break;
   case swimcmd::readBuf:
      setReply(buffer_.data(), readLength_);
      break;
   case swimcmd::readBufSize:
      smallReply_[0] = static_cast<uint8_t>(bufferSize);
      smallReply_[1] = static_cast<uint8_t>(bufferSize >> 8);
      setReply(smallReply_.data(), 2);
      break;
   case swimcmd::speed:
      if(begin()) {
         port_.setSpeed(request_[2] != 0);
      }
      break;
   case swimcmd::enterSeq:
      if(begin()) {
         op_ = Op::EnterSeq;
      }
      break;
   case swimcmd::genRst:
      if(begin()) {
         op_ = Op::Srst;
      }
      break;
   case swimcmd::reset:
      if(begin()) {
         op_ = Op::CommReset;
      }
      break;
   case swimcmd::assertReset:
   case swimcmd::deassertReset:
      if(begin()) {
         port_.setReset(sub == swimcmd::assertReset);
      }
      break;
   case swimcmd::writeMem:
      startWrite();
      break;
   case swimcmd::readMem:
      startRead();
      break;
   default:
      break;
   }
}

bool StLinkSwimProcessor::begin() {
   op_ = Op::None;
   status_ = status::ok;
   done_ = 0;
   if(mode_ != mode::swim || !takePins()) {
      status_ = status::badState;
      return false;
   }
   return true;
}

bool StLinkSwimProcessor::takePins() {
   if(connected_) {
      return true;
   }
   if(owner_ != nullptr && !owner_->acquire(client_)) {
      return false;
   }
   port_.connect();
   connected_ = true;
   return true;
}

void StLinkSwimProcessor::exitSwim() {
   op_ = Op::None;
   if(connected_) {
      port_.disconnect();
      if(owner_ != nullptr) {
         owner_->release(client_);
      }
      connected_ = false;
   }
   mode_ = mode::idle;
}

void StLinkSwimProcessor::startWrite() {
   const uint32_t length = be16(&request_[2]);
   // The host sends the data phase also when the command fails.
   dataRemaining_ = length > commandDataSize ? length - commandDataSize : 0;
   readLength_ = 0;
   if(!begin()) {
      return;
   }
   if(length > bufferSize) {
      status_ = status::badState;
      return;
   }
   address_ = be32(&request_[4]);
   length_ = length;
   received_ = std::min(length, commandDataSize);
   std::copy_n(request_.begin() + 8, received_, buffer_.begin());
   if(length != 0) {
      op_ = Op::Write;
   }
}

void StLinkSwimProcessor::startRead() {
   readLength_ = 0;
   if(!begin()) {
      return;
   }
   const uint32_t length = be16(&request_[2]);
   if(length > bufferSize) {
      status_ = status::badState;
      return;
   }
   address_ = be32(&request_[4]);
   length_ = length;
   readLength_ = length;
   if(length != 0) {
      op_ = Op::Read;
   }
}

bool StLinkSwimProcessor::step() {
   switch(op_) {
   case Op::None:
      return false;
   case Op::EnterSeq:
      finish(port_.enter());
      return true;
   case Op::CommReset:
      finish(port_.commReset());
      return true;
   case Op::Srst:
      finish(port_.srst());
      return true;
   case Op::Read:
   case Op::Write: {
      const bool read = op_ == Op::Read;
      const uint32_t count = std::min(length_ - done_, read ? swim::swimReadFrameBytes : swim::swimMaxFrameBytes);
      if(!read && received_ - done_ < count) {
         // Wait for more data of the host
         return false;
      }
      const swim::SwimStatus result = read ? port_.read(address_ + done_, buffer_.data() + done_, count) :
                                             port_.write(address_ + done_, buffer_.data() + done_, count);
      if(result != swim::SwimStatus::Ok) {
         finish(result);
         return true;
      }
      done_ += count;
      if(done_ == length_) {
         finish(swim::SwimStatus::Ok);
      }
      return true;
   }
   }
   return false;
}

void StLinkSwimProcessor::finish(swim::SwimStatus result) {
   op_ = Op::None;
   status_ = statusOf(result);
}

void StLinkSwimProcessor::setReply(const uint8_t *data, std::size_t length) {
   replyData_ = data;
   replyLength_ = length;
}

} // namespace stlink
