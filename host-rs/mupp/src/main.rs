// SPDX-License-Identifier: GPL-3.0-or-later
//! `mupp`: command line tool for OpenMUPP probes.

use clap::Parser;

#[derive(Parser)]
#[command(name = "mupp", version = openmupp::VERSION, about = "Command line tool for OpenMUPP probes")]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::CommandFactory;

    #[test]
    fn cli_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn version_flag_prints_version() {
        let err = Cli::command()
            .try_get_matches_from(["mupp", "--version"])
            .unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::DisplayVersion);
        assert!(err.to_string().contains(openmupp::VERSION));
    }
}
