// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// Reads a USB trace of tests/replay. A trace has one transfer per line:
// "> hex" is an OUT transfer of the host, "< hex" the IN transfer that the
// device must reply. A "*" at the end of a reply matches the rest of the
// reply. Lines that start with "#" are comments.

#include <doctest/doctest.h>

#include <cstdint>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

namespace mupptest {

struct Transfer {
   int line;
   std::vector<uint8_t> out;
   std::vector<uint8_t> in;
   // The reply only has to start with in.
   bool prefix;
};

inline std::vector<uint8_t> parseHex(std::istringstream &stream, bool *wildcard) {
   std::vector<uint8_t> bytes;
   std::string token;
   while(stream >> token) {
      if(token == "*") {
         *wildcard = true;
         break;
      }
      bytes.push_back(static_cast<uint8_t>(std::stoul(token, nullptr, 16)));
   }
   return bytes;
}

// name: a file in MUPP_REPLAY_DIR
inline std::vector<Transfer> loadTrace(const std::string &name) {
   const std::string path = std::string(MUPP_REPLAY_DIR) + "/" + name;
   std::ifstream file(path);
   REQUIRE_MESSAGE(file.good(), "cannot open ", path);
   std::vector<Transfer> transfers;
   std::string text;
   int lineNumber = 0;
   while(std::getline(file, text)) {
      ++lineNumber;
      std::istringstream stream(text);
      std::string marker;
      if(!(stream >> marker) || marker[0] == '#') {
         continue;
      }
      bool wildcard = false;
      if(marker == ">") {
         transfers.push_back({ lineNumber, parseHex(stream, &wildcard), {}, false });
      } else {
         REQUIRE_MESSAGE(marker == "<", path, ":", lineNumber, ": a line must start with >, < or #");
         REQUIRE_MESSAGE((!transfers.empty() && transfers.back().in.empty() && !transfers.back().prefix), path, ":",
                         lineNumber, ": a reply without a command");
         transfers.back().in = parseHex(stream, &wildcard);
         transfers.back().prefix = wildcard;
      }
   }
   return transfers;
}

} // namespace mupptest
