// SPDX-License-Identifier: GPL-3.0-or-later
// The command handler of the DUT test image (rig/dut/): the signal table of
// OpenMUPP v1, the safe state, and the target supply and VPP with their
// safety rules, on fake hardware.

#include "FakePower.h"
#include "FakeVpp.h"
#include "dut/DutCommands.h"
#include "dut/DutGate.h"
#include "dut/DutHardware.h"
#include "dut/DutSignals.h"

#include <doctest/doctest.h>

#include <algorithm>
#include <array>
#include <cstdint>
#include <iterator>
#include <map>
#include <optional>
#include <string>
#include <vector>

namespace {

using board::Pin;
using board::Port;
using rig::protocol::Code;
using rig::protocol::Endpoint;
using rig::protocol::Frame;
using rig::protocol::PinMode;
using rig::protocol::Signal;
using rig::protocol::Status;

int keyOf(Pin pin) {
   return static_cast<int>(pin.port) * 16 + pin.number;
}

std::string nameOf(Pin pin) {
   return std::string("P") + static_cast<char>('A' + static_cast<int>(pin.port)) + std::to_string(pin.number);
}

// ADC readings of the ID dividers: x = R_ID / (R_ID + 10 kOhm)
constexpr uint16_t idRaw(uint32_t rIdOhm) {
   return static_cast<uint16_t>(rIdOhm * 4095 / (rIdOhm + 10000));
}
constexpr uint16_t boardV1Raw = idRaw(1000);    // board ID slot 1, x = 0.091
constexpr uint16_t rigShieldRaw = idRaw(27000); // adapter ID 12, x = 0.730
constexpr uint16_t hvAvrRaw = idRaw(40000);     // adapter ID 13, x = 0.8

class FakeDutHardware final : public rig::dut::DutHardware {
   public:
   FakeDutHardware() {
      adc[keyOf(Pin{ Port::C, 2 })] = boardV1Raw;
      adc[keyOf(Pin{ Port::B, 1 })] = rigShieldRaw;
   }

   void setMode(Pin pin, PinMode value) override {
      mode[keyOf(pin)] = value;
      events.push_back("mode " + nameOf(pin) + " " + std::to_string(static_cast<int>(value)));
   }
   void write(Pin pin, bool value) override {
      level[keyOf(pin)] = value;
      events.push_back("write " + nameOf(pin) + " " + (value ? "1" : "0"));
   }
   [[nodiscard]] bool read(Pin pin) override {
      const auto it = input.find(keyOf(pin));
      return it != input.end() ? it->second : level[keyOf(pin)];
   }
   [[nodiscard]] std::optional<uint16_t> adcRaw(Pin pin) override {
      const auto it = adc.find(keyOf(pin));
      if(failAdc || it == adc.end()) {
         return std::nullopt;
      }
      return it->second;
   }
   void setLed(rig::protocol::Led led, bool on) override {
      leds[static_cast<std::size_t>(led)] = on;
   }
   void readUid(std::span<uint8_t, rig::dut::uidSize> uid) override {
      for(std::size_t i = 0; i < uid.size(); ++i) {
         uid[i] = static_cast<uint8_t>(0xA0 + i);
      }
   }

   std::optional<PinMode> modeOf(Pin pin) const {
      const auto it = mode.find(keyOf(pin));
      return it == mode.end() ? std::nullopt : std::optional<PinMode>(it->second);
   }
   bool levelOf(Pin pin) {
      return level[keyOf(pin)];
   }

   std::map<int, PinMode> mode;
   std::map<int, bool> level;
   // Levels that the line gives an input pin
   std::map<int, bool> input;
   std::map<int, uint16_t> adc;
   bool failAdc{ false };
   std::array<bool, 3> leds{};
   std::vector<std::string> events;
};

// A switch fault in the settle time of the switch-on
class FaultingDelay final : public protocol::Delay {
   public:
   explicit FaultingDelay(FakePower &power)
      : power_(power) {
   }
   void microseconds(uint16_t) override {
   }
   void milliseconds(uint16_t) override {
      if(faultOnSwitchOn && power_.isOn) {
         power_.fault();
      }
   }
   bool faultOnSwitchOn{ false };

   private:
   FakePower &power_;
};

struct Dut {
   Dut() {
      power.has5vSwitchPin = true;
      targetPower.setTargetGate(targetGate);
   }

