// SPDX-License-Identifier: GPL-3.0-or-later
//! The host program of the factory test rig. Port of `host/src/openmupp/rig/host.py`. It has no test logic. It finds
//! the rig and the DUT, writes the DUT test image with wchisp, relays the frames between the rig and the DUT, and
//! shows the log and the result of the rig to the operator. See docs/rig-protocol.md.
//!
//! The serial ports, the wchisp call, the questions to the operator and the sleep are in the [`RigHost`] trait, so the
//! tests use fakes.

use crate::update::an3155::PortInfo;
use protocol::{Decoder, Endpoint, Frame, code, status};
use std::fmt;
use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod protocol;

/// The role of a port: its USB ID and its product string.
fn device_of(role: Endpoint) -> ((u16, u16), &'static str) {
    match role {
        Endpoint::Rig => ((0x1209, 0x0003), "OpenMUPP test rig"),
        _ => ((0x1209, 0x0001), "OpenMUPP DUT test image"),
    }
}

pub const PING_TIMEOUT: Duration = Duration::from_millis(300);
/// The time that the DUT needs to enumerate after wchisp has written the image.
pub const DUT_WAIT: Duration = Duration::from_secs(20);
const WCHISP_TIMEOUT: Duration = Duration::from_secs(120);

/// A failure of the rig run. The text is for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RigError(pub String);

impl fmt::Display for RigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RigError {}

/// A serial port of the rig or the DUT.
pub trait RigPort {
    fn write(&mut self, data: &[u8]) -> io::Result<()>;

    /// The bytes that are already there, at least one when there are any. Waits only for a short timeout of the
    /// port, and gives no bytes after it.
    fn read(&mut self) -> io::Result<Vec<u8>>;
}

/// What the run needs from the host.
pub trait RigHost {
    type Port: RigPort;

    /// The USB serial ports.
    fn ports(&mut self) -> Vec<PortInfo>;

    fn open(&mut self, device: &str) -> io::Result<Self::Port>;

    /// Writes the DUT test image.
    fn flash(&mut self, image: &str) -> Result<(), RigError>;

    /// Shows the text to the operator and gives the answer line.
    fn ask(&mut self, text: &str) -> io::Result<String>;

    fn sleep(&mut self, duration: Duration);
}

/// The times of a run.
#[derive(Clone, Copy)]
pub struct Timing {
    pub ping: Duration,
    pub dut_wait: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            ping: PING_TIMEOUT,
            dut_wait: DUT_WAIT,
        }
    }
}

/// The frames of one serial port.
struct Link<P> {
    port: P,
    path: String,
    decoder: Decoder,
    frames: std::collections::VecDeque<Frame>,
}

impl<P: RigPort> Link<P> {
    fn new(port: P, path: &str) -> Link<P> {
        Link {
            port,
            path: path.to_owned(),
            decoder: Decoder::new(),
            frames: Default::default(),
        }
    }

    fn send(&mut self, frame: &Frame) -> Result<(), RigError> {
        let bytes = protocol::encode(frame).map_err(|error| RigError(error.to_string()))?;
        self.port
            .write(&bytes)
            .map_err(|error| RigError(format!("cannot write to {}: {error}", self.path)))
    }

    /// The next frame that is already there, or None. Waits only for the timeout of the port.
    fn poll(&mut self) -> Result<Option<Frame>, RigError> {
        if self.frames.is_empty() {
            let data = self
                .port
                .read()
                .map_err(|error| RigError(format!("cannot read from {}: {error}", self.path)))?;
            self.frames.extend(self.decoder.feed(&data));
        }
        Ok(self.frames.pop_front())
    }
}

#[derive(Default)]
struct Sequence(u8);

impl Sequence {
    fn next(&mut self) -> u8 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }
}

