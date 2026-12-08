// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The adapter ID and the board ID (board::IdSense): a divider with a 10 kOhm
// pull-up to 3.3 V and an ID resistor to GND. The ADC reads the ratio
// x = R_ID / (R_ID + 10 kOhm), the reading / adcMaxRaw: the ADC reference is
// the same 3.3 V. The slot tables are in the README of the openmupp-v1
// repository. The board ID has 9 even windows (idReadingOf()), the adapter
// ID has 15 slots from a table of ID resistors (adapterReadingOf()).
// Hardware-independent: the host unit tests check it. board/BoardIdSense.h
// reads the pins of board::current.

#include <array>
#include <cstddef>
#include <cstdint>
#include <iterator>
#include <optional>

#include "board/VrefScale.h"
#include "protocol/TargetGate.h"

namespace board {

// Fault: x below 0.05 (pin shorted to GND). None: x above 0.95 (pin open,
// no adapter). Unknown: a free slot (isFreeSlot() for the adapter ID,
// isFreeBoardSlot() for the board ID).
enum class IdKind : uint8_t { Fault, Slot, Unknown, None };

struct IdReading {
   IdKind kind;
   // For Slot and Unknown: 1 to 15 for the adapter ID, 1 to 9 for the
   // board ID. Else 0.
   uint8_t slot;

