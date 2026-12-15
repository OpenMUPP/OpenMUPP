// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The Wire of the SWIM engine (swim/SwimEngine.h) on board::current.
// Target only. OpenMUPP v1 only (BoardSwimV30x.cpp, CH32V307).
//
// - Probe bits: TIM10_CH4 on the SWDIO pin (PC11) with a DMA burst for
//   each bit, as the one-wire frame of the RISC-V debug wire
//   (board/BoardRvSwdV30x.cpp). The pin drives push-pull through the SWDIO
//   level shifter, with DIR_SWDIO high, so each rising edge is fast.
// - Release: after the low time of the last sent bit, DIR_SWDIO goes low
//   and the pin becomes an input. The 2.2 kOhm pull-up keeps the line high,
//   and the shifter drives the MCU side from the target.
// - Target bits: TIM2_CH2 on the capture pin (PA1) in PWM input mode. A
//   falling edge resets the counter, and CC1 captures the counter at the
//   rising edge: the low time. The capture pin also sees the probe bits;
//   the release clears these captures.
// - All times are core cycles: TIM10 (APB2) and TIM2 (APB1) run at HCLK.
// - transfer() and releaseAndMeasure() run with the interrupts off: the
//   release must come before the ACK of the target (0.6 us after the last
//   bit), and the CPU reads each capture before the next one (1.25 us at
//   high speed). A target that does not answer keeps the interrupts off for
//   the time limit of the engine (1 ms for each bit).
// - NRST is the SRST pin, with the polarity of DebugPins::srstActive.

#include <cmsis_device.h>
#include <cstdint>

#include "board/CycleCounter.h"
#include "swim/SwimEngine.h"

namespace board {

class SwimWire {
   public:
   // See swim/SwimEngine.h for the functions.
   void init();
   void fini();
   [[gnu::always_inline]] uint32_t now() {
      return cycleCount();
   }
   [[gnu::always_inline]] uint32_t coreHz() {
      return SystemCoreClock;
   }
   void drive(bool low);
   void nrst(bool low);
   uint32_t releaseAndMeasure(uint32_t timeout);
   void setFormat(uint32_t bit, uint32_t zeroLow, uint32_t oneLow);
   uint32_t transfer(uint32_t txBits, uint32_t txCount, uint32_t *rxLow, uint32_t rxCount, uint32_t timeout);

   private:
   uint32_t bit_{ 0 };
   uint32_t zeroLow_{ 0 };
   uint32_t oneLow_{ 0 };
   // drive(true) holds the line low.
   bool driven_{ false };
};

using BoardSwim = swim::SwimEngine<SwimWire>;

} // namespace board

// BoardSwimV30x.cpp instantiates the engine, with -O2 (CMakeLists.txt).
extern template class swim::SwimEngine<board::SwimWire>;
