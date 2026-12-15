// SPDX-License-Identifier: GPL-3.0-or-later
// The USB side of SWIM (mupp-swim-tests: MUPP_WITH_SWIM and
// MUPP_CMSIS_DAP_SWIM): the descriptors of the swim personality, the
// interface layout of the cmsis-dap personality with the ST-Link interface,
// and the ST-Link function on the fake controller with the processor on the
// mock STM8 target.

#include "personality/Personality.h"
#include "protocol/stlink/StLinkSwimProcessor.h"
#include "swim/SwimEngine.h"
#include "usb/CmsisDapDescriptors.h"
#include "usb/StLinkSwimDescriptors.h"
#include "usb/StLinkSwimFunction.h"

#include "MockSwimTarget.h"

#include <FakeDeviceController.h>
#include <doctest/doctest.h>
#include <usb/Device.h>

#include <cstdint>
#include <vector>

namespace {

using art::usb::test::FakeDeviceController;
using art::usb::test::setupPacket;
using Bytes = std::vector<uint8_t>;

struct Endpoint {
   uint8_t address;
   uint8_t attributes;
   uint16_t size;
};

struct Interface {
   uint8_t number;
   uint8_t interfaceClass;
   std::vector<Endpoint> endpoints;
};

// The interfaces of a configuration descriptor, with their endpoints
template <std::size_t N>
std::vector<Interface> interfacesOf(const std::array<uint8_t, N> &configuration) {
   std::vector<Interface> interfaces;
   for(std::size_t offset = 0; offset < configuration.size(); offset += configuration[offset]) {
      const uint8_t type = configuration[offset + 1];
      if(type == 4) {
         interfaces.push_back({ configuration[offset + 2], configuration[offset + 5], {} });
      } else if(type == 5) {
         REQUIRE_FALSE(interfaces.empty());
         interfaces.back().endpoints.push_back(
         { configuration[offset + 2], configuration[offset + 3],
           static_cast<uint16_t>(configuration[offset + 4] | (configuration[offset + 5] << 8)) });
      }
   }
   return interfaces;
}

std::vector<uint8_t> addressesOf(const Interface &interface) {
   std::vector<uint8_t> addresses;
   for(const Endpoint &endpoint : interface.endpoints) {
      addresses.push_back(endpoint.address);
   }
   return addresses;
}

// The first interfaces of the function subsets of an MS OS 2.0 descriptor
// set
template <std::size_t N>
std::vector<uint8_t> functionSubsetsOf(const std::array<uint8_t, N> &set) {
   std::vector<uint8_t> interfaces;
   for(std::size_t offset = 10; offset < set.size();) {
      const auto length = static_cast<uint16_t>(set[offset] | (set[offset + 1] << 8));
      const auto type = static_cast<uint16_t>(set[offset + 2] | (set[offset + 3] << 8));
      if(type == 0x0002) {
         interfaces.push_back(set[offset + 4]);
      }
      offset += length;
   }
   return interfaces;
}

} // namespace

TEST_CASE("SWIM build: the swim personality is in the image with code 3") {
   CHECK(personality::toCode(personality::Personality::Swim) == 3);
   CHECK(personality::has(personality::Personality::Swim));
   CHECK(personality::fromCode(3) == personality::Personality::Swim);
}

TEST_CASE("Swim personality: the ST-Link interface 0 and the serial port") {
   using namespace usb::stlink;
   CHECK(deviceDescriptor[2] == 0x01);
   CHECK(deviceDescriptor[3] == 0x02);
   CHECK((deviceDescriptor[8] | (deviceDescriptor[9] << 8)) == 0x1209);
   CHECK((deviceDescriptor[10] | (deviceDescriptor[11] << 8)) == 0x0002);

   const auto interfaces = interfacesOf(configurationDescriptor);
   REQUIRE(interfaces.size() == 3);
   CHECK(interfaces[0].number == 0);
   CHECK(interfaces[0].interfaceClass == 0xFF);
   REQUIRE(interfaces[0].endpoints.size() == 2);
   CHECK(interfaces[0].endpoints[0].address == 0x81);
   CHECK(interfaces[0].endpoints[1].address == 0x02);
   for(const Endpoint &endpoint : interfaces[0].endpoints) {
      CHECK(endpoint.attributes == 0x02);
      CHECK(endpoint.size == 64);
   }
   CHECK(interfaces[1].number == 1);
   CHECK(interfaces[1].interfaceClass == 0x02);
   CHECK(addressesOf(interfaces[1]) == Bytes{ 0x87 });
   CHECK(interfaces[2].number == 2);
   CHECK(addressesOf(interfaces[2]) == Bytes{ 0x04, 0x84 });
   CHECK(endpointCount == 8);
   CHECK(functionSubsetsOf(msOs20DescriptorSet) == Bytes{ 0 });
}

