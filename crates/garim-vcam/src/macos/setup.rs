// SPDX-License-Identifier: GPL-3.0-or-later
//! Placeholder for the macOS lane's driver (design: the host asks for the
//! camera extension's activation); replaced whole by that lane's commit;
//! nothing calls `system_driver_setup` yet.

use std::time::Duration;

use crate::setup::{DriverSetup, Wake};

pub(crate) const LAUNCH_STEP_LIMIT: Duration = Duration::from_secs(11);

pub(crate) struct Driver;

impl Driver {
    pub(crate) fn system() -> Driver {
        Driver
    }

    pub(crate) fn state(&self) -> DriverSetup {
        DriverSetup::Unknown
    }

    pub(crate) fn camera_listed(&self) -> Option<bool> {
        None
    }

    pub(crate) fn request(&self) {}

    pub(crate) fn refresh(&self) {}

    pub(crate) fn set_wake(&self, _wake: Wake) {}

    pub(crate) fn launch_step_ended(&self) -> bool {
        true
    }

    pub(crate) fn wait_launch_step(&self) -> bool {
        true
    }

    pub(crate) fn follow(&self, _watch: &crate::macos::Supervisor) {}
}
