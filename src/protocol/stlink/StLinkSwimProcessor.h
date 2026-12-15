// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// The ST-Link/V2 command processor in SWIM mode (docs/swim.md, "Commands",
// "Status" and "Firmware behaviour"). Hardware-independent and
// transport-independent: it runs on a SwimPort (SwimPort.h), and the host
// unit tests replay USB traces through it on a mock STM8 target.
//
// The host sends each command as one 16-byte packet. WRITEMEM has an OUT
// data phase. Some commands have one IN reply of a fixed length:
//
//   f1     GET_VERSION       -> 6 bytes: V2, JTAG 0, SWIM 7, VID, PID
//   f2 21  DEBUG_EXIT        nothing
//   f3 07  DFU_EXIT          nothing
//   f5     GET_CURRENT_MODE  -> [mode][00]: 00 idle, 03 SWIM
//   f4 00  ENTER             mode 03, takes the target pins
//   f4 01  EXIT              mode 00, gives the target pins back
//   f4 02  READ_CAP          -> 00 01 02 07 00 00 00 00 (real probe)
//   f4 03  SPEED nn          the bit format: 00 low, 01 high speed
//   f4 04  ENTER_SEQ         the entry sequence and the sync frame
//   f4 05  GEN_RST           the SWIM SRST frame
//   f4 06  RESET             the communication reset and the sync frame
//   f4 07  ASSERT_RESET      NRST low
//   f4 08  DEASSERT_RESET    NRST released
//   f4 09  READSTATUS        -> [code][bytes done, 24 bits LE]
//   f4 0a  WRITEMEM len16 addr32 d0..d7, then len - 8 bytes of data
//   f4 0b  READMEM len16 addr32: into the read buffer
//   f4 0c  READBUF           -> the len bytes of the last READMEM
//   f4 0d  READBUFSIZE       -> 00 18 (6144, LE)
//
// Other commands have no reply and do nothing. GET_TARGET_VOLTAGE (f7)
// is one of them: the hosts send it only for a JTAG version of 13 or more.
//
// Status (READSTATUS) of the commands from SPEED to READMEM:
// - 01 (busy) while the command runs, with the bytes done of READMEM and
//   WRITEMEM. The bytes done thus change while busy, as stm8flash needs.
// - 00 (OK) at the end, with the bytes done (0 for a command without
//   data).
// - 04 when the target does not answer: no sync frame, no ACK or data bit,
//   or NACK until the time limit of the engine. The real probe status for
//   this case is not captured (docs/swim.md, "Open questions").
// - 05 (bad state) before ENTER, while another function owns the target
//   pins, or for a length of more than bufferSize bytes.
//
// - READMEM reads ROTF frames of 128 bytes into the read buffer of
//   bufferSize bytes (as the real probe): OpenOCD sends READBUF only after
//   an OK status, so all bytes must be read before.
// - WRITEMEM streams: WOTF frames of up to 255 bytes go out while the data
//   packets come in. The data waits in the read buffer, so a write needs no
//   RAM of its own. READBUF after a WRITEMEM thus gives no valid data.
// - A command other than READSTATUS stops a command that still runs.
// - Target pins: ENTER takes them (sharePins()). While another function
//   owns them, each status command tries again, and its status is 05.
//
// The transport calls submit() for each OUT packet, when canSubmit() is
// true, and runNext() in the main loop. runNext() runs one command, or one
// frame of a running command. Thus a READSTATUS between two frames gets
// its reply at once. Both calls must come from the same context.

#include <array>
#include <cstddef>
#include <cstdint>
#include <utils/compat/span.h>

#include "protocol/TargetPinOwner.h"
#include "protocol/stlink/SwimPort.h"

