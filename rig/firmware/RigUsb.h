// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The USB device of the rig and of the DUT test image: one CDC-ACM serial
// port on the USBHS controller (PB6, PB7), at high speed when the host has
// it. The frames of the test rig protocol go over this port. It is the
// transport of RigLink. Target only.

#include "firmware/RigLink.h"

#include <usb/CdcAcmFunction.h>
#include <usb/Ch32UsbDeviceController.h>
#include <usb/Device.h>
#include <utils/RingBuffer.h>

namespace rig {

class RigUsb final : public Transport {
   public:
   // role: the product string, rig or DUT test image
   explicit RigUsb(protocol::Endpoint role);

   RigUsb(const RigUsb &) = delete;
   RigUsb &operator=(const RigUsb &) = delete;

   // Sets the serial number from the chip UID and connects to the bus
   void start();

   [[nodiscard]] bool isConfigured() const {
      return device_.isConfigured();
   }
   [[nodiscard]] bool hasPendingEvents() const {
      return !events_.empty();
   }

   bool write(std::span<const uint8_t> data) override;
   std::size_t read(std::span<uint8_t> buffer) override;
   void poll() override;
   uint32_t nowMs() override;

   private:
   // One 512-byte packet of a high-speed bulk endpoint
   static constexpr std::size_t rxSize = 512;
   static constexpr std::size_t txSize = 256;

   hw::UsbDevice hardware_;
   RingBuffer<hw::usb::Event, 16> events_;
   Ch32UsbDeviceController controller_;
   art::usb::Device device_;
   art::usb::CdcAcmFunction<rxSize, txSize> serial_;
};

} // namespace rig
