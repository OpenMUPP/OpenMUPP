// SPDX-License-Identifier: GPL-3.0-or-later

#include "dut/DutCommands.h"

#include "dut/DutSignals.h"

#include <array>

namespace rig::dut {

using protocol::Code;
using protocol::Endpoint;
using protocol::PinMode;

void DutCommands::reset() {
   vpp_.switchOff();
   power_.switchOff();
   // The pins first, then the directions: no MCU pin drives against its
   // shifter (docs/rig-firmware.md)
   for(const uint8_t pin : shiftedJ4Pins) {
      hardware_.setMode(signalPin(pin)->pin, PinMode::Input);
   }
   for(const auto signal : outputSignals) {
      const board::Pin pin = signalPin(static_cast<uint8_t>(signal))->pin;
      hardware_.write(pin, false);
      hardware_.setMode(pin, PinMode::PushPull);
   }
}

std::optional<protocol::Frame> DutCommands::handle(const protocol::Frame &request) {
   if(request.isReply()) {
      return std::nullopt;
   }
   const auto code = static_cast<Code>(request.code);
   // Ping with any destination: the host program finds the DUT with it
   if(request.destination != Endpoint::Dut && code != Code::Ping) {
      return std::nullopt;
   }
   const uint8_t *p = request.payload.data();
   const uint8_t length = request.length;
   const auto reply = [&request](Status status, std::span<const uint8_t> data = {}) {
      return protocol::makeReply(request, Endpoint::Dut, status, data);
   };
   const auto expect = [length](uint8_t size) { return length == size; };

   switch(code) {
   case Code::Ping: {
      const std::array<uint8_t, 2> data{ protocol::version, static_cast<uint8_t>(Endpoint::Dut) };
      return expect(0) ? reply(Status::Ok, data) : reply(Status::BadLength);
   }
   case Code::SetPin:
      return reply(expect(2) ? setPin(p[0], p[1]) : Status::BadLength);
   case Code::SetPinMode:
      return reply(expect(2) ? setPinMode(p[0], p[1]) : Status::BadLength);
   case Code::ReadPin: {
      if(!expect(1)) {
         return reply(Status::BadLength);
      }
      const auto signal = signalPin(p[0]);
      if(!signal) {
         return reply(Status::BadArgument);
      }
      const std::array<uint8_t, 1> data{ static_cast<uint8_t>(hardware_.read(signal->pin) ? 1 : 0) };
      return reply(Status::Ok, data);
   }
   case Code::ReadAdc: {
      if(!expect(1)) {
         return reply(Status::BadLength);
      }
      const auto input = adcInput(p[0]);
      if(!input) {
         return reply(Status::BadArgument);
      }
      const auto raw = hardware_.adcRaw(input->pin);
      if(!raw) {
         return reply(Status::Failed);
      }
      const uint16_t mv = adcMillivolts(*input, *raw);
      const std::array<uint8_t, 2> data{ static_cast<uint8_t>(mv), static_cast<uint8_t>(mv >> 8) };
      return reply(Status::Ok, data);
   }
   case Code::SetSupply:
      return reply(expect(1) ? setSupply(p[0]) : Status::BadLength);
   case Code::SetVpp:
      return reply(expect(2) ? setVpp(static_cast<uint16_t>(p[0] | (p[1] << 8))) : Status::BadLength);
   case Code::SetLed:
      if(!expect(2)) {
         return reply(Status::BadLength);
      }
      if(p[0] > static_cast<uint8_t>(protocol::Led::Usb) || p[1] > 1) {
         return reply(Status::BadArgument);
      }
      hardware_.setLed(static_cast<protocol::Led>(p[0]), p[1] != 0);
      return reply(Status::Ok);
   case Code::ReadUid: {
      if(!expect(0)) {
         return reply(Status::BadLength);
      }
      std::array<uint8_t, uidSize> uid{};
      hardware_.readUid(uid);
      return reply(Status::Ok, uid);
   }
   default:
      return reply(Status::UnknownCode);
   }
}

DutCommands::Status DutCommands::setPin(uint8_t signal, uint8_t level) {
   const auto target = signalPin(signal);
   if(!target || target->access == Access::Input || level > 1) {
      return Status::BadArgument;
   }
   hardware_.write(target->pin, level != 0);
   return Status::Ok;
}

DutCommands::Status DutCommands::setPinMode(uint8_t signal, uint8_t mode) {
   const auto target = signalPin(signal);
   if(!target || target->access != Access::Shifted || mode > static_cast<uint8_t>(PinMode::OpenDrain)) {
      return Status::BadArgument;
   }
   hardware_.setMode(target->pin, static_cast<PinMode>(mode));
   return Status::Ok;
}

DutCommands::Status DutCommands::setSupply(uint8_t supply) {
   using ::protocol::Supply;
   if(supply > static_cast<uint8_t>(protocol::Supply::V5)) {
      return Status::BadArgument;
   }
   static_assert(static_cast<uint8_t>(protocol::Supply::V3v3) == static_cast<uint8_t>(Supply::V3v3));
   static_assert(static_cast<uint8_t>(protocol::Supply::V5) == static_cast<uint8_t>(Supply::V5));
   // Clears the report of an earlier fault: the report after the switch-on
   // then shows a fault of a switch during this command
   static_cast<void>(power_.takeFaultReport());
   const auto result = power_.switchOn(static_cast<Supply>(supply));
   const bool fault = power_.takeFaultReport();
   if(result == ::protocol::TargetPower::Result::Ok && !fault) {
      return Status::Ok;
   }
   return fault ? Status::Failed : Status::Refused;
}

DutCommands::Status DutCommands::setVpp(uint16_t millivolts) {
   using Result = ::protocol::Vpp::Result;
   if(millivolts == 0) {
      vpp_.switchOff();
      return Status::Ok;
   }
   switch(vpp_.switchOn(millivolts)) {
   case Result::Ok:
      return Status::Ok;
   case Result::Refused:
      return Status::Refused;
   case Result::NoLevel:
   case Result::TargetFault:
      break;
   }
   return Status::Failed;
}

} // namespace rig::dut
