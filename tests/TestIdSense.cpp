// SPDX-License-Identifier: GPL-3.0-or-later

#include "board/IdSense.h"

#include <doctest/doctest.h>

#include <string>

using board::adapterReadingOf;
using board::IdKind;
using board::IdReading;
using board::idReadingOf;
using board::TargetProtocol;

namespace {

// The smallest raw value with 200 raw >= adcMaxRaw * edge200 (the edge in
// units of 0.005)
constexpr uint32_t firstRawAt(uint32_t edge200) {
   return (board::adcMaxRaw * edge200 + 199) / 200;
}

// The raw value of x = R / (R + 10 kOhm) plus an error in units of 0.001,
// rounded to the nearest raw value
constexpr uint32_t rawOf(uint32_t ohms, int32_t errorMilli = 0) {
   const int64_t scale = 1000LL * (ohms + board::idPullUpOhms);
   const int64_t num = int64_t{ board::adcMaxRaw } * (1000LL * ohms + errorMilli * int64_t{ ohms + board::idPullUpOhms });
   return static_cast<uint32_t>((num + scale / 2) / scale);
}

constexpr IdKind kindOf(const board::AdapterSlot &entry) {
   return entry.used ? IdKind::Slot : IdKind::Unknown;
}

std::string vendor(IdReading adapter) {
   char text[32];
   board::formatAdapterVendor(text, "OpenMUPP", adapter);
   return text;
}

} // namespace

TEST_CASE("The board ID windows: fault, slots 1 to 9, no adapter") {
   CHECK(idReadingOf(0) == IdReading{ IdKind::Fault, 0 });
   CHECK(idReadingOf(firstRawAt(10) - 1) == IdReading{ IdKind::Fault, 0 });
   CHECK(idReadingOf(firstRawAt(10)) == IdReading{ IdKind::Slot, 1 });
   for(uint8_t slot = 1; slot < board::idSlotCount; ++slot) {
      // The upper edge of the slot: 0.1 slot + 0.05
      const uint32_t edge = firstRawAt(10u + 20u * slot);
      const IdKind below = board::isFreeBoardSlot(slot) ? IdKind::Unknown : IdKind::Slot;
      const auto next = static_cast<uint8_t>(slot + 1);
      const IdKind above = board::isFreeBoardSlot(next) ? IdKind::Unknown : IdKind::Slot;
      CAPTURE(slot);
      CHECK(idReadingOf(edge - 1) == IdReading{ below, slot });
      CHECK(idReadingOf(edge) == IdReading{ above, next });
   }
   // x = 0.95 is still slot 9, above it no adapter
   const uint32_t top = board::adcMaxRaw * 190 / 200;
   CHECK(idReadingOf(top) == IdReading{ IdKind::Slot, 9 });
   CHECK(idReadingOf(top + 1) == IdReading{ IdKind::None, 0 });
   CHECK(idReadingOf(board::adcMaxRaw) == IdReading{ IdKind::None, 0 });
}

TEST_CASE("The board ID decoder reads the values of the 9-slot table") {
   // The 9-slot table before the 15-slot adapter table: x = R / (R + 10k)
   const uint32_t ohms[] = { 1100, 2400, 4300, 6800, 10000, 15000, 24000, 39000, 91000 };
   for(uint8_t slot = 1; slot <= board::idSlotCount; ++slot) {
      const uint32_t r = ohms[slot - 1];
      const uint32_t raw = board::adcMaxRaw * r / (r + 10000);
      CAPTURE(slot);
      CHECK(idReadingOf(raw).slot == slot);
   }
   // Board revision 1: R3 1 kOhm, R49 10 kOhm, x = 0.091
   CHECK(board::isKnownBoardRevision(idReadingOf(board::adcMaxRaw * 1000 / 11000)));
   // Board revision 2: R3 2.4 kOhm, x = 0.194
   CHECK(board::isKnownBoardRevision(idReadingOf(board::adcMaxRaw * 2400 / 12400)));
}