/// The role of the endpoint on the link, or None when it does not reply with a Ping reply.
fn ping<P: RigPort>(
    link: &mut Link<P>,
    sequence: &mut Sequence,
    timeout: Duration,
) -> Result<Option<Endpoint>, RigError> {
    let number = sequence.next();
    link.send(&Frame::new(
        Endpoint::Rig,
        Endpoint::Host,
        number,
        code::PING,
        &[],
    ))?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let Some(frame) = link.poll()? else { continue };
        if frame.destination == Endpoint::Host
            && frame.sequence == number
            && frame.code == code::PING | protocol::REPLY_FLAG
            && frame.payload.len() == 3
            && frame.payload[0] == status::OK
            && frame.payload[1] == protocol::VERSION
        {
            match frame.payload[2] {
                1 => return Ok(Some(Endpoint::Rig)),
                2 => return Ok(Some(Endpoint::Dut)),
                _ => {}
            }
        }
    }
    Ok(None)
}

/// The serial ports that can have a role in wanted: its USB ID and its product string. A port with another product
/// string, for example the UART of a probe, gets no Ping. Not each OS gives the product string: a port without one
/// gets a Ping.
fn candidates(ports: Vec<PortInfo>, wanted: &[Endpoint]) -> Vec<PortInfo> {
    ports
        .into_iter()
        .filter(|port| {
            wanted.iter().any(|&role| {
                let (id, product) = device_of(role);
                (port.vid, port.pid) == id && port.product.as_deref().is_none_or(|p| p == product)
            })
        })
        .collect()
}

type Links<P> = Vec<(Endpoint, Link<P>)>;

fn link_of<P>(links: &Links<P>, role: Endpoint) -> Option<&Link<P>> {
    links.iter().find(|(r, _)| *r == role).map(|(_, l)| l)
}

/// Pings the candidate ports. Adds the links of the roles in wanted. Closes the other ports. An error when a role
/// has more than one port.
fn discover<H: RigHost>(
    host: &mut H,
    links: &mut Links<H::Port>,
    sequence: &mut Sequence,
    wanted: &[Endpoint],
    skip: &[String],
    timeout: Duration,
) -> Result<(), RigError> {
    for info in candidates(host.ports(), wanted) {
        if skip.contains(&info.device) {
            continue;
        }
        let port = host
            .open(&info.device)
            .map_err(|error| RigError(format!("cannot open {}: {error}", info.device)))?;
        let mut link = Link::new(port, &info.device);
        let role = ping(&mut link, sequence, timeout)?;
        if let Some(role) = role.filter(|role| wanted.contains(role)) {
            if link_of(links, role).is_none() {
                links.push((role, link));
                continue;
            }
        }
        // The port closes when it drops
        if let Some(role) = role {
            if let Some(found) = link_of(links, role) {
                return Err(RigError(format!(
                    "more than one {} serial port: {} and {}",
                    role.name(),
                    found.path,
                    info.device
                )));
            }
        }
    }
    Ok(())
}

/// The text of a log or prompt payload, without control characters (the terminal of the operator).
fn printable(payload: &[u8]) -> String {
    String::from_utf8_lossy(payload)
        .chars()
        .map(|c| if is_printable(c) { c } else { '?' })
        .collect()
}

