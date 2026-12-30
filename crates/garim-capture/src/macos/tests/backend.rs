// SPDX-License-Identifier: GPL-3.0-or-later
//! The arguments the host gives its child: the leading ones, then one
//! argument of the prefix directly followed by the endpoint's name, read
//! back by the capture start's own parser; and the child's camera system,
//! whose report reaches the host's end of the pipe.

use std::ffi::{CStr, CString, OsStr};
use std::sync::{Arc, Mutex};

use crate::capture_process::{ARGUMENT, requested};
use crate::macos::ChildAvFoundation;
use crate::macos::backend::child_arguments;
use crate::macos::pipe::{self, FrameNotify};
use crate::macos::rendezvous::endpoint_name_of;
use crate::process::child::{ChildSide, Ender, Exit};
use crate::process::fake::FakeRegion;
use crate::process::records::{ChildState, Decoded, Decoder, Record};
use crate::process::seams::Receiver;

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
