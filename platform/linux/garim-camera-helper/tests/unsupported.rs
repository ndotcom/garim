// SPDX-License-Identifier: GPL-3.0-or-later
//! Outside Linux the helper's library answers `Unsupported`. This checks
//! the library's answer only: the program itself exits 1 there before it
//! calls `run`, since it finds no lock directory (its module comment).

#![cfg(not(target_os = "linux"))]

use std::time::Duration;

use garim_vcam::helper::{Config, HelperError, run};

#[test]
fn run_is_unsupported_outside_linux() {
    let config = Config {
        host: vec!["garim".into()],
        host_lock: std::env::temp_dir().join("garim.lock"),
        holding_lock: std::env::temp_dir().join("garim-camera-holding.lock"),
        start_allowance: Duration::from_secs(10),
        entry: None,
    };
    assert!(matches!(run(config), Err(HelperError::Unsupported)));
}