TEST_CASE("The free board ID slots are unknown") {
   CHECK(idReadingOf(board::adcMaxRaw * 6 / 10).kind == IdKind::Unknown);
   CHECK(idReadingOf(board::adcMaxRaw * 7 / 10).kind == IdKind::Unknown);
   CHECK(idReadingOf(board::adcMaxRaw * 8 / 10).kind == IdKind::Slot);
}

TEST_CASE("The adapter ID table: the designed and planned adapters, IDs 1 to 9 at the old values") {
   CHECK(board::adapterSlotCount == 15);
   for(const uint8_t used : { 1, 2, 3, 4, 5, 8, 9 }) {
      CAPTURE(used);
      CHECK_FALSE(board::isFreeSlot(used));
   }
   for(const uint8_t free : { 6, 7, 10, 11, 12, 13, 14, 15 }) {
      CAPTURE(free);
      CHECK(board::isFreeSlot(free));
   }
   CHECK_FALSE(board::isFreeSlot(0));
   CHECK_FALSE(board::isFreeSlot(16));
   // The designed adapters keep their ID resistors and IDs
   CHECK(adapterReadingOf(rawOf(1100)) == IdReading{ IdKind::Slot, 1 });
   CHECK(adapterReadingOf(rawOf(6800)) == IdReading{ IdKind::Slot, 4 });
   CHECK(adapterReadingOf(rawOf(10000)) == IdReading{ IdKind::Slot, 5 });
   CHECK(adapterReadingOf(rawOf(39000)) == IdReading{ IdKind::Slot, 8 });
   CHECK(adapterReadingOf(rawOf(91000)) == IdReading{ IdKind::Slot, 9 });
   // Each new value: the old decoder reads IDs 1 to 9 the same
   for(const auto &entry : board::adapterSlots) {
      if(entry.id <= board::idSlotCount) {
         CAPTURE(entry.id);
         CHECK(idReadingOf(rawOf(entry.ohms)).slot == entry.id);
      }
   }
   // The old decoder allows VPP on slots 8 and 9. Of the new IDs, only the
   // reserved ID 15 reads there.
   for(const auto &entry : board::adapterSlots) {
      if(entry.id > board::idSlotCount) {
         CAPTURE(entry.id);
         for(const int32_t error : { -13, 0, 13 }) {
            CHECK((idReadingOf(rawOf(entry.ohms, error)).slot >= 8) == (entry.id == 15));
         }
      }
   }
}

TEST_CASE("Each adapter ID resistor reads as its ID, also with an error of 0.013 in x") {
   for(const auto &entry : board::adapterSlots) {
      CAPTURE(entry.id);
      const IdReading expected{ kindOf(entry), entry.id };
      CHECK(adapterReadingOf(rawOf(entry.ohms)) == expected);
      CHECK(adapterReadingOf(rawOf(entry.ohms, -13)) == expected);
      CHECK(adapterReadingOf(rawOf(entry.ohms, 13)) == expected);
   }
}

TEST_CASE("The adapter ID edges are the midpoints of the nominal x values") {
   for(std::size_t i = 0; i + 1 < board::adapterSlotCount; ++i) {
      const auto &low = board::adapterSlots[i];
      const auto &high = board::adapterSlots[i + 1];
      // The midpoint (x1 + x2) / 2 in raw units, from floating point
      const double x1 = double(low.ohms) / double(low.ohms + board::idPullUpOhms);
      const double x2 = double(high.ohms) / double(high.ohms + board::idPullUpOhms);
      const double mid = (x1 + x2) / 2 * board::adcMaxRaw;
      const uint32_t edge = board::detail::adapterEdges[i];
      CAPTURE(low.id);
      CAPTURE(high.id);
      CHECK(double(edge) >= mid);
      CHECK(double(edge) - 1 < mid);
      CHECK(adapterReadingOf(edge - 1) == IdReading{ kindOf(low), low.id });
      CHECK(adapterReadingOf(edge) == IdReading{ kindOf(high), high.id });
   }
}

