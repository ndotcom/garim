// SPDX-License-Identifier: GPL-3.0-or-later
//! The arguments the host gives its child: the leading ones, then one
//! argument of the prefix directly followed by the endpoint's name, read
//! back by the capture start's own parser; and the child's camera system,
//! whose report reaches the host's end of the pipe. Then the product's
//! backend: where a start reads the executable from, and the bounds. The
//! product's backend reaches the spawn here only with a path that names no
//! file, so it makes no child; the start's question and the child's exit
//! are shown with children of `/bin/sh -c …`, as the spawn tests' are.

use std::ffi::{CStr, CString, OsStr};
use std::os::unix::process::ExitStatusExt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use garim_core::FrameSize;

use super::capture::{both_line_ends, item};
use crate::capture::{DeviceId, WhenGone};
use crate::capture_process::{ARGUMENT, requested};
use crate::macos::ChildAvFoundation;
use crate::macos::backend::{
    ExeSource, MacBackend, OPEN_BOUND, PolicyMaker, READY_BOUND, START_BOUND, START_PATIENCE,
    child_arguments,
};
use crate::macos::pipe::{self, FrameNotify};
use crate::macos::policy::MacPolicy;
use crate::macos::rendezvous::{Patience, endpoint_name_of};
use crate::macos::spawn::{spawned_count, wait_spawned, wait_status_of};
use crate::process::child::{ChildSide, Ender, Exit};
use crate::process::fake::FakeRegion;
use crate::process::host::TURN;
use crate::process::policy::ReopenPolicy;
use crate::process::records::{ChildState, Decoded, Decoder, Record};
use crate::process::seams::{Backend, Receiver, StartError};

fn a_name() -> CString {
    CString::new(endpoint_name_of(&[0x5A; 16])).unwrap()
}

fn texts(args: &[CString]) -> Vec<&str> {
    args.iter().map(|arg| arg.to_str().unwrap()).collect()
}

#[test]
fn the_product_form_is_one_joined_argument() {
    let name = a_name();
    let args = child_arguments(&[], ARGUMENT, &name).unwrap();
    assert_eq!(args.len(), 1, "{args:?}");
    let only = args[0].to_str().unwrap();
    assert_eq!(
        requested(Some(OsStr::new(only)), false),
        Some(name.to_str().unwrap())
    );
}

#[test]
fn leading_arguments_come_first_and_the_name_last() {
    let name = a_name();
    let leading = [c"--role=macos-capture-child", c"gated"].map(CStr::to_owned);
    let args = child_arguments(&leading, ARGUMENT, &name).unwrap();
    let joined = format!("{ARGUMENT}{}", name.to_str().unwrap());
    assert_eq!(
        texts(&args),
        ["--role=macos-capture-child", "gated", joined.as_str()]
    );
}

#[test]
fn an_empty_prefix_gives_the_bare_name() {
    let name = a_name();
    let leading = [c"--role=macos-capture-child"].map(CStr::to_owned);
    let args = child_arguments(&leading, "", &name).unwrap();
    assert_eq!(
        texts(&args),
        ["--role=macos-capture-child", name.to_str().unwrap()]
    );
}

#[test]
fn a_nul_in_the_prefix_gives_none() {
    let name = a_name();
    assert!(child_arguments(&[], "--capture\0-process=", &name).is_none());
    assert!(child_arguments(&[], "\0", &name).is_none());
}