   // Sends a request to the DUT and returns its reply
   std::optional<Frame>
   call(Code code, std::vector<uint8_t> payload = {}, Endpoint to = Endpoint::Dut, Endpoint from = Endpoint::Rig) {
      Frame request{ .destination = to,
                     .source = from,
                     .sequence = ++sequence,
                     .code = static_cast<uint8_t>(code),
                     .length = static_cast<uint8_t>(payload.size()) };
      std::copy(payload.begin(), payload.end(), request.payload.begin());
      const auto reply = commands.handle(request);
      if(reply) {
         CHECK(reply->source == Endpoint::Dut);
         CHECK(reply->destination == from);
         CHECK(reply->sequence == sequence);
         CHECK(reply->code == (static_cast<uint8_t>(code) | rig::protocol::replyFlag));
         CHECK(reply->length >= 1);
      }
      return reply;
   }

   Status status(Code code, std::vector<uint8_t> payload = {}) {
      const auto reply = call(code, std::move(payload));
      REQUIRE(reply);
      return static_cast<Status>(reply->payload[0]);
   }

   FakeDutHardware hardware;
   FakePower power;
   FaultingDelay delay{ power };
   rig::dut::DutTargetGate targetGate{ hardware };
   protocol::TargetPower targetPower{ power, delay };
   FakeVppBoard vppBoard;
   rig::dut::DutVppGate vppGate{ hardware };
   protocol::Vpp vpp{ vppBoard, vppBoard, vppGate };
   rig::dut::DutCommands commands{ hardware, targetPower, vpp };
   uint8_t sequence{ 0 };
};

uint8_t byteOf(Signal signal) {
   return static_cast<uint8_t>(signal);
}

} // namespace

TEST_CASE("rig DUT: Ping with any destination, other frames to the DUT only") {
   Dut dut;
   for(const Endpoint to : { Endpoint::Dut, Endpoint::Host, Endpoint::Rig }) {
      const auto reply = dut.call(Code::Ping, {}, to, Endpoint::Host);
      REQUIRE(reply);
      REQUIRE(reply->length == 3);
      CHECK(reply->payload[0] == static_cast<uint8_t>(Status::Ok));
      CHECK(reply->payload[1] == rig::protocol::version);
      CHECK(reply->payload[2] == static_cast<uint8_t>(Endpoint::Dut));
   }
   CHECK_FALSE(dut.call(Code::ReadUid, {}, Endpoint::Rig));
   CHECK_FALSE(dut.call(Code::ReadUid, {}, Endpoint::Host));

   Frame reply{ .destination = Endpoint::Dut, .source = Endpoint::Rig, .code = 0x80, .length = 1 };
   CHECK_FALSE(dut.commands.handle(reply));
}

TEST_CASE("rig DUT: reset makes the pins inputs before the directions go low") {
   Dut dut;
   dut.commands.reset();
   for(const uint8_t j4 : { 4, 6, 10, 13, 15, 17, 18 }) {
      CHECK(dut.hardware.modeOf(rig::dut::signalPin(j4)->pin) == PinMode::Input);
   }
   for(const Signal signal : { Signal::DirOut, Signal::DirSwdio, Signal::UartTxDir, Signal::SrstDrive }) {
      const Pin pin = rig::dut::signalPin(byteOf(signal))->pin;
      CHECK(dut.hardware.modeOf(pin) == PinMode::PushPull);
      CHECK_FALSE(dut.hardware.levelOf(pin));
   }
   // The first direction write comes after the last pin mode
   const auto &events = dut.hardware.events;
   const auto firstWrite = std::find(events.begin(), events.end(), "write PB10 0");
   REQUIRE(firstWrite != events.end());
   CHECK(std::distance(events.begin(), firstWrite) == 7);
   // The output level before the output mode: no glitch high
   CHECK(*(firstWrite + 1) == "mode PB10 1");
   CHECK_FALSE(dut.targetPower.isOn());
   CHECK_FALSE(dut.vpp.isOn());
}

