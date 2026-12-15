// SPDX-License-Identifier: GPL-3.0-or-later

#include <cmsis_device.h>
#if defined(__riscv)
#include <peripherals/CycleCounter.h>
#endif
#include <delaybusywait.h>
#include <utils/Timekeeping.h>

#include <array>

#include "ActivityLed.h"
#include "ErrorLed.h"
#include "Hardware.h"
#include "Heartbeat.h"
#include "TargetPowerLed.h"
#include "UptimeMicros.h"
#include "Version.h"
#include "board/Board.h"
#include "board/BoardGpio.h"
#include "board/BoardIdSense.h"
#include "board/BoardJtag.h"
#if defined(MUPP_BOARD_OPENMUPPV1)
#include "board/BoardCJtag.h"
#include "jtag/JtagModePort.h"
#endif
#include "board/BoardPower.h"
#include "board/BoardSwd.h"
#include "board/BoardTargetDrive.h"
#include "board/Leds.h"
#include "boot/Bootloader.h"
#include "boot/BootloaderEntry.h"
#include "debug/DebugLog.h"
#include "protocol/Background.h"
#include "protocol/TargetPower.h"
#include "uart/SerialBridge.h"
#include "usb/UsbStack.h"
#if defined(MUPP_SWIM_BENCH) || defined(MUPP_USB_STLINK_SWIM)
#include "board/BoardSwim.h"
#endif
#if defined(MUPP_USB_STLINK_SWIM)
#include "protocol/stlink/StLinkSwimProcessor.h"
#include "protocol/stlink/SwimPort.h"
#endif

#if defined(MUPP_WITH_WCH_LINK)
#include "board/BoardRvSwd.h"
#include "protocol/wchlink/WchLinkProcessor.h"
#endif
#if defined(MUPP_WITH_CMSIS_DAP)
#include <peripherals/Uid.h>

#include "protocol/cmsisdap/BitBangDapSwd.h"
#include "protocol/cmsisdap/DapProcessor.h"
#if defined(CH32V30x_D8C)
#include "board/BoardVpp.h"
#include "protocol/Vpp.h"
#include "protocol/cmsisdap/DapVpp.h"
#endif
#if defined(MUPP_CMSIS_DAP_RV_BRIDGE)
#include "board/BoardRvSwd.h"
#include "protocol/cmsisdap/RvBridge.h"
#include "protocol/cmsisdap/RvDtmTap.h"
#endif
#if defined(MUPP_CMSIS_DAP_SWO)
#include "swo/SwoReceiver.h"
#endif
#if defined(MUPP_CMSIS_DAP_AVR)
#include "avr/AvrJtagTarget.h"
#include "board/BoardDebugWire.h"
#include "board/BoardIsp.h"
#include "protocol/avr/EdbgTransport.h"
#endif
#endif
#if defined(MUPP_WITH_VERSALOON)
#include "protocol/versaloon/GpioBlock.h"
#include "protocol/versaloon/JtagRawBlock.h"
#include "protocol/versaloon/PowerBlock.h"
#include "protocol/versaloon/SwdBlock.h"
#include "protocol/versaloon/UsbToAll.h"
#endif
#if defined(MUPP_MULTI_PERSONALITY) || defined(MUPP_CMSIS_DAP_RV_BRIDGE)
#include "board/SettingsFlashPage.h"
#include "personality/PersonalityStore.h"
#endif
#if defined(MUPP_MULTI_PERSONALITY)
#include "board/BoardPins.h"
#include "personality/KeyGesture.h"
#include "personality/PersonalitySwitch.h"
#endif

