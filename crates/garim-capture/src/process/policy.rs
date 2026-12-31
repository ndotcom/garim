// SPDX-License-Identifier: GPL-3.0-or-later
//! The per-system reopen policy the host asks (ADR-0032): whether a request acts, on which device the next
//! child opens, whether a reopen is under way, and what a silent receiver
//! is told. The host gives it events and answers and holds no clock of its
//! own for the warm-up; each system fills it from its `reopen.rs` rules.
//!
//! Everything the host calls is called under the host's one lock, except
//! the timeout hook, which runs on a consumer's thread and must read and
//! write only atomics the policy shares with it.

use garim_core::{CaptureErrorKind, CaptureTime, StageError};

use super::records::ChildState;
use super::seams::Clock;
use crate::capture::{Device, DeviceId, ReopenCause};
use crate::handoff::{Counts, TimeoutHook};

/// What a request or a state did to the policy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Asked {
    /// A reopen acts: the host's reader thread runs one.
    Act,
    /// A reopen is under way: the request joins it and is dropped when it
    /// is answered.
    Join,
    /// Nothing is to be done.
    Nothing,
}

/// How a reopen the host ran ended: every way out is one of these seven
/// and none leaves a reopen under way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    /// The new child said `Opened`.
    Opened,
    /// The new child said `Failed`, or sent what a child never sends.
    Failed,
    /// The new child ended before it answered.
    ChildEnded,
    /// The look-up's listing failed (its error went to the receivers).
    ListingFailed,
    /// The look-up found no device the rule allows.
    NoDevice,
    /// No child could be started, or it could not be asked to open in
    /// time.
    StartFailed,
    /// The old child did not exit within the bound: nothing was looked up
    /// and no child started; `withdrawn` follows when it exits.
    OldChildNotEnded,
}

/// Which devices a look-up may choose.
#[expect(
    clippy::enum_variant_names,
    reason = "each reads as the rule: the device, or what may stand in for it"
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LookUp {
    /// Only the rule's device.
    TheDevice,
    /// The rule's device when listed, else the first listed: the camera a
    /// fresh start would open ([`crate::WhenGone::OpenDefault`] for a
    /// user's request) where the system names no preferred one.
    TheDeviceOrFirstListed,
    /// The rule's device when listed, else the listing's
    /// [`crate::Capture::default_device`], asked with no lock held, when it
    /// is in the listing just read: the camera a fresh start would open
    /// where the system names one.
    TheDeviceOrDefault,
}

/// The look-up as data, so that the host lists the devices with no lock
/// held and the policy is not called meanwhile.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DeviceRule {
    /// The device asked for.
    pub device: DeviceId,
    /// What else may be chosen.
    pub look_up: LookUp,
}

/// A look-up found no device the rule allows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NoDevice;

impl DeviceRule {
    /// Whether the rule's device is in `listed`.
    pub fn listed_in(&self, listed: &[Device]) -> bool {
        listed.iter().any(|device| device.id == self.device)
    }

    /// The device to open from `listed`, or [`NoDevice`]; `default` is the
    /// listing's default device, read for [`LookUp::TheDeviceOrDefault`]
    /// when the rule's device is not listed (`None` otherwise, or when the
    /// listing names none).
    pub fn choose(
        &self,
        listed: &[Device],
        default: Option<&DeviceId>,
    ) -> Result<DeviceId, NoDevice> {
        if self.listed_in(listed) {
            return Ok(self.device.clone());
        }
        match self.look_up {
            LookUp::TheDevice => Err(NoDevice),
            LookUp::TheDeviceOrFirstListed => {
                listed.first().map(|first| first.id.clone()).ok_or(NoDevice)
            }
            LookUp::TheDeviceOrDefault => default
                .filter(|default| listed.iter().any(|device| device.id == **default))
                .cloned()
                .ok_or(NoDevice),
        }
    }
}

