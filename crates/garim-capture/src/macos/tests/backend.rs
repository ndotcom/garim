// SPDX-License-Identifier: GPL-3.0-or-later
//! The arguments the host gives its child: the leading ones, then one
//! argument of the prefix directly followed by the endpoint's name, read
//! back by the capture start's own parser.

use std::ffi::{CStr, CString, OsStr};

use crate::capture_process::{ARGUMENT, requested};
use crate::macos::backend::child_arguments;
use crate::macos::rendezvous::endpoint_name_of;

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
