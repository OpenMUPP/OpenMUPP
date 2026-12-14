// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The cJTAG OScan1 port of board::current (jtag/OScan1Port.h) on the SWD
// pins: TCKC is TCK/SWCLK, TMSC is TMS/SWDIO. Target only. TMSC changes its
// direction in each JTAG bit, so only a board with level shifters uses it:
// DIR_SWDIO turns the TMS/SWDIO shifter (board/BoardSwd.h).

#include "board/BoardSwd.h"
#include "jtag/OScan1Port.h"

namespace board {

using BoardCJtag = jtag::OScan1Port<SwdPins>;

} // namespace board

// BoardSwd.cpp instantiates the engine on OpenMUPP v1, with -O2
// (CMakeLists.txt).
extern template class jtag::OScan1Port<board::SwdPins>;