/// The child system's report is the child side's state sink: what a
/// camera reports reaches the host's end of the pipe as those very states.
/// An end of the child would panic here, so a sink that failed shows.
#[test]
fn the_child_systems_report_reaches_the_sink() {
    let (sender, mut from_child, _host_wake) = pipe::channel().unwrap();
    let (_to_child, child_receiver, child_wake) = pipe::channel().unwrap();
    let sender = Arc::new(Mutex::new(sender));
    let exit: Exit = Arc::new(|code| panic!("the child ended with {code}"));
    let ender = Ender::new(exit);
    let notify = FrameNotify::new(Arc::clone(&sender), ender.clone());
    let region = Arc::new(FakeRegion::new(8));
    let side = ChildSide::new(region, sender, child_receiver, child_wake, notify, ender);
    let system = ChildAvFoundation::new(side.states());
    (system.report)(ChildState::InterruptedBegan);
    (system.report)(ChildState::InterruptedEnded);
    let mut decoder = Decoder::default();
    let mut next = || match decoder.next(|into| from_child.take(into).ok()) {
        Decoded::Record(record) => record,
        other => panic!("the host's end gave {other:?}"),
    };
    for what in [ChildState::InterruptedBegan, ChildState::InterruptedEnded] {
        assert_eq!(next(), Record::State { what });
    }
    assert!(matches!(
        decoder.next(|into| from_child.take(into).ok()),
        Decoded::Nothing
    ));
}

fn mac_policy() -> PolicyMaker {
    Box::new(|device: &DeviceId, when_gone: WhenGone| {
        Box::new(MacPolicy::new(device, when_gone)) as Box<dyn ReopenPolicy>
    })
}

/// A source that counts its calls and answers `answer` each time.
fn counting(answer: Option<&'static CStr>) -> (ExeSource, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let source: ExeSource = Box::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        answer.map(CStr::to_owned)
    });
    (source, asked)
}

fn backend_over(source: ExeSource) -> MacBackend {
    MacBackend::from_source(source, Vec::new(), ARGUMENT, mac_policy(), START_PATIENCE)
}

fn size() -> FrameSize {
    FrameSize::new(64, 48).unwrap()
}

/// Under `/var/empty`, which the system keeps empty and owned by root.
const NO_SUCH_EXECUTABLE: &CStr = c"/var/empty/garim-capture-test-no-such-executable";

#[test]
fn the_products_backend_reads_the_executable_at_every_start() {
    let (source, asked) = counting(Some(NO_SUCH_EXECUTABLE));
    let backend = backend_over(source);
    for _ in 0..2 {
        // Asked at every start. Where this binary can make its own
        // identity and the endpoint, the start goes on to the spawn, which
        // fails: no file, no child.
        assert!(matches!(
            backend.start(size(), &|_| {}, &|| true),
            Err(StartError)
        ));
    }
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}

#[test]
fn a_start_whose_executable_cannot_be_read_is_not_started() {
    let (source, asked) = counting(None);
    let backend = backend_over(source);
    let initialised = AtomicU64::new(0);
    let result = backend.start(
        size(),
        &|_| {
            initialised.fetch_add(1, Ordering::SeqCst);
        },
        &|| true,
    );
    assert!(matches!(result, Err(StartError)));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // No region was made: its header is written before anything else.
    assert_eq!(initialised.load(Ordering::SeqCst), 0);
}

#[test]
fn the_products_backend_passes_the_capture_argument_and_no_leading_word() {
    let backend = MacBackend::product();
    assert!(backend.leading().is_empty());
    assert_eq!(backend.prefix(), ARGUMENT);
    let patience = backend.patience();
    assert_eq!(patience.each, START_PATIENCE.each);
    assert_eq!(patience.messages, START_PATIENCE.messages);
}

#[test]
fn the_products_patience_is_a_hundred_looks_of_a_tenth_of_a_second() {
    assert_eq!(START_PATIENCE.each, Duration::from_millis(100));
    assert_eq!(START_PATIENCE.each, TURN);
    assert_eq!(START_PATIENCE.messages, 100);
    assert_eq!(START_PATIENCE.each * START_PATIENCE.messages, START_BOUND);
    assert_eq!(START_BOUND, Duration::from_secs(10));
}

/// A wait that only a broken implementation reaches the end of.
const LONG: Duration = Duration::from_secs(30);

/// 60 s of looks: a start that reaches its end has not felt what it asks.
const MANY_LOOKS: Patience = Patience {
    each: Duration::from_millis(100),
    messages: 600,
};

