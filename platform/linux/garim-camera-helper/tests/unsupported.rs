// SPDX-License-Identifier: GPL-3.0-or-later
//! Outside Linux the helper's library answers `Unsupported`, which the
//! binary turns into exit status 2 (its module comment).

#![cfg(not(target_os = "linux"))]

use std::time::Duration;

use garim_vcam::helper::{Config, HelperError, run};

#[test]
fn run_is_unsupported_outside_linux() {
    let config = Config {
        host: vec!["garim".into()],
        host_lock: std::env::temp_dir().join("garim.lock"),
        start_allowance: Duration::from_secs(10),
    };
    assert!(matches!(run(config), Err(HelperError::Unsupported)));
}