/// str.isprintable() of Python: no control, format, separator (but the space) or unassigned character. The
/// standard library has no table for the categories, so this checks the common ones.
fn is_printable(c: char) -> bool {
    c == ' '
        || !(c.is_control()
            || c.is_whitespace()
            || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}

fn ask_operator<H: RigHost>(
    host: &mut H,
    text: &str,
    out: &mut dyn FnMut(&str),
) -> Result<u8, RigError> {
    loop {
        let answer = host
            .ask(&format!("{text} [y/n] "))
            .map_err(|error| RigError(format!("cannot read the answer: {error}")))?;
        match answer.trim().to_lowercase().as_str() {
            "y" | "yes" => return Ok(1),
            "n" | "no" => return Ok(0),
            _ => out("Answer y or n"),
        }
    }
}

/// Executes a command with the destination host and replies to the rig. Gives Some(true) or Some(false) for a PASS
/// or FAIL result, and None for each other command.
fn handle_host_frame<H: RigHost>(
    frame: &Frame,
    rig: &mut Link<H::Port>,
    host: &mut H,
    out: &mut dyn FnMut(&str),
) -> Result<Option<bool>, RigError> {
    if frame.is_reply() {
        // The host program sends no request to the rig after the discovery
        return Ok(None);
    }
    let (mut state, mut data, mut result) = (status::OK, Vec::new(), None);
    match frame.code {
        code::PING => data = vec![protocol::VERSION, Endpoint::Host as u8],
        code::LOG => out(&format!("rig: {}", printable(&frame.payload))),
        code::PROMPT => data = vec![ask_operator(host, &printable(&frame.payload), out)?],
        code::RESULT => match frame.payload[..] {
            [value] if value <= 1 => result = Some(value == 1),
            [_] => state = status::BAD_ARGUMENT,
            _ => state = status::BAD_LENGTH,
        },
        _ => state = status::UNKNOWN_CODE,
    }
    // The length of a Log or Prompt payload has no limit but the frame size, so a reply always fits
    let reply = protocol::make_reply(frame, Endpoint::Host, state, &data)
        .map_err(|error| RigError(error.to_string()))?;
    rig.send(&reply)?;
    Ok(result)
}

/// Relays frames by their destination until the rig sends a result. Gives true for PASS, false for FAIL.
fn relay<H: RigHost>(
    rig: &mut Link<H::Port>,
    dut: &mut Link<H::Port>,
    host: &mut H,
    out: &mut dyn FnMut(&str),
) -> Result<bool, RigError> {
    loop {
        if let Some(frame) = rig.poll()? {
            match frame.destination {
                Endpoint::Dut => dut.send(&frame)?,
                Endpoint::Host => {
                    if let Some(result) = handle_host_frame(&frame, rig, host, out)? {
                        return Ok(result);
                    }
                }
                Endpoint::Rig => {}
            }
        }
        if let Some(frame) = dut.poll()? {
            if frame.destination == Endpoint::Rig {
                rig.send(&frame)?;
            }
        }
    }
}

/// Finds the rig, writes the image (when given), finds the DUT and relays until the result. Gives true for PASS,
/// false for FAIL.
pub fn run<H: RigHost>(
    host: &mut H,
    image: Option<&str>,
    timing: Timing,
    out: &mut dyn FnMut(&str),
) -> Result<bool, RigError> {
    let mut sequence = Sequence::default();
    let mut links: Links<H::Port> = Vec::new();
    let missing = |role: Endpoint| {
        let ((vid, pid), product) = device_of(role);
        format!(
            "no {} found (serial port {vid:04x}:{pid:04x}, product \"{product}\")",
            if role == Endpoint::Rig { "rig" } else { "DUT" }
        )
    };
    discover(
        host,
        &mut links,
        &mut sequence,
        &[Endpoint::Rig],
        &[],
        timing.ping,
    )?;
    let Some(rig_path) = link_of(&links, Endpoint::Rig).map(|l| l.path.clone()) else {
        return Err(RigError(missing(Endpoint::Rig)));
    };
    out(&format!("Rig: {rig_path}"));
    if let Some(image) = image {
        out(&format!("Writing {image} to the DUT with wchisp ..."));
        host.flash(image)?;
    }
    let deadline = Instant::now()
        + if image.is_some() {
            timing.dut_wait
        } else {
            Duration::ZERO
        };
    loop {
        discover(
            host,
            &mut links,
            &mut sequence,
            &[Endpoint::Dut],
            std::slice::from_ref(&rig_path),
            timing.ping,
        )?;
        if link_of(&links, Endpoint::Dut).is_some() {
            break;
        }
        if Instant::now() >= deadline {
            return Err(RigError(missing(Endpoint::Dut)));
        }
        host.sleep(Duration::from_millis(500));
    }
    let take = |links: &mut Links<H::Port>, role: Endpoint| {
        let index = links.iter().position(|(r, _)| *r == role).expect("found");
        links.swap_remove(index).1
    };
    let mut rig = take(&mut links, Endpoint::Rig);
    let mut dut = take(&mut links, Endpoint::Dut);
    out(&format!("DUT: {}", dut.path));
    out("Push the USR key of the rig to start the test");
    let result = relay(&mut rig, &mut dut, host, out)?;
    out(&format!("Result: {}", if result { "PASS" } else { "FAIL" }));
    Ok(result)
}

/// The operating system: the `serialport` crate, the external command wchisp, stdin and the sleep.
pub struct SystemRig;

/// The serial port of the rig and the DUT. The timeout of a read is short, as the relay polls two ports.
pub struct SystemPort(Box<dyn serialport::SerialPort>);

impl RigPort for SystemPort {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        io::Write::write_all(&mut self.0, data)?;
        io::Write::flush(&mut self.0)
    }

    fn read(&mut self) -> io::Result<Vec<u8>> {
        let waiting = self.0.bytes_to_read().map_err(io::Error::from)?;
        let mut data = vec![0; usize::try_from(waiting).unwrap_or(1).max(1)];
        match io::Read::read(&mut self.0, &mut data) {
            Ok(size) => {
                data.truncate(size);
                Ok(data)
            }
            Err(error) if error.kind() == io::ErrorKind::TimedOut => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }
}

impl RigHost for SystemRig {
    type Port = SystemPort;

    fn ports(&mut self) -> Vec<PortInfo> {
        crate::update::an3155::usb_ports().unwrap_or_default()
    }

    fn open(&mut self, device: &str) -> io::Result<SystemPort> {
        // The default baud rate does not matter on a USB serial port
        serialport::new(device, 115_200)
            .timeout(Duration::from_millis(10))
            .open()
            .map(SystemPort)
            .map_err(io::Error::from)
    }

    fn flash(&mut self, image: &str) -> Result<(), RigError> {
        run_wchisp(image)
    }

    fn ask(&mut self, text: &str) -> io::Result<String> {
        use io::Write;
        let mut stdout = io::stdout();
        stdout.write_all(text.as_bytes())?;
        stdout.flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "end of input"));
        }
        Ok(line)
    }

    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Reads a stream of wchisp to its end in a thread, so that a full pipe does not block the child.
