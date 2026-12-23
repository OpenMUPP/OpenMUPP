// SPDX-License-Identifier: GPL-3.0-or-later
//! Host setup: the udev rules of Linux, and the check of the host for the probe (`mupp setup --check`).
//!
//! The udev rules are the files of `etc/udev`, built into the program. `mupp setup` writes them to a
//! private directory, copies them to /etc/udev/rules.d and reloads udev.

use crate::probe::request_identity;
use crate::usb::{Personality, Selection, Usb, UsbDevice, find_devices, personality_name};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const RULES_DIR: &str = "/etc/udev/rules.d";
/// udev reads a file in /etc before a file with the same name in the system directories.
pub const RULES_SEARCH_DIRS: [&str; 4] = [
    RULES_DIR,
    "/run/udev/rules.d",
    "/usr/lib/udev/rules.d",
    "/lib/udev/rules.d",
];
/// The fix in the text of each problem with the udev rules.
pub const SETUP_HINT: &str = "run 'mupp setup'";

/// The reason in the text of [`install_rules`] when the user cancels the password dialog of pkexec.
pub const CANCELLED_REASON: &str = ": the password dialog was cancelled";

/// The udev rule files of the package, sorted by name: (name, content).
pub const RULE_FILES: [(&str, &[u8]); 5] = [
    (
        "70-openmupp-avr.rules",
        include_bytes!("../../../etc/udev/70-openmupp-avr.rules"),
    ),
    (
        "70-openmupp-bootloader.rules",
        include_bytes!("../../../etc/udev/70-openmupp-bootloader.rules"),
    ),
    (
        "70-openmupp-cmsis-dap.rules",
        include_bytes!("../../../etc/udev/70-openmupp-cmsis-dap.rules"),
    ),
    (
        "70-openmupp-swim.rules",
        include_bytes!("../../../etc/udev/70-openmupp-swim.rules"),
    ),
    (
        "70-openmupp-wch-link.rules",
        include_bytes!("../../../etc/udev/70-openmupp-wch-link.rules"),
    ),
];

pub fn is_linux() -> bool {
    cfg!(target_os = "linux")
}

/// The text as one shell word, as `shlex.quote` of Python.
pub fn shell_quote(text: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c);
    if !text.is_empty() && text.chars().all(safe) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\"'\"'"))
    }
}

/// The shell commands that install the rule files and reload udev.
pub fn install_commands<P: AsRef<Path>>(sources: &[P], rules_dir: &str) -> Vec<String> {
    let sources: Vec<String> = sources
        .iter()
        .map(|source| shell_quote(&source.as_ref().to_string_lossy()))
        .collect();
    vec![
        format!(
            "install -m 644 {} {}",
            sources.join(" "),
            shell_quote(rules_dir)
        ),
        "udevadm control --reload".to_owned(),
    ]
}

/// The system calls of the installation, so that the tests need no root.
pub trait InstallHost {
    /// The effective user ID.
    fn euid(&self) -> Option<u32>;
    fn has_pkexec(&self) -> bool;
    /// Runs the program. Returns the exit code, None after a signal.
    fn run(&self, argv: &[&str]) -> io::Result<Option<i32>>;
}

/// The host of the system.
pub struct SystemHost;

impl InstallHost for SystemHost {
    fn euid(&self) -> Option<u32> {
        // Without unsafe code and libc: the second field of the Uid line is the effective user ID
        let status = fs::read_to_string("/proc/self/status").ok()?;
        status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    }

    fn has_pkexec(&self) -> bool {
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|directory| directory.join("pkexec").is_file())
        })
    }

    fn run(&self, argv: &[&str]) -> io::Result<Option<i32>> {
        Ok(Command::new(argv[0]).args(&argv[1..]).status()?.code())
    }
}

/// Installs the udev rules as root: directly for root, else with pkexec.
///
/// Returns true after the installation. Returns false when it did not run or failed (the message is in `err`):
/// then the caller prints the commands for sudo.
pub fn install_rules<P: AsRef<Path>>(
    host: &dyn InstallHost,
    sources: &[P],
    rules_dir: &str,
    err: &mut dyn io::Write,
) -> io::Result<bool> {
    let script = install_commands(sources, rules_dir).join(" && ");
    let as_root = host.euid() == Some(0);
    let argv: Vec<&str> = if as_root {
        vec!["/bin/sh", "-c", &script]
    } else if host.has_pkexec() {
        vec!["pkexec", "/bin/sh", "-c", &script]
    } else {
        writeln!(err, "pkexec is not available")?;
        return Ok(false);
    };
    let code = match host.run(&argv) {
        Ok(Some(0)) => return Ok(true),
        Ok(code) => code,
        Err(error) => {
            writeln!(err, "The installation failed: {error}")?;
            return Ok(false);
        }
    };
    // pkexec gives 126 when the user cancels the dialog, and 127 when the user is not authorized. It writes its own
    // reason to file descriptor 2, which mupp-gui does not see, so the text tells the reason.
    let reason = match (as_root, code) {
        (false, Some(126)) => CANCELLED_REASON,
        (false, Some(127)) => ": not authorized to install the udev rules",
        _ => "",
    };
    match code {
        Some(code) => writeln!(err, "The installation failed (exit code {code}){reason}")?,
        None => writeln!(err, "The installation failed (stopped by a signal)")?,
    }
    Ok(false)
}

