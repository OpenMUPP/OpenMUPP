// SPDX-License-Identifier: GPL-3.0-or-later
// Writes the compiled version into each file of the command line

#include "Version.h"

#include <fstream>

int main(int argc, char **argv) {
   for(int i = 1; i < argc; i++) {
      std::ofstream(argv[i]) << versionString;
   }
}