TEST_CASE("The adapter ID fault and open zones are the same as for the board ID") {
   for(uint32_t raw = 0; raw <= board::adcMaxRaw; ++raw) {
      const IdReading board = idReadingOf(raw);
      const IdReading adapter = adapterReadingOf(raw);
      if(board.kind == IdKind::Fault || board.kind == IdKind::None) {
         CHECK(adapter == board);
      } else {
         CHECK(adapter.kind != IdKind::Fault);
         CHECK(adapter.kind != IdKind::None);
      }
   }
   CHECK(adapterReadingOf(0) == IdReading{ IdKind::Fault, 0 });
   CHECK(adapterReadingOf(firstRawAt(10)) == IdReading{ IdKind::Slot, 1 });
   const uint32_t top = board::adcMaxRaw * 190 / 200;
   CHECK(adapterReadingOf(top) == IdReading{ IdKind::Slot, 9 });
   CHECK(adapterReadingOf(top + 1) == IdReading{ IdKind::None, 0 });
}

TEST_CASE("Only board ID slots 1 and 2 are known revisions") {
   CHECK(board::isKnownBoardRevision({ IdKind::Slot, 1 }));
   CHECK(board::isKnownBoardRevision({ IdKind::Slot, 2 }));
   CHECK_FALSE(board::isKnownBoardRevision({ IdKind::Slot, 3 }));
   CHECK_FALSE(board::isKnownBoardRevision({ IdKind::Unknown, 6 }));
   CHECK_FALSE(board::isKnownBoardRevision({ IdKind::Fault, 0 }));
   CHECK_FALSE(board::isKnownBoardRevision({ IdKind::None, 0 }));
}

TEST_CASE("The adapter slots of the protocols") {
   const IdReading avr{ IdKind::Slot, 1 };
   const IdReading arm{ IdKind::Slot, 4 };
   const IdReading header{ IdKind::Slot, 5 };
   const IdReading pic{ IdKind::Slot, 9 };
   for(const auto protocol : { TargetProtocol::Swd, TargetProtocol::RvSwd }) {
      CHECK(board::adapterMatches(protocol, arm));
      CHECK(board::adapterMatches(protocol, header));
      CHECK_FALSE(board::adapterMatches(protocol, avr));
      CHECK_FALSE(board::adapterMatches(protocol, pic));
   }
   CHECK(board::adapterMatches(TargetProtocol::Jtag, avr));
   CHECK(board::adapterMatches(TargetProtocol::Jtag, arm));
   CHECK(board::adapterMatches(TargetProtocol::Jtag, header));
   CHECK(board::adapterMatches(TargetProtocol::Avr, avr));
   CHECK_FALSE(board::adapterMatches(TargetProtocol::Avr, arm));
   CHECK_FALSE(board::adapterMatches(TargetProtocol::Avr, header));
   // No match without a known adapter
   for(const IdReading other : { IdReading{ IdKind::Fault, 0 }, IdReading{ IdKind::None, 0 }, IdReading{ IdKind::Unknown, 6 } }) {
      CHECK_FALSE(board::adapterMatches(TargetProtocol::Jtag, other));
      // No protocol: never a mismatch
      CHECK(board::adapterMatches(TargetProtocol::None, other));
   }
}

TEST_CASE("VPP only on slots 8 and 9, and on no adapter with the setting") {
   for(const auto &entry : board::adapterSlots) {
      const IdReading reading = adapterReadingOf(rawOf(entry.ohms));
      CAPTURE(entry.id);
      // Not on the reserved ID 15 before it has an adapter
      const bool hv = entry.id == 8 || entry.id == 9;
      CHECK(board::isVppAllowed(reading, false) == hv);
      // The setting is for no adapter only
      CHECK(board::isVppAllowed(reading, true) == hv);
   }
   CHECK_FALSE(board::isVppAllowed({ IdKind::None, 0 }, false));
   CHECK(board::isVppAllowed({ IdKind::None, 0 }, true));
   CHECK_FALSE(board::isVppAllowed({ IdKind::Fault, 0 }, false));
   CHECK_FALSE(board::isVppAllowed({ IdKind::Fault, 0 }, true));
}

