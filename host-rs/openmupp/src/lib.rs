// SPDX-License-Identifier: GPL-3.0-or-later
//! Host library for OpenMUPP probes.

pub mod image;
pub mod probe;
pub mod releases;
pub mod rig;
pub mod setup;
pub mod update;
pub mod usb;

/// The version of the host tools. The release builds set `OPENMUPP_VERSION` to the release tag (and CI builds to a dev
/// version, see `packaging/host-rs/version.sh`). Without it, the version is the one of the workspace `Cargo.toml`.
pub const VERSION: &str = match option_env!("OPENMUPP_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert!(!super::VERSION.is_empty());
    }
}
