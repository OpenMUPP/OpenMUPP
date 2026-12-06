// SPDX-License-Identifier: GPL-3.0-or-later
// The DUT test image of the factory test rig (docs/rig-dut-image.md). It runs on
// the OpenMUPP v1 board under test and does what the rig tells it through
// the host program. The start-up code (src/initialize_hardware.cpp) sets
// the clocks and the safe state of the board pins before main().

#include "Hardware.h"
#include "board/Board.h"
#include "board/BoardPower.h"
#include "board/BoardVpp.h"
#include "board/Leds.h"
#include "dut/DutBoard.h"
#include "dut/DutCommands.h"
#include "dut/DutGate.h"
#include "firmware/RigUsb.h"
#include "protocol/Delay.h"
#include "protocol/TargetPower.h"
#include "protocol/Vpp.h"

#include <array>
#include <cmsis_device.h>
#include <delaybusywait.h>
#include <utils/Timekeeping.h>

namespace {

static_assert(board::current.name == "openmuppv1", "the DUT test image runs on OpenMUPP v1 only");

class BusyWaitDelay final : public protocol::Delay {
   public:
   void microseconds(uint16_t us) override {
      delayuS(us);
   }
   void milliseconds(uint16_t ms) override {
      delaymS(ms);
   }
};

BusyWaitDelay delay;
board::BoardPower boardPower;
board::BoardVpp boardVpp{ boardPower };
rig::dut::DutBoard dutBoard{ boardPower };
rig::dut::DutTargetGate targetGate{ dutBoard };
rig::dut::DutVppGate vppGate{ dutBoard };
protocol::TargetPower targetPower{ boardPower, delay };
protocol::Vpp vpp{ boardVpp, delay, vppGate };
rig::dut::DutCommands commands{ dutBoard, targetPower, vpp };
rig::RigUsb usb{ rig::protocol::Endpoint::Dut };
rig::protocol::Decoder decoder;

void answer(const rig::protocol::Frame &request) {
   const auto reply = commands.handle(request);
   if(!reply) {
      return;
   }
   std::array<uint8_t, rig::protocol::maxFrameSize> bytes{};
   const std::size_t size = rig::protocol::encode(*reply, bytes);
   // A full port drops the reply: the rig reports the timeout
   static_cast<void>(usb.write({ bytes.data(), size }));
}

} // namespace

int main() {
   boardPower.init();
   targetPower.setTargetGate(targetGate);
   commands.reset();
   // USB needs the crystal. Without it, the red LED shows the fault.
   if(!hardware::isClockFromCrystal()) {
      board::setLed(board::Led::State, true);
      for(;;) {
         __WFI();
      }
   }
   usb.start();

   for(;;) {
      usb.poll();
      std::array<uint8_t, rig::protocol::maxFrameSize> bytes{};
      const std::size_t count = usb.read(bytes);
      for(std::size_t i = 0; i < count; ++i) {
         for(auto frame = decoder.push(bytes[i]); frame; frame = decoder.next()) {
            answer(*frame);
         }
      }
      // The fault handling of the target supply and of VPP
      const uint64_t nowMs = getUptimeTicks();
      targetPower.poll(nowMs);
      static_cast<void>(vpp.poll(nowMs));
      // The SysTick and the USB interrupt end the WFI (see src/main.cpp)
      if(count == 0 && !usb.hasPendingEvents()) {
         __WFI();
      }
   }
}