namespace {

using personality::Personality;

#if defined(MUPP_WITH_VERSALOON) || defined(MUPP_WITH_CMSIS_DAP) || defined(MUPP_USB_STLINK_SWIM)
// The serial port during a long command. It runs only the serial port
// events of the USB device (UsbStack::pollSerial()), so no command starts
// and the host stays connected for the running command.
class SerialService final : public protocol::Background {
   public:
   void service() override;
};

SerialService serialService;
#endif

#if defined(MUPP_WITH_VERSALOON) || defined(MUPP_WITH_CMSIS_DAP)

// The SWD and JTAG ports of the Versaloon and CMSIS-DAP personalities

board::BoardGpio boardGpio;
board::SwdPins swdPins;
board::BoardSwd boardSwd{ swdPins, &serialService };
board::JtagPins jtagPins;
board::BoardJtag boardJtag{ jtagPins, &serialService };
#if defined(MUPP_BOARD_OPENMUPPV1)
// The JTAG wire mode: 4-wire JTAG, or cJTAG (OScan1) on TCK and TMS/SWDIO.
// Only a board with level shifters: TMSC changes its direction with
// DIR_SWDIO. The mode at the start is the stored mode (ID_DAP_Vendor7), in
// each personality.
static_assert(board::current.shifters.has_value(), "cJTAG needs DIR_SWDIO");

// The stored JTAG wire mode: 4-wire in an image without the settings page
jtag::WireMode storedJtagWireMode() {
#if defined(MUPP_MULTI_PERSONALITY) || defined(MUPP_CMSIS_DAP_RV_BRIDGE)
   static_assert(static_cast<uint8_t>(jtag::WireMode::Auto) + 1 == personality::jtagWireModes,
                 "the JTAG wire modes of the settings page");
   board::SettingsFlashPage page;
   const auto settings = personality::PersonalityStore{ page }.loadSettings();
   return static_cast<jtag::WireMode>(settings ? settings->jtagWireMode : personality::jtagWireFourWire);
#else
   return jtag::WireMode::FourWire;
#endif
}

board::BoardCJtag boardCJtag{ swdPins, &serialService };

// Auto: a cJTAG target from an earlier session stops to drive TMSC before
// the 4-wire try
void cJtagResetEscape() {
   boardCJtag.resetEscape();
}

// Auto found no IDCODE on both wires
void logNoJtagTarget() {
   LOG_WARN(debug::appLog, "JTAG auto: no IDCODE in 4-wire and cJTAG, 4-wire");
}

jtag::JtagModePort jtagModePort{ boardJtag, boardCJtag, storedJtagWireMode(), cJtagResetEscape, logNoJtagTarget };
// The JTAG port of all JTAG users
constexpr protocol::JtagPort &targetJtag = jtagModePort;
#else
constexpr protocol::JtagPort &targetJtag = boardJtag;
#endif

#endif

#if defined(MUPP_MULTI_PERSONALITY)

Personality loadPersonality() {
   board::SettingsFlashPage page;
   return personality::PersonalityStore{ page }.load().value_or(personality::defaultPersonality);
}

// The personality of this start. Before the USB stack, which takes it.
const Personality activePersonality = loadPersonality();
personality::PersonalitySwitch personalitySwitch{ activePersonality };
personality::KeyGesture keyGesture;

#else

// The one personality of the image
constexpr Personality activePersonality = personality::all[0];

#endif

// True when the personality runs in this start. In an image with one
// personality it is a constant, so the compiler drops the other groups.
// The constructors only keep references, so no group touches the hardware
// before main(). Only the active personality configures its pins, timers
// and DMA channels. A personality switch resets the MCU, so nothing is set
// back.
bool isActive(Personality personality) {
   return activePersonality == personality;
}

#if defined(MUPP_USB_STLINK_SWIM)
// The ST-Link interface in SWIM mode (protocol/stlink/StLinkSwimProcessor.h),
// in the swim personality and in the cmsis-dap personality with
// MUPP_CMSIS_DAP_SWIM. GET_VERSION gives the USB ID of the device.
struct UsbId {
   uint16_t vendorId;
   uint16_t productId;
};
UsbId stlinkUsbId() {
#if defined(MUPP_CMSIS_DAP_SWIM)
   if(isActive(Personality::CmsisDap)) {
      return { usb::dap::vendorId, usb::dap::productId };
   }
#endif
   return { usb::stlink::vendorId, usb::stlink::productId };
}
const UsbId stlinkId = stlinkUsbId();
board::SwimWire swimWire;
board::BoardSwim swimEngine{ swimWire, &serialService };
stlink::EngineSwimPort<board::SwimWire> swimPort{ swimEngine };
stlink::StLinkSwimProcessor stlinkSwimProcessor{ swimPort, stlinkId.vendorId, stlinkId.productId };
#endif

// The Vref sense and the target switch. The target power LED reads the
// sense in every personality.
board::BoardPower boardPower;

// The adapter ID and the board ID (board/BoardIdSense.h). Only a board with
// an IdSense block gives it to the protocols: the other boards have no gate.
constexpr bool hasTargetGate = board::current.idSense.has_value();
board::BoardTargetGate targetGate{ boardPower };

#if defined(MUPP_WITH_VERSALOON) || defined(MUPP_WITH_CMSIS_DAP)

// The DELAY block busy-waits: the main loop stops for the delay, up to
// 32.767 s. The host waits for the reply in this time. The target power
// busy-waits for the settle time of the rail.
class BusyWaitDelay final : public protocol::Delay {
   public:
   void microseconds(uint16_t us) override {
      delayuS(us);
   }
   void milliseconds(uint16_t ms) override {
      delaymS(ms);
   }
};

BusyWaitDelay busyWaitDelay;

// The target supply of the POWER block and of ID_DAP_Vendor2
protocol::TargetPower targetPower{ boardPower, busyWaitDelay };

#endif

// The bootloader entry of FW_UPDATE and of the bootloader code of the switch
// commands, in every personality. On the STM32F1 and the CH32V307 only the
// app-8k image enters the bootloader, behind openmupp-bootloader. On the STM32H5 the
// standalone image enters the ROM bootloader. CMake defines
// MUPP_HAS_BOOTLOADER_ENTRY for this file of these images only
// (mupp_add_app_image() in CMakeLists.txt). The other sources are shared by
// all images and compiled without the define, so the value is here and not
// in a shared header.
#if defined(MUPP_HAS_BOOTLOADER_ENTRY)
constexpr bool hasBootloaderEntry = true;
#else
constexpr bool hasBootloaderEntry = false;
#endif
// The reply of the identity request on EP0
// (usb/IdentityRequest.h). CMake defines MUPP_IMAGE_TYPE for this file of
// each image, for the same reason as MUPP_HAS_BOOTLOADER_ENTRY.
#if !defined(MUPP_IMAGE_TYPE)
#error "MUPP_IMAGE_TYPE is not defined: mupp_add_app_image() in CMakeLists.txt defines it"
#endif
constexpr usb::Identity identityFields{
   .board = board::current.name,
   .image = usb::ImageType::MUPP_IMAGE_TYPE,
   .personalities =
   usb::personalityMask(art::span<const personality::Personality>(personality::all.data(), personality::all.size())),
   .version = versionString,
};
// Not const: UsbStack sets the active personality in it
constinit auto identity = usb::encodeIdentity<usb::identitySize(identityFields)>(identityFields);
boot::BootloaderEntry bootloaderEntry;
boot::BootloaderEntry *const bootloader = hasBootloaderEntry ? &bootloaderEntry : nullptr;

#if defined(MUPP_WITH_WCH_LINK)

// --- WCH-Link ---------------------------------------------------------
// The processor runs in the main loop, outside the USB event delivery. The
// target gets no Background: the personality has no serial port to service
// during a long command. rvSwdPins.init() sets up the one-wire timer and
// its DMA channels when the host attaches the target (wchProcessor), so
// only in a WCH-Link start. The personality has no start, no poll work and no error count.

class WchPlatform final : public wchlink::Platform {
   public:
   void delayUs(uint32_t microseconds) override {
      delayuS(microseconds);
   }
};

WchPlatform wchPlatform;
board::RvSwdPins rvSwdPins;
wchlink::RvSwdTarget<board::RvSwdPins> wchTarget{ rvSwdPins };
wchlink::Processor wchProcessor{ wchTarget, wchPlatform };

#endif

#if defined(MUPP_WITH_CMSIS_DAP)

// --- CMSIS-DAP --------------------------------------------------------
// The CMSIS-DAP strings are NUL-terminated and must stay valid, so the
// processor keeps a pointer to the serial number text.
// With the target gate, the vendor string also shows the adapter.
const char *const dapVendor = hasTargetGate ? targetGate.vendorText() : "OpenMUPP";
constexpr const char *dapProduct = "OpenMUPP CMSIS-DAP";

// ID_DAP_Vendor4: the board ID and the adapter ID of the target gate
class GateIdSource final : public cmsisdap::IdSource {
   public:
   [[nodiscard]] cmsisdap::IdReport read() override {
      const board::IdReading board = targetGate.board();
      const auto adapter = targetGate.readAdapterNow();
      const board::IdReading shown = adapter.value_or(board::IdReading{ board::IdKind::Fault, 0 });
      return { .boardKind = board::idKindCode(board.kind),
               .boardSlot = board.slot,
               .adapterKind = board::idKindCode(shown.kind),
               .adapterSlot = shown.slot,
               .allowed = board::isTargetAllowed(targetGate.isBoardKnown(), adapter),
               .adapterRead = adapter.has_value() };
   }
};

GateIdSource dapIdSource;

std::array<char, 2 * hw::Uid::SizeBytes + 1> dapSerialNumber{};

// Time of the processor. It is the uptime in microseconds (1 ms per
// SysTick) and wraps at 2^32 as the processor needs. getUptimeMilliTicks()
// of system-stm32 can go back by 1 ms when the SysTick counter wraps
// with interrupts off, so the registers are read here (UptimeMicros.h).
class DapPlatform final : public cmsisdap::Platform {
   public:
   uint32_t nowUs() override {
#if defined(__riscv)
      // The SysTick counter of the CH32V307 runs free at the core clock from SysTick_Config() on (64 bits,
      // utils/Timekeeping.h), so it is the uptime in cycles.
      return static_cast<uint32_t>(hw::CycleCounter::count64() / (SystemCoreClock / 1000000u));
#else
      const uint32_t primask = __get_PRIMASK();
      __disable_irq();
      const auto ticks = static_cast<uint64_t>(getUptimeTicks());
      const uint32_t value = SysTick->VAL;
      const bool tickPending = (SCB->ICSR & SCB_ICSR_PENDSTSET_Msk) != 0;
      __set_PRIMASK(primask);
      return uptimeMicroseconds(ticks, SysTick->LOAD + 1, value, tickPending);
#endif
   }
   void delayUs(uint32_t microseconds) override {
      // DAP_Delay (up to 65 535 us) and the SRST pulse. The pin wait of DAP_SWJ_Pins polls nowUs().
      delayuS(microseconds);
   }
   // The LEDs show the target power, the activity and the USB state, as
   // in the Versaloon personality. DAP_HostStatus changes nothing.
   void setLed(cmsisdap::Led /*led*/, bool /*on*/) override {
   }
};

DapPlatform dapPlatform;
cmsisdap::BitBangDapSwd<board::BoardSwd> dapSwd{ boardSwd };
#if defined(MUPP_BOARD_OPENMUPPV1)
static_assert(static_cast<uint8_t>(cmsisdap::JtagWireMode::FourWire) == static_cast<uint8_t>(jtag::WireMode::FourWire) &&
              static_cast<uint8_t>(cmsisdap::JtagWireMode::CJtag) == static_cast<uint8_t>(jtag::WireMode::CJtag) &&
              static_cast<uint8_t>(cmsisdap::JtagWireMode::Auto) == static_cast<uint8_t>(jtag::WireMode::Auto),
              "the JTAG wire modes of ID_DAP_Vendor7");

// ID_DAP_Vendor7: the mode of jtagModePort, stored in the settings page with
// the personality. A store stalls the CPU during the flash write, see
// board/SettingsFlashPage.h.
class JtagWireFlash final : public cmsisdap::JtagWire {
   public:
   void setMode(cmsisdap::JtagWireMode mode) override {
      jtagModePort.setMode(static_cast<jtag::WireMode>(mode));
   }
   bool storeMode(cmsisdap::JtagWireMode mode) override {
#if defined(MUPP_MULTI_PERSONALITY) || defined(MUPP_CMSIS_DAP_RV_BRIDGE)
      board::SettingsFlashPage page;
      return personality::PersonalityStore{ page }.storeJtagWireMode(static_cast<uint8_t>(mode), activePersonality);
#else
      static_cast<void>(mode);
      return false;
#endif
   }
   [[nodiscard]] cmsisdap::JtagWireMode storedMode() const override {
      return static_cast<cmsisdap::JtagWireMode>(storedJtagWireMode());
   }
   [[nodiscard]] cmsisdap::JtagWireMode mode() const override {
      return static_cast<cmsisdap::JtagWireMode>(jtagModePort.mode());
   }
   [[nodiscard]] std::optional<cmsisdap::JtagWireMode> wire() const override {
      const auto wire = jtagModePort.wire();
      return wire ? std::optional{ static_cast<cmsisdap::JtagWireMode>(*wire) } : std::nullopt;
   }
};

JtagWireFlash dapJtagWire;
#endif
#if defined(MUPP_CMSIS_DAP_RV_BRIDGE)
// The RISC-V bridge: the JTAG port is the port of the board or the
// emulated RISC-V DTM on the debug wire engine. ID_DAP_Vendor1 sets the
// mode and can store it; auto finds the port at the first JTAG command after DAP_Connect. In a multi image the wire
// pins are separate objects from the ones of wch-link: only the active personality sets them up.
board::RvSwdPins dapRvSwdPins;
wchlink::RvSwdTarget<board::RvSwdPins> dapRvTarget{ dapRvSwdPins, &serialService };
cmsisdap::RvDtmTap dapRvTap{ dapRvTarget };

static_assert(static_cast<uint8_t>(cmsisdap::BridgeMode::Auto) == personality::bridgeModeAuto &&
              static_cast<uint8_t>(cmsisdap::BridgeMode::Auto) + 1 == personality::bridgeModes,
              "the bridge modes of the settings page");

// The stored mode of the bridge: in the settings page, with the personality.
// A store stalls the CPU during the flash write, see board/SettingsFlashPage.h.
class BridgeModeFlash final : public cmsisdap::BridgeModeStore {
   public:
   static cmsisdap::BridgeMode load() {
      board::SettingsFlashPage page;
      const auto settings = personality::PersonalityStore{ page }.loadSettings();
      return static_cast<cmsisdap::BridgeMode>(settings ? settings->bridgeMode : personality::bridgeModeAuto);
   }

