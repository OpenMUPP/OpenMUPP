// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The ST-Link interface in SWIM mode (interface 0, usb/StLinkSwimDescriptors.h)
// on the processor of protocol/stlink/StLinkSwimProcessor.h, in the swim
// personality and in the cmsis-dap personality with MUPP_CMSIS_DAP_SWIM.
// Hardware-independent: the host unit tests run it on a fake controller.
//
// - Bulk OUT 0x02: each packet goes to the processor
//   (StLinkSwimProcessor::submit()): a command, or data of WRITEMEM. The
//   endpoint is held (NAK) while the processor takes no packet: a command
//   waits, or a reply is not sent yet.
// - Bulk IN 0x81: each reply is one transfer in packets of the bus packet
//   size, without a zero-length packet. The host reads exactly the length
//   of the reply (READBUF: up to 6144 bytes), and a ZLP would end its next
//   read.
//
// poll() runs one command or one SWIM frame (StLinkSwimProcessor::runNext())
// in the main loop, outside the delivery of the OUT packet. The USB events
// that come during a frame are delivered between two frames, so a
// READSTATUS gets its busy reply while a READMEM runs.
//
// When the host closes the interface (bus reset or deconfigure), the
// function calls StLinkSwimProcessor::hostGone(): it leaves the SWIM mode
// and gives the target pins back. A suspend changes nothing: the host must
// send EXIT.

#include <cstdint>
#include <usb/VendorBulkFunction.h>

#include "protocol/stlink/StLinkSwimProcessor.h"
#include "usb/StLinkSwimDescriptors.h"

namespace usb {

class StLinkSwimFunction final : public art::usb::VendorBulkFunction {
   public:
   // The processor must outlive the function.
   explicit StLinkSwimFunction(::stlink::StLinkSwimProcessor &processor);

   // Runs the received command or the next frame, and sends the reply.
   // Returns false when it did nothing. Call it in the main loop after the
   // USB events, and deliver the USB events again before the next call.
   bool poll();

   // Number of OUT packets received. It wraps at 2^32.
   [[nodiscard]] uint32_t commandCount() const {
      return commandCount_;
   }

   protected:
   bool dataReceived(art::span<const uint8_t> packet) override;
   void transferSent() override;
   void dataPathClosed() override;

   private:
   // Starts the IN transfer of the reply, if the IN endpoint is free. A
   // reply that cannot be sent (not configured) is dropped.
   void sendReply();
   // Arms the OUT endpoint again when the processor takes a packet.
   void resume();

   ::stlink::StLinkSwimProcessor &processor_;
   uint32_t commandCount_{ 0 };
};

} // namespace usb
