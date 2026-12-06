// SPDX-License-Identifier: GPL-3.0-or-later

#include "dut/DutBoard.h"

#include "board/BoardPins.h"
#include "board/Leds.h"

#include <algorithm>
#include <array>
#include <peripherals/GpioPin.h>
#include <peripherals/Uid.h>

namespace rig::dut {

using hw::GpioPin;

void DutBoard::setMode(board::Pin pin, protocol::PinMode mode) {
   const GpioPin gpio = board::gpioPin(pin);
   switch(mode) {
   case protocol::PinMode::Input:
      gpio.configure(GpioPin::Mode::Input);
      break;
   case protocol::PinMode::PushPull:
      gpio.configure(GpioPin::Mode::Output, GpioPin::OutputType::PushPull);
      break;
   case protocol::PinMode::OpenDrain:
      gpio.configure(GpioPin::Mode::Output, GpioPin::OutputType::OpenDrain);
      break;
   }
}

void DutBoard::write(board::Pin pin, bool level) {
   board::gpioPin(pin).write(level);
}

bool DutBoard::read(board::Pin pin) {
   return board::gpioPin(pin).read();
}

std::optional<uint16_t> DutBoard::adcRaw(board::Pin pin) {
   return power_.meanRaw(pin);
}

void DutBoard::setLed(protocol::Led led, bool on) {
   switch(led) {
   case protocol::Led::Power:
      board::setLed(board::Led::Power, on);
      break;
   case protocol::Led::State:
      board::setLed(board::Led::State, on);
      break;
   case protocol::Led::Usb:
      board::setLed(board::Led::Usb, on);
      break;
   }
}

void DutBoard::readUid(std::span<uint8_t, uidSize> uid) {
   static_assert(hw::Uid::SizeBytes == uidSize);
   std::array<uint8_t, uidSize> bytes{};
   hw::Uid::read(bytes);
   std::copy(bytes.begin(), bytes.end(), uid.begin());
}

} // namespace rig::dut