   bool store(cmsisdap::BridgeMode mode) override {
      board::SettingsFlashPage page;
      return personality::PersonalityStore{ page }.storeBridgeMode(static_cast<uint8_t>(mode), activePersonality);
   }
};

BridgeModeFlash dapRvModeStore;

// The setting "VPP without an adapter" of ID_DAP_Vendor3: in the settings
// page, with the personality and the bridge mode.
class VppSettingFlash final : public cmsisdap::VppSetting {
   public:
   [[nodiscard]] bool load() const override {
      board::SettingsFlashPage page;
      const auto settings = personality::PersonalityStore{ page }.loadSettings();
      return settings && settings->vppWithoutAdapter;
   }

   bool store(bool allowed) override {
      board::SettingsFlashPage page;
      return personality::PersonalityStore{ page }.storeVppWithoutAdapter(allowed, activePersonality);
   }
};

VppSettingFlash dapVppSetting;
#if defined(MUPP_BOARD_OPENMUPPV1)
const cmsisdap::JtagWire *const dapRvBridgeWire = &dapJtagWire;
#else
const cmsisdap::JtagWire *const dapRvBridgeWire = nullptr;
#endif
cmsisdap::RvBridge dapRvBridge{ targetJtag, dapSwd, dapRvTap, dapRvModeStore, BridgeModeFlash::load(), dapRvBridgeWire };
#endif

// VPP on J4 pin 19 (protocol/Vpp.h) for ID_DAP_Vendor5. Only a board with a
// vpp block and a target gate has it. Only the CH32V307 has the DAC code
// (board/BoardVpp.cpp), and the STM32F1 images have no room for it.
#if defined(CH32V30x_D8C)
constexpr bool hasVpp = board::current.vpp.has_value() && hasTargetGate;

// The setting "VPP without an adapter" (ID_DAP_Vendor3): off in an image
// without the settings page of the bridge
bool vppWithoutAdapter() {
#if defined(MUPP_CMSIS_DAP_RV_BRIDGE)
   return dapVppSetting.load();
#else
   return false;
#endif
}

// The VPP rule of the target gate (board/BoardIdSense.h). A switch-on is a
// connect without a protocol: it reads the adapter ID again.
class GateVpp final : public protocol::VppGate {
   public:
   [[nodiscard]] std::optional<uint16_t> check() override {
      if(!targetGate.check(protocol::TargetProtocol::None) || !targetGate.isVppAllowed(vppWithoutAdapter())) {
         LOG_ERROR(debug::appLog, "VPP: the adapter does not allow VPP");
         return std::nullopt;
      }
      return board::vppLimitMillivolts(targetGate.adapter());
   }
   [[nodiscard]] bool isAllowed() const override {
      return targetGate.isVppAllowed(vppWithoutAdapter());
   }
};

GateVpp dapVppGate;
board::BoardVpp boardVpp{ boardPower };
protocol::Vpp dapVpp{ boardVpp, busyWaitDelay, dapVppGate };
cmsisdap::DapVpp dapVppCommand{ dapVpp };
#endif
const cmsisdap::DeviceInfo dapInfo{
   .vendor = dapVendor,
   .product = dapProduct,
   .serialNumber = dapSerialNumber.data(),
   .firmwareVersion = versionString,
};
#if defined(MUPP_CMSIS_DAP_RV_BRIDGE)
protocol::JtagPort *const dapJtag = &dapRvBridge;
#else
protocol::JtagPort *const dapJtag = &targetJtag;
#endif
// The buffers are separate globals, not a BulkProcessor: a derived class
// costs flash (a vtable and its constructor), and the STM32 app-8k image
// is full.
cmsisdap::PacketBuffers<cmsisdap::Processor::maxPacketSize> dapBuffers;
cmsisdap::Processor dapProcessor{ dapBuffers.view(),  dapSwd,     boardGpio, dapPlatform, dapInfo, dapJtag,
#if defined(MUPP_MULTI_PERSONALITY)
                                  &personalitySwitch,
#else
                                  nullptr,
#endif
                                  uart::dapUart(),    bootloader,
#if defined(MUPP_CMSIS_DAP_RV_BRIDGE)
                                  &dapRvBridge,
#else
                                  nullptr,
#endif
                                  &targetPower };
#if defined(MUPP_CMSIS_DAP_SWO)
// The SWO receiver of the DAP_SWO_* commands and of the SWO trace endpoint,
// on the bulk interface only. Only the CH32V307 boards have it;
// swo/SwoReceiverV30x.cpp checks that the board has the SWO pin.
swo::SwoReceiver dapSwo;
#endif
// The owner of the target pins (protocol/TargetPinOwner.h), for the HID
// interface and for a board without safe debug outputs.
protocol::TargetPinOwner dapPinOwner;
#if defined(MUPP_CMSIS_DAP_HID)
// The CMSIS-DAP v1 (HID) interface: its own processor on the same engines
// and pins. The first interface that drives the pins owns them
// (protocol/TargetPinOwner.h). It has the RISC-V bridge, so that
// DAP_SWJ_Pins re-attaches the wire and ID_DAP_Vendor1 sets the mode. The
// other vendor commands (personality, bootloader, target power) and the
// UART commands are on the v2 interface only. With MUPP_CMSIS_DAP_AVR, the
// vendor commands of this interface are the AVR commands.
#if defined(MUPP_CMSIS_DAP_RV_BRIDGE)
cmsisdap::Bridge *const dapHidBridge = &dapRvBridge;
#else
cmsisdap::Bridge *const dapHidBridge = nullptr;
#endif
// A HID report is fullSpeedPacketSize bytes, also on a high-speed bus.
cmsisdap::PacketBuffers<cmsisdap::Processor::fullSpeedPacketSize> dapHidBuffers;
cmsisdap::Processor dapHidProcessor{
   dapHidBuffers.view(), dapSwd, boardGpio, dapPlatform, dapInfo, dapJtag, nullptr, nullptr, nullptr, dapHidBridge
};
#endif
#if defined(MUPP_CMSIS_DAP_AVR)
// The AVR commands of avrdude and Bloom on the HID interface
// (protocol/avr/EdbgTransport.h), with the ISP engine, the debugWIRE
// engine and the JTAG port on the target pins. The host sends the device
// parameters at the start of each debugWIRE or JTAG session.
board::IspPins ispPins;
board::BoardIsp ispEngine{ ispPins, &serialService };
avr::IspScope<board::BoardIsp> ispScope{ ispEngine };
board::DebugWirePins debugWirePins;
board::BoardDebugWire debugWireEngine{ debugWirePins, &serialService };
board::BoardDebugWireTarget debugWireTarget{ debugWireEngine, avr::DwDevice{} };
avr::Avr8Scope<board::BoardDebugWireTarget> debugWireScope{ debugWireTarget };
avr::AvrJtagTarget avrJtagTarget{ targetJtag };
avr::Avr8Scope<avr::AvrJtagTarget> avrJtagScope{ avrJtagTarget };
avr::Avr8Select avr8Scope{ debugWireScope, avrJtagScope };
const avr::ToolInfo edbgTool{
   .name = dapProduct,
   .serialNumber = dapSerialNumber.data(),
   .hardwareVersion = 0,
   .firmwareMajor = VERSION_MAJOR,
   .firmwareMinor = VERSION_MINOR,
   .firmwareBuild = VERSION_BUILD,
};
avr::EdbgTransport edbgTransport{ edbgTool, ispScope, avr8Scope, dapHidProcessor, &targetPower, &dapPinOwner };
#endif

// The chip UID as the 24 hexadecimal digits of the USB serial number
// string (usb/UsbDescriptors.h: SerialNumber), so the host tools see one
// serial number in the USB string and in DAP_Info.
void setDapSerialNumber() {
   std::array<uint8_t, hw::Uid::SizeBytes> uid{};
   hw::Uid::read(uid);
   constexpr char digits[] = "0123456789ABCDEF";
   for(std::size_t i = 0; i < uid.size(); ++i) {
      dapSerialNumber[2 * i] = digits[uid[i] >> 4];
      dapSerialNumber[2 * i + 1] = digits[uid[i] & 0x0F];
   }
}

// The CMSIS-DAP processor has no periodic work: UsbStack::poll() runs it.
void startDap() {
   setDapSerialNumber();
#if defined(MUPP_CMSIS_DAP_SWO)
   // The bulk interface has the SWO trace endpoint (usb/CmsisDapDescriptors.h).
   dapProcessor.setSwo(dapSwo, true);
#endif
#if defined(MUPP_CMSIS_DAP_HID) || defined(MUPP_CMSIS_DAP_SWIM)
   dapProcessor.sharePins(dapPinOwner, protocol::PinClient::CmsisDapBulk);
#endif
#if defined(MUPP_CMSIS_DAP_HID)
   dapHidProcessor.sharePins(dapPinOwner, protocol::PinClient::CmsisDapHid);
#endif
#if defined(MUPP_CMSIS_DAP_SWIM)
   // The ST-Link interface (interface 0)
   stlinkSwimProcessor.sharePins(dapPinOwner, protocol::PinClient::StLinkSwim);
#endif
#if defined(MUPP_CMSIS_DAP_AVR)
   dapHidProcessor.setVendorCommands(edbgTransport);
#endif
   // ID_DAP_Vendor6: only on a board with UART_TX_DIR
   if(cmsisdap::UartWire *wire = uart::uartWire(); wire != nullptr) {
      dapProcessor.setUartWire(*wire);
   }
#if defined(MUPP_BOARD_OPENMUPPV1)
   dapProcessor.setJtagWire(dapJtagWire);
#endif
#if defined(CH32V30x_D8C)
   if constexpr(hasVpp) {
      dapProcessor.setVpp(dapVppCommand);
   }
#endif
   if constexpr(hasTargetGate) {
      dapProcessor.setTargetGate(targetGate);
      dapProcessor.setIdSource(dapIdSource);
#if defined(MUPP_CMSIS_DAP_HID)
      dapHidProcessor.setTargetGate(targetGate);
#endif
#if defined(MUPP_CMSIS_DAP_AVR)
      edbgTransport.setTargetGate(targetGate);
#endif
#if defined(MUPP_CMSIS_DAP_RV_BRIDGE)
      // The settings page is in the image with the bridge
      dapProcessor.setVppSetting(dapVppSetting);
#endif
   }
}

#endif

#if defined(MUPP_WITH_VERSALOON)

// --- Versaloon --------------------------------------------------------
protocol::UsbToAll usbToAll{ busyWaitDelay };
protocol::GpioBlock gpioBlock{ boardGpio };
protocol::JtagRawBlock jtagRawBlock{ targetJtag };
protocol::SwdBlock swdBlock{ boardSwd };
protocol::PowerBlock powerBlock{ targetPower };
const usb::UsbStack::VersaloonDeps versaloonDeps{
   .usbToXxx = &usbToAll,
};

// Adds the blocks of USB_TO_ALL before the first command
void startVersaloon() {
   if(!usbToAll.add(gpioBlock)) {
      LOG_ERROR(debug::appLog, "USB_TO_ALL: cannot add the GPIO block");
   }
   if(!usbToAll.add(jtagRawBlock)) {
      LOG_ERROR(debug::appLog, "USB_TO_ALL: cannot add the JTAG_RAW block");
   }
   if(!usbToAll.add(swdBlock)) {
      LOG_ERROR(debug::appLog, "USB_TO_ALL: cannot add the SWD block");
   }
   if(!usbToAll.add(powerBlock)) {
      LOG_ERROR(debug::appLog, "USB_TO_ALL: cannot add the POWER block");
   }
   usbToAll.setTargetVoltage(&powerBlock);
   if constexpr(hasTargetGate) {
      gpioBlock.setTargetGate(targetGate);
      jtagRawBlock.setTargetGate(targetGate);
      swdBlock.setTargetGate(targetGate);
   }
}

#endif

usb::UsbStack usbStack{ activePersonality, usb::UsbStack::Functions{
#if defined(MUPP_WITH_VERSALOON)
                                           .versaloon = &versaloonDeps,
#else
                                           .versaloon = nullptr,
#endif
#if defined(MUPP_WITH_CMSIS_DAP)
                                           .dap = &dapProcessor,
#else
                                           .dap = nullptr,
#endif
#if defined(MUPP_CMSIS_DAP_HID)
                                           .dapHid = &dapHidProcessor,
#else
                                           .dapHid = nullptr,
#endif
#if defined(MUPP_WITH_WCH_LINK)
                                           .wch = &wchProcessor,
#else
                                           .wch = nullptr,
#endif
#if defined(MUPP_USB_STLINK_SWIM)
                                           .stlinkSwim = &stlinkSwimProcessor,
#else
                                           .stlinkSwim = nullptr,
#endif
#if defined(MUPP_MULTI_PERSONALITY)
                                           .personalitySwitch = &personalitySwitch,
#else
                                           .personalitySwitch = nullptr,
#endif
                                           .bootloader = bootloader,
                                           .identity = art::span<uint8_t>(identity.data(), identity.size()),
                                           } };

#if defined(MUPP_WITH_VERSALOON) || defined(MUPP_WITH_CMSIS_DAP) || defined(MUPP_USB_STLINK_SWIM)
// A command runs only after usbStack.start(), so the USB device and the
// bridge run. Only the Versaloon, CMSIS-DAP and SWIM engines call it. As in the
// main loop, the bridge runs only with the serial port, and the log sends to
// the CDC port only with the serial port.
void SerialService::service() {
#if defined(MUPP_CMSIS_DAP_SWO)
   // The Manchester decoder keeps up with the edges during the command.
   dapSwo.poll();
#endif
   usbStack.pollSerial();
   debug::pollLog(usbStack);
   if(usbStack.hasSerialPort()) {
      uart::pollBridge();
   }
}
#endif

#if defined(MUPP_MULTI_PERSONALITY)

// --- Personality switch -----------------------------------------------
// Stores the personality and resets. The USB device then enumerates with
// the descriptors of that personality. When the store fails, the reset
// keeps the active personality.
[[noreturn]] void switchPersonality(Personality target) {
   LOG_INFO(debug::appLog, "Switch to the %s personality", personality::name(target));
   usbStack.disconnect();
   board::SettingsFlashPage page;
   static_cast<void>(personality::PersonalityStore{ page }.store(target));
   NVIC_SystemReset();
   for(;;) {
   }
}

// The key gesture and the switch commands. The key gesture gives the
// request when the key has been down for 3 s, and the LEDs flash. The
// reset waits for the release of the key, with a 50 ms debounce: a key
// that is down at the reset starts the bootloader.
void pollPersonality(uint64_t nowMs) {
   bool keyDown = false;
   if(const auto key = board::current.key) {
      keyDown = board::isAsserted(*key);
      if(keyGesture.update(keyDown, nowMs)) {
         personalitySwitch.request(personality::next(personalitySwitch.active()), personality::PersonalitySwitch::flashDelayMs);
      }
   }
   // The reset waits for the release of the key (PersonalitySwitch.h)
   if(personalitySwitch.isDue(nowMs, keyDown)) {
      switchPersonality(*personalitySwitch.requested());
   }
}

#endif

// --- The active personality -------------------------------------------
// Before the first command
void startProtocol() {
   boardPower.init();
   if constexpr(hasTargetGate) {
      targetGate.init();
#if defined(MUPP_WITH_VERSALOON) || defined(MUPP_WITH_CMSIS_DAP)
      targetPower.setTargetGate(targetGate);
#endif
#if defined(MUPP_WITH_WCH_LINK)
      wchProcessor.setTargetGate(targetGate);
#endif
   }
#if defined(MUPP_WITH_CMSIS_DAP)
   if(isActive(Personality::CmsisDap)) {
      startDap();
   }
#endif
#if defined(MUPP_WITH_VERSALOON)
   if(isActive(Personality::Versaloon)) {
      startVersaloon();
   }
#endif
}

// The reset of the switch request on EP0 (boot::resetCode). The start-up
// then turns off the target supply and VPP, and keeps the stored
// personality and bridge mode. The reset waits for the release of the key
// (boot::DelayedRequest::isDue()). A pending personality switch also
// resets, so it goes first: a reset now would lose the switch.
void pollReset(uint64_t nowMs) {
#if defined(MUPP_MULTI_PERSONALITY)
   if(personalitySwitch.requested()) {
      return;
   }
#endif
   const auto key = board::current.key;
   if(usbStack.isResetDue(nowMs, key && board::isAsserted(*key))) {
      LOG_INFO(debug::appLog, "Reset on the host request");
      usbStack.disconnect();
      NVIC_SystemReset();
   }
}

void beforeUsbPoll(uint64_t nowMs) {
   // Only the images with the bootloader entry link boot::enterBootloader()
   if constexpr(hasBootloaderEntry) {
      // On OpenMUPP v1 the key is on BOOT0: a key that is down at the reset
      // starts the ROM ISP of WCH, not openmupp-bootloader.
      const auto key = board::current.key;
      if(bootloaderEntry.isDue(nowMs, key && board::isAsserted(*key))) {
         boot::enterBootloader();
      }
   }
#if defined(MUPP_MULTI_PERSONALITY)
   pollPersonality(nowMs);
#endif
   pollReset(nowMs);
}

uint32_t probeErrorCount();

#if defined(MUPP_WITH_CMSIS_DAP) && defined(CH32V30x_D8C)
// VPP goes off when the VPP rule does not allow it any more, at a short or
// an overvoltage (protocol/Vpp.h), and at each probe error.
void pollVpp(uint64_t nowMs) {
   if constexpr(hasVpp) {
      if(dapVpp.poll(nowMs)) {
         LOG_ERROR(debug::appLog, "VPP: off: the VPP rule, a short on pin 19 or an overvoltage");
      }
      static uint32_t seenErrors = 0;
      const uint32_t errors = probeErrorCount();
      if(errors != seenErrors) {
         seenErrors = errors;
         if(dapVpp.isOn()) {
            dapVpp.switchOff();
            LOG_ERROR(debug::appLog, "VPP: off after a probe error");
         }
      }
   }
}
#endif

void afterUsbPoll([[maybe_unused]] uint64_t nowMs) {
#if defined(MUPP_CMSIS_DAP_SWO)
   // The Manchester decoder (swo/SwoReceiver.h). The DMA interrupts of the
   // edges end the WFI, and the SysTick each millisecond.
   dapSwo.poll();
#endif
#if defined(MUPP_WITH_VERSALOON) || defined(MUPP_WITH_CMSIS_DAP)
   // Switches the target supply off when the rail drops. Only the active
   // personality switches the supply on.
   targetPower.poll(nowMs);
   static uint32_t loggedFaults = 0;
   if(targetPower.faultCount() != loggedFaults) {
      loggedFaults = targetPower.faultCount();
      LOG_ERROR(debug::appLog, "target power: a switch fault turned the supply off");
   }
#endif
#if defined(MUPP_WITH_CMSIS_DAP) && defined(CH32V30x_D8C)
   pollVpp(nowMs);
#endif
}

// Number of JTAG and SWD errors of the active personality and of the failed
// connect self-tests (board/BoardTargetDrive.h), for the error LED. It
// wraps at 2^32: only the difference between two values counts.
uint32_t personalityErrorCount() {
#if defined(MUPP_WITH_VERSALOON)
   if(isActive(Personality::Versaloon)) {
      return swdBlock.errorCount();
   }
#endif
#if defined(MUPP_WITH_CMSIS_DAP)
   if(isActive(Personality::CmsisDap)) {
#if defined(MUPP_CMSIS_DAP_HID)
      return dapProcessor.errorCount() + dapHidProcessor.errorCount();
#else
      return dapProcessor.errorCount();
#endif
   }
#endif
   return 0;
}

// The errors above and the target power faults
uint32_t probeErrorCount() {
#if defined(MUPP_WITH_VERSALOON) || defined(MUPP_WITH_CMSIS_DAP)
   return personalityErrorCount() + board::selfTestErrors + targetPower.faultCount();
#else
   return personalityErrorCount() + board::selfTestErrors;
#endif
}

// True while the target gate refuses the target: a board ID that is not a
// known revision, an ADC that fails, or an adapter fault (pin 16 shorted to
// GND). It reads the adapter ID each gateFaultIntervalMs, also between
// the connects, so the state LED shows a short when it occurs.
constexpr uint32_t gateFaultIntervalMs = 100; // docs/boards.md
bool isGateFault(uint64_t nowMs) {
   if constexpr(!hasTargetGate) {
      return false;
   }
   static bool fault = false;
   static bool read = false;
   static uint64_t lastMs = 0;
   if(!read || nowMs >= lastMs + gateFaultIntervalMs) {
      read = true;
      lastMs = nowMs;
      fault = !board::isTargetAllowed(targetGate.isBoardKnown(), targetGate.readAdapterNow());
   }
   return fault;
}

constexpr Heartbeat clockFaultBlink{ Heartbeat::clockFault };
ActivityLed activityLed;
ErrorLed errorLed;
TargetPowerLed targetPowerLed;

// Drives the LEDs (docs/boards.md, "LEDs"). Call it in each main loop
// iteration, after the USB poll.
void updateLeds(uint64_t nowMs, bool clockFromCrystal) {
#if defined(MUPP_MULTI_PERSONALITY)
   // The key gesture flashes all LEDs before the switch.
   if(const auto flash = personalitySwitch.indication(nowMs)) {
      board::setLed(board::Led::Power, *flash);
      board::showState(*flash ? board::StateShow::Activity : board::StateShow::Idle);
      board::setLed(board::Led::Usb, *flash);
      return;
   }
#endif
   if(boardPower.hasSense() && targetPowerLed.isDue(nowMs)) {
      targetPowerLed.update(nowMs, boardPower.senseMillivolts());
   }
   activityLed.update(nowMs, usbStack.commandCount());
   errorLed.update(nowMs, probeErrorCount());
   board::setLed(board::Led::Power, targetPowerLed.isOn());
   // A probe error replaces the activity for some time (ErrorLed.h). A
   // gate fault keeps the state LED on.
   using board::StateShow;
   StateShow show = activityLed.isOn() ? StateShow::Activity : StateShow::Idle;
   if(!clockFromCrystal) {
      show = clockFaultBlink.isOn(nowMs) ? StateShow::Fault : StateShow::Idle;
   } else if(isGateFault(nowMs)) {
      show = StateShow::Fault;
   } else if(errorLed.isActive()) {
      show = errorLed.isOn() ? StateShow::Fault : StateShow::Idle;
   }
   board::showState(show);
   board::setLed(board::Led::Usb, usbStack.isConfigured());
}

#if defined(MUPP_SWIM_BENCH)
// The SWIM bench test (docs/swim.md, "Bench test"): each second NRST low,
// the entry sequence, one ROTF of SWIM_CSR at low speed, HS set with a
// WOTF, one ROTF of SWIM_CSR at high speed, NRST released. It uses the
// debug pins without the pin owner: no host tool may use the probe.
void swimBench(uint64_t nowMs) {
   static uint64_t nextMs = 2000;
   if(nowMs < nextMs) {
      return;
   }
   nextMs = nowMs + 1000;
   static board::SwimWire wire;
   static board::BoardSwim engine{ wire };
   engine.connect();
   engine.setReset(true);
   const swim::SwimStatus entry = engine.enter();
   constexpr uint32_t swimCsr = 0x7F80;
   uint8_t csr = 0;
   const swim::SwimStatus read = entry == swim::SwimStatus::Ok ? engine.rotf(swimCsr, &csr, 1) : entry;
   // High speed: SAFE_MASK, SWIM_DM and HS at low speed (as OpenOCD), then
   // the high-speed bit format for the second ROTF
   constexpr uint8_t csrHighSpeed = 0xB0;
   const swim::SwimStatus write = read == swim::SwimStatus::Ok ? engine.wotf(swimCsr, &csrHighSpeed, 1) : read;
   engine.setSpeed(true);
   uint8_t csrHs = 0;
   const swim::SwimStatus readHs = write == swim::SwimStatus::Ok ? engine.rotf(swimCsr, &csrHs, 1) : write;
   engine.setReset(false);
   LOG_INFO(debug::appLog, "SWIM bench: enter %u, sync %u cycles, ROTF %u, SWIM_CSR 0x%02x, WOTF HS %u, HS ROTF %u, SWIM_CSR 0x%02x",
            static_cast<unsigned>(entry), static_cast<unsigned>(engine.syncCycles()), static_cast<unsigned>(read),
            static_cast<unsigned>(csr), static_cast<unsigned>(write), static_cast<unsigned>(readHs),
            static_cast<unsigned>(csrHs));
   engine.disconnect();
}
#endif

// On the STM32H5, a debugger reads zeros from the memory bus while the
// core sleeps in WFI, and DBGMCU_CR has no DBG_SLEEP bit (#115).
bool isDebuggerConnected() {
#if defined(__riscv)
   // The QingKe V4F has no register that shows a debugger. Not checked: if WFI breaks the debug link of the probe
   // MCU (PA13, PA14), return true here.
   return false;
#elif defined(DCB)
   return (DCB->DHCSR & DCB_DHCSR_C_DEBUGEN_Msk) != 0;
#else
   return (CoreDebug->DHCSR & CoreDebug_DHCSR_C_DEBUGEN_Msk) != 0;
#endif
}

} // namespace