/// One camera's reopen policy, made by [`super::seams::Backend::policy`].
pub trait ReopenPolicy: Send + 'static {
    /// The publisher's counts, once the hand-off exists (after
    /// [`ReopenPolicy::timeout_hook`], which reaches them through a slot
    /// this fills).
    fn attach(&mut self, counts: Counts);
    /// A request with its cause.
    fn request(&mut self, cause: ReopenCause, now: CaptureTime) -> Asked;
    /// The child reported a state.
    fn state(&mut self, what: ChildState, now: CaptureTime) -> Asked;
    /// A request or a state answered `Act` and no reopen has answered it.
    fn wants_reopen(&self) -> bool;
    /// The look-up for the next child, with the causes merged until now.
    fn device_rule(&mut self) -> DeviceRule;
    /// A child a REOPEN started is open, on `device`; never called for the
    /// first open.
    fn reopened(&mut self, device: &DeviceId, now: CaptureTime);
    /// How a reopen ended. After [`Answer::ChildEnded`],
    /// [`Answer::StartFailed`] (a ready-bound timeout included) and
    /// [`Answer::OldChildNotEnded`] the host publishes nothing more to the
    /// receivers than the `Timeout` of the reopen's act: what a silent
    /// receiver is told from then on is the timeout hook's to decide from
    /// this answer (a lasting kind, where the system wants one). After
    /// `Failed`, `ListingFailed` and `NoDevice` the host has published that
    /// error (or `NotFound`) itself.
    fn answered(&mut self, answer: Answer, now: CaptureTime);
    /// The old child a reopen answered [`Answer::OldChildNotEnded`] for
    /// has exited.
    fn withdrawn(&mut self, now: CaptureTime);
    /// A reopen acted: the error went to the receivers and the stored
    /// loss is cleared.
    fn acted(&mut self, now: CaptureTime);
    /// A child was given up with `kind`, or a look-up found no device
    /// (`NotFound`). Called before that error reaches the receivers, so
    /// that, where the system stores a lasting kind, the timeout hook never
    /// answers a receiver that took it with a plain timeout.
    fn lost(&mut self, kind: CaptureErrorKind, now: CaptureTime);
    /// The receivers' hook for a silent wait, reading time from `clock`;
    /// asked once, before [`ReopenPolicy::attach`]. Never blocks and takes
    /// no lock.
    fn timeout_hook(&mut self, clock: Clock) -> TimeoutHook;
    /// The hook asked for a look whether the device is still listed.
    fn wants_listing_check(&self, now: CaptureTime) -> bool;
    /// What that look found (made with no lock held).
    fn listing_checked(&mut self, listed: &Result<Vec<Device>, StageError>, now: CaptureTime);
    /// The device is known not to be listed: the reader thread with no
    /// child stops waking for listing checks.
    fn known_gone(&self) -> bool;
    /// Whether a reopen is under way; field reads only.
    fn reopening(&self, now: CaptureTime) -> bool;
    /// The camera is closing: nothing acts from now on.
    fn closing(&mut self);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str) -> Device {
        Device {
            id: DeviceId(id.to_owned()),
            name: id.to_owned(),
        }
    }

    fn rule(look_up: LookUp) -> DeviceRule {
        DeviceRule {
            device: DeviceId("b".to_owned()),
            look_up,
        }
    }

    #[test]
    fn the_rules_device_is_chosen_when_listed() {
        let listed = [device("a"), device("b")];
        for look_up in [LookUp::TheDevice, LookUp::TheDeviceOrFirstListed] {
            assert_eq!(
                rule(look_up).choose(&listed, None),
                Ok(DeviceId("b".to_owned()))
            );
        }
    }

    #[test]
    fn a_missing_device_takes_the_default_only_when_it_is_listed() {
        let rule = rule(LookUp::TheDeviceOrDefault);
        let listed = [device("a"), device("c")];
        let c = DeviceId("c".to_owned());
        assert_eq!(rule.choose(&listed, Some(&c)), Ok(c));
        let gone = DeviceId("z".to_owned());
        assert_eq!(rule.choose(&listed, Some(&gone)), Err(NoDevice));
        assert_eq!(rule.choose(&listed, None), Err(NoDevice));
        // The rule's device listed wins over any default.
        let listed = [device("a"), device("b")];
        let a = DeviceId("a".to_owned());
        assert_eq!(rule.choose(&listed, Some(&a)), Ok(DeviceId("b".to_owned())));
    }

    #[test]
    fn a_missing_device_is_no_device_or_the_first_listed() {
        let listed = [device("a")];
        assert_eq!(rule(LookUp::TheDevice).choose(&listed, None), Err(NoDevice));
        assert_eq!(
            rule(LookUp::TheDeviceOrFirstListed).choose(&listed, None),
            Ok(DeviceId("a".to_owned()))
        );
        assert_eq!(
            rule(LookUp::TheDeviceOrFirstListed).choose(&[], None),
            Err(NoDevice)
        );
    }
}
