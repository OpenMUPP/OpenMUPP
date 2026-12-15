// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The Wire of the SWIM engine (swim/SwimEngine.h) on board::current.
// Target only. OpenMUPP v1 only (BoardSwimV30x.cpp, CH32V307).
//
// - Probe bits: TIM10_CH4 on the SWDIO pin (PC11) with a DMA burst for
//   each bit, as the one-wire frame of the RISC-V debug wire
//   (board/BoardRvSwdV30x.cpp). TIM10_CH3 makes DIR_SWDIO (PC3): high while
//   the probe sends, so the shifter drives the line push-pull and each
//   rising edge is fast.
// - Release: in the last sent bit, after its low time, DIR_SWDIO goes low
//   (TIM10_CH3), and a DMA request of the TIM10_CH2 compare makes PC11 an
//   input. The 2.2 kOhm pull-up keeps the line high, and the shifter drives
//   the MCU side from the target.
// - Target bits: TIM2 on the capture pin (PA1, TI2) captures each falling
//   and each rising edge. A DMA request at each rising edge reads both
//   captures. The capture also sees the probe bits; transfer() drops them.
// - All times are core cycles: TIM10 (APB2) and TIM2 (APB1) run at HCLK.
// - The timers and the DMA make all edges and captures. The interrupts are
//   off in transfer() up to the release request enable, and in the release
//   in drive() and releaseAndMeasure().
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
