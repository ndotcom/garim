// SPDX-License-Identifier: GPL-3.0-or-later
//! The backend object: the product's value carries no hook, its log lines,
//! its policy, and real starts. A start here runs this test binary as the
//! child, which refuses the token's argument and exits at once: enough to
//! look at the handles, the job and the ring a start makes, never a
//! capture.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use garim_core::FrameSize;

use super::super::backend::WindowsBackend;
use super::super::spawn::{Hooks, job};
use super::super::sys;
use crate::capture::{DeviceId, WhenGone};
use crate::process::ring::words_for;
use crate::process::seams::{Backend, Region, StartError};

fn size() -> FrameSize {
    FrameSize::new(64, 48).unwrap()
}

#[test]
fn the_products_backend_carries_no_hook() {
    let backend = WindowsBackend::new();
    assert_eq!(backend.hooks(), Hooks::NONE);
    assert!(backend.arguments().is_empty());
}

#[test]
fn the_backend_knows_its_three_log_lines_and_no_other() {
    let backend = WindowsBackend::new();
    assert_eq!(
        backend.log_line(0x0100),
        Some("the camera did not open within the bound")
    );
    assert_eq!(
        backend.log_line(0x0101),
        Some("the camera did not close within a second")
    );
    assert_eq!(
        backend.log_line(0x0102),
        Some("the camera did not flush in time; its objects are leaked")
    );
    for unknown in [0x0001, 0x00FF, 0x0103, 0xFFFF] {
        assert_eq!(backend.log_line(unknown), None, "{unknown:#06x}");
    }
}

#[test]
fn the_policy_opens_the_device_asked_for() {
    let device = DeviceId(String::from("camera-a"));
    let mut policy = WindowsBackend::new().policy(&device, WhenGone::NotFound);
    assert_eq!(policy.device_rule().device, device);
}

#[test]
fn the_start_initialises_the_ring_and_puts_the_child_in_our_job() {
    let initialised = AtomicU64::new(0);
    let started = WindowsBackend::new()
        .start(size(), &|words| {
            initialised.store(words.len() as u64, Ordering::SeqCst);
            words[0].store(0xA5, Ordering::SeqCst);
        })
        .unwrap();
    assert_eq!(
        initialised.load(Ordering::SeqCst),
        words_for(size()).unwrap() as u64
    );
    assert_eq!(started.region.words()[0].load(Ordering::SeqCst), 0xA5);
    let job = job(&Hooks::NONE).unwrap();
    let child = started.receiver.peer().process();
    assert!(sys::in_job(child, &job).unwrap());
    // The child refuses the unknown argument and ends by itself.
    assert!(started.child.wait(Duration::from_secs(30)));
}

#[test]
fn no_handle_is_inheritable() {
    let started = WindowsBackend::new().start(size(), &|_| {}).unwrap();
    let job = job(&Hooks::NONE).unwrap();
    let mut handles = vec![
        &*job,
        started.wake.ask_event(),
        started.receiver.peer().process(),
    ];
    handles.extend(started.region.kept().iter().map(|kept| &**kept));
    // The section and the three shared events, the host's ask, the job and
    // the child's process.
    assert_eq!(handles.len(), 7);
    for handle in handles {
        assert!(!handle.inheritable().unwrap());
    }
    started.child.terminate();
}

#[test]
fn a_child_found_outside_the_job_is_a_start_error() {
    // That the child is also terminated is not asserted here: the start
    // drops its handle on the error, so the test has no handle to read its
    // exit code through; `start_child` terminates it before it returns.
    let hooks = Hooks {
        in_job_says: Some(false),
        ..Hooks::NONE
    };
    let backend = WindowsBackend::with(Vec::new(), hooks);
    assert!(matches!(backend.start(size(), &|_| {}), Err(StartError)));
}

#[test]
fn a_size_no_ring_holds_is_a_start_error() {
    // A row of 4 * 3 bytes is not a multiple of eight.
    let odd = FrameSize::new(3, 2).unwrap();
    let called = AtomicU64::new(0);
    let result = WindowsBackend::new().start(odd, &|_| {
        called.fetch_add(1, Ordering::SeqCst);
    });
    assert!(matches!(result, Err(StartError)));
    assert_eq!(called.load(Ordering::SeqCst), 0);
}