TEST_CASE("CMSIS-DAP with SWIM: ST-Link 0, CMSIS-DAP v2 1, CDC 2-3, HID 4") {
   using namespace usb::dap;
   CHECK(hasSwim);
   for(const uint16_t size : { packetSize, highSpeedPacketSize }) {
      CAPTURE(size);
      const auto interfaces = interfacesOf(makeConfiguration(size, usb::cdcNotificationInterval));
      REQUIRE(interfaces.size() == (hasHid ? 5 : 4));
      CHECK(interfaces[0].number == 0);
      CHECK(interfaces[0].interfaceClass == 0xFF);
      CHECK(addressesOf(interfaces[0]) == Bytes{ 0x81, 0x02 });
      for(const Endpoint &endpoint : interfaces[0].endpoints) {
         CHECK(endpoint.size == size);
      }
      CHECK(interfaces[1].number == 1);
      CHECK(interfaces[1].interfaceClass == 0xFF);
      CHECK(addressesOf(interfaces[1]) == (hasSwo ? Bytes{ 0x03, 0x82, 0x86 } : Bytes{ 0x03, 0x82 }));
      CHECK(interfaces[2].number == 2);
      CHECK(addressesOf(interfaces[2]) == Bytes{ 0x87 });
      CHECK(interfaces[3].number == 3);
      CHECK(addressesOf(interfaces[3]) == Bytes{ 0x04, 0x84 });
      if(hasHid) {
         CHECK(interfaces[4].number == 4);
         CHECK(addressesOf(interfaces[4]) == Bytes{ 0x85, 0x05 });
      }
   }
   CHECK(endpointCountOfImage == 8);
   // WinUSB for the ST-Link interface and for CMSIS-DAP v2
   CHECK(functionSubsetsOf(msOs20DescriptorSet) == Bytes{ 0, 1 });
}

namespace {

constexpr uint8_t stlinkOut = usb::stlink::outEndpoint;
constexpr uint8_t stlinkIn = usb::stlink::inEndpoint;

Bytes command(std::initializer_list<uint8_t> head) {
   Bytes packet(stlink::StLinkSwimProcessor::commandSize, 0);
   std::copy(head.begin(), head.end(), packet.begin());
   return packet;
}

// The swim personality on the fake controller: the ST-Link function on the
// processor and the mock STM8 target, and a placeholder for the serial port
class SwimBench {
   public:
   SwimBench()
      : engine(target)
      , port(engine)
      , processor(port, usb::stlink::vendorId, usb::stlink::productId)
      , function(processor)
      , device_(controller_, descriptors_)
      , cdc_(usb::stlink::cdcControlInterface, 2) {
      REQUIRE(device_.addFunction(function));
      REQUIRE(device_.addFunction(cdc_));
      device_.start();
      controller_.busReset();
      control(5, 5);
      control(9, 1);
      REQUIRE(device_.isConfigured());
      controller_.queueEvents(true);
   }

   void control(uint8_t request, uint16_t value) {
      bool ok = false;
      static_cast<void>(controller_.controlOut(setupPacket(0x00, request, value, 0, 0), {}, &ok));
      CHECK(ok);
   }

   // As UsbStack::poll(): the USB events, then the commands and frames,
   // with the USB events after each one
   void mainLoop() {
      controller_.deliverQueuedEvents();
      while(function.poll()) {
         controller_.deliverQueuedEvents();
      }
   }

   // The host sends packets of 64 bytes. False when the endpoint NAKs.
   bool send(const Bytes &data) {
      for(std::size_t offset = 0; offset < data.size(); offset += 64) {
         const std::size_t size = std::min<std::size_t>(64, data.size() - offset);
         if(!controller_.sendOut(stlinkOut, { data.data() + offset, size })) {
            return false;
         }
         controller_.deliverQueuedEvents();
      }
      return true;
   }

   // The host reads length bytes: whole packets, as libusb does
   Bytes read(std::size_t length) {
      Bytes data;
      while(data.size() < length) {
         const auto packet = controller_.takeIn(stlinkIn);
         REQUIRE(packet.has_value());
         REQUIRE_FALSE(packet->empty());
         data.insert(data.end(), packet->begin(), packet->end());
         controller_.deliverQueuedEvents();
      }
      CHECK(data.size() == length);
      return data;
   }

   Bytes transact(const Bytes &packet, std::size_t length) {
      REQUIRE(send(packet));
      mainLoop();
      return read(length);
   }

   FakeDeviceController &controller() {
      return controller_;
   }

