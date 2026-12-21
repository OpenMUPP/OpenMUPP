// SPDX-License-Identifier: GPL-3.0-or-later
//! `mupp`: command line tool for OpenMUPP probes. The commands are in the library of this crate.

use std::process::ExitCode;

fn main() -> ExitCode {
    mupp::main()
}
