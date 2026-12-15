// SPDX-License-Identifier: GPL-3.0-or-later

#include "usb/StLinkSwimFunction.h"

namespace usb {

StLinkSwimFunction::StLinkSwimFunction(::stlink::StLinkSwimProcessor &processor)
   : VendorBulkFunction(stlink::stlinkInterface,
                        art::usb::VendorBulkEndpoints{ .out = stlink::outEndpoint, .in = stlink::inEndpoint, .maxPacketSize = stlink::packetSize })
   , processor_(processor) {
}

bool StLinkSwimFunction::poll() {
   if(!isConfigured() || !processor_.runNext()) {
      return false;
   }
   // Send the reply at once, before the next command runs.
   sendReply();
   resume();
   return true;
}

bool StLinkSwimFunction::dataReceived(art::span<const uint8_t> packet) {
   // The OUT endpoint is held while the processor takes no packet, so a
   // packet that arrives here always fits. poll() runs it.
   if(!packet.empty()) {
      ++commandCount_;
      processor_.submit(packet);
   }
   return processor_.canSubmit();
}

void StLinkSwimFunction::transferSent() {
   processor_.popReply();
   resume();
}

void StLinkSwimFunction::dataPathClosed() {
   processor_.hostGone();
}

void StLinkSwimFunction::sendReply() {
   if(isInTransferBusy() || !processor_.hasReply()) {
      return;
   }
   if(!sendInTransfer(processor_.reply(), ZeroLengthPacket::Never)) {
      processor_.popReply();
   }
}

void StLinkSwimFunction::resume() {
   if(isOutHeld() && processor_.canSubmit()) {
      resumeOut();
   }
}

} // namespace usb