fn drain(stream: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stream {
            let _ = stream.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Writes the image to the ROM bootloader of the CH32V307 with the external command wchisp.
fn run_wchisp(image: &str) -> Result<(), RigError> {
    let mut child = Command::new("wchisp")
        .args(["flash", image])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                RigError(
                    "wchisp is not installed or not in PATH: it writes the DUT test image"
                        .to_owned(),
                )
            } else {
                RigError(format!("wchisp failed: {error}"))
            }
        })?;
    let (stdout, stderr) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let deadline = Instant::now() + WCHISP_TIMEOUT;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(exit)) => break exit,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RigError(format!(
                    "wchisp did not finish in {} s",
                    WCHISP_TIMEOUT.as_secs()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(RigError(format!("wchisp failed: {error}"))),
        }
    };
    if exit.success() {
        return Ok(());
    }
    let (stdout, stderr) = (
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default(),
    );
    let reason = [stderr.trim(), stdout.trim()]
        .into_iter()
        .find(|text| !text.is_empty())
        .map_or_else(
            || format!("exit code {}", exit.code().unwrap_or(-1)),
            str::to_owned,
        );
    Err(RigError(format!("wchisp failed: {reason}")))
}

#[cfg(test)]
mod tests {
    use super::fake::{DUT_PRODUCT, FakePort, FakeRigHost, RIG_PRODUCT};
    use super::protocol::{Endpoint::*, encode, make_reply, status};
    use super::*;

    fn frame(to: Endpoint, source: Endpoint, sequence: u8, code: u8, data: &[u8]) -> Frame {
        Frame::new(to, source, sequence, code, data)
    }

    fn result(value: u8) -> Frame {
        frame(Host, Rig, 1, code::RESULT, &[value])
    }

    /// The timing of the tests: no wait for a Ping, a short wait for the DUT.
    const TIMING: Timing = Timing {
        ping: Duration::from_millis(1),
        dut_wait: Duration::from_millis(10),
    };

