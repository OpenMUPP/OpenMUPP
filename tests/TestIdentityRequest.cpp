// SPDX-License-Identifier: GPL-3.0-or-later
// The identity request on EP0 (usb/IdentityRequest.h): the reply encoder and
// the answer of usb::SwitchRequestHandler.

#include "personality/Personality.h"
#include "personality/PersonalitySwitch.h"
#include "usb/CmsisDapDescriptors.h"
#include "usb/IdentityRequest.h"
#include "usb/SwitchRequest.h"

#include <doctest/doctest.h>

#include <array>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace {

using personality::Personality;

constexpr std::array<Personality, 2> dual{ Personality::Versaloon, Personality::CmsisDap };

constexpr usb::Identity dualIdentity{
   .board = "stlinkv21",
   .image = usb::ImageType::App8k,
   .personalities = usb::personalityMask(art::span<const Personality>(dual.data(), dual.size())),
   .version = "v0.13.0-5-gabcdef0",
};
constexpr auto dualReply = usb::encodeIdentity<usb::identitySize(dualIdentity)>(dualIdentity);
const art::span<const uint8_t> dualSpan(dualReply.data(), dualReply.size());


art::usb::SetupPacket identitySetupPacket(uint16_t length = 64) {
   return art::usb::SetupPacket{ .bmRequestType = usb::identityRequestType,
                                 .bRequest = usb::identityRequestCode,
                                 .wValue = 0,
                                 .wIndex = 0,
                                 .wLength = length };
}

// The reply of the handler. usb::Device sends at most wLength bytes of it.
std::vector<uint8_t> reply(usb::SwitchRequestHandler &handler) {
   std::array<uint8_t, usb::identityMaxSize> buffer{};
   const auto result = handler.vendorRequest(identitySetupPacket(), art::span<uint8_t>(buffer.data(), buffer.size()));
   REQUIRE(result.has_value());
   return { result->begin(), result->end() };
}

std::vector<uint8_t> bytesOf(std::initializer_list<uint8_t> header, const std::string &board, const std::string &version) {
   std::vector<uint8_t> bytes(header);
   bytes.push_back(static_cast<uint8_t>(board.size()));
   bytes.insert(bytes.end(), board.begin(), board.end());
   bytes.push_back(static_cast<uint8_t>(version.size()));
   bytes.insert(bytes.end(), version.begin(), version.end());
   return bytes;
}

// A handler of an image with one personality that answers the identity request
struct IdentityHandler {
   explicit IdentityHandler(Personality active)
      : handler(nullptr) {
      usb::setActivePersonality(art::span<uint8_t>(identity.data(), identity.size()), active);
      handler.setIdentity(art::span<const uint8_t>(identity.data(), identity.size()));
   }
   std::array<uint8_t, dualReply.size()> identity = dualReply;
   usb::SwitchRequestHandler handler;
};

// The next handler in the chain: it counts its calls and accepts each request
class CountingHandler final : public art::usb::VendorRequestHandler {
   public:
   std::optional<art::span<const uint8_t>> vendorRequest(const art::usb::SetupPacket & /*setup*/, art::span<uint8_t> /*buffer*/) override {
      ++calls;
      return art::span<const uint8_t>();
   }
   int calls = 0;
};

} // namespace

TEST_CASE("The identity request code differs from the other vendor request codes") {
   CHECK(usb::identityRequestCode != usb::switchRequestCode);
   CHECK(usb::identityRequestCode != usb::dap::msOs20VendorCode);
}

TEST_CASE("The identity reply has the format version, the image, the personalities, the board and the version") {
   CHECK(std::vector<uint8_t>(dualReply.begin(), dualReply.end()) == bytesOf({ 1, 1, 0, 0x03 }, "stlinkv21", "v0.13.0-5-gabcdef0"));
}