TEST_CASE("rig DUT: the signal table of OpenMUPP v1") {
   using rig::dut::Access;
   struct Expect {
      uint8_t signal;
      Pin pin;
      Access access;
   };
   const std::array<Expect, 21> table{ {
   { 4, { Port::C, 11 }, Access::Shifted },
   { 6, { Port::B, 13 }, Access::Shifted },
   { 8, { Port::B, 14 }, Access::Input },
   { 10, { Port::B, 15 }, Access::Shifted },
   { 11, { Port::A, 8 }, Access::Input },
   { 13, { Port::A, 6 }, Access::Shifted },
   { 14, { Port::A, 7 }, Access::Input },
   { 15, { Port::B, 9 }, Access::Shifted },
   { 17, { Port::A, 2 }, Access::Shifted },
   { 18, { Port::A, 0 }, Access::Shifted },
   { byteOf(Signal::DirOut), { Port::B, 10 }, Access::Output },
   { byteOf(Signal::DirSwdio), { Port::C, 3 }, Access::Output },
   { byteOf(Signal::UartTxDir), { Port::C, 9 }, Access::Output },
   { byteOf(Signal::TckReadBack), { Port::C, 6 }, Access::Input },
   { byteOf(Signal::TdiReadBack), { Port::C, 7 }, Access::Input },
   { byteOf(Signal::Aux1ReadBack), { Port::C, 8 }, Access::Input },
   { byteOf(Signal::SrstSense), { Port::B, 11 }, Access::Input },
   { byteOf(Signal::SrstDrive), { Port::B, 12 }, Access::Output },
   { byteOf(Signal::Fault3v3), { Port::A, 11 }, Access::Input },
   { byteOf(Signal::Fault5v), { Port::A, 12 }, Access::Input },
   { byteOf(Signal::Key), { Port::B, 3 }, Access::Input },
   } };
   for(const auto &expect : table) {
      CAPTURE(static_cast<int>(expect.signal));
      const auto pin = rig::dut::signalPin(expect.signal);
      REQUIRE(pin);
      CHECK(pin->pin == expect.pin);
      CHECK(pin->access == expect.access);
   }
   // No MCU pin: VTREF, pin 2, GND, nRESET (Q1 and its read-back are board
   // signals), the adapter ID (an ADC channel), VPP, and unknown values
   for(const uint8_t signal : { 0, 1, 2, 3, 5, 7, 9, 12, 16, 19, 20, 21, 0x3F, 0x4B, 0xFF }) {
      CAPTURE(static_cast<int>(signal));
      CHECK_FALSE(rig::dut::signalPin(signal));
   }
}

TEST_CASE("rig DUT: SetPin, SetPinMode and ReadPin") {
   Dut dut;
   dut.commands.reset();

   SUBCASE("a shifted J4 line: level, mode and read") {
      CHECK(dut.status(Code::SetPin, { 6, 1 }) == Status::Ok);
      CHECK(dut.status(Code::SetPinMode, { 6, 1 }) == Status::Ok);
      CHECK(dut.hardware.levelOf({ Port::B, 13 }));
      CHECK(dut.hardware.modeOf({ Port::B, 13 }) == PinMode::PushPull);
      CHECK(dut.status(Code::SetPinMode, { 6, 2 }) == Status::Ok);
      CHECK(dut.hardware.modeOf({ Port::B, 13 }) == PinMode::OpenDrain);
      CHECK(dut.status(Code::SetPinMode, { 6, 0 }) == Status::Ok);
      CHECK(dut.hardware.modeOf({ Port::B, 13 }) == PinMode::Input);
      CHECK(dut.status(Code::SetPinMode, { 6, 3 }) == Status::BadArgument);
      CHECK(dut.status(Code::SetPin, { 6, 2 }) == Status::BadArgument);
   }

   SUBCASE("ReadPin gives the pin level") {
      dut.hardware.input[keyOf({ Port::A, 8 })] = true;
      auto reply = dut.call(Code::ReadPin, { 11 });
      REQUIRE(reply);
      REQUIRE(reply->length == 2);
      CHECK(reply->payload[0] == static_cast<uint8_t>(Status::Ok));
      CHECK(reply->payload[1] == 1);
      dut.hardware.input[keyOf({ Port::C, 6 })] = false;
      reply = dut.call(Code::ReadPin, { byteOf(Signal::TckReadBack) });
      REQUIRE(reply);
      CHECK(reply->payload[1] == 0);
   }

   SUBCASE("read-only signals refuse SetPin and SetPinMode") {
      // The fixed shifter U4 drives these MCU pins
      for(const uint8_t signal : { uint8_t{ 8 }, uint8_t{ 11 }, uint8_t{ 14 }, byteOf(Signal::TckReadBack),
                                   byteOf(Signal::SrstSense), byteOf(Signal::Fault3v3), byteOf(Signal::Key) }) {
         CAPTURE(static_cast<int>(signal));
         const auto modes = dut.hardware.mode;
         CHECK(dut.status(Code::SetPinMode, { signal, 1 }) == Status::BadArgument);
         CHECK(dut.status(Code::SetPin, { signal, 1 }) == Status::BadArgument);
         CHECK(dut.status(Code::ReadPin, { signal }) == Status::Ok);
         CHECK(dut.hardware.mode == modes);
      }
   }

   SUBCASE("the directions and the nRESET drive: SetPin only") {
      CHECK(dut.status(Code::SetPin, { byteOf(Signal::SrstDrive), 1 }) == Status::Ok);
      CHECK(dut.hardware.levelOf({ Port::B, 12 }));
      CHECK(dut.status(Code::SetPin, { byteOf(Signal::DirOut), 1 }) == Status::Ok);
      CHECK(dut.hardware.levelOf({ Port::B, 10 }));
      CHECK(dut.status(Code::SetPinMode, { byteOf(Signal::DirOut), 0 }) == Status::BadArgument);
      CHECK(dut.hardware.modeOf({ Port::B, 10 }) == PinMode::PushPull);
   }

   SUBCASE("J4 pins without an MCU pin") {
      for(const uint8_t signal : { 1, 12, 16, 19 }) {
         CAPTURE(static_cast<int>(signal));
         CHECK(dut.status(Code::SetPin, { signal, 0 }) == Status::BadArgument);
         CHECK(dut.status(Code::SetPinMode, { signal, 0 }) == Status::BadArgument);
         CHECK(dut.status(Code::ReadPin, { signal }) == Status::BadArgument);
      }
   }

   SUBCASE("wrong lengths and unknown codes") {
      CHECK(dut.status(Code::SetPin, { 6 }) == Status::BadLength);
      CHECK(dut.status(Code::SetPinMode, { 6, 1, 0 }) == Status::BadLength);
      CHECK(dut.status(Code::ReadPin, {}) == Status::BadLength);
      CHECK(dut.status(Code::Ping, { 0 }) == Status::BadLength);
      CHECK(dut.status(Code::UartSend, { 0x55 }) == Status::UnknownCode);
      CHECK(dut.status(Code::Log, {}) == Status::UnknownCode);
      CHECK(dut.status(static_cast<Code>(0x7F), {}) == Status::UnknownCode);
   }
}