    fn run_with(
        host: &mut FakeRigHost,
        image: Option<&str>,
        timing: Timing,
    ) -> (Result<bool, RigError>, Vec<String>) {
        let mut lines = Vec::new();
        let outcome = run(host, image, timing, &mut |line| lines.push(line.to_owned()));
        (outcome, lines)
    }

    /// The rig on ttyACM1 with the queued frames, the DUT on ttyACM0.
    fn standard(queued: &[Frame], dut: FakePort) -> (FakeRigHost, FakePort, FakePort) {
        let rig = FakePort::new(Some(Rig)).queued(queued);
        let host = FakeRigHost::new()
            .port("/dev/ttyACM0", DUT_PRODUCT, &dut)
            .port("/dev/ttyACM1", RIG_PRODUCT, &rig);
        (host, rig, dut)
    }

    #[test]
    fn finds_the_ports_by_their_role_not_their_order() {
        let (mut host, rig, dut) = standard(&[result(1)], FakePort::new(Some(Dut)));
        let (outcome, lines) = run_with(&mut host, None, TIMING);
        assert_eq!(outcome, Ok(true));
        assert!(lines.contains(&"Rig: /dev/ttyACM1".to_owned()), "{lines:?}");
        assert!(lines.contains(&"DUT: /dev/ttyACM0".to_owned()), "{lines:?}");
        assert!(rig.closed() && dut.closed());
    }

    #[test]
    fn same_usb_id_other_product_gets_no_ping() {
        let (host, ..) = standard(&[result(1)], FakePort::new(Some(Dut)));
        let other = FakePort::new(Some(Rig));
        let mut host = host.port("/dev/ttyACM2", "OpenMUPP CMSIS-DAP", &other);
        // The product string of a probe on the rig USB ID
        host = host.port_with(
            "/dev/ttyACM3",
            (0x1209, 0x0003),
            Some("OpenMUPP CMSIS-DAP"),
            &other,
        );
        assert_eq!(run_with(&mut host, None, TIMING).0, Ok(true));
        assert_eq!(other.raw(), Vec::<Vec<u8>>::new());
        assert!(!host.opened.contains(&"/dev/ttyACM2".to_owned()));
        assert!(!host.opened.contains(&"/dev/ttyACM3".to_owned()));
    }

    #[test]
    fn port_without_a_product_string_is_found_by_the_ping() {
        let rig = FakePort::new(Some(Rig)).queued(&[result(0)]);
        let dut = FakePort::new(Some(Dut));
        let mut host = FakeRigHost::new()
            .port_with("/dev/ttyACM1", (0x1209, 3), None, &rig)
            .port("/dev/ttyACM0", DUT_PRODUCT, &dut);
        assert_eq!(run_with(&mut host, None, TIMING).0, Ok(false));
    }

    #[test]
    fn rig_with_the_dut_usb_id_or_another_usb_id_is_not_found() {
        for id in [(0x1209, 0x0001), (0x1209, 0x0002)] {
            let rig = FakePort::new(Some(Rig));
            let mut host = FakeRigHost::new()
                .port_with("/dev/ttyACM1", id, Some(RIG_PRODUCT), &rig)
                .port_with(
                    "/dev/ttyACM0",
                    id,
                    Some(DUT_PRODUCT),
                    &FakePort::new(Some(Dut)),
                );
            let (outcome, _) = run_with(&mut host, None, TIMING);
            assert!(outcome.unwrap_err().0.starts_with("no rig found"), "{id:?}");
            assert_eq!(rig.raw(), Vec::<Vec<u8>>::new());
        }
    }

