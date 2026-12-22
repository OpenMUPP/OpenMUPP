// SPDX-License-Identifier: GPL-3.0-or-later
//! The worker thread: it does all USB access, so the window never waits for USB. Port of `ProbeWorker` in
//! `host/src/openmupp/gui/window.py`.

use crate::actions::{run_action, run_setup};
use crate::poll::{Row, poll};
use crate::services::Services;
use crate::state::Request;
use openmupp::update::Step;
use openmupp::usb::Usb;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// libusb has no hot-plug events on Windows, so the worker polls.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// A result of the worker thread.
#[derive(Debug)]
pub enum Reply {
    /// The result of a poll: the rows and the text of the status bar.
    Probes(Vec<Row>, String),
    /// The result of an action or of the setup: ok and the output of mupp.
    Done(bool, String),
    /// The progress of an update: (step, bytes done, bytes total) as [`openmupp::update::Context::progress`].
    Progress(Step, usize, usize),
}

/// The handle of the worker thread. A drop stops the thread and waits for the end of the running action.
pub struct Worker {
    requests: Option<Sender<Request>>,
    replies: Receiver<Reply>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts the thread on usb, with the services for an update. It calls notify after each reply, so that the window
    /// shows it.
    pub fn start<U: Usb + Send + 'static, S: Services>(
        usb: U,
        mut services: S,
        notify: impl Fn() + Send + 'static,
    ) -> Worker {
        let (request_sender, requests) = mpsc::channel();
        let (reply_sender, replies) = mpsc::channel();
        let thread = thread::spawn(move || {
            let send = |reply| {
                // The window has gone: the next recv() ends the thread
                let _ = reply_sender.send(reply);
                notify();
            };
            let mut dap_serial = None;
            loop {
                let (rows, message) = poll(&usb, dap_serial.take().as_deref());
                send(Reply::Probes(rows, message));
                // The timer never reads the CMSIS-DAP fields: a claim each second can make the start of a debugger
                // fail. After a failed claim, the next read waits for the next request.
                match requests.recv_timeout(POLL_INTERVAL) {
                    Ok(Request::Refresh(serial)) => dap_serial = Some(serial),
                    Ok(Request::Run { serial, arguments }) => {
                        let (ok, text) = run_action(
                            &usb,
                            &mut services,
                            Some(&serial),
                            &arguments,
                            &mut |step, done, total| send(Reply::Progress(step, done, total)),
                        );
                        send(Reply::Done(ok, text));
                        // Read the fields again after the action
                        dap_serial = Some(serial);
                    }
                    // The worker waits here for the password dialog of pkexec, so the window stays free
                    Ok(Request::Setup { check }) => {
                        let (ok, text) = run_setup(&usb, &mut services, check);
                        send(Reply::Done(ok, text));
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Worker {
            requests: Some(request_sender),
            replies,
            thread: Some(thread),
        }
    }

    pub fn send(&self, request: Request) {
        if let Some(requests) = &self.requests {
            // A send fails only after the end of the thread, for example after a panic in it
            let _ = requests.send(request);
        }
    }

    /// The replies since the last call.
    pub fn replies(&self) -> Vec<Reply> {
        self.replies.try_iter().collect()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeServices;
    use crate::test_data::cmsis_dap;
    use openmupp::usb::fake::{Call, FakeUsb};
    use std::time::Instant;

    /// The replies of the worker until one passes the check. Panics after 5 s.
    fn wait_for(worker: &Worker, mut check: impl FnMut(&Reply) -> bool) -> Vec<Reply> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            for reply in worker.replies() {
                let done = check(&reply);
                seen.push(reply);
                if done {
                    return seen;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("no such reply in {seen:?}");
    }

    fn dap_read(reply: &Reply) -> bool {
        matches!(reply, Reply::Probes(rows, _) if rows.iter().any(|row| row.dap_read))
    }

    #[test]
    fn polls_without_a_claim_and_reads_on_request() {
        let device = cmsis_dap("A");
        let worker = Worker::start(
            FakeUsb::new(std::slice::from_ref(&device)),
            FakeServices::new(),
            || {},
        );
        // Two timer polls
        let mut polls = 0;
        wait_for(&worker, |reply| {
            polls += matches!(reply, Reply::Probes(rows, _) if rows.len() == 1) as u32;
            polls == 2
        });
        assert!(
            !device
                .calls()
                .iter()
                .any(|call| matches!(call, Call::Claim(_)))
        );
        worker.send(Request::Refresh("A".to_owned()));
        wait_for(&worker, dap_read);
        assert!(
            device
                .calls()
                .iter()
                .any(|call| matches!(call, Call::Claim(_)))
        );
    }

    #[test]
    fn action_then_read() {
        let device = cmsis_dap("A");
        let worker = Worker::start(
            FakeUsb::new(std::slice::from_ref(&device)),
            FakeServices::new(),
            || {},
        );
        let arguments = vec!["uart".to_owned(), "status".to_owned()];
        worker.send(Request::Run {
            serial: "A".to_owned(),
            arguments,
        });
        let replies = wait_for(&worker, dap_read);
        assert!(replies.iter().any(|reply| matches!(
            reply,
            Reply::Done(true, text) if text == "UART mode: single wire"
        )));
    }

    #[test]
    fn plug_and_unplug() {
        let usb = FakeUsb::new(&[]);
        let handle = usb.handle();
        let worker = Worker::start(usb, FakeServices::new(), || {});
        wait_for(
            &worker,
            |reply| matches!(reply, Reply::Probes(_, message) if message == "No probe found"),
        );
        handle.set_devices(&[cmsis_dap("A")]);
        wait_for(
            &worker,
            |reply| matches!(reply, Reply::Probes(rows, _) if rows.len() == 1),
        );
        handle.set_devices(&[]);
        wait_for(
            &worker,
            |reply| matches!(reply, Reply::Probes(rows, _) if rows.is_empty()),
        );
    }
}
