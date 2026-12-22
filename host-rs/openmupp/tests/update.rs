// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of openmupp::update::update() with the fake probe of openmupp::update::fake and real images. Port of the
//! class UpdateTest in host/tests/test_update.py.

use flate2::read::GzDecoder;
use openmupp::image::{self, Image};
use openmupp::update::dfu::TRANSFER_SIZE;
use openmupp::update::fake::{MINI_VERSION, SERIAL, State, V1_VERSION, World, identity_reply};
use openmupp::update::{self, Context, Step, UpdateError};
use std::io::Read;
use std::time::Duration;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../host/tests/data");

fn gunzip(name: &str) -> Vec<u8> {
    let mut data = Vec::new();
    GzDecoder::new(std::fs::File::open(format!("{DATA}/{name}")).unwrap())
        .read_to_end(&mut data)
        .unwrap();
    data
}

fn v1_image() -> Image {
    Image {
        data: gunzip("openmuppv1-cmsis-dap-app-8k.bin.gz"),
        start_address: None,
    }
}

fn mini_image() -> Image {
    let text = String::from_utf8(gunzip("mini-cmsis-dap-app-8k.hex.gz")).unwrap();
    image::read_hex(&text, "mini-cmsis-dap-app-8k.hex").unwrap()
}

/// The progress steps: (step, done, total).
type Steps = Vec<(Step, usize, usize)>;

/// Runs the update with a fake sleep: the result and the progress steps.
fn run(
    world: &World,
    firmware: &Image,
    board: Option<&str>,
) -> (Result<String, UpdateError>, Steps) {
    let mut steps = Vec::new();
    let mut progress = |step, done, total| steps.push((step, done, total));
    let mut sleep = |_| {};
    let mut context = Context {
        progress: &mut progress,
        timeout: Duration::from_millis(50),
        sleep: &mut sleep,
        ports: world.ports(),
    };
    let result = update::update(world, firmware, board, None, &mut context);
    (result, steps)
}

fn fails(
    world: &World,
    firmware: &Image,
    board: Option<&str>,
    text: &str,
    in_bootloader: bool,
) -> UpdateError {
    let error = run(world, firmware, board).0.unwrap_err();
    assert!(error.message.contains(text), "{error}");
    assert_eq!(error.in_bootloader, in_bootloader, "{error}");
    error
}

#[test]
fn openmuppv1() {
    let world = World::new("openmuppv1");
    let firmware = v1_image();
    let (result, steps) = run(&world, &firmware, None);
    assert_eq!(result.unwrap(), V1_VERSION);
    let dfu = world.dfu.as_ref().unwrap();
    assert_eq!(dfu.boot().flash[..firmware.data.len()], firmware.data);
    assert!(world.bootloader_requested());
    let mut order: Vec<Step> = Vec::new();
    for &(step, _, _) in &steps {
        if !order.contains(&step) {
            order.push(step);
        }
    }
    assert_eq!(
        order,
        [
            Step::Check,
            Step::Bootloader,
            Step::Write,
            Step::Restart,
            Step::Version
        ]
    );
    let total = firmware.data.len();
    assert_eq!(steps[2], (Step::Write, 0, total));
    assert_eq!(steps[steps.len() - 3], (Step::Write, total, total));
    assert_eq!(
        steps
            .iter()
            .filter(|(step, done, _)| *step == Step::Write && *done > 0)
            .count(),
        total.div_ceil(TRANSFER_SIZE)
    );
}

#[test]
fn mini() {
    let world = World::new("mini");
    let firmware = mini_image();
    assert_eq!(run(&world, &firmware, None).0.unwrap(), MINI_VERSION);
    assert_eq!(
        world.port.lock().unwrap().flash[0x2000..0x2000 + firmware.data.len()],
        firmware.data
    );
    assert_eq!(*world.opened.lock().unwrap(), ["/dev/ttyACM0", "closed"]);
}

#[test]
fn waits_for_the_permissions_of_the_port() {
    let world = World::new("mini");
    *world.denied_opens.lock().unwrap() = 3;
    assert_eq!(run(&world, &mini_image(), None).0.unwrap(), MINI_VERSION);
    assert_eq!(*world.denied_opens.lock().unwrap(), 0);
    assert_eq!(*world.opened.lock().unwrap(), ["/dev/ttyACM0", "closed"]);
}

#[test]
fn port_without_permissions() {
    let world = World::new("mini");
    *world.denied_opens.lock().unwrap() = usize::MAX;
    let error = fails(
        &world,
        &mini_image(),
        None,
        "cannot open /dev/ttyACM0 in 0 s: permission denied. On Linux, run 'mupp setup'",
        true,
    );
    assert_eq!((error.retry, error.board.as_deref()), (true, Some("mini")));
    assert!(world.opened.lock().unwrap().is_empty());
}