TEST_CASE("rig DUT: ReadAdc") {
   Dut dut;
   const auto read = [&dut](uint8_t channel) -> std::optional<uint16_t> {
      const auto reply = dut.call(Code::ReadAdc, { channel });
      REQUIRE(reply);
      if(reply->payload[0] != static_cast<uint8_t>(Status::Ok)) {
         return std::nullopt;
      }
      REQUIRE(reply->length == 3);
      return static_cast<uint16_t>(reply->payload[1] | (reply->payload[2] << 8));
   };
   // VTREF and +5V: divider 2
   dut.hardware.adc[keyOf({ Port::B, 0 })] = 2048;
   dut.hardware.adc[keyOf({ Port::C, 0 })] = 3102;
   // VPP_SENSE and VPP_SENSE2: 100k / 27k
   dut.hardware.adc[keyOf({ Port::A, 4 })] = 1315;
   dut.hardware.adc[keyOf({ Port::C, 1 })] = 4095;
   CHECK(read(0) == 3301);
   CHECK(read(1) == board::vrefMillivolts(3102, 2));
   CHECK(read(2) == 4985);
   CHECK(read(3) == 15522);
   // The ID pins: mV at the pin
   CHECK(read(4) == board::vrefMillivolts(rigShieldRaw, 1));
   CHECK(read(5) == board::vrefMillivolts(boardV1Raw, 1));
   CHECK(dut.status(Code::ReadAdc, { 6 }) == Status::BadArgument);
   CHECK(dut.status(Code::ReadAdc, {}) == Status::BadLength);
   dut.hardware.failAdc = true;
   CHECK(dut.status(Code::ReadAdc, { 0 }) == Status::Failed);
}

