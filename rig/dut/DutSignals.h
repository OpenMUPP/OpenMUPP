// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The signals and the ADC channels of the protocol (common/RigProtocol.h)
// on the MCU pins of OpenMUPP v1 (docs/rig-firmware.md, "DUT signals").
// Hardware-independent: the host tests use it.

#include "board/VrefScale.h"
#include "board/boards/OpenMuppV1.h"
#include "common/RigProtocol.h"

#include <array>
#include <cstdint>
#include <optional>

namespace rig::dut {

// What the DUT can do with the pin of a signal
enum class Access : uint8_t {
   // A J4 line with a level shifter that can drive the target: SetPinMode
   // and SetPin. A direction pin selects the shifter direction.
   Shifted,
   // Read only: a J4 line from a fixed shifter (U4), a read-back, a fault
   // line or the key. The pin stays an input with its start-up pull.
   Input,
   // A board output (direction, nRESET drive): SetPin only. The pin is a
   // push-pull output from the start.
   Output,
};

struct SignalPin {
   board::Pin pin;
   Access access;
};

inline constexpr const board::Definition &v1 = board::openMuppV1;

// The pin of a signal. No value for a J4 pin without an MCU pin: GND,
// VTREF, VPP, pin 2, pin 12 (nRESET: use SrstDrive and SrstSense) and pin
// 16 (the adapter ID: use ReadAdc).
constexpr std::optional<SignalPin> signalPin(uint8_t signal) {
   using protocol::Signal;
   switch(signal) {
   case 4:
      return SignalPin{ v1.debug.tmsOut, Access::Shifted };
   case 6:
      return SignalPin{ v1.debug.tck, Access::Shifted };
   case 8:
      return SignalPin{ v1.debug.tdo, Access::Input };
   case 10:
      return SignalPin{ v1.debug.tdi, Access::Shifted };
   case 11:
      return SignalPin{ *v1.debug.rtck, Access::Input };
   case 13:
      return SignalPin{ v1.uart->tx, Access::Shifted };
   case 14:
      return SignalPin{ v1.uart->rx, Access::Input };
   case 15:
      return SignalPin{ *v1.debug.trst, Access::Shifted };
   case 17:
      return SignalPin{ v1.shifters->aux1, Access::Shifted };
   case 18:
      return SignalPin{ v1.shifters->aux2, Access::Shifted };
   default:
      break;
   }
   switch(static_cast<Signal>(signal)) {
   case Signal::DirOut:
      return SignalPin{ v1.shifters->dirOut, Access::Output };
   case Signal::DirSwdio:
      return SignalPin{ v1.shifters->dirSwdio, Access::Output };
   case Signal::UartTxDir:
      return SignalPin{ v1.shifters->uartTxDir, Access::Output };
   case Signal::TckReadBack:
      return SignalPin{ v1.shifters->tckReadBack, Access::Input };
   case Signal::TdiReadBack:
      return SignalPin{ v1.shifters->tdiReadBack, Access::Input };
   case Signal::Aux1ReadBack:
      return SignalPin{ v1.shifters->aux1ReadBack, Access::Input };
   case Signal::SrstSense:
      return SignalPin{ *v1.debug.srstSense, Access::Input };
   case Signal::SrstDrive:
      return SignalPin{ v1.debug.srst, Access::Output };
   case Signal::Fault3v3:
      return SignalPin{ v1.targetSupply->fault3v3, Access::Input };
   case Signal::Fault5v:
      return SignalPin{ v1.targetSupply->fault5v, Access::Input };
   case Signal::Key:
      return SignalPin{ v1.key->pin, Access::Input };
   default:
      break;
   }
   return std::nullopt;
}

// The board outputs, for the safe state at the start
inline constexpr std::array<protocol::Signal, 4> outputSignals{ protocol::Signal::DirOut, protocol::Signal::DirSwdio,
                                                                protocol::Signal::UartTxDir, protocol::Signal::SrstDrive };

// The J4 lines with a shifter output
inline constexpr std::array<uint8_t, 7> shiftedJ4Pins{ 4, 6, 10, 13, 15, 17, 18 };

struct AdcInput {
   board::Pin pin;
   // The divider ratio of a VTREF sense; 0 for the VPP sense divider
   uint8_t divider;
};

constexpr std::optional<AdcInput> adcInput(uint8_t channel) {
   using protocol::AdcChannel;
   switch(static_cast<AdcChannel>(channel)) {
   case AdcChannel::Vtref:
      return AdcInput{ v1.vref->pin, v1.vref->divider };
   case AdcChannel::V5:
      return AdcInput{ v1.targetSupply->v5Sense.pin, v1.targetSupply->v5Sense.divider };
   case AdcChannel::VppSense:
      return AdcInput{ v1.vpp->sense, 0 };
   case AdcChannel::VppSense2:
      return AdcInput{ v1.vpp->sense2, 0 };
   case AdcChannel::AdapterId:
      return AdcInput{ v1.idSense->adapterId, 1 };
   case AdcChannel::BoardId:
      return AdcInput{ v1.idSense->boardId, 1 };
   }
   return std::nullopt;
}

// The voltage in mV at the divider input for an ADC reading
constexpr uint16_t adcMillivolts(const AdcInput &input, uint16_t raw) {
   return input.divider == 0 ? board::vppSenseMillivolts(raw) : board::vrefMillivolts(raw, input.divider);
}

} // namespace rig::dut
