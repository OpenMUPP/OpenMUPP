// SPDX-License-Identifier: GPL-3.0-or-later

#include "dut/DutGate.h"

#include "dut/DutSignals.h"

namespace rig::dut {

std::optional<IdReadings> readIds(DutHardware &hardware) {
   const auto boardRaw = hardware.adcRaw(v1.idSense->boardId);
   const auto adapterRaw = hardware.adcRaw(v1.idSense->adapterId);
   if(!boardRaw || !adapterRaw) {
      return std::nullopt;
   }
   return IdReadings{ board::idReadingOf(*boardRaw), board::adapterReadingOf(*adapterRaw) };
}

bool DutTargetGate::check(::protocol::TargetProtocol /*protocol*/) {
   const auto ids = readIds(hardware_);
   allowed_ = ids && board::isTargetAllowed(board::isKnownBoardRevision(ids->board), ids->adapter);
   return allowed_;
}

std::optional<uint16_t> DutVppGate::check() {
   const auto ids = readIds(hardware_);
   allowed_ = ids && board::isTargetAllowed(board::isKnownBoardRevision(ids->board), ids->adapter) &&
              board::isVppAllowed(ids->adapter, false);
   if(!allowed_) {
      return std::nullopt;
   }
   return board::vppLimitMillivolts(ids->adapter);
}

} // namespace rig::dut
