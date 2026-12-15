// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// USB identity and descriptors of the ST-Link interface in SWIM mode
// (docs/swim.md, "USB interface of the probe"), and of the swim personality.
//
// The ST-Link interface: vendor class 0xFF, bulk IN 0x81 and bulk OUT 0x02,
// the endpoints of the ST-Link/V2. OpenOCD and stm8flash claim interface 0
// and use these endpoint numbers without a look at the descriptors. Thus
// the interface is interface 0 in each image. The packet size is 64 bytes
// (512 bytes in the high-speed configuration of the cmsis-dap personality,
// usb/CmsisDapDescriptors.h).
//
// The swim personality (MUPP_WITH_SWIM), a full-speed device:
//
//   Interface 0     the ST-Link interface
//   Interfaces 1-2  CDC-ACM with IAD: notification 0x87, bulk OUT 0x04,
//                   bulk IN 0x84. The notification endpoint is 0x87, as in
//                   the cmsis-dap personality with SWIM: 0x81 is the
//                   ST-Link IN endpoint.
//
// Windows binds WinUSB to interface 0 through the MS OS 2.0 descriptors, as
// in the cmsis-dap personality.
//
// With MUPP_SWIM_ST_USB_ID, the ID of the ST-Link/V2 (0483:3748), for
// personal use only: one interface, no serial port, no BOS. The ST-Link/V2
// is not a composite device, and the ST Windows driver binds to the device.
// The own ID is the pid.codes test ID 1209:0002 until the project has its
// own product ID. 1209:0001 is the ID of the other personalities, so a host
// configuration tells the swim personality from them by the ID.
//
// Hardware-independent: the host unit tests check the descriptors.

#include "usb/UsbDescriptors.h"

#include <cstdint>
#include <usb/DescriptorBuilder.h>
#include <usb/MsOs20.h>