#[test]
fn mini_in_the_bootloader_needs_the_board() {
    let world = World::new("mini").in_state(State::Bootloader);
    fails(
        &world,
        &mini_image(),
        None,
        "give it with --board (mini, otheruse, stlinkv21, stlinkv2miniclone)",
        true,
    );
    let world = World::new("mini").in_state(State::Bootloader);
    assert_eq!(
        run(&world, &mini_image(), Some("mini")).0.unwrap(),
        MINI_VERSION
    );
}

#[test]
fn openmuppv1_in_the_bootloader() {
    let world = World::new("openmuppv1").in_state(State::Bootloader);
    assert_eq!(run(&world, &v1_image(), None).0.unwrap(), V1_VERSION);
    let world = World::new("openmuppv1").in_state(State::Bootloader);
    fails(
        &world,
        &v1_image(),
        Some("mini"),
        "not the bootloader of mini",
        true,
    );
}

#[test]
fn image_of_another_board() {
    let world = World::new("mini");
    fails(
        &world,
        &v1_image(),
        None,
        "the image is not for this probe",
        false,
    );
    assert!(!world.bootloader_requested());
}

#[test]
fn image_of_another_stm32f1_board() {
    let world = World::new("stlinkv21");
    fails(
        &world,
        &mini_image(),
        None,
        "the image is not for stlinkv21",
        false,
    );
    assert!(!world.bootloader_requested());
}

#[test]
fn retry_only_after_the_start_of_the_write() {
    let world = World::new("mini");
    world.port.lock().unwrap().corrupt_reads = true;
    let error = run(&world, &mini_image(), None).0.unwrap_err();
    assert_eq!(
        (error.retry, error.board.as_deref(), error.serial.as_deref()),
        (true, Some("mini"), Some(SERIAL))
    );
    // In the bootloader, but the same command gives the same error
    let world = World::new("mini").in_state(State::Bootloader);
    let error = run(&world, &v1_image(), Some("mini")).0.unwrap_err();
    assert_eq!((error.in_bootloader, error.retry), (true, false));
}

#[test]
fn standalone_firmware() {
    let world = World::new("mini");
    *world.identity.lock().unwrap() = Some(identity_reply("mini", "v0.14.0", "standalone"));
    fails(
        &world,
        &mini_image(),
        None,
        "runs the standalone image",
        false,
    );
}

#[test]
fn board_differs_from_the_identity() {
    let world = World::new("mini");
    fails(
        &world,
        &mini_image(),
        Some("stlinkv21"),
        "the probe is a mini, not a stlinkv21",
        false,
    );
}

#[test]
fn old_firmware_needs_the_board() {
    let world = World::new("mini");
    *world.identity.lock().unwrap() = None;
    fails(
        &world,
        &mini_image(),
        None,
        "from before the identity request",
        false,
    );
    let world = World::new("mini");
    *world.identity.lock().unwrap() = None;
    assert_eq!(
        run(&world, &mini_image(), Some("mini")).0.unwrap(),
        MINI_VERSION
    );
}

#[test]
fn write_failure_stays_in_the_bootloader() {
    let world = World::new("mini");
    world.port.lock().unwrap().corrupt_reads = true;
    fails(
        &world,
        &mini_image(),
        None,
        "the write failed: the read-back",
        true,
    );
    assert_eq!(world.state(), State::Bootloader);
    assert_eq!(
        world.opened.lock().unwrap().last().map(String::as_str),
        Some("closed")
    );
}

#[test]
fn dfu_refusal() {
    let world = World::new("openmuppv1");
    world.dfu.as_ref().unwrap().boot().refuse = true;
    fails(&world, &v1_image(), None, "errVERIFY", true);
}

#[test]
fn firmware_does_not_start() {
    let mut world = World::new("openmuppv1");
    world.restarts = false;
    fails(&world, &v1_image(), None, "it did not start", true);
}

#[test]
fn other_version() {
    let world = World::new("mini");
    *world.new_identity.lock().unwrap() = Some(identity_reply("mini", "v0.14.0", "app-8k"));
    fails(
        &world,
        &mini_image(),
        None,
        "reports version v0.14.0, which is not the version of the image",
        false,
    );
}

#[test]
fn no_probe() {
    let world = World::new("mini").in_state(State::Gone);
    fails(&world, &mini_image(), None, "no probe found", false);
}

#[test]
fn read_probe_of_the_firmware_and_the_bootloader() {
    let world = World::new("openmuppv1");
    let identity = update::read_probe(&world, None).unwrap();
    assert_eq!(
        (identity.board.as_str(), identity.version.as_str()),
        ("openmuppv1", "v0.14.0")
    );
    let error = update::read_probe(&World::new("openmuppv1").in_state(State::Bootloader), None)
        .unwrap_err();
    assert!(
        error.message.contains("give the image with --file") && error.in_bootloader,
        "{error}"
    );
    let world = World::new("openmuppv1");
    *world.identity.lock().unwrap() = None;
    let error = update::read_probe(&world, None).unwrap_err();
    assert!(
        error.message.contains("from before the identity request"),
        "{error}"
    );
}
