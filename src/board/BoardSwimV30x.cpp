// SPDX-License-Identifier: GPL-3.0-or-later

#include "board/Board.h"
#include "board/BoardPins.h"
#include "board/BoardSwim.h"

#include <array>
#include <peripherals/Dma.h>
#include <peripherals/Rcc.h>
#include <peripherals/Timer.h>

// The SWIM wire on the OpenMUPP v1 (board/BoardSwim.h). CH32FV2x_V3xRM
// chapters 11 (DMA, table 11-2) and 14 (timers).
//
// Probe bits, TIM10 and DMA2:
// - TIM10_CH4 on PC11 (default map) makes the line, inverted PWM 1: CNT <
//   CH4CVR is the low level. TIM10_CH3 on PC3 makes DIR_SWDIO, PWM 1: high
//   for all bits, low from the release point of the last bit.
// - TIM10_UP on DMA2 channel 11 loads a burst of 6 words for each bit:
//   ATRLR, RPTCR, CH1CVR to CH4CVR. This is the timer and the DMA channel
//   of the RISC-V one-wire frame (BoardRvSwdV30x.cpp). The two engines do
//   not run at the same time: the SWDIO pin belongs to one function.
// - The compare of TIM10_CH2 (no pin) at the release point requests DMA2
//   channel 10. It writes one word to GPIOC CFGHR: PC11 becomes an input.
//   DIR_SWDIO is low at the same time, so the shifter drives PC11 from the
//   target, and no pin drives against it. The other pins of CFGHR (PC8 to
//   PC15) keep their configuration: only the main loop changes it, and the
//   main loop waits in transfer().
// - The DMA request of TIM10_CH3 (DMA2 channel 9, UART7 RX) stays off.
//
// Target bits, TIM2 and DMA1:
// - TIM2 counts free. IC1 (from TI2, PA1) captures at the falling edge, IC2
//   (TI2) at the rising edge. The request of CC2 (DMA1 channel 7) reads
//   CH1CVR and CH2CVR with a DMA burst (DMACFGR, DMAADR). The low time of
//   the bit is CH2CVR - CH1CVR.
// - The capture also sees the probe bits. transfer() arms it before the
//   first probe bit and drops the first txCount pairs.
// - DMA1 channel 7 is also USART2_TX, I2C1_RX and TIM4_UP. The firmware
//   uses none of them: USART2 (SWO) uses only its receiver (DMA1 channel
//   6). The other DMA1 users are the JTAG fast path (channels 4 and 5).
//   TIM5 (SWO Manchester) is not used.
//
// The timers and the DMA make all edges and captures. The interrupts are
// off in transfer() from the first probe bit up to the release request
// enable, and in the release of the line in drive() and
// releaseAndMeasure(): the pin must become an input before the sync frame
// of the target (0.5 us after the release). Else they stay on.
template class swim::SwimEngine<board::SwimWire>;