TEST_CASE("The VPP limit of the adapter: 12.5 V on AVR, 13.5 V on PIC, 14.7 V without an adapter") {
   CHECK(board::vppLimitMillivolts({ IdKind::Slot, 8 }) == 12500);
   CHECK(board::vppLimitMillivolts({ IdKind::Slot, 9 }) == 13500);
   CHECK(board::vppLimitMillivolts({ IdKind::None, 0 }) == 14700);
}

TEST_CASE("The DAP_Info vendor string shows the adapter") {
   CHECK(vendor({ IdKind::Slot, 4 }) == "OpenMUPP, adapter 4");
   CHECK(vendor({ IdKind::Unknown, 7 }) == "OpenMUPP, adapter 7 (unknown)");
   CHECK(vendor({ IdKind::Unknown, 12 }) == "OpenMUPP, adapter 12 (unknown)");
   CHECK(vendor({ IdKind::Unknown, 15 }) == "OpenMUPP, adapter 15 (unknown)");
   CHECK(vendor({ IdKind::Slot, 10 }) == "OpenMUPP, adapter 10");
   CHECK(vendor({ IdKind::None, 0 }) == "OpenMUPP, no adapter");
   CHECK(vendor({ IdKind::Fault, 0 }) == "OpenMUPP, adapter fault");
   // Cut to the buffer, with the NUL
   char shortText[12];
   board::formatAdapterVendor(shortText, "OpenMUPP", { IdKind::Slot, 4 });
   CHECK(std::string(shortText) == "OpenMUPP, a");
}

TEST_CASE("The target gate decision: board ID, ADC and adapter fault") {
   const IdReading arm{ IdKind::Slot, 4 };
   CHECK(board::isTargetAllowed(true, arm));
   CHECK(board::isTargetAllowed(true, IdReading{ IdKind::None, 0 }));
   CHECK(board::isTargetAllowed(true, IdReading{ IdKind::Unknown, 6 }));
   CHECK_FALSE(board::isTargetAllowed(true, IdReading{ IdKind::Fault, 0 }));
   // An unknown board revision, and an ADC that fails
   CHECK_FALSE(board::isTargetAllowed(false, arm));
   CHECK_FALSE(board::isTargetAllowed(true, std::nullopt));
}

TEST_CASE("VPP needs the gate decision and the VPP rule") {
   // As BoardTargetGate::isVppAllowed()
   const auto vpp = [](bool boardKnown, std::optional<IdReading> adapter, IdReading last, bool setting) {
      return board::isTargetAllowed(boardKnown, adapter) && board::isVppAllowed(last, setting);
   };
   const IdReading open{ IdKind::None, 0 };
   const IdReading pic{ IdKind::Slot, 9 };
   CHECK(vpp(true, open, open, true));
   CHECK(vpp(true, pic, pic, false));
   // Unknown board revision, pin 16 open, setting on
   CHECK_FALSE(vpp(false, open, open, true));
   CHECK_FALSE(vpp(false, pic, pic, false));
   // The ADC fails: the old reading (no adapter) does not allow VPP
   CHECK_FALSE(vpp(true, std::nullopt, open, true));
}

TEST_CASE("The kind codes of ID_DAP_Vendor4") {
   CHECK(board::idKindCode(IdKind::None) == 0);
   CHECK(board::idKindCode(IdKind::Slot) == 1);
   CHECK(board::idKindCode(IdKind::Fault) == 2);
   CHECK(board::idKindCode(IdKind::Unknown) == 3);
}
