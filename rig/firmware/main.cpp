// SPDX-License-Identifier: GPL-3.0-or-later
// The rig firmware of the factory test rig (docs/rig-firmware.md). The USR
// key starts the test. The green LED shows PASS and the red LED shows FAIL
// until the next start. The start-up code (src/initialize_hardware.cpp) sets
// the clocks, the LEDs and the key of the YD board before main().

#include "Hardware.h"
#include "board/Board.h"
#include "board/BoardPins.h"
#include "board/Leds.h"
#include "firmware/DigitalTest.h"
#include "firmware/RigBoard.h"
#include "firmware/RigLink.h"
#include "firmware/RigUsb.h"

#include <cmsis_device.h>
#include <utils/Timekeeping.h>

namespace {

static_assert(board::current.name == "ydch32v307", "the rig firmware runs on the YD-CH32V307VCT6 board only");

// The LEDs of the YD board: green (PB4) is the state LED, red (PA15) the USB
// LED of the probe firmware
constexpr board::Led passLed = board::Led::State;
constexpr board::Led failLed = board::Led::Usb;

// A key press must be stable this long
constexpr uint32_t debounceMs = 20;

rig::RigBoard rigBoard;
rig::RigUsb rigUsb{ rig::protocol::Endpoint::Rig };
rig::RigLink link{ rigUsb };
rig::DigitalTest digitalTest{ rigBoard, link };

bool keyDown() {
   return board::isAsserted(*board::current.key);
}

void showResult(bool pass) {
   board::setLed(passLed, pass);
   board::setLed(failLed, !pass);
}

} // namespace

int main() {
   rigBoard.init();
   board::setLed(passLed, false);
   board::setLed(failLed, false);
   // USB needs the crystal. Without it, the rig shows FAIL and does not test.
   if(!hardware::isClockFromCrystal()) {
      showResult(false);
      for(;;) {
         __WFI();
      }
   }
   rigUsb.start();

   bool wasDown = false;
   uint32_t downSinceMs = 0;
   for(;;) {
      rigUsb.poll();
      link.service();
      const uint32_t nowMs = rigUsb.nowMs();
      bool down = keyDown();
      if(down && !wasDown) {
         downSinceMs = nowMs;
      }
      if(down && nowMs - downSinceMs >= debounceMs && rigUsb.isConfigured()) {
         // Both LEDs on while the test runs
         board::setLed(passLed, true);
         board::setLed(failLed, true);
         showResult(digitalTest.run());
         // Wait for the release: one press starts one test
         while(keyDown()) {
            rigUsb.poll();
            link.service();
         }
         down = false;
      }
      wasDown = down;
      // The SysTick and the USB interrupt end the WFI (see src/main.cpp)
      if(!rigUsb.hasPendingEvents()) {
         __WFI();
      }
   }
}