namespace board {

namespace {

using hw::GpioPin;

static_assert(current.swimCapture == Pin{ Port::A, 1 }, "the SWIM capture input must be PA1 (TIM2_CH2)");
static_assert(current.shifters.has_value() && current.shifters->dirSwdio == Pin{ Port::C, 3 },
              "SWIM on the CH32V307 needs the SWDIO shifter with DIR_SWDIO on PC3 (TIM10_CH3)");
static_assert(current.debug.tmsOut == Pin{ Port::C, 11 }, "SWIM on the CH32V307 needs the SWDIO pin on PC11 (TIM10_CH4)");
static_assert(oneWireTimerOf(current.family, current.debug.tmsOut), "the SWDIO output pin has no timer");
constexpr OneWireTimer out = *oneWireTimerOf(current.family, current.debug.tmsOut);
static_assert(out.timer == 10 && out.channel == 4 && out.sampleChannel == 2, "SWIM needs TIM10_CH4 and TIM10_CH2");

using Line = FastPinOf<current.debug.tmsOut>;
using Dir = FastPinOf<current.shifters->dirSwdio>;
using Capture = FastPinOf<*current.swimCapture>;

constexpr Signal resetSignal{ current.debug.srst, current.debug.srstActive };
// SRST drives the gate of Q1: high pulls NRST low.
static_assert(current.debug.srstActive == Active::High, "SWIM on the OpenMUPP v1 drives NRST through a transistor");

constexpr uint8_t afPushPull =
hw::gpio_f1::pinConfig(GpioPin::Mode::Alternate, GpioPin::OutputType::PushPull, GpioPin::Pull::None, GpioPin::Speed::VeryHigh);
constexpr uint8_t gpioPushPull =
hw::gpio_f1::pinConfig(GpioPin::Mode::Output, GpioPin::OutputType::PushPull, GpioPin::Pull::None, GpioPin::Speed::VeryHigh);
constexpr uint8_t floatingInput = hw::gpio_f1::pinConfig(GpioPin::Mode::Input);

// PC11 in CFGHR: bits 15:12
constexpr uint32_t lineConfigShift = (current.debug.tmsOut.number - 8u) * 4u;

// ATRLR is register index 11, CH1CVR index 13. DMACFGR: DBL in bits 12:8.
constexpr uint32_t arrIndex = 11;
constexpr uint32_t ch1cvrIndex = 13;
constexpr uint32_t dblShift = 8;
constexpr uint32_t burstWords = 2 + 4;
// A compare value that the counter does not reach in a bit
constexpr uint16_t noCompare = 0xFFFF;
// The time before bit 0, in which the pins become the timer outputs
constexpr uint32_t leadTicks = 64;
// The time that the pin drives the line high before the release: the
// rising edge of drive(false)
constexpr uint32_t riseCycles = 16;
// The longest transfer() has 10 probe bits and 11 target bits.
constexpr uint32_t maxTxBits = 10;
constexpr uint32_t maxRxBits = 11;
// The time after the end of the lead in which TIM10 sets CC2IF (bench: 15
// cycles or less). The release is 40 cycles or more into a bit (high speed,
// SWIM clock 21 MHz).
constexpr uint32_t leadFlagCycles = 32;
// The time after the release point in which the release DMA must be done
constexpr uint32_t releaseMarginUs = 100;

// Bits 1 to count-1 and two end entries. Bit 0 goes to the registers.
std::array<uint16_t, (maxTxBits + 1) * burstWords> table{};
// CFGHR of GPIOC with PC11 an input, for the release DMA
uint32_t releaseConfig = 0;
// The captures: CH1CVR (falling) and CH2CVR (rising) of each bit
std::array<uint16_t, 2 * (maxTxBits + maxRxBits)> captures{};

TIM_TypeDef &txTimer() {
   return *TIM10;
}

TIM_TypeDef &rxTimer() {
   return *TIM2;
}

Dma::Channel updateDma() {
   return { DMA2, out.updateDma };
}

Dma::Channel releaseDma() {
   return { DMA2, out.sampleDma };
}

// TIM2_CH2 (and TIM2_CH4) on DMA1 channel 7 (RM table 11-2)
Dma::Channel captureDma() {
   return { DMA1, 7 };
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

void fillEntry(uint16_t *entry, uint32_t period, uint32_t low, uint32_t dirHigh, uint16_t release) {
   entry[0] = static_cast<uint16_t>(period - 1u);
   entry[1] = 0;
   entry[2] = 0;
   entry[3] = release;
   entry[4] = static_cast<uint16_t>(dirHigh);
   entry[5] = static_cast<uint16_t>(low);
}

void stopTx() {
   TIM_TypeDef &tim = txTimer();
   tim.CTLR1 &= ~TIM_CEN;
   tim.DMAINTENR = 0;
   updateDma().disable();
   releaseDma().disable();
}

void stopCapture() {
   rxTimer().DMAINTENR = 0;
   captureDma().disable();
}

// Both pins as GPIO: DIR_SWDIO a low output, PC11 an input
void pinsToGpio() {
   Dir::clear();
   Dir::setConfig<gpioPushPull>();
   Line::set();
   Line::setConfig<floatingInput>();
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
   t.setOcMode(hw::Timer::Channel::Ch3, hw::Timer::OcMode::Pwm1);
   t.enableOcPreload(hw::Timer::Channel::Ch3);
   // Frozen: the compare sets the flag and the DMA request, no output.
   t.setOcMode(hw::Timer::Channel::Ch2, hw::Timer::OcMode::Frozen);
   t.enableOcPreload(hw::Timer::Channel::Ch2);
   // CH4 inverted (OCREF high is the low level), CH3 not inverted
   tim.CCER = (TIM_CC1E | TIM_CC1P) << 12 | TIM_CC3E;
   // An advanced timer: the outputs need MOE.
   t.enableMainOutput();
   tim.DMACFGR = (burstWords - 1u) << dblShift | arrIndex;

   const Dma::Channel update = updateDma();
   update.disable();
   update.configure(const_cast<uint16_t *>(&tim.DMAADR), table.data(), Dma::DataSize::Size16Bits,
                    Dma::DataSize::Size16Bits, Dma::Direction::MemoryToPeripheral, true, false);
   update.setPriority(Dma::ChannelPriority::very_high);
   const Dma::Channel release = releaseDma();
   release.disable();
   release.configure(const_cast<uint32_t *>(&GPIOC->CFGHR), &releaseConfig, Dma::DataSize::Size32Bits,
                     Dma::DataSize::Size32Bits, Dma::Direction::MemoryToPeripheral, false, false);
   release.setPriority(Dma::ChannelPriority::very_high);
}

void initRx() {
   Rcc::enableDMA1Clock();
   Rcc::detail::enableClock(RCC->APB1PCENR, RCC_TIM2EN);
   TIM_TypeDef &tim = rxTimer();
   tim.CTLR1 = 0;
   tim.SMCFGR = 0;
   tim.PSC = 0;
   tim.ATRLR = 0xFFFF;
   // IC1 on TI2 (CC1S = 10), IC2 on TI2 (CC2S = 01). Filter fCK_INT, N = 4
   // (IC1F = IC2F = 0010): 28 ns on both edges, so the low time does not
   // change.
   tim.CHCTLR1 = TIM_CC1S_1 | (2u << 4) | TIM_CC2S_0 | (2u << 12);
   // IC1 at the falling edge, IC2 at the rising edge
   tim.CCER = TIM_CC1E | TIM_CC1P | TIM_CC2E;
   // The CC2 request reads CH1CVR and CH2CVR.
   tim.DMACFGR = (2u - 1u) << dblShift | ch1cvrIndex;
   tim.SWEVGR = TIM_UG;
   tim.CTLR1 = TIM_CEN;

   const Dma::Channel capture = captureDma();
   capture.disable();
   capture.configure(const_cast<uint16_t *>(&tim.DMAADR), captures.data(), Dma::DataSize::Size16Bits,
                     Dma::DataSize::Size16Bits, Dma::Direction::PeripheralToMemory, true, false);
   capture.setPriority(Dma::ChannelPriority::very_high);
}

// Captures the next bits (pairs) on the line. The request enable is on only
// while the DMA channel is on: the CH32V307 keeps a request that comes while
// the channel is off, and the channel then takes a pair of an older edge.
void armCapture(uint32_t bits) {
   TIM_TypeDef &tim = rxTimer();
   tim.DMAINTENR = 0;
   const Dma::Channel capture = captureDma();
   capture.disable();
   capture.setMemoryAddress(reinterpret_cast<uint32_t>(captures.data()));
   capture.setTransferCount(static_cast<uint16_t>(2u * bits));
   capture.clearGlobalInterruptFlag();
   capture.enable();
   tim.DMAINTENR = TIM_CC2DE;
}

// The count of captured bits
uint32_t capturedBits(uint32_t armed) {
   return armed - (captureDma().getDataCount() + 1u) / 2u;
}

uint32_t capturedLow(uint32_t bit) {
   return static_cast<uint16_t>(captures[2u * bit + 1u] - captures[2u * bit]);
}

// Waits for bits, up to timeout after the last captured bit. Returns the
// count of captured bits.
uint32_t waitCaptured(uint32_t armed, uint32_t want, uint32_t timeout) {
   uint32_t got = capturedBits(armed);
   uint32_t last = cycleCount();
   while(got < want) {
      const uint32_t now = capturedBits(armed);
      if(now != got) {
         got = now;
         last = cycleCount();
      } else if(cycleCount() - last >= timeout) {
         break;
      }
   }
   return got;
}

} // namespace

void SwimWire::init() {
   startCycleCounter();
   driven_ = false;
   Capture::setConfig<floatingInput>();
   pinsToGpio();
   configureOutput(resetSignal, false);
   initTx();
   initRx();
}

void SwimWire::fini() {
   stopTx();
   stopCapture();
   Rcc::resetTIM10();
   Rcc::detail::resetPeripheral(RCC->APB1PRSTR, RCC_TIM2RST);
   pinsToGpio();
   driven_ = false;
   // PA1 floats when SWIM does not run (docs/boards.md).
   Capture::setConfig<floatingInput>();
   configureOutput(resetSignal, false);
}

void SwimWire::drive(bool low) {
   if(low) {
      // The pin first, then DIR_SWDIO (board/BoardSwd.h order)
      Line::clear();
      Line::setConfig<gpioPushPull>();
      Dir::set();
      driven_ = true;
      return;
   }
   if(!driven_) {
      return;
   }
   // A fast rising edge, then DIR_SWDIO low, then the pin an input. An
   // interrupt must not delay the input after the sync frame starts.
   const uint32_t irq = lockIrq();
   Line::set();
   const uint32_t start = cycleCount();
   while(cycleCount() - start < riseCycles) {
   }
   Dir::clear();
   Line::setConfig<floatingInput>();
   unlockIrq(irq);
   driven_ = false;
}

void SwimWire::nrst(bool low) {
   write(resetSignal, low);
}

uint32_t SwimWire::releaseAndMeasure(uint32_t timeout) {
   startCycleCounter();
   // The rising edge of the release gives a bit too.
   const uint32_t armed = driven_ ? 2u : 1u;
   armCapture(armed);
   drive(false);
   // The pulse must start and end in time: 2 time limits for the 2 edges.
   const uint32_t got = waitCaptured(armed, armed, 2u * timeout);
   stopCapture();
   return got == armed ? capturedLow(armed - 1u) : 0u;
}

void SwimWire::setFormat(uint32_t bit, uint32_t zeroLow, uint32_t oneLow) {
   bit_ = bit;
   zeroLow_ = zeroLow;
   oneLow_ = oneLow;
}

uint32_t SwimWire::transfer(uint32_t txBits, uint32_t txCount, uint32_t *rxLow, uint32_t rxCount, uint32_t timeout) {
   if(txCount == 0 || txCount > maxTxBits || rxCount > maxRxBits || bit_ == 0) {
      return 0;
   }
   startCycleCounter();
   auto lowOf = [&](uint32_t i) { return ((txBits >> (txCount - 1u - i)) & 1u) != 0 ? oneLow_ : zeroLow_; };
   // The release: half of the high time of the last bit, after its low
   // time. Thus the line rises driven, and the target starts its ACK after
   // the end of the bit.
   const uint32_t lastLow = lowOf(txCount - 1u);
   const auto release = static_cast<uint16_t>(lastLow + (bit_ - lastLow) / 2u);
   // Bit i: DIR_SWDIO high for the full bit (CH3CVR = the period), or up to
   // the release in the last bit
   auto fillBit = [&](uint16_t *entry, uint32_t i) {
      const bool last = i + 1u == txCount;
      fillEntry(entry, bit_, lowOf(i), last ? release : bit_, last ? release : noCompare);
   };

   TIM_TypeDef &tim = txTimer();
   stopTx();
   // No old request: the enables come back after the DMA setup.
   tim.DMAINTENR = 0;
   // The lead: CH4CVR 0 keeps the line high, CH3CVR keeps DIR_SWDIO high.
   // The update generation loads it without a DMA request (URS). The
   // preload registers then hold bit 0.
   tim.ATRLR = leadTicks - 1u;
   tim.CH2CVR = noCompare;
   tim.CH3CVR = leadTicks;
   tim.CH4CVR = 0;
   tim.CNT = 0;
   tim.SWEVGR = TIM_UG;
   std::array<uint16_t, burstWords> first{};
   fillBit(first.data(), 0);
   tim.ATRLR = first[0];
   tim.CH2CVR = first[3];
   tim.CH3CVR = first[4];
   tim.CH4CVR = first[5];
   uint32_t entries = 0;
   for(uint32_t i = 1; i < txCount; ++i) {
      fillBit(&table[entries++ * burstWords], i);
   }
   // The end: the line high, DIR_SWDIO low. Two entries, as the one-wire
   // frame: the request of the last update event can still come.
   fillEntry(&table[entries++ * burstWords], 0x1'0000, 0, 0, noCompare);
   fillEntry(&table[entries++ * burstWords], 0x1'0000, 0, 0, noCompare);
   const Dma::Channel update = updateDma();
   update.setMemoryAddress(reinterpret_cast<uint32_t>(table.data()));
   update.setTransferCount(static_cast<uint16_t>(entries * burstWords));
   update.clearGlobalInterruptFlag();
   update.enable();
   releaseConfig = (GPIOC->CFGHR & ~(0xFu << lineConfigShift)) | uint32_t{ floatingInput } << lineConfigShift;
   const Dma::Channel releaseChannel = releaseDma();
   releaseChannel.setTransferCount(1);
   releaseChannel.clearGlobalInterruptFlag();
   releaseChannel.enable();
   tim.INTFR = 0;
   tim.DMAINTENR = TIM_UDE;
   const uint32_t armed = txCount + rxCount;
   armCapture(armed);

   // The first probe bit starts one bit time or more after the falling edge
   // of the last bit on the line: the target receiver is ready after the
   // end of its own bit (an ACK). CH1CVR holds the last falling edge. After
   // a wrap of the counter (455 us), the wait is one bit time at most.
   const TIM_TypeDef &rxTim = rxTimer();
   while(static_cast<uint16_t>(rxTim.CNT - rxTim.CH1CVR) < bit_) {
   }
   // The interrupts stay off up to the release request enable: an
   // interrupt there made the enable too late, and the transfer failed
   // (OpenOCD on the bench). This is 27 us or less (10 bits, low speed,
   // SWIM clock 8 MHz).
   const uint32_t irq = lockIrq();
   // The pins become the timer outputs: the line high, DIR_SWDIO high.
   driven_ = false;
   Line::set();
   Line::setConfig<afPushPull>();
   Dir::setConfig<afPushPull>();
   const uint32_t start = cycleCount();
   tim.CTLR1 |= TIM_CEN;

   // TIM10 also sets CC2IF at update events, not only at the release
   // compare (bench test: at the end of the lead, not at the start of the
   // last bit of a longer frame). Thus the release request goes on in the
   // middle of the bit before the last bit, or after the lead in a frame of
   // one bit.
   const uint32_t lastStart = leadTicks + (txCount - 1u) * bit_;
   const uint32_t releaseAt = lastStart + release;
   while(cycleCount() - start < (txCount > 1u ? lastStart - bit_ / 2u : leadTicks + leadFlagCycles)) {
   }
   tim.INTFR = static_cast<uint16_t>(~TIM_CC2IF);
   tim.DMAINTENR = TIM_UDE | TIM_CC2DE;
   const bool inTime = cycleCount() - start < releaseAt;
   unlockIrq(irq);

   // The release DMA ends the probe bits. An interrupt can make the wait
   // longer, not the bits.
   const uint32_t releaseLimit = releaseAt + SystemCoreClock / 1'000'000u * releaseMarginUs;
   bool released = false;
   while(inTime && !(released = releaseChannel.getDataCount() == 0) && cycleCount() - start < releaseLimit) {
   }
   uint32_t got = 0;
   if(released) {
      got = waitCaptured(armed, armed, timeout);
   }
   stopTx();
   stopCapture();
   // DIR_SWDIO stays low (CH3CVR 0), and PC11 is an input.
   pinsToGpio();
   if(!released || got <= txCount) {
      return 0;
   }
   const uint32_t rx = got - txCount;
   for(uint32_t i = 0; i < rx; ++i) {
      rxLow[i] = capturedLow(txCount + i);
   }
   return rx;
}

} // namespace board
