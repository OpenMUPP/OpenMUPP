// SPDX-License-Identifier: GPL-3.0-or-later
// ID_DAP_Vendor7 of the CMSIS-DAP processor (DapProcessor.h): the JTAG wire
// mode, on a JtagModePort (jtag/JtagModePort.h) with two fake ports.

#include "CmsisDapBench.h"
#include "jtag/JtagModePort.h"
#include "protocol/TargetPinOwner.h"
#include "protocol/cmsisdap/DapProcessor.h"

#include <doctest/doctest.h>

#include <cstdint>
#include <string>
#include <vector>

namespace {

using Bytes = std::vector<uint8_t>;
using Calls = std::vector<std::string>;
using cmsisdap::JtagWireMode;

// Records init() and fini(). shift() fills TDO with tdoFill.
class FakePort final : public protocol::JtagPort {
   public:
   void init() override {
      calls.emplace_back("init");
   }
   void fini() override {
      calls.emplace_back("fini");
   }
   bool setSpeed(uint32_t /*kHz*/) override {
      return true;
   }
   bool shift(uint32_t /*bitCount*/, art::span<const uint8_t>, art::span<const uint8_t>, art::span<uint8_t> tdo) override {
      for(auto &byte : tdo) {
         byte = tdoFill;
      }
      return true;
   }

   Calls calls;
   uint8_t tdoFill{ 0 };
};

// The JtagWire of main.cpp, with the stored mode in a variable
class FakeJtagWire final : public cmsisdap::JtagWire {
   public:
   explicit FakeJtagWire(jtag::JtagModePort &port)
      : port_(port) {
   }
   void setMode(JtagWireMode mode) override {
      port_.setMode(static_cast<jtag::WireMode>(mode));
   }
   bool storeMode(JtagWireMode mode) override {
      ++stores;
      if(failStore) {
         return false;
      }
      stored = mode;
      return true;
   }
   [[nodiscard]] JtagWireMode storedMode() const override {
      return stored;
   }
   [[nodiscard]] JtagWireMode mode() const override {
      return static_cast<JtagWireMode>(port_.mode());
   }
   [[nodiscard]] std::optional<JtagWireMode> wire() const override {
      const auto wire = port_.wire();
      return wire ? std::optional{ static_cast<JtagWireMode>(*wire) } : std::nullopt;
   }

   JtagWireMode stored{ JtagWireMode::FourWire };
   int stores{ 0 };
   bool failStore{ false };

   private:
   jtag::JtagModePort &port_;
};

Bytes run(cmsisdap::Processor &dap, const Bytes &request) {
   REQUIRE(dap.canSubmit());
   dap.submit(request);
   dap.run();
   REQUIRE(dap.hasResponse());
   const auto span = dap.response();
   Bytes response(span.begin(), span.end());
   dap.popResponse();
   return response;
}

struct Dap {
   Dap()
      : info(mupptest::dapTestInfo())
      , dap(swd, gpio, platform, info, &port) {
      dap.setJtagWire(wire);
   }

   Bytes run(const Bytes &request) {
      return ::run(dap, request);
   }

   mupptest::FakeDapSwd swd;
   mupptest::FakeDapGpio gpio;
   mupptest::FakeDapPlatform platform;
   cmsisdap::DeviceInfo info;
   FakePort fourWire;
   FakePort cJtag;
   jtag::JtagModePort port{ fourWire, cJtag };
   FakeJtagWire wire{ port };
   cmsisdap::BulkProcessor dap;
};

constexpr uint8_t vendor7 = 0x87;
constexpr uint8_t ok = 0x00;
constexpr uint8_t error = 0xFF;
constexpr uint8_t readMode = 0x7F;
constexpr uint8_t store = 0x80;
constexpr uint8_t unknown = 0xFF;
// DAP_JTAG_Sequence: one bit, TMS 0. It starts the JTAG port.
const Bytes jtagSequence{ 0x14, 0x01, 0x01, 0x00 };

} // namespace

TEST_CASE("JTAG wire: read, cJTAG, auto, 4-wire") {
   Dap d;
   CHECK(d.run({ vendor7, readMode }) == Bytes{ vendor7, ok, 0, 0 });
   CHECK(d.run({ vendor7, 1 }) == Bytes{ vendor7, ok, 1, 1 });
   CHECK(d.port.mode() == jtag::WireMode::CJtag);
   // Auto: the wire is not known before the next port start
   CHECK(d.run({ vendor7, 2 }) == Bytes{ vendor7, ok, 2, unknown });
   CHECK(d.run({ vendor7, readMode }) == Bytes{ vendor7, ok, 2, unknown });
   CHECK(d.run({ vendor7, 0 }) == Bytes{ vendor7, ok, 0, 0 });
   CHECK(d.wire.stores == 0);
   // No port was started
   CHECK(d.fourWire.calls.empty());
   CHECK(d.cJtag.calls.empty());
}

