// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The conversion from raw ADC values to the voltages at J4, with the dividers
// of the rig shield. Hardware-independent, so the host tests can check it.

#include <cstdint>

namespace rig {

// The line voltage at J4 is the pin voltage times numerator / denominator.
struct Divider {
   int32_t numerator;
   int32_t denominator;
};

// Lines 100k / 150k, VTREF 100k / 150k, VPP 100k / 27k
constexpr Divider lineDivider{ 5, 3 };
constexpr Divider vtrefDivider{ 5, 3 };
constexpr Divider vppDivider{ 127, 27 };

// The ADC reference is the 3.3 V supply of the YD board. Not calibrated: the
// limits allow the tolerance of the supply.
constexpr int32_t adcReferenceMv = 3300;
constexpr int32_t adcFullScale = 4095;

// The J4 voltage from the sum of `conversions` raw ADC values
constexpr int32_t toMillivolts(uint32_t rawSum, uint32_t conversions, Divider divider) {
   const int32_t pinMv = static_cast<int32_t>(rawSum) * adcReferenceMv / (adcFullScale * static_cast<int32_t>(conversions));
   return pinMv * divider.numerator / divider.denominator;
}

} // namespace rig
