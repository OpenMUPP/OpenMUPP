// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The command handler of the DUT test image: the DUT end of the test rig
// protocol (docs/rig-protocol.md). It takes each request to the DUT and
// returns its reply. Hardware-independent: the host tests use a fake
// DutHardware, a fake target supply and a fake VPP boost.
//
// - SetPin, SetPinMode and ReadPin use the signal table (DutSignals.h). A
//   J4 line from a fixed shifter and a read-back are read only: the shifter
//   drives the MCU pin. The direction pins and the nRESET drive are always
//   outputs. The handler does not check the order of the pin modes and the
//   directions: the rig does (docs/rig-firmware.md, "Test sequence").
// - SetSupply and SetVpp use the drivers of the probe firmware
//   (protocol/TargetPower.h, protocol/Vpp.h) with their safety rules: the
//   supply order, the VPP sequence, the gates (DutGate.h) and the fault
//   handling. A refused command gives Refused, a fault during the command
//   gives Failed.
// - The UART commands are not in this version: they give UnknownCode.

#include "dut/DutHardware.h"

#include "common/RigProtocol.h"
#include "protocol/TargetPower.h"
#include "protocol/Vpp.h"

#include <optional>

namespace rig::dut {

class DutCommands {
   public:
   DutCommands(DutHardware &hardware, ::protocol::TargetPower &power, ::protocol::Vpp &vpp)
      : hardware_(hardware)
      , power_(power)
      , vpp_(vpp) {
   }

   // The safe state: VPP and the target supply off, the J4 lines with a
   // shifter output are inputs, the directions and the nRESET drive are low
   // outputs. Call it once at the start.
   void reset();

   // The reply to a request, or nothing for a frame without a reply: a
   // reply, or a request to another endpoint (except Ping).
   [[nodiscard]] std::optional<protocol::Frame> handle(const protocol::Frame &request);

   private:
   using Status = protocol::Status;

   [[nodiscard]] Status setPin(uint8_t signal, uint8_t level);
   [[nodiscard]] Status setPinMode(uint8_t signal, uint8_t mode);
   [[nodiscard]] Status setSupply(uint8_t supply);
   [[nodiscard]] Status setVpp(uint16_t millivolts);

   DutHardware &hardware_;
   ::protocol::TargetPower &power_;
   ::protocol::Vpp &vpp_;
};

} // namespace rig::dut