int main() {
   // os_startup_initialize_hardware() (initialize_hardware.cpp) set up the
   // clocks and the board pins before main().
   const bool clockFromCrystal = hardware::isClockFromCrystal();

   debug::startLog();
   // The board names are string literals, so name.data() ends with a NUL.
   LOG_INFO(debug::appLog, "openmupp %s, board %s", versionString, board::current.name.data());
   startProtocol();

   // USB needs the 48 MHz clock from the PLL. Without the crystal the
   // device stays disconnected, and the UART bridge is off.
   if(clockFromCrystal) {
      if(usbStack.hasSerialPort()) {
         uart::startBridge(usbStack);
      }
      usbStack.start();
   }

   for(;;) {
      // One SysTick is 1 ms (initialize_hardware.cpp)
      const auto nowMs = static_cast<uint64_t>(getUptimeTicks());
      beforeUsbPoll(nowMs);
      if(clockFromCrystal) {
         usbStack.poll();
         if(usbStack.hasSerialPort()) {
            uart::pollBridge();
         }
      }
      // Also without USB: the debug UART carries the log then
      debug::pollLog(usbStack);
      afterUsbPoll(nowMs);
#if defined(MUPP_SWIM_BENCH)
      swimBench(nowMs);
#endif
      updateLeds(nowMs, clockFromCrystal);
      // The SysTick and the USB interrupt end the WFI.
      // Sleep only when no USB event waits. An event that came after the
      // USB poll has no pending interrupt to end the WFI: the interrupt
      // handler already ran, or the main loop queued the event itself (the
      // double-buffered OUT endpoint reports a waiting packet when it is
      // armed again).
#if defined(__riscv)
      // The QingKe V4F does not end the WFI for a pending interrupt while MIE is 0 (measured on the
      // CH32V307), so the interrupts stay enabled. An interrupt between the check and the WFI is not
      // lost, but the core then sleeps until the next one: at most one SysTick (1 ms).
      if(!isDebuggerConnected() && (!clockFromCrystal || !usbStack.hasPendingEvents())) {
         __WFI();
      }
#else
      // With the interrupts masked, an interrupt still ends the WFI, and its handler runs after __enable_irq().
      __disable_irq();
      if(!isDebuggerConnected() && (!clockFromCrystal || !usbStack.hasPendingEvents())) {
         __WFI();
      }
      __enable_irq();
#endif
   }
}