TEST_CASE("The identity reply of an image with one personality") {
   constexpr std::array<Personality, 1> wch{ Personality::WchLink };
   constexpr usb::Identity identity{ .board = "openmuppv1",
                                     .image = usb::ImageType::Standalone,
                                     .personalities = usb::personalityMask(art::span<const Personality>(wch.data(), wch.size())),
                                     .version = "v1.0.0" };
   constexpr auto encoded = usb::encodeIdentity<usb::identitySize(identity)>(identity);
   CHECK(std::vector<uint8_t>(encoded.begin(), encoded.end()) == bytesOf({ 1, 0, 0, 0x04 }, "openmuppv1", "v1.0.0"));
}

TEST_CASE("The identity reply cuts a long string so that the reply fits the EP0 buffer") {
   constexpr std::string_view longText = "0123456789012345678901234567890123456789";
   constexpr usb::Identity identity{ .board = longText, .image = usb::ImageType::App32k, .personalities = 0x07, .version = longText };
   static_assert(usb::identitySize(identity) == usb::identityMaxSize);
   constexpr auto encoded = usb::encodeIdentity<usb::identitySize(identity)>(identity);
   const std::string cut(longText.substr(0, usb::identityMaxStringLength));
   CHECK(std::vector<uint8_t>(encoded.begin(), encoded.end()) == bytesOf({ 1, 3, 0, 0x07 }, cut, cut));
}

TEST_CASE("The identity reply has the active personality") {
   std::vector<uint8_t> expected(dualReply.begin(), dualReply.end());
   expected[usb::identityActiveOffset] = personality::toCode(Personality::CmsisDap);
   IdentityHandler identity(Personality::CmsisDap);
   CHECK(reply(identity.handler) == expected);
}

TEST_CASE("setActivePersonality() does not write past a short reply") {
   std::array<uint8_t, 2> part{ 1, 1 };
   usb::setActivePersonality(art::span<uint8_t>(part.data(), part.size()), Personality::WchLink);
   CHECK(part == std::array<uint8_t, 2>{ 1, 1 });
}

TEST_CASE("The identity request in another form stalls") {
   IdentityHandler identity(Personality::Versaloon);
   auto &handler = identity.handler;
   std::array<uint8_t, usb::identityMaxSize> buffer{};
   const art::span<uint8_t> span(buffer.data(), buffer.size());

   auto setup = identitySetupPacket();
   setup.bmRequestType = 0x40;
   CHECK_FALSE(handler.vendorRequest(setup, {}).has_value());
   setup = identitySetupPacket();
   setup.wValue = 1;
   CHECK_FALSE(handler.vendorRequest(setup, span).has_value());
   setup = identitySetupPacket();
   setup.wIndex = 1;
   CHECK_FALSE(handler.vendorRequest(setup, span).has_value());
}

TEST_CASE("The identity request goes to the next handler without setIdentity()") {
   CountingHandler next;
   usb::SwitchRequestHandler handler(nullptr, nullptr, &next);
   CHECK(handler.vendorRequest(identitySetupPacket(), {}).has_value());
   CHECK(next.calls == 1);

   usb::SwitchRequestHandler last(nullptr);
   CHECK_FALSE(last.vendorRequest(identitySetupPacket(), {}).has_value());
}

TEST_CASE("With the identity, the other requests still work") {
   personality::PersonalitySwitch personalitySwitch{ Personality::Versaloon };
   CountingHandler next;
   usb::SwitchRequestHandler handler(&personalitySwitch, nullptr, &next);
   handler.setIdentity(dualSpan);

   auto setup = identitySetupPacket();
   setup.bRequest = usb::dap::msOs20VendorCode;
   CHECK(handler.vendorRequest(setup, {}).has_value());
   CHECK(next.calls == 1);

   const art::usb::SetupPacket switchSetup{ .bmRequestType = usb::switchRequestType,
                                            .bRequest = usb::switchRequestCode,
                                            .wValue = personality::toCode(Personality::CmsisDap) };
   CHECK(handler.vendorRequest(switchSetup, {}).has_value());
   CHECK(personalitySwitch.requested() == Personality::CmsisDap);

   CHECK(reply(handler) == std::vector<uint8_t>(dualReply.begin(), dualReply.end()));
   CHECK(next.calls == 1);
}
