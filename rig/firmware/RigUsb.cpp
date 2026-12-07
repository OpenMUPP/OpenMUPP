// SPDX-License-Identifier: GPL-3.0-or-later

#include "firmware/RigUsb.h"

#include "Hardware.h"
#include "Version.h"

#include <array>
#include <cmsis_device.h>
#include <peripherals/Uid.h>
#include <usb/DescriptorBuilder.h>
#include <utils/Timekeeping.h>

namespace rig {

namespace {

namespace desc = art::usb::descriptor;

// The pid.codes test IDs. The rig has its own ID. The DUT test image keeps the
// ID of the probe images. The host program finds each by its ID and its
// product string.
constexpr uint16_t vendorId = 0x1209;
constexpr uint16_t rigProductId = 0x0003;
constexpr uint16_t dutProductId = 0x0001;
constexpr uint16_t maxPowerMilliamps = 100;

constexpr uint8_t controlInterface = 0;
constexpr uint8_t dataInterface = 1;
constexpr uint8_t notificationEndpoint = 0x81;
constexpr uint16_t notificationPacketSize = 16;
constexpr uint8_t dataOutEndpoint = 0x02;
constexpr uint8_t dataInEndpoint = 0x82;
constexpr uint8_t endpointCount = 3;

enum StringIndex : uint8_t { stringLanguages = 0, stringManufacturer, stringProduct, stringSerialNumber, stringCount };

constexpr uint8_t toBcd(uint32_t value) {
   return static_cast<uint8_t>(((value / 10) % 10) << 4 | (value % 10));
}

// Miscellaneous/common/IAD: Windows binds its CDC driver to the pair
constexpr desc::DeviceFields makeDeviceFields(uint16_t productId) {
   return {
      .bDeviceClass = desc::classcode::kMiscellaneous,
      .bDeviceSubClass = desc::classcode::kMiscellaneousSubclassCommon,
      .bDeviceProtocol = desc::classcode::kMiscellaneousProtocolIad,
      .idVendor = vendorId,
      .idProduct = productId,
      .bcdDevice = static_cast<uint16_t>(toBcd(VERSION_MAJOR) << 8 | toBcd(VERSION_MINOR)),
      .iManufacturer = stringManufacturer,
      .iProduct = stringProduct,
      .iSerialNumber = stringSerialNumber,
   };
}

constexpr auto makeConfiguration(uint16_t bulkPacketSize, uint8_t notificationInterval) {
   return desc::configuration(
   desc::ConfigurationFields{ .maxPowerMilliamps = maxPowerMilliamps },
   desc::interfaceAssociation(controlInterface, 2, desc::classcode::kCdc, desc::cdc::kSubclassAcm, 0, 0),
   desc::interfaceDescriptor(
   desc::InterfaceFields{ controlInterface, 0, desc::classcode::kCdc, desc::cdc::kSubclassAcm, 0, 0 }, desc::cdcHeader(),
   desc::cdcCallManagement(0, dataInterface), desc::cdcAcm(), desc::cdcUnion(controlInterface, dataInterface),
   desc::endpoint(notificationEndpoint, art::usb::EndpointType::Interrupt, notificationPacketSize, notificationInterval)),
   desc::interfaceDescriptor(desc::InterfaceFields{ dataInterface, 0, desc::classcode::kCdcData, 0, 0, 0 },
                             desc::endpoint(dataOutEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize),
                             desc::endpoint(dataInEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize)));
}

// bInterval: 16 ms at full speed, 2^(8-1) microframes (16 ms) at high speed
constexpr auto rigDeviceDescriptor = desc::device(makeDeviceFields(rigProductId));
constexpr auto dutDeviceDescriptor = desc::device(makeDeviceFields(dutProductId));
// idProduct is at offset 10 of the device descriptor
static_assert(rigDeviceDescriptor[10] == 0x03 && rigDeviceDescriptor[11] == 0x00);
static_assert(dutDeviceDescriptor[10] == 0x01 && dutDeviceDescriptor[11] == 0x00);
constexpr auto configurationDescriptor = makeConfiguration(art::usb::CdcAcmFunctionBase::kDataPacketSize, 16);
constexpr auto highSpeedConfigurationDescriptor = makeConfiguration(art::usb::CdcAcmFunctionBase::kHighSpeedDataPacketSize, 8);
constexpr auto deviceQualifierDescriptor = desc::deviceQualifier(makeDeviceFields(rigProductId));
constexpr auto languageDescriptor = desc::languages(desc::kLanguageEnglishUs);
constexpr auto manufacturerDescriptor = desc::stringDescriptor(u"OpenMUPP");
constexpr auto rigProductDescriptor = desc::stringDescriptor(u"OpenMUPP test rig");
constexpr auto dutProductDescriptor = desc::stringDescriptor(u"OpenMUPP DUT test image");

constexpr std::size_t uidBytes = 12;
static_assert(hw::Uid::SizeBytes == uidBytes);
desc::SerialNumber<uidBytes> serialNumber;

// The constructor sets the product string of the role
std::array<art::span<const uint8_t>, stringCount> strings{
   desc::asSpan(languageDescriptor),
   desc::asSpan(manufacturerDescriptor),
   desc::asSpan(rigProductDescriptor),
   serialNumber.bytes(),
};

// The roles differ in the device descriptor (the product ID); the constructor sets the product string.
// Constant initialization: the global RigUsb copies the descriptors before any dynamic initializer runs.
template <typename Device>
constexpr art::usb::Descriptors makeDescriptors(const Device &device) {
   return {
      .device = desc::asSpan(device),
      .configuration = desc::asSpan(configurationDescriptor),
      .strings = art::span<const art::span<const uint8_t>>(strings.data(), strings.size()),
      .bos = {},
      .highSpeedConfiguration = desc::asSpan(highSpeedConfigurationDescriptor),
      .deviceQualifier = desc::asSpan(deviceQualifierDescriptor),
   };
}

constinit const art::usb::Descriptors rigDescriptors = makeDescriptors(rigDeviceDescriptor);
constinit const art::usb::Descriptors dutDescriptors = makeDescriptors(dutDeviceDescriptor);

const art::usb::Descriptors &descriptorsFor(protocol::Endpoint role) {
   return role == protocol::Endpoint::Dut ? dutDescriptors : rigDescriptors;
}

constexpr art::usb::CdcAcmEndpoints endpoints{
   .notification = notificationEndpoint,
   .notificationMaxPacketSize = notificationPacketSize,
   .dataOut = dataOutEndpoint,
   .dataIn = dataInEndpoint,
};

} // namespace

RigUsb::RigUsb(protocol::Endpoint role)
   : hardware_(endpointCount, hw::UsbDevice::Speed::High)
   , controller_(hardware_, events_)
   , device_(controller_, descriptorsFor(role))
   , serial_(controlInterface, endpoints) {
   if(role == protocol::Endpoint::Dut) {
      strings[stringProduct] = desc::asSpan(dutProductDescriptor);
   }
   // Fails only for an interface range that does not fit the device
   static_cast<void>(device_.addFunction(serial_));
}

void RigUsb::start() {
   std::array<uint8_t, uidBytes> uid{};
   hw::Uid::read(uid);
   serialNumber.set(uid);
   // Before begin(), which enables the interrupt
   NVIC_SetPriority(USBHS_IRQn, hardware::usbIrqPriority);
   controller_.begin();
   device_.start();
}

bool RigUsb::write(std::span<const uint8_t> data) {
   if(serial_.writeAvailable() < data.size()) {
      return false;
   }
   return serial_.write(art::span<const uint8_t>(data.data(), data.size())) == data.size();
}

std::size_t RigUsb::read(std::span<uint8_t> buffer) {
   return serial_.read(art::span<uint8_t>(buffer.data(), buffer.size()));
}

void RigUsb::poll() {
   controller_.poll();
}

uint32_t RigUsb::nowMs() {
   // One SysTick is 1 ms (src/initialize_hardware.cpp)
   return static_cast<uint32_t>(getUptimeTicks());
}

} // namespace rig
