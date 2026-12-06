// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The gates of the target supply and of VPP in the DUT test image. They
// keep the rules of the probe firmware (board/BoardIdSense.h,
// board/IdSense.h), without its debug log:
//
// - The target supply needs a known board ID and an adapter ID that is not
//   a fault.
// - VPP also needs an adapter ID that allows VPP (slot 8 or 9). The setting
//   "VPP without an adapter" is off. Thus VPP stays off on the rig shield
//   (slot 7) until the analog tests define their rule.
//
// Each check reads both IDs again. Hardware-independent: the host tests
// use a fake DutHardware.

#include "dut/DutHardware.h"

#include "board/IdSense.h"
#include "protocol/TargetGate.h"
#include "protocol/Vpp.h"

#include <cstdint>
#include <optional>

namespace rig::dut {

// The board ID and the adapter ID. No value when the ADC fails.
struct IdReadings {
   board::IdReading board;
   board::IdReading adapter;
};
std::optional<IdReadings> readIds(DutHardware &hardware);

class DutTargetGate final : public ::protocol::TargetGate {
   public:
   explicit DutTargetGate(DutHardware &hardware)
      : hardware_(hardware) {
   }

   bool check(::protocol::TargetProtocol protocol) override;
   [[nodiscard]] bool isAllowed() const override {
      return allowed_;
   }

   private:
   DutHardware &hardware_;
   bool allowed_{ false };
};

class DutVppGate final : public ::protocol::VppGate {
   public:
   explicit DutVppGate(DutHardware &hardware)
      : hardware_(hardware) {
   }

   [[nodiscard]] std::optional<uint16_t> check() override;
   [[nodiscard]] bool isAllowed() const override {
      return allowed_;
   }

   private:
   DutHardware &hardware_;
   bool allowed_{ false };
};

} // namespace rig::dut
