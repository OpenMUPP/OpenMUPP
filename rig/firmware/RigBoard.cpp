// SPDX-License-Identifier: GPL-3.0-or-later

#include "firmware/RigBoard.h"

#include "firmware/RigLines.h"

#include <Adc.h>
#include <array>
#include <cmsis_device.h>
#include <delaybusywait.h>
#include <peripherals/GpioPin.h>
#include <peripherals/Rcc.h>

namespace rig {

namespace {

using hw::GpioPin;

GpioPin portE(uint8_t number) {
   return { GPIOE, number };
}

// The open-drain drive pin of each line, in the order of rig::lines (all FT)
constexpr std::array<uint8_t, lineCount> drivePins{ 0, 1, 2, 3, 4, 5, 6, 9, 10, 11, 12 };

struct AnalogPin {
   GPIO_TypeDef *port;
   uint8_t number;
   Adc::Channel channel;
};

// The ADC pin of each line, in the order of rig::lines
const std::array<AnalogPin, lineCount> linePins{ {
{ GPIOA, 0, Adc::PA0 },
{ GPIOA, 1, Adc::PA1 },
{ GPIOA, 3, Adc::PA3 },
{ GPIOB, 0, Adc::PB0 },
{ GPIOB, 1, Adc::PB1 },
{ GPIOC, 2, Adc::PC2 },
{ GPIOC, 3, Adc::PC3 },
{ GPIOC, 4, Adc::PC4 },
{ GPIOC, 5, Adc::PC5 },
{ GPIOA, 2, Adc::PA2 },
{ GPIOA, 6, Adc::PA6 },
} };
const AnalogPin vtrefPin{ GPIOA, 5, Adc::PA5 };
const AnalogPin vppPin{ GPIOA, 7, Adc::PA7 };

// Dividers of the shield: the line voltage at J4 is the pin voltage times
// numerator / denominator. Lines 100k / 200k, VTREF 100k / 150k, VPP 100k / 27k.
struct Divider {
   int32_t numerator;
   int32_t denominator;
};
constexpr Divider lineDivider{ 3, 2 };
constexpr Divider vtrefDivider{ 5, 3 };
constexpr Divider vppDivider{ 127, 27 };

// The ADC reference is the 3.3 V supply of the YD board. Not calibrated: the
// limits allow the tolerance of the supply.
constexpr int32_t adcReferenceMv = 3300;
constexpr int32_t adcFullScale = 4095;
constexpr unsigned conversions = 8;

// The RC filter at each ADC pin: 66 kOhm (100k || 200k) and 10 nF, so 0.66 ms.
// 5 ms is more than 7 time constants.
constexpr uint32_t settleMs = 5;

// The LDO and load control pins (docs/rig-firmware.md). The tests that use
// them come later: here they only stay off.
constexpr uint8_t ldoEnablePin = 13; // high: LDO on
constexpr uint8_t ldoSwitchPin = 14; // open-drain low: switch on
constexpr uint8_t vtrefLoadPin = 15; // high: load on
constexpr uint8_t vppLoadPin = 7;    // high: load on

} // namespace

void RigBoard::init() {
   // Port E: the drive pins and the control pins. Rcc has no helper for port E.
   RCC->APB2PCENR |= RCC_IOPEEN;
   releaseAll();
   for(const uint8_t pin : { ldoEnablePin, vtrefLoadPin, vppLoadPin }) {
      portE(pin).write(false);
      portE(pin).configure(GpioPin::Mode::Output);
   }
   // Released: the gate pull-up holds the switch off
   portE(ldoSwitchPin).configure(GpioPin::Mode::Input);

   for(const AnalogPin &pin : linePins) {
      GpioPin{ pin.port, pin.number }.configure(GpioPin::Mode::Analog);
   }
   for(const AnalogPin *pin : { &vtrefPin, &vppPin }) {
      GpioPin{ pin->port, pin->number }.configure(GpioPin::Mode::Analog);
   }

   // The rig needs no fast GPIO: PCLK2 = HCLK / 2 all the time, so the ADC
   // clock stays within its limit (src/board/BoardPower.cpp switches it).
   Rcc::setAPB2Prescaler(Rcc::APBPrescaler::div2);
   Adc::enableClock();
   Adc::configureClock();
   const Adc adc(ADC1);
   adc.enable();
   // The dividers have a high source impedance: the longest sample time
   for(const AnalogPin &pin : linePins) {
      adc.setSamplingTime(pin.channel, Adc::SamplingCycles::Cycles239_5);
   }
   adc.setSamplingTime(vtrefPin.channel, Adc::SamplingCycles::Cycles239_5);
   adc.setSamplingTime(vppPin.channel, Adc::SamplingCycles::Cycles239_5);
   adcReady_ = adc.calibrate();
}

void RigBoard::releaseAll() {
   for(std::size_t i = 0; i < lineCount; ++i) {
      pullLow(i, false);
   }
}

void RigBoard::pullLow(std::size_t line, bool low) {
   if(line >= lineCount) {
      return;
   }
   const GpioPin pin = portE(drivePins[line]);
   if(low) {
      // Output register first, so the pin never drives high
      pin.write(false);
      pin.configure(GpioPin::Mode::Output, GpioPin::OutputType::OpenDrain);
   } else {
      pin.configure(GpioPin::Mode::Input);
   }
}

namespace {

std::optional<int32_t> measure(bool ready, Adc::Channel channel, Divider divider) {
   if(!ready) {
      return std::nullopt;
   }
   const Adc adc(ADC1);
   uint32_t sum = 0;
   for(unsigned i = 0; i < conversions; ++i) {
      uint16_t raw = 0;
      if(!adc.convert(channel, raw)) {
         return std::nullopt;
      }
      sum += raw;
   }
   const int32_t pinMv = static_cast<int32_t>(sum) * adcReferenceMv / (adcFullScale * static_cast<int32_t>(conversions));
   return pinMv * divider.numerator / divider.denominator;
}

} // namespace

std::optional<int32_t> RigBoard::lineMillivolts(std::size_t line) {
   if(line >= lineCount) {
      return std::nullopt;
   }
   return measure(adcReady_, linePins[line].channel, lineDivider);
}

std::optional<int32_t> RigBoard::vtrefMillivolts() {
   return measure(adcReady_, vtrefPin.channel, vtrefDivider);
}

std::optional<int32_t> RigBoard::vppMillivolts() {
   return measure(adcReady_, vppPin.channel, vppDivider);
}

void RigBoard::settle() {
   delaymS(settleMs);
}

} // namespace rig