   constexpr bool operator==(const IdReading &) const = default;
};

inline constexpr uint8_t idSlotCount = 9;

// The kind code of ID_DAP_Vendor4 (protocol/cmsisdap/DapProcessor.h)
constexpr uint8_t idKindCode(IdKind kind) {
   switch(kind) {
   case IdKind::None:
      return 0;
   case IdKind::Slot:
      return 1;
   case IdKind::Fault:
      return 2;
   case IdKind::Unknown:
      return 3;
   }
   return 2;
}

// A slot of the adapter ID table: the ID and the ID resistor R_ID
struct AdapterSlot {
   uint8_t id;
   uint32_t ohms;
   // An adapter is designed or planned for the slot
   bool used;
};

// The pull-up of the ID pins (R30 for the adapter ID)
inline constexpr uint32_t idPullUpOhms = 10000;

// The adapter ID table, sorted by R_ID (README of the openmupp-v1
// repository). IDs 1 to 9 keep the slot of the 9-window decoder of old
// firmware. ID 15 is reserved for a high-voltage adapter: old firmware reads
// it as slot 8 or 9 and allows VPP.
inline constexpr AdapterSlot adapterSlots[] = {
   { 1, 1100, true },    // AVR variant A
   { 10, 1800, false },  // free
   { 2, 2700, true },    // AVR variant B, PDI (planned)
   { 11, 3600, false },  // free
   { 3, 4700, true },    // AVR variant C, TPI and aWire (planned)
   { 4, 6800, true },    // Arm
   { 12, 8200, false },  // free
   { 5, 10000, true },   // pin header
   { 13, 12000, false }, // free
   { 6, 15000, false },  // free
   { 14, 20000, false }, // free
   { 7, 27000, false },  // free
   { 8, 39000, true },   // AVR high voltage
   { 15, 56000, false }, // reserved for high voltage
   { 9, 91000, true },   // PIC high voltage
};

inline constexpr std::size_t adapterSlotCount = std::size(adapterSlots);

// True for an adapter ID with no adapter: a free ID of the adapter table
constexpr bool isFreeSlot(uint8_t id) {
   for(const AdapterSlot &entry : adapterSlots) {
      if(entry.id == id) {
         return !entry.used;
      }
   }
   return false;
}

// True for a board ID slot with no board revision
constexpr bool isFreeBoardSlot(uint8_t slot) {
   return slot == 6 || slot == 7;
}

namespace detail {

// The smallest raw value at or above the midpoint of the nominal x of two
// ID resistors: x = R / (R + pull-up)
constexpr uint32_t midpointRaw(uint32_t lowOhms, uint32_t highOhms) {
   const uint64_t lowSum = lowOhms + idPullUpOhms;
   const uint64_t highSum = highOhms + idPullUpOhms;
   const uint64_t num = adcMaxRaw * (lowOhms * highSum + highOhms * lowSum);
   const uint64_t den = 2 * lowSum * highSum;
   return static_cast<uint32_t>((num + den - 1) / den);
}

// The table is sorted and the x values of neighbors are 0.045 or more apart:
// x2 - x1 = P (R2 - R1) / ((R1 + P) (R2 + P))
constexpr bool hasAdapterSpacing() {
   for(std::size_t i = 1; i < adapterSlotCount; ++i) {
      const uint64_t low = adapterSlots[i - 1].ohms;
      const uint64_t high = adapterSlots[i].ohms;
      if(high <= low || 1000 * idPullUpOhms * (high - low) < 45 * (low + idPullUpOhms) * (high + idPullUpOhms)) {
         return false;
      }
   }
   return true;
}

// Each ID 1 to 15 is in the table one time
constexpr bool hasAdapterIds() {
   for(uint8_t id = 1; id <= adapterSlotCount; ++id) {
      std::size_t count = 0;
      for(const AdapterSlot &entry : adapterSlots) {
         count += entry.id == id ? 1 : 0;
      }
      if(count != 1) {
         return false;
      }
   }
   return true;
}

static_assert(hasAdapterSpacing(), "the adapter table must be sorted, with a spacing of 0.045 or more in x");
static_assert(hasAdapterIds(), "the adapter table must have each ID 1 to 15 one time");

// The edges between neighbor slots, calculated at compile time
inline constexpr auto adapterEdges = [] {
   std::array<uint32_t, adapterSlotCount - 1> edges{};
   for(std::size_t i = 0; i < edges.size(); ++i) {
      edges[i] = midpointRaw(adapterSlots[i].ohms, adapterSlots[i + 1].ohms);
   }
   return edges;
}();

} // namespace detail

// The fault zone (x below 0.05) and the open zone (x above 0.95) of the
// board ID and of the adapter ID
constexpr bool isIdFault(uint32_t raw) {
   return raw * 200 < adcMaxRaw * 10;
}

constexpr bool isIdOpen(uint32_t raw) {
   return raw * 200 > adcMaxRaw * 190;
}

// The reading of a mean ADC value. The window of slot n is 0.1 n - 0.05 to
// 0.1 n + 0.05. A value on the edge between two slots is in the higher slot.
// x = 0.05 is slot 1, x = 0.95 is slot 9.
constexpr IdReading idReadingOf(uint32_t raw) {
   // 200 x, compared with adcMaxRaw times the edge in units of 0.005
   const uint32_t scaled = raw * 200;
   if(isIdFault(raw)) {
      return { IdKind::Fault, 0 };
   }
   if(isIdOpen(raw)) {
      return { IdKind::None, 0 };
   }
   uint8_t slot = 1;
   while(slot < idSlotCount && scaled >= adcMaxRaw * (10u + 20u * slot)) {
      ++slot;
   }
   return { isFreeBoardSlot(slot) ? IdKind::Unknown : IdKind::Slot, slot };
}

// The reading of the adapter ID: the slot of adapterSlots with the nearest
// nominal x. The edge between two slots is the midpoint of their nominal x
// values. A value on the edge is in the higher slot. The fault and open
// zones are the same as in idReadingOf().
constexpr IdReading adapterReadingOf(uint32_t raw) {
   if(isIdFault(raw)) {
      return { IdKind::Fault, 0 };
   }
   if(isIdOpen(raw)) {
      return { IdKind::None, 0 };
   }
   std::size_t index = 0;
   while(index < detail::adapterEdges.size() && raw >= detail::adapterEdges[index]) {
      ++index;
   }
   const AdapterSlot &entry = adapterSlots[index];
   return { entry.used ? IdKind::Slot : IdKind::Unknown, entry.id };
}

// The board ID of the revisions that this firmware knows: revision 1 is
// slot 1 (R3 1 kOhm, x = 0.091). Revision 2 is slot 2 (R3 2.4 kOhm,
// x = 0.194): it adds the pull-up on UART TX (openmupp-v1 issue #10).
constexpr bool isKnownBoardRevision(IdReading reading) {
   return reading == IdReading{ IdKind::Slot, 1 } || reading == IdReading{ IdKind::Slot, 2 };
}

using protocol::TargetProtocol;

// True when the adapter has a connector for the protocol: slot 1 (AVR JTAG
// and ISP) has JTAG and the AVR protocols (ISP, debugWIRE, AVR JTAG). Slot 4
// (Arm) and slot 5 (pin header) have SWD, JTAG and the RISC-V wire. Each
// adapter matches TargetProtocol::None.
constexpr bool adapterMatches(TargetProtocol protocol, IdReading adapter) {
   if(protocol == TargetProtocol::None) {
      return true;
   }
   if(adapter.kind != IdKind::Slot) {
      return false;
   }
   switch(protocol) {
   case TargetProtocol::None:
      return true;
   case TargetProtocol::Swd:
   case TargetProtocol::RvSwd:
      return adapter.slot == 4 || adapter.slot == 5;
   case TargetProtocol::Jtag:
      return adapter.slot == 1 || adapter.slot == 4 || adapter.slot == 5;
   case TargetProtocol::Avr:
      return adapter.slot == 1;
   }
   return false;
}

constexpr const char *nameOf(TargetProtocol protocol) {
   switch(protocol) {
   case TargetProtocol::None:
      return "none";
   case TargetProtocol::Swd:
      return "SWD";
   case TargetProtocol::Jtag:
      return "JTAG";
   case TargetProtocol::RvSwd:
      return "RISC-V wire";
   case TargetProtocol::Avr:
      return "AVR";
   }
   return "";
}

// The decision of the target gate (decisions D14, D15): the board ID is a
// known revision, the ADC gave the adapter ID (a value), and the adapter ID
// is not a fault.
constexpr bool isTargetAllowed(bool boardKnown, std::optional<IdReading> adapter) {
   return boardKnown && adapter && adapter->kind != IdKind::Fault;
}

// The VPP rule (decision D2): VPP only on slot 8 (AVR high voltage) and
// slot 9 (PIC high voltage), and with no adapter (pin open) when the setting
// "VPP without an adapter" is on. Never on a fault or an unknown slot.
// This rule does not know the board ID: the VPP driver uses
// BoardTargetGate::isVppAllowed() (board/BoardIdSense.h), which also needs
// isTargetAllowed().
constexpr bool isVppAllowed(IdReading adapter, bool vppWithoutAdapter) {
   if(adapter.kind == IdKind::None) {
      return vppWithoutAdapter;
   }
   return adapter.kind == IdKind::Slot && (adapter.slot == 8 || adapter.slot == 9);
}

// The highest VPP level in mV on an adapter that isVppAllowed() allows
// (docs/boards.md, "VPP driver"). Slot 8: 12.5 V, a margin below the 13 V
// absolute maximum of the AVR RESET pin. Slot 9: 13.5 V, the typical VIHH
// maximum of the PIC parts, until the driver has a limit for each part.
// No adapter: the hardware maximum, 14.7 V.
constexpr uint16_t vppLimitMillivolts(IdReading adapter) {
   if(adapter.kind == IdKind::Slot && adapter.slot == 8) {
      return 12500;
   }
   if(adapter.kind == IdKind::Slot && adapter.slot == 9) {
      return 13500;
   }
   return 14700;
}

// The vendor string of DAP_Info with the adapter: "OpenMUPP, adapter 4",
// "OpenMUPP, adapter 12 (unknown)", "OpenMUPP, no adapter" or
// "OpenMUPP, adapter fault". The text is cut to the buffer and ends with a
// NUL. No printf: the firmware links no newlib stdio.
template <std::size_t N>
void formatAdapterVendor(char (&text)[N], const char *vendor, IdReading adapter) {
   static_assert(N > 0);
   std::size_t length = 0;
   const auto append = [&](const char *part) {
      for(; *part != '\0' && length + 1 < N; ++part) {
         text[length++] = *part;
      }
   };
   // One or two digits: IDs 1 to 15
   char slot[3] = {};
   if(adapter.slot >= 10) {
      slot[0] = static_cast<char>('0' + adapter.slot / 10);
      slot[1] = static_cast<char>('0' + adapter.slot % 10);
   } else {
      slot[0] = static_cast<char>('0' + adapter.slot);
   }
   append(vendor);
   switch(adapter.kind) {
   case IdKind::Fault:
      append(", adapter fault");
      break;
   case IdKind::Slot:
   case IdKind::Unknown:
      append(", adapter ");
      append(slot);
      if(adapter.kind == IdKind::Unknown) {
         append(" (unknown)");
      }
      break;
   case IdKind::None:
      append(", no adapter");
      break;
   }
   text[length] = '\0';
}

} // namespace board