    #[test]
    fn no_rig_no_dut_and_two_rigs() {
        let mut host =
            FakeRigHost::new().port("/dev/ttyACM0", DUT_PRODUCT, &FakePort::new(Some(Dut)));
        let error = run_with(&mut host, None, TIMING).0.unwrap_err();
        assert_eq!(
            error.0,
            "no rig found (serial port 1209:0003, product \"OpenMUPP test rig\")"
        );
        let mut host =
            FakeRigHost::new().port("/dev/ttyACM1", RIG_PRODUCT, &FakePort::new(Some(Rig)));
        let error = run_with(&mut host, None, TIMING).0.unwrap_err();
        assert_eq!(
            error.0,
            "no DUT found (serial port 1209:0001, product \"OpenMUPP DUT test image\")"
        );
        let mut host = FakeRigHost::new()
            .port("/dev/ttyACM1", RIG_PRODUCT, &FakePort::new(Some(Rig)))
            .port("/dev/ttyACM2", RIG_PRODUCT, &FakePort::new(Some(Rig)));
        let error = run_with(&mut host, None, TIMING).0.unwrap_err();
        assert_eq!(
            error.0,
            "more than one rig serial port: /dev/ttyACM1 and /dev/ttyACM2"
        );
    }

    #[test]
    fn image_is_written_before_the_dut_search_and_the_dut_may_show_late() {
        let rig = FakePort::new(Some(Rig)).queued(&[result(1)]);
        let dut = FakePort::new(Some(Dut));
        let mut host = FakeRigHost::new()
            .port("/dev/ttyACM1", RIG_PRODUCT, &rig)
            .late_dut("/dev/ttyACM0", &dut);
        let timing = Timing {
            dut_wait: Duration::from_secs(60),
            ..TIMING
        };
        let (outcome, lines) = run_with(&mut host, Some("dut.bin"), timing);
        assert_eq!(outcome, Ok(true));
        assert_eq!(host.flashed, ["dut.bin"]);
        assert_eq!(host.sleeps.len(), 1);
        assert!(lines.contains(&"Writing dut.bin to the DUT with wchisp ...".to_owned()));
    }

    #[test]
    fn flash_error_stops_the_run() {
        let (mut host, rig, _) = standard(&[], FakePort::new(Some(Dut)));
        host.flash_error = Some(RigError("wchisp is not installed".to_owned()));
        let error = run_with(&mut host, Some("dut.bin"), TIMING).0.unwrap_err();
        assert!(error.0.contains("wchisp"));
        assert!(rig.closed());
    }

    #[test]
    fn relays_the_dut_command_and_its_reply_unchanged() {
        let request = frame(Dut, Rig, 9, 0x13, &[0]);
        let dut = FakePort::new(Some(Dut))
            .script(|received| vec![make_reply(received, Dut, status::OK, &[0xE4, 0x0C]).unwrap()]);
        let (mut host, rig, dut) = standard(&[request.clone(), frame(Host, Rig, 10, 3, &[1])], dut);
        assert_eq!(run_with(&mut host, None, TIMING).0, Ok(true));
        assert_eq!(dut.raw().last().unwrap(), &encode(&request).unwrap());
        let reply = make_reply(&request, Dut, status::OK, &[0xE4, 0x0C]).unwrap();
        assert!(rig.raw().contains(&encode(&reply).unwrap()));
    }

    #[test]
    fn does_not_relay_a_frame_for_the_host_or_a_frame_to_the_wrong_side() {
        let queued = [
            frame(Host, Rig, 1, 1, b"hello"),
            frame(Rig, Rig, 2, 0x12, &[1]),
            frame(Host, Rig, 3, 3, &[1]),
        ];
        let (mut host, _, dut) = standard(&queued, FakePort::new(Some(Dut)));
        run_with(&mut host, None, TIMING).0.unwrap();
        // Only discovery Pings
        assert!(dut.received().iter().all(|f| f.code == 0));
    }

    #[test]
    fn dut_frame_for_the_host_is_not_relayed_to_the_rig() {
        let (mut host, rig, dut) =
            standard(&[frame(Host, Rig, 3, 3, &[1])], FakePort::new(Some(Dut)));
        dut.push(&frame(Host, Dut, 4, 1, b"x"));
        run_with(&mut host, None, TIMING).0.unwrap();
        // The Ping and the reply to the result
        let codes: Vec<u8> = rig.received().iter().map(|f| f.code).collect();
        assert_eq!(codes, [0, 0x83]);
    }