/// A backend whose child is `/bin/sh -c script`, met with [`MANY_LOOKS`].
fn shell_backend(script: &str) -> MacBackend {
    let leading = vec![c"-c".to_owned(), CString::new(script).unwrap()];
    MacBackend::new(c"/bin/sh".to_owned(), leading, "", mac_policy(), MANY_LOOKS)
}

/// A question that answers `yes` and counts its asks.
fn counted_question(yes: bool) -> (impl Fn() -> bool, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let ask = move || {
        counted.fetch_add(1, Ordering::SeqCst);
        yes
    };
    (ask, asked)
}

/// The child takes the whole spawn value (so the host's `put` is done and
/// the start reaches the meeting) and exits. The start is still wanted, so
/// only the child's exit, asked at each look, ends it before its patience.
/// The child is the spawn this call recorded, which rests on one test per
/// process (nextest's).
#[test]
fn a_child_that_exits_ends_the_start_within_the_patience() {
    let backend = shell_backend("head -c 16 <&3 >/dev/null; exit 0");
    let (still, asked) = counted_question(true);
    let before = spawned_count();
    let result = backend.start(size(), &|_| {}, &still);
    assert!(matches!(result, Err(StartError)));
    assert_eq!(spawned_count(), before + 1);
    let asks = asked.load(Ordering::SeqCst);
    assert!(
        (1..MANY_LOOKS.messages as usize).contains(&asks),
        "{asks} asks"
    );
    let pid = wait_spawned(before, LONG).unwrap();
    let status = wait_status_of(pid, LONG).expect("the child's status");
    assert_eq!(status.code(), Some(0), "{status:?}");
}

/// The child would stay until its pipe closes; the question says no at
/// its first ask, so the start ends and kills it. The child is the spawn
/// this call recorded, which rests on one test per process (nextest's).
#[test]
fn a_start_that_is_no_longer_wanted_terminates_its_child() {
    let backend = shell_backend("head -c 16 <&3 >/dev/null; cat <&3 >/dev/null");
    let (still, asked) = counted_question(false);
    let before = spawned_count();
    let result = backend.start(size(), &|_| {}, &still);
    assert!(matches!(result, Err(StartError)));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let pid = wait_spawned(before, LONG).unwrap();
    let status = wait_status_of(pid, LONG).expect("the child's status");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status:?}");
}

#[test]
fn the_ready_bound_is_the_opens_bound() {
    assert_eq!(READY_BOUND, OPEN_BOUND);
    assert_eq!(OPEN_BOUND, Duration::from_secs(10));
}

const BACKEND: &str = include_str!("../backend.rs");
const HELPER_ROLES: &str = include_str!("../helper_roles.rs");

#[test]
fn the_products_backend_is_the_running_executable_the_capture_argument_and_the_mac_policy() {
    for text in both_line_ends(BACKEND) {
        let body = item(&text, "pub(crate) fn product()").join("\n");
        for named in ["current_exe", "capture_process::ARGUMENT", "MacPolicy::new"] {
            assert!(body.contains(named), "{named}: {body}");
        }
    }
}

#[test]
fn a_start_asks_for_the_executable_before_it_makes_anything() {
    for text in both_line_ends(BACKEND) {
        let body = item(&text, "fn start(");
        let first = |needle: &str| {
            body.iter()
                .position(|line| line.contains(needle))
                .unwrap_or_else(|| panic!("`{needle}` is not in `start`"))
        };
        let asked = first("(self.exe)()");
        for made in [
            "MacBackend::region(",
            "OwnIdentity::of_this_process()",
            "Endpoint::open()",
            "spawn(&plan)",
        ] {
            assert!(asked < first(made), "{made} comes before the executable");
        }
    }
}

#[test]
fn the_helper_uses_the_products_ready_bound() {
    for text in both_line_ends(HELPER_ROLES) {
        let code: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect();
        assert!(
            !code.iter().any(|line| line.contains("const READY_BOUND")),
            "the helper defines its own ready bound"
        );
        assert!(
            code.iter()
                .any(|line| line.contains("backend::READY_BOUND"))
        );
    }
}