TEST_CASE("JTAG wire: bit 7 stores the mode, mode 3 sets the stored mode") {
   Dap d;
   CHECK(d.run({ vendor7, store | 1 }) == Bytes{ vendor7, ok, 1, 1 });
   CHECK(d.wire.stored == JtagWireMode::CJtag);
   CHECK(d.run({ vendor7, 0 }) == Bytes{ vendor7, ok, 0, 0 });
   CHECK(d.run({ vendor7, 3 }) == Bytes{ vendor7, ok, 1, 1 });
   CHECK(d.wire.stores == 1);
   // The stored mode takes no store flag
   CHECK(d.run({ vendor7, store | 3 }) == Bytes{ vendor7, error, 1, 1 });
   CHECK(d.wire.stores == 1);
}

TEST_CASE("JTAG wire: a failed store still sets the mode") {
   Dap d;
   d.wire.failStore = true;
   CHECK(d.run({ vendor7, store | 2 }) == Bytes{ vendor7, error, 2, unknown });
   CHECK(d.port.mode() == jtag::WireMode::Auto);
   CHECK(d.wire.stored == JtagWireMode::FourWire);
}

TEST_CASE("JTAG wire: another value replies DAP_ERROR with the mode") {
   Dap d;
   CHECK(d.run({ vendor7, 1 }) == Bytes{ vendor7, ok, 1, 1 });
   for(const uint8_t value : { 4, 0x7E, 0x84, 0xFF }) {
      CAPTURE(value);
      CHECK(d.run({ vendor7, value }) == Bytes{ vendor7, error, 1, 1 });
   }
   CHECK(d.wire.stores == 0);
   // No mode byte
   CHECK(d.run({ vendor7 }) == Bytes{ 0xFF });
}

TEST_CASE("JTAG wire: a change restarts the active JTAG port") {
   Dap d;
   CHECK(d.run({ 0x02, 0x02 }) == Bytes{ 0x02, 0x02 });
   CHECK(d.run(jtagSequence) == Bytes{ 0x14, 0x00 });
   REQUIRE(d.fourWire.calls == Calls{ "init" });

   CHECK(d.run({ vendor7, 1 }) == Bytes{ vendor7, ok, 1, 1 });
   CHECK(d.fourWire.calls == Calls{ "init", "fini" });
   CHECK(d.cJtag.calls == Calls{ "init" });
   // The JTAG commands go on, on the cJTAG port
   CHECK(d.run(jtagSequence) == Bytes{ 0x14, 0x00 });
   CHECK(d.dap.connected());

   // Auto restarts the port too, and then knows the wire: a valid IDCODE
   // on the 4-wire port
   d.fourWire.tdoFill = 0xAA;
   CHECK(d.run({ vendor7, 2 }) == Bytes{ vendor7, ok, 2, 0 });
   CHECK(d.cJtag.calls == Calls{ "init", "fini" });
   CHECK(d.fourWire.calls == Calls{ "init", "fini", "init" });

   CHECK(d.run({ 0x03 }) == Bytes{ 0x03, 0x00 });
   CHECK(d.fourWire.calls == Calls{ "init", "fini", "init", "fini" });
   // The result of auto stays after the disconnect
   CHECK(d.run({ vendor7, readMode }) == Bytes{ vendor7, ok, 2, 0 });
}

TEST_CASE("JTAG wire: hostGone sets the stored mode") {
   Dap d;
   d.wire.stored = JtagWireMode::CJtag;
   CHECK(d.run({ vendor7, 0 }) == Bytes{ vendor7, ok, 0, 0 });
   d.dap.hostGone();
   CHECK(d.port.mode() == jtag::WireMode::CJtag);
}

TEST_CASE("JTAG wire: in DAP_ExecuteCommands") {
   Dap d;
   CHECK(d.run({ 0x7F, 2, vendor7, 1, vendor7, readMode }) == Bytes{ 0x7F, 2, vendor7, ok, 1, 1, vendor7, ok, 1, 1 });
}

TEST_CASE("JTAG wire: without a JtagWire the command is invalid") {
   mupptest::FakeDapSwd swd;
   mupptest::FakeDapGpio gpio;
   mupptest::FakeDapPlatform platform;
   const cmsisdap::DeviceInfo info = mupptest::dapTestInfo();
   cmsisdap::BulkProcessor dap(swd, gpio, platform, info);
   CHECK(run(dap, { vendor7, readMode }) == Bytes{ 0xFF });
}

TEST_CASE("JTAG wire: no change while the other processor owns the pins") {
   Dap d;
   cmsisdap::BulkProcessor hid(d.swd, d.gpio, d.platform, d.info, &d.port);
   protocol::TargetPinOwner owner;
   d.dap.sharePins(owner, protocol::PinClient::CmsisDapBulk);
   hid.sharePins(owner, protocol::PinClient::CmsisDapHid);
   d.wire.stored = JtagWireMode::CJtag;

   CHECK(run(hid, { 0x02, 0x02 }) == Bytes{ 0x02, 0x02 });
   REQUIRE(owner.owner() == protocol::PinClient::CmsisDapHid);
   CHECK(d.run({ vendor7, 1 }) == Bytes{ vendor7, error, 0, 0 });
   // The read works
   CHECK(d.run({ vendor7, readMode }) == Bytes{ vendor7, ok, 0, 0 });
   d.dap.hostGone();
   CHECK(d.port.mode() == jtag::WireMode::FourWire);
}
