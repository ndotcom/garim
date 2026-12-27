// SPDX-License-Identifier: GPL-3.0-or-later
//! The registration of Garim's start agent with the system (ADR-0012 item
//! 6): `SMAppService.agent(plistName:)` over the list the host bundle
//! carries, so that a camera reader's open can start Garim.
//!
//! The set-up machine asks for it once per run; what is done is decided by
//! the pure `ensure_agent` and `agent_step` in `setup.rs`. This file only
//! makes the three calls of the class, off the set-up queue, on a global
//! queue: the system's calls may wait, and `System`'s operations return at
//! once. Nothing here takes the registration away: doing so kills a Garim
//! that the agent started, mid-call. Logs carry fixed words and numbers
//! only.

use std::panic::{AssertUnwindSafe, catch_unwind};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSError, NSString};

use super::setup::{AgentOutcome, ensure_agent};
use crate::start::CAMERA_START_AGENT_LIST;

// SAFETY: declares nothing; it only links the system's ServiceManagement
// framework, whose class is then looked up by name at run time.
#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

/// Hands the work to a global queue and returns at once. No answer comes
/// back: the outcome is logged.
pub(super) fn ensure_elsewhere() {
    let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
        DispatchQoS::Utility,
    ));
    queue.exec_async(|| {
        // A global queue drains no autorelease pool of its own, and a
        // dispatch block may not unwind.
        autoreleasepool(|_| {
            if catch_unwind(AssertUnwindSafe(ensure_now)).is_err() {
                tracing::error!("the start agent: the registration step panicked");
            }
        });
    });
}

fn ensure_now() {
    // Looked up at run time: the class exists from macOS 13, and the host
    // does not run below 14, so a miss is a guard, not a case.
    let Some(class) = AnyClass::get(c"SMAppService") else {
        tracing::info!("the start agent: not offered by this system");
        return;
    };
    let name = NSString::from_str(CAMERA_START_AGENT_LIST);
    // SAFETY: `agentServiceWithPlistName:` is a class method of
    // `SMAppService` taking an `NSString` and returning an autoreleased
    // instance or nil; the call runs inside the caller's autorelease pool.
    let service: Option<Retained<AnyObject>> =
        unsafe { msg_send![class, agentServiceWithPlistName: &*name] };
    let Some(service) = service else {
        tracing::info!("the start agent: not offered by this system");
        return;
    };
    let outcome = ensure_agent(
        // SAFETY: `status` is a property of `SMAppService` of type
        // `SMAppServiceStatus`, an `NSInteger`; `service` is such an
        // instance and is retained for the call.
        || unsafe { msg_send![&*service, status] },
        || {
            // SAFETY: the instance method below takes an `NSError **` and
            // returns `BOOL`; objc2 maps that to a `Result` whose error is
            // the `NSError` set on `NO`. `service` is retained for the call.
            let registered: Result<(), Retained<NSError>> =
                unsafe { msg_send![&*service, registerAndReturnError: _] };
            registered.map_err(|error| error.code())
        },
    );
    log(outcome);
}

/// One line per outcome: numbers only, never an error's text or domain.
fn log(outcome: AgentOutcome) {
    match outcome {
        AgentOutcome::Left(status) => {
            tracing::info!(status, "the start agent: left as it is");
        }
        AgentOutcome::Registered { status_after } => {
            tracing::info!(status = status_after, "the start agent: registered");
        }
        AgentOutcome::Answered { code, status_after } => {
            tracing::warn!(
                code,
                status = status_after,
                "the start agent: the registration answered an error"
            );
        }
    }
}
