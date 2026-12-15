// SPDX-License-Identifier: GPL-3.0-or-later

#include "board/Board.h"
#include "board/BoardPins.h"
#include "board/BoardSwim.h"

#include <array>
#include <peripherals/Dma.h>
#include <peripherals/Rcc.h>
#include <peripherals/Timer.h>

// The SWIM wire on the OpenMUPP v1 (board/BoardSwim.h): TIM10 and DMA2
// channel 11 for the probe bits, TIM2 for the target bits.
// CH32FV2x_V3xRM chapters 11 (DMA) and 14 (timers).
//
// - TIM10_CH4 on PC11 (default map) and TIM10_UP on DMA2 channel 11 are the
//   timer and the DMA channel of the RISC-V one-wire frame
//   (BoardRvSwdV30x.cpp). The two engines do not run at the same time: the
//   SWDIO pin belongs to one function. fini() resets TIM10.
// - The burst of each bit has 6 words: ATRLR, RPTCR, CH1CVR to CH4CVR. Only
//   ATRLR and CH4CVR change. TIM10_CH4 is inverted PWM 1: CNT < CH4CVR is the
//   low level.
// - DIR_SWDIO (PC3) is a GPIO output: high for the full transfer of the
//   probe bits, low at the release. TIM10_CH3 is not used, so its DMA
//   request (DMA2 channel 9, UART7 RX) stays off.
// - TIM2 uses no DMA and no interrupt: the CPU polls CC1IF. Thus SWIM uses
//   none of the DMA1 channels of TIM2 (5 and 7), and none of TIM5, the SWO
//   timer (swo/SwoReceiverV30x.cpp).
template class swim::SwimEngine<board::SwimWire>;

