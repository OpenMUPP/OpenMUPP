// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// USB identity and descriptors of the CMSIS-DAP personality: a composite
// device with the CMSIS-DAP v2 interface and one CDC-ACM serial port.
//
//   Interface 0     vendor class 0xFF, bulk OUT 0x03, bulk IN 0x82, 64 bytes
//                   (512 bytes at high speed). With MUPP_CMSIS_DAP_SWO
//                   (CH32V307 only) a third endpoint: the SWO trace
//                   endpoint, bulk IN 0x86, of the same size. CMSIS-DAP v2
//                   tools find it as the third endpoint of the interface.
//                   The interface string contains "CMSIS-DAP": the host
//                   tools find a CMSIS-DAP v2 interface by that string.
//   Interfaces 1-2  CDC-ACM with IAD, as in the Versaloon personality
//   Interface 3     MUPP_CMSIS_DAP_HID only: the CMSIS-DAP v1 interface,
//                   HID class 0x03, interrupt OUT 0x05, interrupt IN 0x85,
//                   64-byte reports at both speeds, bInterval 1 (1 ms at
//                   full speed, 125 us at high speed). The v1 tools find it
//                   by "CMSIS-DAP" in the product string. It is after the
//                   other interfaces, so their numbers stay.
//
// With MUPP_AVR_USB_ID_MEDBG (ID 03eb:2145) the numbers are different: HID 0,
// CMSIS-DAP v2 1, CDC 2-3. Bloom opens the HID interface of this ID by the
// number 0. WinUSB then binds interface 1.
//
// With MUPP_CMSIS_DAP_SWIM the ST-Link interface (usb/StLinkSwimDescriptors.h)
// is interface 0 with the endpoints 0x81 and 0x02, because OpenOCD and
// stm8flash use these numbers without a look at the descriptors. The other
// interfaces move up by one: CMSIS-DAP v2 1, CDC 2-3 (notification 0x87
// instead of 0x81), HID 4. The CMSIS-DAP v2 tools find the interface by its
// string, not by its number. WinUSB binds interfaces 0 and 1. The CMSIS-DAP
// endpoints stay: IN 0x82 shares the number 2 with the ST-Link OUT 0x02.
// 0x83 is not possible: a double-buffered OUT 0x03 takes both directions of
// the number 3.
//
// Windows 8.1 and later bind WinUSB to interface 0 with no driver
// installation: bcdUSB 2.01 makes Windows read the BOS, the BOS has the
// MS OS 2.0 platform capability, and the MS OS 2.0 descriptor set gives
// interface 0 the compatible ID "WINUSB" and a device interface GUID.
// UsbStack answers the vendor request for the set. The CDC interfaces get
// no MS OS 2.0 descriptors: Windows 10 and later bind their own CDC driver
// (usbser.sys).
//
// The endpoint numbers and sizes are those of the Versaloon personality
// (usb/UsbDescriptors.h), so the packet memory budget does not change. Only
// one personality is active in an image. The Versaloon identity stays the
// default.
//
// High speed (CH32V307 only): the same configuration with 512-byte bulk
// endpoints (USB 2.0 section 5.8.3), and a device qualifier. UsbStack lets
// the controller connect at high speed only with these descriptors.
//
// Hardware-independent: the host unit tests check the descriptors.
// The USB stack serves them, with the serial number string from the chip
// UID, in a CMSIS-DAP image.

#include "usb/UsbDescriptors.h"
#if defined(MUPP_CMSIS_DAP_SWIM)
#include "usb/StLinkSwimDescriptors.h"
#endif

#include <cstdint>
#include <usb/DescriptorBuilder.h>
#include <usb/HidFunction.h>
#include <usb/MsOs20.h>

