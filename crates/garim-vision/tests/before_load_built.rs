// SPDX-License-Identifier: GPL-3.0-or-later
//! Once the runtime is built, later calls return it without the hook.
//!
//! A binary of its own: it builds the process-wide runtime, which would
//! change what any other test in this process sees.

#![expect(clippy::unwrap_used, reason = "a failed load fails the test")]

#[expect(dead_code, reason = "this binary uses only the library path")]
mod common;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use garim_vision::runtime::onnx_runtime_before_load;

#[test]
fn a_built_runtime_does_not_call_the_hook_again() {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn hook(_: &Path) -> std::io::Result<()> {
        CALLS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    let library = common::library_path();
    let first = onnx_runtime_before_load(&library, hook).unwrap();
    assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    let second = onnx_runtime_before_load(&library, hook).unwrap();
    assert!(std::ptr::eq(first, second));
    assert_eq!(CALLS.load(Ordering::SeqCst), 1);
}