namespace usb::stlink {

#if defined(MUPP_SWIM_ST_USB_ID)
inline constexpr uint16_t vendorId = 0x0483;
inline constexpr uint16_t productId = 0x3748;
inline constexpr bool hasSerialPort = false;
#else
inline constexpr uint16_t vendorId = 0x1209;
inline constexpr uint16_t productId = 0x0002;
inline constexpr bool hasSerialPort = true;
#endif

// The ST-Link interface, in the swim personality and in the cmsis-dap
// personality with MUPP_CMSIS_DAP_SWIM
inline constexpr uint8_t stlinkInterface = 0;
inline constexpr uint8_t inEndpoint = 0x81;
inline constexpr uint8_t outEndpoint = 0x02;
inline constexpr uint16_t packetSize = 64;
inline constexpr uint16_t highSpeedPacketSize = 512;

// The CDC-ACM endpoints of the images with the ST-Link interface
inline constexpr uint8_t cdcNotificationEndpoint = 0x87;
inline constexpr uint8_t cdcControlInterface = 1;
inline constexpr uint8_t cdcDataInterface = 2;

// The device interface GUID of the ST-Link interface (WinUSB)
inline constexpr char16_t interfaceGuid[] = u"{E1343BE3-6C41-490F-A411-CB864D91D117}";

// The ST-Link interface at a bulk packet size, with the interface string
// stringIndex
constexpr auto makeInterface(uint16_t bulkPacketSize, uint8_t stringIndex) {
   return desc::interfaceDescriptor(desc::InterfaceFields{ stlinkInterface, 0, desc::classcode::kVendorSpecific, 0, 0, stringIndex },
                                    desc::endpoint(inEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize),
                                    desc::endpoint(outEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize));
}

inline constexpr auto interfaceStringDescriptor = desc::stringDescriptor(u"OpenMUPP ST-Link SWIM");

// The function subset of the MS OS 2.0 descriptor set: WinUSB for the
// ST-Link interface
inline constexpr auto msOs20FunctionSubset =
art::usb::msos20::functionSubset(stlinkInterface,
                                 art::usb::msos20::compatibleId("WINUSB"),
                                 art::usb::msos20::deviceInterfaceGuid(interfaceGuid));

// The swim personality

// String descriptor indexes. Index 0 is the LANGID table.
enum StringIndex : uint8_t {
   stringLanguages = 0,
   stringManufacturer,
   stringProduct,
   stringSerialNumber,
   stringSerialPort,
   stringInterface,
   stringCount
};

// The highest endpoint number plus 1
inline constexpr uint8_t endpointCount = hasSerialPort ? (cdcNotificationEndpoint & 0x0F) + 1 : (outEndpoint & 0x0F) + 1;

// The USB packet memory of the STM32F1 in bytes: the buffer descriptor
// table, EP0 (64 bytes each way), the two ST-Link endpoints and the CDC-ACM
// endpoints
inline constexpr unsigned packetMemorySize = 512;
inline constexpr unsigned packetMemoryUsed =
endpointCount * 8 + 2 * 64 + 2 * packetSize + (hasSerialPort ? cdcNotificationPacketSize + 2 * cdcDataPacketSize : 0);
static_assert(packetMemoryUsed <= packetMemorySize);

// bRequest of the vendor request that reads the MS OS 2.0 descriptor set
inline constexpr uint8_t msOs20VendorCode = 0x20;

#if defined(MUPP_SWIM_ST_USB_ID)
inline constexpr auto deviceDescriptor = desc::device(desc::DeviceFields{
.idVendor = vendorId,
.idProduct = productId,
.bcdDevice = static_cast<uint16_t>(toBcd(VERSION_MAJOR) << 8 | toBcd(VERSION_MINOR)),
.iManufacturer = stringManufacturer,
.iProduct = stringProduct,
.iSerialNumber = stringSerialNumber,
});

inline constexpr auto configurationDescriptor =
desc::configuration(desc::ConfigurationFields{ .maxPowerMilliamps = maxPowerMilliamps }, makeInterface(packetSize, stringInterface));
#else
inline constexpr auto deviceDescriptor = desc::device(desc::DeviceFields{
.bcdUSB = 0x0201,
.bDeviceClass = desc::classcode::kMiscellaneous,
.bDeviceSubClass = desc::classcode::kMiscellaneousSubclassCommon,
.bDeviceProtocol = desc::classcode::kMiscellaneousProtocolIad,
.idVendor = vendorId,
.idProduct = productId,
.bcdDevice = static_cast<uint16_t>(toBcd(VERSION_MAJOR) << 8 | toBcd(VERSION_MINOR)),
.iManufacturer = stringManufacturer,
.iProduct = stringProduct,
.iSerialNumber = stringSerialNumber,
});

inline constexpr auto configurationDescriptor = desc::configuration(
desc::ConfigurationFields{ .maxPowerMilliamps = maxPowerMilliamps },
makeInterface(packetSize, stringInterface),
desc::interfaceAssociation(cdcControlInterface, 2, desc::classcode::kCdc, desc::cdc::kSubclassAcm, 0, stringSerialPort),
desc::interfaceDescriptor(
desc::InterfaceFields{ cdcControlInterface, 0, desc::classcode::kCdc, desc::cdc::kSubclassAcm, 0, stringSerialPort },
desc::cdcHeader(),
desc::cdcCallManagement(0, cdcDataInterface),
desc::cdcAcm(),
desc::cdcUnion(cdcControlInterface, cdcDataInterface),
desc::endpoint(cdcNotificationEndpoint, art::usb::EndpointType::Interrupt, cdcNotificationPacketSize, cdcNotificationInterval)),
desc::interfaceDescriptor(desc::InterfaceFields{ cdcDataInterface, 0, desc::classcode::kCdcData, 0, 0, 0 },
                          desc::endpoint(cdcDataOutEndpoint, art::usb::EndpointType::Bulk, cdcDataPacketSize),
                          desc::endpoint(cdcDataInEndpoint, art::usb::EndpointType::Bulk, cdcDataPacketSize)));

inline constexpr auto msOs20DescriptorSet = art::usb::msos20::descriptorSet(art::usb::msos20::kWindows81, msOs20FunctionSubset);
inline constexpr auto bosDescriptor = desc::bos(art::usb::msos20::platformCapability(msOs20VendorCode, msOs20DescriptorSet));
#endif

inline constexpr auto languageDescriptor = desc::languages(desc::kLanguageEnglishUs);
inline constexpr auto manufacturerDescriptor = desc::stringDescriptor(u"OpenMUPP");
inline constexpr auto productDescriptor = desc::stringDescriptor(u"OpenMUPP ST-Link SWIM");
inline constexpr auto serialPortDescriptor = desc::stringDescriptor(u"OpenMUPP serial port");

} // namespace usb::stlink
