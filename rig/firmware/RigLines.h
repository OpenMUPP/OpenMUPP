// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The 11 J4 signal lines of the rig shield, and how the DUT (OpenMUPP v1)
// drives and reads each line. The rig pins are in docs/rig-firmware.md. Each
// line has a 470 R open-drain drive and an ADC read on the rig, and a pull-up
// to VTREF on the rig shield or on the DUT. Hardware-independent: the host
// tests use it.

#include "common/RigProtocol.h"

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string_view>

namespace rig {

// How the DUT drives a line
enum class DutDrive : uint8_t {
   // Input only on the DUT (fixed level shifter from the target)
   None,
   // Push-pull through the shifter when DIR_OUT is high
   DirOut,
   // Push-pull through the shifter when DIR_SWDIO is high
   DirSwdio,
   // Push-pull through U6 when the UART TX direction is high
   UartTxDir,
   // Q1 pulls the line low when the nRESET drive is high (open-drain)
   Srst,
};

struct Line {
   uint8_t j4Pin;
   std::string_view name;
   DutDrive dutDrive;
   // The DUT signal that reads the line with the DUT drivers off. For a line
   // with a shifter (DirOut, DirSwdio, UartTxDir), the MCU pin reads the line
   // while its direction is low.
   protocol::Signal dutRead;
   // A second DUT read: the read-back of TCK, TDI and AUX1
   std::optional<protocol::Signal> dutReadBack;
};

constexpr protocol::Signal j4(uint8_t pin) {
   return static_cast<protocol::Signal>(pin);
}

using protocol::Signal;

// The order is the order of the rig drive pins (PE0 to PE6, PE9 to PE12) and
// of the rig ADC pins.
inline constexpr std::array<Line, 11> lines{ {
{ 4, "TMS/SWDIO", DutDrive::DirSwdio, j4(4), std::nullopt },
{ 6, "TCK", DutDrive::DirOut, j4(6), Signal::TckReadBack },
{ 8, "TDO", DutDrive::None, j4(8), std::nullopt },
{ 10, "TDI", DutDrive::DirOut, j4(10), Signal::TdiReadBack },
{ 11, "RTCK", DutDrive::None, j4(11), std::nullopt },
{ 12, "nRESET", DutDrive::Srst, Signal::SrstSense, std::nullopt },
{ 13, "UART TX", DutDrive::UartTxDir, j4(13), std::nullopt },
{ 14, "UART RX", DutDrive::None, j4(14), std::nullopt },
{ 15, "TRST", DutDrive::DirOut, j4(15), std::nullopt },
{ 17, "AUX1", DutDrive::DirOut, j4(17), Signal::Aux1ReadBack },
{ 18, "AUX2", DutDrive::DirOut, j4(18), std::nullopt },
} };

inline constexpr std::size_t lineCount = lines.size();

// True when the DUT drives the line with an MCU pin (push-pull through a
// shifter). nRESET has no MCU pin on J4: Q1 drives it.
constexpr bool hasDutPin(const Line &line) {
   return line.dutDrive == DutDrive::DirOut || line.dutDrive == DutDrive::DirSwdio || line.dutDrive == DutDrive::UartTxDir;
}

// True when the DUT can pull the line low
constexpr bool isDutDriven(const Line &line) {
   return line.dutDrive != DutDrive::None;
}

} // namespace rig
