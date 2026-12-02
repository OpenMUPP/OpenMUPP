// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The identity request on EP0 (docs/usb-device.md, "Identity request on
// EP0"). Hardware-independent: the host unit tests check it.
//
// Each image accepts the request in each personality, so a host tool can
// read the board and the image type of each probe, also in WCH-Link. The
// request is a USB vendor request to the device, device to host:
//
//   bmRequestType  0xC0 (vendor, device-to-host, device)
//   bRequest       identityRequestCode
//   wValue         0
//   wIndex         0
//   wLength        the size of the host buffer, normally 64
//
// The reply, format version 1. encodeIdentity() makes it at compile time.
// At the start, setActivePersonality() only sets the active personality.
//
//   [0]  format version (identityFormatVersion)
//   [1]  image type (ImageType)
//   [2]  active personality code (personality/Personality.h,
//        identityActiveOffset)
//   [3]  personalities of the image: bit n set for personality code n
//   [4]  board name length N, then N bytes of the board name (ASCII)
//   [5+N] version length M, then M bytes of the version string (ASCII)
//
// A later format version only adds fields at the end, so an old host tool
// can read the fields that it knows. The device sends at most wLength bytes.
//
// usb::Device has one handler for the vendor requests to the device:
// usb::SwitchRequestHandler (usb/SwitchRequest.h) calls identityRequest().
// This costs less flash than a handler of its own, and the debug images
// of the Mini have little free flash.

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <initializer_list>
#include <optional>
#include <string_view>
#include <usb/UsbTypes.h>
#include <utils/compat/span.h>

#include "personality/Personality.h"

namespace usb {

// bmRequestType of the identity request
inline constexpr uint8_t identityRequestType = 0xC0;
// bRequest of the identity request: the first code after the common codes
// of the Versaloon protocol. It must differ from the switch request code and
// from the MS OS 2.0 vendor code (usb/UsbStack.cpp checks it).
inline constexpr uint8_t identityRequestCode = 0x10;
// The format version of the reply
inline constexpr uint8_t identityFormatVersion = 1;
// The largest reply: the EP0 buffer of usb::Device (usb/UsbStack.cpp checks it)
inline constexpr std::size_t identityMaxSize = 64;
// The longest board name and version string in the reply. A longer string
// is cut, so that the reply fits identityMaxSize.
inline constexpr std::size_t identityMaxStringLength = (identityMaxSize - 6) / 2;

// The application image (CMakeLists.txt, MUPP_APP_IMAGES). app-10k is the
// image behind the 10 KB Versaloon bootloader of the old Mini firmware; the
// build of this firmware does not make it.
enum class ImageType : uint8_t {
   Standalone = 0,
   App8k = 1,
   App10k = 2,
   App32k = 3,
};

// The offset of the active personality code in the reply
inline constexpr std::size_t identityActiveOffset = 2;

// The personalities bits of the reply: bit n for the personality code n
constexpr uint8_t personalityMask(art::span<const personality::Personality> personalities) {
   uint8_t mask = 0;
   for(const auto entry : personalities) {
      mask = static_cast<uint8_t>(mask | (1u << personality::toCode(entry)));
   }
   return mask;
}

// What the identity request tells, except the active personality
struct Identity {
   std::string_view board;
   ImageType image;
   // The personalities of the image (personalityMask())
   uint8_t personalities;
   std::string_view version;
};

// The size of the reply of the identity
constexpr std::size_t identitySize(const Identity &identity) {
   return 6 + std::min(identity.board.size(), identityMaxStringLength) + std::min(identity.version.size(), identityMaxStringLength);
}

// The reply of the identity request, with the active personality code 0
// (setActivePersonality()). Size must be identitySize(identity).
template <std::size_t Size>
constexpr std::array<uint8_t, Size> encodeIdentity(const Identity &identity) {
   static_assert(Size <= identityMaxSize);
   std::array<uint8_t, Size> reply{};
   std::size_t size = 0;
   reply[size++] = identityFormatVersion;
   reply[size++] = static_cast<uint8_t>(identity.image);
   reply[size++] = 0;
   reply[size++] = identity.personalities;
   for(const std::string_view text : { identity.board, identity.version }) {
      const std::size_t length = std::min(text.size(), identityMaxStringLength);
      reply[size++] = static_cast<uint8_t>(length);
      for(std::size_t index = 0; index < length; ++index) {
         reply[size++] = static_cast<uint8_t>(text[index]);
      }
   }
   return reply;
}

// Sets the active personality code in the reply of encodeIdentity()
inline void setActivePersonality(art::span<uint8_t> reply, personality::Personality active) {
   if(reply.size() > identityActiveOffset) {
      reply[identityActiveOffset] = personality::toCode(active);
   }
}

// Answers the identity request. reply: the result of encodeIdentity(), with
// the active personality code (setActivePersonality()). usb::Device sends
// at most wLength bytes of it. std::nullopt stalls the request.
inline std::optional<art::span<const uint8_t>> identityRequest(const art::usb::SetupPacket &setup, art::span<const uint8_t> reply) {
   if(setup.bmRequestType != identityRequestType || setup.wValue != 0 || setup.wIndex != 0) {
      return std::nullopt;
   }
   return reply;
}

} // namespace usb