    #[test]
    fn log_prompt_and_result() {
        let queued = [
            frame(Host, Rig, 1, 1, b"step 1: \x1b[31mok"),
            frame(Host, Rig, 2, 2, b"Is the LED on?"),
            frame(Host, Rig, 3, 3, &[0]),
        ];
        let (mut host, rig, _) = standard(&queued, FakePort::new(Some(Dut)));
        host = host.answers(&["maybe", "n"]);
        let (outcome, lines) = run_with(&mut host, None, TIMING);
        assert_eq!(outcome, Ok(false));
        assert!(
            lines.contains(&"rig: step 1: ?[31mok".to_owned()),
            "{lines:?}"
        );
        assert!(lines.contains(&"Answer y or n".to_owned()));
        assert_eq!(host.questions, ["Is the LED on? [y/n] "; 2]);
        assert!(lines.contains(&"Result: FAIL".to_owned()));
        let replies: Vec<Frame> = rig.received().into_iter().filter(Frame::is_reply).collect();
        let shown: Vec<(u8, u8, Vec<u8>)> = replies
            .iter()
            .map(|f| (f.code, f.sequence, f.payload.clone()))
            .collect();
        assert_eq!(
            shown,
            [
                (0x81, 1, vec![0]),
                (0x82, 2, vec![0, 0]),
                (0x83, 3, vec![0])
            ]
        );
        assert!(
            replies
                .iter()
                .all(|f| f.destination == Rig && f.source == Host)
        );
    }

    #[test]
    fn host_commands_with_wrong_data_get_a_status() {
        let queued = [
            frame(Host, Rig, 1, 0x7F, &[]),
            frame(Host, Rig, 2, 3, &[1, 1]),
            frame(Host, Rig, 3, 3, &[2]),
            frame(Host, Rig, 4, 0, &[]),
            frame(Host, Rig, 5, 3, &[1]),
        ];
        let (mut host, rig, _) = standard(&queued, FakePort::new(Some(Dut)));
        assert_eq!(run_with(&mut host, None, TIMING).0, Ok(true));
        let replies: Vec<(u8, Vec<u8>)> = rig
            .received()
            .into_iter()
            .filter(Frame::is_reply)
            .map(|f| (f.sequence, f.payload))
            .collect();
        assert_eq!(
            replies,
            [
                (1, vec![status::UNKNOWN_CODE]),
                (2, vec![status::BAD_LENGTH]),
                (3, vec![status::BAD_ARGUMENT]),
                (4, vec![status::OK, 1, Host as u8]),
                (5, vec![0])
            ]
        );
    }

    #[test]
    fn port_write_error_is_a_rig_error() {
        let dut = FakePort::new(None).broken();
        let mut host = FakeRigHost::new()
            .port("/dev/ttyACM1", RIG_PRODUCT, &FakePort::new(Some(Rig)))
            .port("/dev/ttyACM0", DUT_PRODUCT, &dut);
        let error = run_with(&mut host, None, TIMING).0.unwrap_err();
        assert!(
            error.0.starts_with("cannot write to /dev/ttyACM0"),
            "{error}"
        );
    }

    #[test]
    fn no_answer_is_an_error() {
        let queued = [frame(Host, Rig, 2, 2, b"Is the LED on?")];
        let (mut host, ..) = standard(&queued, FakePort::new(Some(Dut)));
        host = host.answers(&[]);
        let error = run_with(&mut host, None, TIMING).0.unwrap_err();
        assert!(error.0.starts_with("cannot read the answer"), "{error}");
    }

    #[test]
    fn missing_wchisp_is_reported() {
        // Only when the test machine has no wchisp: the call must not hang or panic either way
        let error = run_wchisp("/nonexistent/dut.bin");
        if let Err(RigError(text)) = error {
            assert!(text.starts_with("wchisp"), "{text}");
        }
    }

    #[test]
    fn printable_replaces_control_characters() {
        assert_eq!(printable(b"a\x1b[1m\tb\n"), "a?[1m?b?");
        assert_eq!(printable("é ü".as_bytes()), "é ü");
        assert_eq!(printable(&[0xFF]), "\u{fffd}");
    }
}