TEST_CASE("rig DUT: SetSupply keeps the rules of the target supply") {
   Dut dut;
   using protocol::Supply;

   SUBCASE("3.3 V, 5 V and off") {
      CHECK(dut.status(Code::SetSupply, { 1 }) == Status::Ok);
      CHECK(dut.power.selected == Supply::V3v3);
      CHECK(dut.status(Code::SetSupply, { 2 }) == Status::Ok);
      CHECK(dut.power.selected == Supply::V5);
      // The change goes through off
      CHECK(dut.power.selections == std::vector<Supply>{ Supply::V3v3, Supply::Off, Supply::V5 });
      CHECK(dut.status(Code::SetSupply, { 0 }) == Status::Ok);
      CHECK_FALSE(dut.power.isOn);
      CHECK(dut.status(Code::SetSupply, { 3 }) == Status::BadArgument);
      CHECK(dut.status(Code::SetSupply, {}) == Status::BadLength);
   }

   SUBCASE("a target with its own supply") {
      dut.power.externalMv = 3300;
      CHECK(dut.status(Code::SetSupply, { 1 }) == Status::Refused);
      CHECK_FALSE(dut.power.isOn);
   }

   SUBCASE("an unknown board ID or an adapter fault") {
      dut.hardware.adc[keyOf({ Port::C, 2 })] = idRaw(15000);
      CHECK(dut.status(Code::SetSupply, { 1 }) == Status::Refused);
      dut.hardware.adc[keyOf({ Port::C, 2 })] = boardV1Raw;
      dut.hardware.adc[keyOf({ Port::B, 1 })] = 0;
      CHECK(dut.status(Code::SetSupply, { 1 }) == Status::Refused);
      dut.hardware.failAdc = true;
      CHECK(dut.status(Code::SetSupply, { 1 }) == Status::Refused);
      CHECK(dut.power.switches.empty());
   }

   SUBCASE("an overload: the rail does not come up") {
      dut.power.loadedMv = 500;
      CHECK(dut.status(Code::SetSupply, { 1 }) == Status::Refused);
      CHECK_FALSE(dut.power.isOn);
   }

   SUBCASE("a switch fault during the switch-on") {
      dut.delay.faultOnSwitchOn = true;
      CHECK(dut.status(Code::SetSupply, { 1 }) == Status::Failed);
      CHECK_FALSE(dut.power.isOn);
      CHECK_FALSE(dut.targetPower.isOn());
      // A fault before the command does not fail the next one
      dut.delay.faultOnSwitchOn = false;
      dut.power.fault();
      CHECK(dut.status(Code::SetSupply, { 1 }) == Status::Ok);
   }
}

TEST_CASE("rig DUT: SetVpp keeps the VPP gate") {
   Dut dut;
   const auto setVpp = [&dut](uint16_t mv) {
      return dut.status(Code::SetVpp, { static_cast<uint8_t>(mv), static_cast<uint8_t>(mv >> 8) });
   };

   SUBCASE("the rig shield (adapter ID 12) does not allow VPP") {
      CHECK(setVpp(12000) == Status::Refused);
      CHECK_FALSE(dut.vpp.isOn());
      CHECK_FALSE(dut.vppBoard.on);
      CHECK_FALSE(dut.vppBoard.enable);
   }

   SUBCASE("a high-voltage adapter: on, the adapter limit, off") {
      dut.hardware.adc[keyOf({ Port::B, 1 })] = hvAvrRaw;
      CHECK(setVpp(12000) == Status::Ok);
      CHECK(dut.vpp.level() == 12000);
      CHECK(dut.vppBoard.on);
      // Adapter ID 13: 12.5 V at most
      CHECK(setVpp(13000) == Status::Refused);
      CHECK(setVpp(0) == Status::Ok);
      CHECK_FALSE(dut.vpp.isOn());
      CHECK_FALSE(dut.vppBoard.on);
      CHECK(setVpp(1000) == Status::Refused);
   }

   SUBCASE("a short on pin 19") {
      dut.hardware.adc[keyOf({ Port::B, 1 })] = hvAvrRaw;
      dut.vppBoard.shortedPin = true;
      CHECK(setVpp(12000) == Status::Failed);
      CHECK_FALSE(dut.vpp.isOn());
      CHECK_FALSE(dut.vppBoard.on);
   }

   SUBCASE("an unknown board ID") {
      dut.hardware.adc[keyOf({ Port::B, 1 })] = hvAvrRaw;
      dut.hardware.adc[keyOf({ Port::C, 2 })] = idRaw(15000);
      CHECK(setVpp(12000) == Status::Refused);
   }

   CHECK(dut.status(Code::SetVpp, { 0 }) == Status::BadLength);
}

TEST_CASE("rig DUT: SetLed and ReadUid") {
   Dut dut;
   CHECK(dut.status(Code::SetLed, { 1, 1 }) == Status::Ok);
   CHECK(dut.hardware.leds == std::array<bool, 3>{ false, true, false });
   CHECK(dut.status(Code::SetLed, { 3, 1 }) == Status::BadArgument);
   CHECK(dut.status(Code::SetLed, { 0, 2 }) == Status::BadArgument);
   CHECK(dut.status(Code::SetLed, { 0 }) == Status::BadLength);

   const auto reply = dut.call(Code::ReadUid);
   REQUIRE(reply);
   REQUIRE(reply->length == 13);
   CHECK(reply->payload[0] == static_cast<uint8_t>(Status::Ok));
   CHECK(reply->payload[1] == 0xA0);
   CHECK(reply->payload[12] == 0xAB);
}