namespace stlink {

namespace command {
inline constexpr uint8_t getVersion = 0xf1;
inline constexpr uint8_t debug = 0xf2;
inline constexpr uint8_t dfu = 0xf3;
inline constexpr uint8_t swim = 0xf4;
inline constexpr uint8_t getCurrentMode = 0xf5;
} // namespace command

// The sub-commands of f4
namespace swimcmd {
inline constexpr uint8_t enter = 0x00;
inline constexpr uint8_t exit = 0x01;
inline constexpr uint8_t readCap = 0x02;
inline constexpr uint8_t speed = 0x03;
inline constexpr uint8_t enterSeq = 0x04;
inline constexpr uint8_t genRst = 0x05;
inline constexpr uint8_t reset = 0x06;
inline constexpr uint8_t assertReset = 0x07;
inline constexpr uint8_t deassertReset = 0x08;
inline constexpr uint8_t readStatus = 0x09;
inline constexpr uint8_t writeMem = 0x0a;
inline constexpr uint8_t readMem = 0x0b;
inline constexpr uint8_t readBuf = 0x0c;
inline constexpr uint8_t readBufSize = 0x0d;
} // namespace swimcmd

namespace mode {
inline constexpr uint8_t idle = 0x00;
inline constexpr uint8_t swim = 0x03;
} // namespace mode

namespace status {
inline constexpr uint8_t ok = 0x00;
inline constexpr uint8_t busy = 0x01;
inline constexpr uint8_t noResponse = 0x04;
inline constexpr uint8_t badState = 0x05;
} // namespace status

// GET_VERSION: ST-Link version 2, JTAG version 0, SWIM version 7, as the
// real probe. JTAG 0 makes the hosts refuse SWD and JTAG.
inline constexpr uint16_t versionWord = (2u << 12) | (0u << 6) | 7u;
// READ_CAP of the real probe with SWIM version 7
inline constexpr std::array<uint8_t, 8> readCapReply{ 0x00, 0x01, 0x02, 0x07, 0x00, 0x00, 0x00, 0x00 };

class StLinkSwimProcessor {
   public:
   static constexpr std::size_t commandSize = 16;
   // The read buffer (STLINK_SWIM_DATA_SIZE of OpenOCD, READBUFSIZE)
   static constexpr uint32_t bufferSize = 6144;
   // The data bytes of WRITEMEM in the command packet
   static constexpr uint32_t commandDataSize = 8;

   // vid and pid: the USB ID in the GET_VERSION reply. The hosts read it
   // from there, not from the descriptor.
   StLinkSwimProcessor(SwimPort &port, uint16_t vid, uint16_t pid)
      : port_(port)
      , vid_(vid)
      , pid_(pid) {
   }

   // ENTER takes the pins from owner for client. The owner must outlive
   // the processor. Without an owner, ENTER always gets the pins.
   void sharePins(protocol::TargetPinOwner &owner, protocol::PinClient client) {
      owner_ = &owner;
      client_ = client;
   }

   // True in the data phase of WRITEMEM, else when no command waits and no
   // reply is unsent.
   [[nodiscard]] bool canSubmit() const {
      return dataRemaining_ != 0 || (!hasRequest_ && replyLength_ == 0);
   }

   // An OUT packet: a command, or data of WRITEMEM. Needs canSubmit(). A
   // command keeps its first commandSize bytes.
   void submit(art::span<const uint8_t> packet);

   // Runs the stored command, else one frame of the running command.
   // Returns false when it did nothing.
   bool runNext();

   [[nodiscard]] bool hasReply() const {
      return replyLength_ != 0;
   }
   // The reply, valid until popReply()
   [[nodiscard]] art::span<const uint8_t> reply() const {
      return { replyData_, replyLength_ };
   }
   void popReply() {
      replyLength_ = 0;
   }

   // The host went away (USB reset): as EXIT, and the command, the reply
   // and the data phase are dropped.
   void hostGone();

   [[nodiscard]] uint8_t mode() const {
      return mode_;
   }

   // A command from ENTER_SEQ to WRITEMEM runs.
   [[nodiscard]] bool busy() const {
      return op_ != Op::None;
   }

   private:
   enum class Op : uint8_t { None, EnterSeq, CommReset, Srst, Read, Write };

   void execute();
   void swimCommand(uint8_t sub);
   // Starts a status command: true when it may drive the target
   bool begin();
   bool takePins();
   void exitSwim();
   void startRead();
   void startWrite();
   // One frame of the running command
   bool step();
   void finish(swim::SwimStatus result);
   void setReply(const uint8_t *data, std::size_t length);

   SwimPort &port_;
   uint16_t vid_;
   uint16_t pid_;
   protocol::TargetPinOwner *owner_{ nullptr };
   protocol::PinClient client_{ protocol::PinClient::None };

   uint8_t mode_{ mode::idle };
   // The pins are taken and the port is connected.
   bool connected_{ false };

   std::array<uint8_t, commandSize> request_{};
   bool hasRequest_{ false };

   std::array<uint8_t, 8> smallReply_{};
   const uint8_t *replyData_{ nullptr };
   std::size_t replyLength_{ 0 };

   Op op_{ Op::None };
   uint8_t status_{ status::ok };
   uint32_t done_{ 0 };
   uint32_t address_{ 0 };
   uint32_t length_{ 0 };
   // WRITEMEM: the bytes in buffer_, and the bytes of the data phase that
   // the host still sends
   uint32_t received_{ 0 };
   uint32_t dataRemaining_{ 0 };
   // The length of the data of READBUF
   uint32_t readLength_{ 0 };
   std::array<uint8_t, bufferSize> buffer_{};
};

} // namespace stlink