/// Only Unix systems have the rules.
#[cfg(not(unix))]
pub fn stage_rules() -> io::Result<(PathBuf, Vec<PathBuf>)> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// Writes the rule files to a new directory that only the user can write, so that root copies the right files.
/// The caller removes the directory.
#[cfg(unix)]
pub fn stage_rules() -> io::Result<(PathBuf, Vec<PathBuf>)> {
    use std::os::unix::fs::DirBuilderExt;
    let base = std::env::temp_dir();
    let pid = std::process::id();
    // create fails for an existing path, so a planted directory or link is never used
    for attempt in 0..100 {
        let directory = base.join(format!("mupp-setup-{pid}-{attempt}"));
        // the script for the shell is text, so a path that is not UTF-8 would name another file
        if directory.to_str().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the temporary directory is not valid UTF-8",
            ));
        }
        match fs::DirBuilder::new().mode(0o700).create(&directory) {
            Ok(()) => {
                let mut sources = Vec::new();
                for (name, content) in RULE_FILES {
                    let path = directory.join(name);
                    fs::write(&path, content)?;
                    sources.push(path);
                }
                return Ok((directory, sources));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free directory name in the temporary directory",
    ))
}

/// A text for each rule file of the package that udev does not have, or has in an other version.
pub fn rules_problems(search_dirs: &[&Path]) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, content) in RULE_FILES {
        let installed = search_dirs
            .iter()
            .map(|directory| directory.join(name))
            .find(|path| path.is_file());
        match installed {
            None => problems.push(format!("No udev rules {name}: {SETUP_HINT}")),
            // An unreadable file is another version too
            Some(path) if fs::read(&path).ok().as_deref() != Some(content) => {
                problems.push(format!(
                    "{} is not the version of this package: {SETUP_HINT}",
                    path.display()
                ))
            }
            Some(_) => {}
        }
    }
    problems
}

/// The result of `mupp setup --check`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CheckResult {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    /// The number of probes found.
    pub count: usize,
}