namespace board {

namespace {

using hw::GpioPin;

static_assert(current.swimCapture == Pin{ Port::A, 1 }, "the SWIM capture input must be PA1 (TIM2_CH2)");
static_assert(current.shifters.has_value() && current.shifters->dirSwdio == Pin{ Port::C, 3 },
              "SWIM on the CH32V307 needs the SWDIO shifter with DIR_SWDIO on PC3");
static_assert(oneWireTimerOf(current.family, current.debug.tmsOut), "the SWDIO output pin has no timer");
constexpr OneWireTimer out = *oneWireTimerOf(current.family, current.debug.tmsOut);
static_assert(out.timer == 10 && out.channel == 4, "SWIM on the CH32V307 needs TIM10_CH4 on the SWDIO pin");

using Line = FastPinOf<current.debug.tmsOut>;
using Dir = FastPinOf<current.shifters->dirSwdio>;
using Capture = FastPinOf<*current.swimCapture>;

constexpr Signal resetSignal{ current.debug.srst, current.debug.srstActive };
// As debugWIRE (BoardDebugWireV30x.cpp): active low is open-drain, active
// high drives a transistor (the v1).
constexpr GpioPin::OutputType resetType =
current.debug.srstActive == Active::Low ? GpioPin::OutputType::OpenDrain : GpioPin::OutputType::PushPull;

constexpr uint8_t afPushPull =
hw::gpio_f1::pinConfig(GpioPin::Mode::Alternate, GpioPin::OutputType::PushPull, GpioPin::Pull::None, GpioPin::Speed::VeryHigh);
constexpr uint8_t gpioPushPull =
hw::gpio_f1::pinConfig(GpioPin::Mode::Output, GpioPin::OutputType::PushPull, GpioPin::Pull::None, GpioPin::Speed::VeryHigh);
constexpr uint8_t floatingInput = hw::gpio_f1::pinConfig(GpioPin::Mode::Input);

// ATRLR is register index 11. DMACFGR: DBL in bits 12:8.
constexpr uint32_t arrIndex = 11;
constexpr uint32_t dblShift = 8;
constexpr uint32_t burstWords = 2 + 4;
// The time before bit 0, in which the pin becomes the timer output (high)
constexpr uint32_t leadTicks = 64;
// The time that the pin drives the line high before the release: the
// rising edge of releaseAndMeasure()
constexpr uint32_t riseCycles = 16;
// The longest transfer() has 10 probe bits.
constexpr uint32_t maxTxBits = 10;

// Bits 1 to count-1 and two end entries. Bit 0 goes to the registers.
std::array<uint16_t, (maxTxBits + 1) * burstWords> table{};

TIM_TypeDef &txTimer() {
   return *TIM10;
}

TIM_TypeDef &rxTimer() {
   return *TIM2;
}

Dma::Channel updateDma() {
   return { DMA2, out.updateDma };
}

// QingKe: mstatus.MIE (bit 3) is the global interrupt enable, as in
// board/BoardRvSwd.h.
constexpr uint32_t mstatusMie = 1u << 3;

[[gnu::always_inline]] inline uint32_t lockIrq() {
   uint32_t mstatus = 0;
   asm volatile("csrrc %0, mstatus, %1" : "=r"(mstatus) : "r"(mstatusMie) : "memory");
   return mstatus & mstatusMie;
}

[[gnu::always_inline]] inline void unlockIrq(uint32_t mie) {
   if(mie != 0) {
      asm volatile("csrs mstatus, %0" : : "r"(mstatusMie) : "memory");
   }
}

void fillEntry(uint16_t *entry, uint32_t period, uint32_t low) {
   entry[0] = static_cast<uint16_t>(period - 1u);
   entry[1] = 0;
   entry[2] = 0;
   entry[3] = 0;
   entry[4] = 0;
   entry[5] = static_cast<uint16_t>(low);
}

void stopTx() {
   txTimer().CTLR1 &= ~TIM_CEN;
   updateDma().disable();
}

void initTx() {
   Rcc::enableTIM10Clock();
   Rcc::enableDMA2Clock();
   TIM_TypeDef &tim = txTimer();
   const hw::Timer t(&tim);
   tim.CTLR1 = TIM_ARPE | TIM_URS;
   tim.PSC = 0;
   t.setOcMode(hw::Timer::Channel::Ch4, hw::Timer::OcMode::Pwm1);
   t.enableOcPreload(hw::Timer::Channel::Ch4);
   // Inverted output: OCREF high (CNT < CVR) is the low level.
   tim.CCER = (TIM_CC1E | TIM_CC1P) << 12;
   // An advanced timer: the output needs MOE.
   t.enableMainOutput();
   tim.DMACFGR = (burstWords - 1u) << dblShift | arrIndex;
   tim.DMAINTENR = TIM_UDE;

   const Dma::Channel update = updateDma();
   update.disable();
   update.configure(const_cast<uint16_t *>(&tim.DMAADR), table.data(), Dma::DataSize::Size16Bits,
                    Dma::DataSize::Size16Bits, Dma::Direction::MemoryToPeripheral, true, false);
   update.setPriority(Dma::ChannelPriority::very_high);
}

void initRx() {
   Rcc::detail::enableClock(RCC->APB1PCENR, RCC_TIM2EN);
   TIM_TypeDef &tim = rxTimer();
   tim.CTLR1 = 0;
   tim.PSC = 0;
   tim.ATRLR = 0xFFFF;
   // PWM input mode on TI2: IC1 on TI2 (CC1S = 10), IC2 on TI2 (CC2S = 01).
   // Filter fCK_INT, N = 4 (IC1F = IC2F = 0010): 28 ns on both edges, so
   // the low time does not change.
   tim.CHCTLR1 = TIM_CC1S_1 | (2u << 4) | TIM_CC2S_0 | (2u << 12);
   // IC1 at the rising edge, IC2 at the falling edge
   tim.CCER = TIM_CC1E | TIM_CC2E | TIM_CC2P;
   // Reset mode (SMS = 100) on TI2FP2 (TS = 110): the falling edge resets
   // the counter.
   tim.SMCFGR = TIM_TS_2 | TIM_TS_1 | TIM_SMS_2;
   tim.SWEVGR = TIM_UG;
   tim.INTFR = 0;
   tim.CTLR1 = TIM_CEN;
}

// DIR_SWDIO low first, then the pin to input (board/BoardSwd.h order)
void releaseLine() {
   Dir::clear();
   Line::setConfig<floatingInput>();
}

} // namespace

void SwimWire::init() {
   startCycleCounter();
   driven_ = false;
   Capture::setConfig<floatingInput>();
   Dir::clear();
   Dir::setConfig<gpioPushPull>();
   Line::set();
   Line::setConfig<floatingInput>();
   configureOutput(resetSignal, false, resetType);
   initTx();
   initRx();
}

void SwimWire::fini() {
   stopTx();
   Rcc::resetTIM10();
   Rcc::detail::resetPeripheral(RCC->APB1PRSTR, RCC_TIM2RST);
   releaseLine();
   driven_ = false;
   // PA1 floats when SWIM does not run (docs/boards.md).
   Capture::setConfig<floatingInput>();
   configureOutput(resetSignal, false, resetType);
   if(current.debug.srstActive == Active::Low) {
      gpioPin(resetSignal.pin).configure(GpioPin::Mode::Input, GpioPin::OutputType::PushPull, GpioPin::Pull::Up);
   }
}

void SwimWire::drive(bool low) {
   if(low) {
      // The pin first, then DIR_SWDIO
      Line::clear();
      Line::setConfig<gpioPushPull>();
      Dir::set();
      driven_ = true;
      return;
   }
   if(driven_) {
      // A fast rising edge, then the release
      Line::set();
      const uint32_t start = cycleCount();
      while(cycleCount() - start < riseCycles) {
      }
      releaseLine();
      driven_ = false;
   }
}

void SwimWire::nrst(bool low) {
   write(resetSignal, low);
}

uint32_t SwimWire::releaseAndMeasure(uint32_t timeout) {
   startCycleCounter();
   TIM_TypeDef &tim = rxTimer();
   const uint32_t irq = lockIrq();
   drive(false);
   // The captures of the probe low are old.
   tim.INTFR = 0;
   uint32_t low = 0;
   uint32_t start = cycleCount();
   bool fell = false;
   for(;;) {
      const uint32_t flags = tim.INTFR;
      if(!fell && (flags & TIM_CC2IF) != 0) {
         fell = true;
         start = cycleCount();
      } else if(!fell && (flags & TIM_CC1IF) != 0) {
         // A rising edge without a falling edge: the end of the probe low.
         // The read clears CC1IF.
         static_cast<void>(tim.CH1CVR);
      } else if(fell && (flags & TIM_CC1IF) != 0) {
         low = tim.CH1CVR;
         break;
      }
      if(cycleCount() - start >= timeout) {
         break;
      }
   }
   unlockIrq(irq);
   return low;
}

void SwimWire::setFormat(uint32_t bit, uint32_t zeroLow, uint32_t oneLow) {
   bit_ = bit;
   zeroLow_ = zeroLow;
   oneLow_ = oneLow;
}

uint32_t SwimWire::transfer(uint32_t txBits, uint32_t txCount, uint32_t *rxLow, uint32_t rxCount, uint32_t timeout) {
   if(txCount == 0 || txCount > maxTxBits || bit_ == 0) {
      return 0;
   }
   startCycleCounter();
   auto lowOf = [&](uint32_t i) { return ((txBits >> (txCount - 1u - i)) & 1u) != 0 ? oneLow_ : zeroLow_; };

   TIM_TypeDef &tim = txTimer();
   stopTx();
   // The lead: CH4CVR 0 keeps the line high while the pin becomes the
   // timer output. The update generation loads the lead without a DMA
   // request (URS). The preload registers then hold bit 0.
   tim.ATRLR = leadTicks - 1u;
   tim.CH4CVR = 0;
   tim.CNT = 0;
   tim.SWEVGR = TIM_UG;
   tim.ATRLR = bit_ - 1u;
   tim.CH4CVR = lowOf(0);
   uint32_t entries = 0;
   for(uint32_t i = 1; i < txCount; ++i) {
      fillEntry(&table[entries++ * burstWords], bit_, lowOf(i));
   }
   // The end: the line high. Two entries, as the one-wire frame: the request
   // of the last update event can still come.
   fillEntry(&table[entries++ * burstWords], 0x1'0000, 0);
   fillEntry(&table[entries++ * burstWords], 0x1'0000, 0);
   const Dma::Channel update = updateDma();
   update.setMemoryAddress(reinterpret_cast<uint32_t>(table.data()));
   update.setTransferCount(static_cast<uint16_t>(entries * burstWords));
   update.clearGlobalInterruptFlag();
   update.enable();
   tim.INTFR = 0;

   // The release: half of the high time of the last bit, after its low
   // time. Thus the line rises driven, and the target starts its ACK after
   // the end of the bit.
   const uint32_t lastLow = lowOf(txCount - 1u);
   const uint32_t releaseAt = leadTicks + (txCount - 1u) * bit_ + lastLow + (bit_ - lastLow) / 2u;

   const uint32_t irq = lockIrq();
   // The pin first (high), then DIR_SWDIO
   Line::set();
   Line::setConfig<afPushPull>();
   Dir::set();
   driven_ = false;
   const uint32_t start = cycleCount();
   tim.CTLR1 |= TIM_CEN;
   while(cycleCount() - start < releaseAt) {
   }
   releaseLine();
   TIM_TypeDef &rx = rxTimer();
   // The captures of the probe bits
   rx.INTFR = 0;
   // At the last bit, the DMA has written all bits and the first end entry.
   const bool ok = update.getDataCount() <= burstWords;
   stopTx();

   uint32_t got = 0;
   uint32_t last = cycleCount();
   while(ok && got < rxCount) {
      const uint32_t flags = rx.INTFR;
      if((flags & TIM_CC1IF) != 0) {
         // The read clears CC1IF.
         rxLow[got++] = rx.CH1CVR;
         last = cycleCount();
      } else if((flags & TIM_CC2IF) != 0) {
         rx.INTFR = static_cast<uint16_t>(~TIM_CC2IF);
         last = cycleCount();
      } else if(cycleCount() - last >= timeout) {
         break;
      }
   }
   unlockIrq(irq);
   return got;
}

} // namespace board