namespace usb::dap {

#if defined(MUPP_AVR_USB_ID_MEDBG)
// The ID of the Atmel Xplained Mini (mEDBG), for personal use only. Bloom
// opens the HID interface of this ID by the number 0, so the HID interface
// is first and the other interfaces move up by one (docs/avr.md).
inline constexpr uint16_t vendorId = 0x03EB;
inline constexpr uint16_t productId = 0x2145;
inline constexpr uint8_t hidInterface = 0;
inline constexpr uint8_t dapInterface = 1;
inline constexpr uint8_t cdcControlInterface = 2;
inline constexpr uint8_t cdcDataInterface = 3;
#elif defined(MUPP_CMSIS_DAP_SWIM)
inline constexpr uint16_t vendorId = 0x1209;
inline constexpr uint16_t productId = 0x0001;
inline constexpr uint8_t hidInterface = 4;
inline constexpr uint8_t dapInterface = 1;
inline constexpr uint8_t cdcControlInterface = 2;
inline constexpr uint8_t cdcDataInterface = 3;
#else
inline constexpr uint16_t vendorId = 0x1209;
inline constexpr uint16_t productId = 0x0001;
inline constexpr uint8_t hidInterface = 3;
inline constexpr uint8_t dapInterface = 0;
inline constexpr uint8_t cdcControlInterface = usb::cdcControlInterface;
inline constexpr uint8_t cdcDataInterface = usb::cdcDataInterface;
#endif
// The ST-Link interface (MUPP_CMSIS_DAP_SWIM)
#if defined(MUPP_CMSIS_DAP_SWIM)
inline constexpr bool hasSwim = true;
inline constexpr uint8_t cdcNotificationEndpoint = stlink::cdcNotificationEndpoint;
#else
inline constexpr bool hasSwim = false;
inline constexpr uint8_t cdcNotificationEndpoint = usb::cdcNotificationEndpoint;
#endif
inline constexpr uint8_t outEndpoint = versaloonOutEndpoint;
inline constexpr uint8_t inEndpoint = versaloonInEndpoint;
// One CMSIS-DAP command or response is one packet: 64 bytes at full speed,
// 512 bytes at high speed (cmsisdap::Processor::setPacketSize()).
inline constexpr uint16_t packetSize = 64;
inline constexpr uint16_t highSpeedPacketSize = 512;
// bInterval of the notification endpoint at high speed: 2^(8-1) microframes
// of 125 us, 16 ms as at full speed.
inline constexpr uint8_t cdcNotificationHighSpeedInterval = 8;

// The SWO trace endpoint of the CMSIS-DAP v2 interface (MUPP_CMSIS_DAP_SWO)
#if defined(MUPP_CMSIS_DAP_SWO)
inline constexpr bool hasSwo = true;
#else
inline constexpr bool hasSwo = false;
#endif
inline constexpr uint8_t swoEndpoint = 0x86;

// The CMSIS-DAP v1 interface (MUPP_CMSIS_DAP_HID)
#if defined(MUPP_CMSIS_DAP_HID)
inline constexpr bool hasHid = true;
#else
inline constexpr bool hasHid = false;
#endif
inline constexpr uint8_t hidOutEndpoint = 0x05;
inline constexpr uint8_t hidInEndpoint = 0x85;
// One CMSIS-DAP v1 command or response is one report, also at high speed:
// avrdude and Bloom take 64-byte reports.
inline constexpr uint16_t hidReportSize = 64;
inline constexpr uint8_t hidInterval = 1;
inline constexpr auto hidReportDescriptor = desc::vendorReportDescriptor<hidReportSize>();
// The highest endpoint number plus 1, with and without the HID interface
// and the SWO trace endpoint
inline constexpr uint8_t hidEndpointCount = (hidInEndpoint & 0x0F) + 1;
static_assert((hidOutEndpoint & 0x0F) == (hidInEndpoint & 0x0F) && (hidInEndpoint & 0x0F) == endpointCount);
inline constexpr uint8_t swoEndpointCount = (swoEndpoint & 0x0F) + 1;
static_assert((swoEndpoint & 0x0F) == hidEndpointCount);
inline constexpr uint8_t swimEndpointCount = (cdcNotificationEndpoint & 0x0F) + 1;
inline constexpr uint8_t endpointCountOfImage = hasSwim ? swimEndpointCount :
                                                hasSwo  ? swoEndpointCount :
                                                hasHid  ? hidEndpointCount :
                                                          endpointCount;
static_assert(!hasSwim || swimEndpointCount > swoEndpointCount);

// String descriptor indexes. Index 0 is the LANGID table.
enum StringIndex : uint8_t {
   stringLanguages = 0,
   stringManufacturer,
   stringProduct,
   stringSerialNumber,
   stringSerialPort,
   stringInterface,
#if defined(MUPP_CMSIS_DAP_SWIM)
   // The ST-Link interface
   stringStLinkInterface,
#endif
   stringCount
};

// The USB packet memory of the STM32F1 in bytes
inline constexpr unsigned packetMemorySize = 512;
// The buffer descriptor table, EP0 (64 bytes each way), the double-buffered
// OUT endpoint of the DAP interface, the IN endpoint, and the CDC-ACM
// endpoints.
// With the HID interface also its two report endpoints. CMake refuses the
// HID interface on the STM32F1 (cmake/Personalities.cmake), and gives the
// SWO trace endpoint to the CH32V307 only (CMakeLists.txt).
inline constexpr unsigned packetMemoryUsed =
endpointCountOfImage * 8 + 2 * 64 + 2 * packetSize + packetSize + cdcNotificationPacketSize + 2 * cdcDataPacketSize +
(hasHid ? 2 * hidReportSize : 0) + (hasSwo ? packetSize : 0) + (hasSwim ? 2 * packetSize : 0);
static_assert(hasHid || hasSwo || hasSwim || packetMemoryUsed <= packetMemorySize);

// USB 2.01: a USB 2.0 device with a BOS descriptor
inline constexpr uint16_t bcdUsb = 0x0201;

// bRequest of the vendor request that reads the MS OS 2.0 descriptor set.
// The device has no other device vendor requests.
inline constexpr uint8_t msOs20VendorCode = 0x20;

// The device interface GUID of a CMSIS-DAP v2 interface, the GUID of the
// Arm CMSIS-DAP and DAPLink firmware. Tools that look for a CMSIS-DAP v2
// probe by this GUID find the probe.
inline constexpr char16_t dapInterfaceGuid[] = u"{CDB3B5AD-293B-4663-AA36-1AAE46463776}";

// Miscellaneous/common/IAD device class: Windows then groups the two CDC
// interfaces through the IAD and binds its CDC driver to the pair.
inline constexpr desc::DeviceFields deviceFields{
   .bcdUSB = bcdUsb,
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
inline constexpr auto deviceDescriptor = desc::device(deviceFields);

// The CMSIS-DAP v1 interface: the same at both speeds
inline constexpr auto hidInterfaceDescriptor =
desc::interfaceDescriptor(desc::InterfaceFields{ hidInterface, 0, art::usb::hid::kInterfaceClass, 0, 0, 0 },
                          desc::hidDescriptor(static_cast<uint16_t>(hidReportDescriptor.size())),
                          desc::endpoint(hidInEndpoint, art::usb::EndpointType::Interrupt, hidReportSize, hidInterval),
                          desc::endpoint(hidOutEndpoint, art::usb::EndpointType::Interrupt, hidReportSize, hidInterval));

// The CMSIS-DAP v2 interface, with the SWO trace endpoint when withSwo is
// true
template <bool withSwo>
constexpr auto makeDapInterface(uint16_t bulkPacketSize) {
   constexpr desc::InterfaceFields fields{ dapInterface, 0, desc::classcode::kVendorSpecific, 0, 0, stringInterface };
   if constexpr(withSwo) {
      return desc::interfaceDescriptor(fields, desc::endpoint(outEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize),
                                       desc::endpoint(inEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize),
                                       desc::endpoint(swoEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize));
   } else {
      return desc::interfaceDescriptor(fields, desc::endpoint(outEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize),
                                       desc::endpoint(inEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize));
   }
}

// The configuration at a bulk packet size and a notification bInterval,
// with the HID interface when withHid is true, and the SWO trace endpoint
// when withSwo is true.
template <bool withHid = hasHid, bool withSwo = hasSwo>
constexpr auto makeConfiguration(uint16_t bulkPacketSize, uint8_t notificationInterval) {
   const auto interfaces =
   desc::concat(makeDapInterface<withSwo>(bulkPacketSize),
                desc::interfaceAssociation(cdcControlInterface, 2, desc::classcode::kCdc, desc::cdc::kSubclassAcm, 0, stringSerialPort),
                desc::interfaceDescriptor(desc::InterfaceFields{ cdcControlInterface, 0, desc::classcode::kCdc,
                                                                 desc::cdc::kSubclassAcm, 0, stringSerialPort },
                                          desc::cdcHeader(), desc::cdcCallManagement(0, cdcDataInterface),
                                          desc::cdcAcm(), desc::cdcUnion(cdcControlInterface, cdcDataInterface),
                                          desc::endpoint(dap::cdcNotificationEndpoint, art::usb::EndpointType::Interrupt,
                                                         cdcNotificationPacketSize, notificationInterval)),
                desc::interfaceDescriptor(desc::InterfaceFields{ cdcDataInterface, 0, desc::classcode::kCdcData, 0, 0, 0 },
                                          desc::endpoint(cdcDataOutEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize),
                                          desc::endpoint(cdcDataInEndpoint, art::usb::EndpointType::Bulk, bulkPacketSize)));
   const desc::ConfigurationFields fields{ .maxPowerMilliamps = maxPowerMilliamps };
#if defined(MUPP_CMSIS_DAP_SWIM)
   const auto stlinkInterface = stlink::makeInterface(bulkPacketSize, stringStLinkInterface);
   if constexpr(withHid) {
      return desc::configuration(fields, stlinkInterface, interfaces, hidInterfaceDescriptor);
   } else {
      return desc::configuration(fields, stlinkInterface, interfaces);
   }
#else
   if constexpr(withHid) {
#if defined(MUPP_AVR_USB_ID_MEDBG)
      return desc::configuration(fields, hidInterfaceDescriptor, interfaces);
#else
      return desc::configuration(fields, interfaces, hidInterfaceDescriptor);
#endif
   } else {
      return desc::configuration(fields, interfaces);
   }
#endif
}

static_assert(packetSize == cdcDataPacketSize, "the DAP and CDC bulk endpoints have the same size");
inline constexpr auto configurationDescriptor = makeConfiguration(packetSize, cdcNotificationInterval);
inline constexpr auto highSpeedConfigurationDescriptor = makeConfiguration(highSpeedPacketSize, cdcNotificationHighSpeedInterval);
inline constexpr auto deviceQualifierDescriptor = desc::deviceQualifier(deviceFields);

inline constexpr auto languageDescriptor = desc::languages(desc::kLanguageEnglishUs);
inline constexpr auto manufacturerDescriptor = desc::stringDescriptor(u"OpenMUPP");
// pyOCD looks for "CMSIS-DAP" in the product string.
inline constexpr auto productDescriptor = desc::stringDescriptor(u"OpenMUPP CMSIS-DAP");
inline constexpr auto serialPortDescriptor = desc::stringDescriptor(u"OpenMUPP serial port");
// A CMSIS-DAP v2 interface is the vendor interface with "CMSIS-DAP" in this
// string.
inline constexpr auto interfaceStringDescriptor = desc::stringDescriptor(u"OpenMUPP CMSIS-DAP v2");

// The MS OS 2.0 descriptor set: WinUSB for the CMSIS-DAP v2 interface, and
// for the ST-Link interface with MUPP_CMSIS_DAP_SWIM. The device has one
// configuration, so the function subsets follow the set header directly.
inline constexpr auto dapFunctionSubset =
art::usb::msos20::functionSubset(dapInterface,
                                 art::usb::msos20::compatibleId("WINUSB"),
                                 art::usb::msos20::deviceInterfaceGuid(dapInterfaceGuid));
#if defined(MUPP_CMSIS_DAP_SWIM)
inline constexpr auto msOs20DescriptorSet =
art::usb::msos20::descriptorSet(art::usb::msos20::kWindows81, stlink::msOs20FunctionSubset, dapFunctionSubset);
#else
inline constexpr auto msOs20DescriptorSet = art::usb::msos20::descriptorSet(art::usb::msos20::kWindows81, dapFunctionSubset);
#endif

inline constexpr auto bosDescriptor = desc::bos(art::usb::msos20::platformCapability(msOs20VendorCode, msOs20DescriptorSet));

} // namespace usb::dap