/// The result of `mupp setup --check`.
///
/// A device with a known ID whose strings the host cannot read is only a note: other devices share the IDs
/// (0483:5740, 1209:0001), and the rules and drivers must not change for them. With `rules_dirs`, missing or other
/// udev rules are the problems that `mupp setup` fixes. `rules_dirs` is None on a system without udev.
pub fn check<U: Usb>(usb: &U, rules_dirs: Option<&[&Path]>) -> CheckResult {
    let mut result = CheckResult {
        problems: rules_dirs.map(rules_problems).unwrap_or_default(),
        ..CheckResult::default()
    };
    let found = match find_devices(usb, &Selection::default()) {
        Ok(found) => found,
        Err(error) => {
            // libusb 1.0 is the system library on Linux and built in on Windows: an error here is a host problem
            result.problems.push(format!(
                "Cannot list the USB devices ({error}): check that libusb 1.0 works"
            ));
            return result;
        }
    };
    // With correct rules, a probe without access got its rules after it was plugged in
    let hint = if rules_dirs.is_some() && result.problems.is_empty() {
        ". If it is a probe, plug it in again"
    } else {
        ""
    };
    for info in &found.unreadable {
        result.notes.push(format!(
            "cannot read the strings of {:04x}:{:04x} on bus {} address {}: a probe without access, or another \
             device with this ID{hint}",
            info.vendor_id, info.product_id, info.bus, info.address
        ));
    }
    result.count = found.devices.len();
    for (personality, mut device) in found.devices {
        if personality == Some(Personality::Bootloader) {
            continue;
        }
        let info = device.info();
        let name = personality_name(personality);
        match request_identity(&mut device) {
            Err(error) => result.problems.push(format!(
                "{name} {:04x}:{:04x}: no identity ({error})",
                info.vendor_id, info.product_id
            )),
            Ok(None) => result.problems.push(format!(
                "{name} {:04x}:{:04x}: the firmware is from before the identity request: update the firmware",
                info.vendor_id, info.product_id
            )),
            Ok(Some(_)) => {}
        }
        device.close();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::UsbError;
    use crate::usb::fake::{FakeDevice, FakeUsb};
    use std::cell::RefCell;

    const IDENTITY_REPLY: &[u8] = b"\x01\x01\x01\x03\x09stlinkv21\x07v0.13.0";

    #[test]
    fn package_has_the_rules() {
        let names: Vec<&str> = RULE_FILES.iter().map(|(name, _)| *name).collect();
        // each 70-openmupp-*.rules file of etc/udev is in the program
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../../etc/udev");
        let mut files: Vec<String> = fs::read_dir(data)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("70-openmupp-") && name.ends_with(".rules"))
            .collect();
        files.sort();
        assert_eq!(names, files);
        assert!(RULE_FILES.iter().all(|(_, content)| !content.is_empty()));
    }

    #[test]
    fn install_commands_quote_the_paths() {
        assert_eq!(
            install_commands(&["/a b/70-x.rules"], "/etc/udev/rules.d"),
            [
                "install -m 644 '/a b/70-x.rules' /etc/udev/rules.d",
                "udevadm control --reload"
            ]
        );
        assert_eq!(shell_quote("it's"), "'it'\"'\"'s'");
        assert_eq!(shell_quote(""), "''");
    }

    /// A temporary directory with an etc and a lib directory.
    struct Dirs(PathBuf);

    impl Dirs {
        fn new(name: &str) -> Dirs {
            let path =
                std::env::temp_dir().join(format!("mupp-test-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join("etc")).unwrap();
            fs::create_dir_all(path.join("lib")).unwrap();
            Dirs(path)
        }
        fn etc(&self) -> PathBuf {
            self.0.join("etc")
        }
        fn lib(&self) -> PathBuf {
            self.0.join("lib")
        }
        fn install(&self, directory: &Path, change: Option<&str>) {
            for (name, content) in RULE_FILES {
                let mut data = content.to_vec();
                if change == Some(name) {
                    data.extend_from_slice(b"# other\n");
                }
                fs::write(directory.join(name), data).unwrap();
            }
        }
        fn problems(&self) -> Vec<String> {
            rules_problems(&[&self.etc(), &self.lib()])
        }
    }

    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn no_rules() {
        let dirs = Dirs::new("none");
        let problems = dirs.problems();
        assert_eq!(problems.len(), 5);
        assert!(
            problems.contains(&"No udev rules 70-openmupp-avr.rules: run 'mupp setup'".to_owned())
        );
    }

    #[test]
    fn installed_rules() {
        let dirs = Dirs::new("etc");
        dirs.install(&dirs.etc(), None);
        assert_eq!(dirs.problems(), Vec::<String>::new());
    }

    #[test]
    fn rules_of_a_system_package() {
        let dirs = Dirs::new("lib");
        dirs.install(&dirs.lib(), None);
        assert_eq!(dirs.problems(), Vec::<String>::new());
    }

    #[test]
    fn other_version() {
        let dirs = Dirs::new("other");
        dirs.install(&dirs.etc(), Some("70-openmupp-wch-link.rules"));
        assert_eq!(
            dirs.problems(),
            [format!(
                "{} is not the version of this package: run 'mupp setup'",
                dirs.etc().join("70-openmupp-wch-link.rules").display()
            )]
        );
    }

    #[test]
    fn file_in_etc_hides_the_system_file() {
        let dirs = Dirs::new("hide");
        dirs.install(&dirs.lib(), None);
        dirs.install(&dirs.etc(), Some("70-openmupp-avr.rules"));
        assert_eq!(dirs.problems().len(), 1);
    }

    struct FakeHost {
        euid: u32,
        pkexec: bool,
        code: Option<i32>,
        runs: RefCell<Vec<Vec<String>>>,
    }

    impl InstallHost for FakeHost {
        fn euid(&self) -> Option<u32> {
            Some(self.euid)
        }
        fn has_pkexec(&self) -> bool {
            self.pkexec
        }
        fn run(&self, argv: &[&str]) -> io::Result<Option<i32>> {
            self.runs
                .borrow_mut()
                .push(argv.iter().map(|part| (*part).to_owned()).collect());
            Ok(self.code)
        }
    }

    fn install(euid: u32, pkexec: bool, code: i32) -> (bool, Vec<Vec<String>>, String) {
        let host = FakeHost {
            euid,
            pkexec,
            code: Some(code),
            runs: RefCell::new(Vec::new()),
        };
        let mut err = Vec::new();
        let result = install_rules(&host, &["/p/70-x.rules"], RULES_DIR, &mut err).unwrap();
        (
            result,
            host.runs.into_inner(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn pkexec() {
        let (result, runs, _) = install(1000, true, 0);
        assert!(result);
        assert_eq!(
            runs,
            [[
                "pkexec",
                "/bin/sh",
                "-c",
                "install -m 644 /p/70-x.rules /etc/udev/rules.d && udevadm control --reload"
            ]]
        );
    }

    #[test]
    fn root_needs_no_pkexec() {
        let (result, runs, _) = install(0, false, 0);
        assert!(result);
        assert_eq!(runs[0][..2], ["/bin/sh", "-c"]);
    }

    #[test]
    fn no_pkexec() {
        let (result, runs, err) = install(1000, false, 0);
        assert!(!result);
        assert!(runs.is_empty());
        assert!(err.contains("pkexec is not available"));
    }

    #[test]
    fn cancelled_dialog() {
        let (result, _, err) = install(1000, true, 126);
        assert!(!result);
        assert!(err.contains(
            "The installation failed (exit code 126): the password dialog was cancelled"
        ));
    }

    #[test]
    fn not_authorized() {
        let (_, _, err) = install(1000, true, 127);
        assert!(err.contains("(exit code 127): not authorized to install the udev rules"));
    }

    #[test]
    fn failure_as_root_has_no_pkexec_reason() {
        let (_, _, err) = install(0, false, 127);
        assert!(err.contains("The installation failed (exit code 127)\n"));
    }

    #[cfg(unix)]
    #[test]
    fn staged_rules_are_the_package_rules() {
        let (directory, sources) = stage_rules().unwrap();
        for (path, (name, content)) in sources.iter().zip(RULE_FILES) {
            assert_eq!(path.file_name().unwrap(), name);
            assert_eq!(fs::read(path).unwrap(), content);
        }
        fs::remove_dir_all(directory).unwrap();
    }

    fn run_check(devices: &[FakeDevice], rules_dirs: Option<&[&Path]>) -> CheckResult {
        check(&FakeUsb::new(devices), rules_dirs)
    }

    #[test]
    fn no_problems() {
        let device = FakeDevice::new(0x0483, 0xA038).control_reply(IDENTITY_REPLY);
        let result = run_check(&[device, FakeDevice::new(0x0483, 0xDF11)], None);
        assert_eq!(
            result,
            CheckResult {
                problems: vec![],
                notes: vec![],
                count: 2
            }
        );
    }

    #[test]
    fn old_firmware() {
        let device = FakeDevice::new(0x0483, 0xA038).control_error(UsbError::Pipe);
        let result = run_check(&[device], None);
        assert_eq!(
            result.problems,
            [
                "versaloon 0483:a038: the firmware is from before the identity request: update the firmware"
            ]
        );
    }

    #[test]
    fn identity_error() {
        let device = FakeDevice::new(0x0483, 0xA038).control_error(UsbError::Access);
        let result = run_check(&[device], None);
        assert_eq!(
            result.problems,
            ["versaloon 0483:a038: no identity (Access denied (insufficient permissions))"]
        );
    }

    fn denied() -> FakeDevice {
        FakeDevice::new(0x1209, 0x0001).product_error(UsbError::Access)
    }

    #[test]
    fn unreadable_device_without_rules() {
        // The exit code comes from the rules, not from the device
        let dirs = Dirs::new("unreadable-none");
        let result = run_check(&[denied()], Some(&[&dirs.etc()]));
        assert_eq!(result.problems.len(), 5);
        assert_eq!(
            result.notes,
            [
                "cannot read the strings of 1209:0001 on bus 1 address 7: a probe without access, or another device with this ID"
            ]
        );
    }

    #[test]
    fn unreadable_device_with_rules_is_a_note() {
        // Another device with a shared ID: the rules cannot give access to it
        let dirs = Dirs::new("unreadable-rules");
        dirs.install(&dirs.etc(), None);
        let result = run_check(&[denied()], Some(&[&dirs.etc()]));
        assert!(result.problems.is_empty());
        assert_eq!(
            result.notes,
            [
                "cannot read the strings of 1209:0001 on bus 1 address 7: a probe without access, or another device with this ID. If it is a probe, plug it in again"
            ]
        );
    }

    #[test]
    fn stm32_virtual_com_port_is_a_note_without_driver_hint() {
        let device = FakeDevice::new(0x0483, 0x5740).product_error(UsbError::NotSupported);
        let result = run_check(&[device], None);
        assert!(result.problems.is_empty());
        assert_eq!(
            result.notes,
            [
                "cannot read the strings of 0483:5740 on bus 1 address 7: a probe without access, or another device with this ID"
            ]
        );
    }

    #[test]
    fn no_libusb() {
        let usb = FakeUsb::new(&[]).devices_error(UsbError::Other);
        let result = check(&usb, None);
        assert_eq!(
            result.problems,
            ["Cannot list the USB devices (Unknown error): check that libusb 1.0 works"]
        );
        assert_eq!(result.count, 0);
    }
}