   mupptest::MockSwimTarget target;
   swim::SwimEngine<mupptest::MockSwimTarget> engine;
   stlink::EngineSwimPort<mupptest::MockSwimTarget> port;
   stlink::StLinkSwimProcessor processor;
   usb::StLinkSwimFunction function;

   private:
   FakeDeviceController controller_;
   usb::SerialNumber serial_;
   const std::array<art::span<const uint8_t>, usb::stlink::stringCount> strings_{
      usb::desc::asSpan(usb::stlink::languageDescriptor),   usb::desc::asSpan(usb::stlink::manufacturerDescriptor),
      usb::desc::asSpan(usb::stlink::productDescriptor),    serial_.bytes(),
      usb::desc::asSpan(usb::stlink::serialPortDescriptor), usb::desc::asSpan(usb::stlink::interfaceStringDescriptor),
   };
   const art::usb::Descriptors descriptors_{
      .device = usb::desc::asSpan(usb::stlink::deviceDescriptor),
      .configuration = usb::desc::asSpan(usb::stlink::configurationDescriptor),
      .strings = art::span<const art::span<const uint8_t>>(strings_.data(), strings_.size()),
      .bos = usb::desc::asSpan(usb::stlink::bosDescriptor),
   };
   art::usb::Device device_;
   art::usb::Function cdc_;
};

} // namespace

TEST_CASE("ST-Link function: an OpenOCD session over USB") {
   SwimBench bench;
   CHECK(bench.transact(command({ 0xf1 }), 6) == Bytes{ 0x20, 0x07, 0x09, 0x12, 0x02, 0x00 });
   CHECK(bench.transact(command({ 0xf5 }), 2) == Bytes{ 0x00, 0x00 });
   REQUIRE(bench.send(command({ 0xf4, 0x00 })));
   bench.mainLoop();
   REQUIRE(bench.send(command({ 0xf4, 0x04 })));
   bench.mainLoop();
   CHECK(bench.transact(command({ 0xf4, 0x09 }), 4) == Bytes{ 0, 0, 0, 0 });
   CHECK(bench.target.active);

   SUBCASE("READMEM of 6144 bytes: busy while the frames run, then READBUF without a ZLP") {
      Bytes readMem = command({ 0xf4, 0x0b, 0x18, 0x00, 0x00, 0x00, 0x80, 0x00 });
      REQUIRE(bench.send(readMem));
      // READSTATUS while the frames run: one frame between the events
      bench.controller().deliverQueuedEvents();
      REQUIRE(bench.function.poll());
      REQUIRE(bench.function.poll());
      REQUIRE(bench.send(command({ 0xf4, 0x09 })));
      REQUIRE(bench.function.poll());
      const Bytes busy = bench.read(4);
      CHECK(busy[0] == 0x01);
      CHECK((busy[1] | (busy[2] << 8)) == 128);
      bench.mainLoop();
      CHECK(bench.transact(command({ 0xf4, 0x09 }), 4) == Bytes{ 0x00, 0x00, 0x18, 0x00 });

      const Bytes data = bench.transact(command({ 0xf4, 0x0c }), 6144);
      CHECK(data[0] == bench.target.read(0x8000));
      CHECK(data[6143] == bench.target.read(0x8000 + 6143));
      // No ZLP after 96 full packets
      CHECK_FALSE(bench.controller().takeIn(stlinkIn).has_value());
   }

   SUBCASE("WRITEMEM with a data phase in packets of 64 bytes") {
      Bytes writeMem = command({ 0xf4, 0x0a, 0x00, 0x64, 0x00, 0x00, 0x10, 0x00 });
      Bytes data(100);
      for(std::size_t i = 0; i < data.size(); ++i) {
         data[i] = static_cast<uint8_t>(i + 1);
      }
      std::copy_n(data.begin(), 8, writeMem.begin() + 8);
      REQUIRE(bench.send(writeMem));
      bench.mainLoop();
      REQUIRE(bench.send(Bytes(data.begin() + 8, data.end())));
      bench.mainLoop();
      CHECK(bench.transact(command({ 0xf4, 0x09 }), 4) == Bytes{ 0x00, 0x64, 0x00, 0x00 });
      for(std::size_t i = 0; i < data.size(); ++i) {
         CHECK(bench.target.read(0x1000 + static_cast<uint32_t>(i)) == data[i]);
      }
   }

   SUBCASE("A bus reset leaves the SWIM mode") {
      CHECK(bench.processor.mode() == stlink::mode::swim);
      bench.controller().busReset();
      bench.mainLoop();
      CHECK(bench.processor.mode() == stlink::mode::idle);
      CHECK(bench.target.finiCalls == 1);
   }
}
