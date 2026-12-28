// SPDX-License-Identifier: GPL-3.0-or-later
//! Signals into and decisions out of the cover policy (ADR-0004), and its
//! timing limits.

use std::time::Duration;

/// Whether segmentation sees a person in the frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PersonSignal {
    /// A person is in the picture.
    Present,
    /// Nobody is in the picture.
    Absent,
    /// Segmentation gave no answer for this frame. There is deliberately no
    /// default: "unknown" must be stated, never assumed.
    Unknown,
}

/// Whether the user has covering switched on (ADR-0004, amendment of
/// 2026-12-13). A separate switch beside the cover style, so the style
/// always names a covering style and a plan with regions is always drawn
/// covered.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Covering {
    /// Every found face that counts is covered (a face that does not count
    /// yet is not, ADR-0004's second amendment of 2026-12-20); the default,
    /// and what every start begins with.
    #[default]
    On,
    /// The user chose to cover no face: every output but `Neutral` becomes
    /// [`PolicyOutput::NotCovering`].
    Off,
}

/// The user setting for a person present whose face stays lost after the
/// grace period (ADR-0004).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FaceLostSetting {
    /// Strong blur of the whole frame; the default.
    #[default]
    StrongBlur,
    /// A solid black frame; no pixel of the camera picture.
    WholeFrameCover,
    /// The frame as it is, bare face included; the status line says so while
    /// it happens.
    ShowAsIs,
    /// The last frame the cover drew covered with every face of that frame
    /// detected, sent again unchanged while it is at most [`FREEZE_BOUND`]
    /// old by capture time; otherwise the solid whole-frame cover. No pixel
    /// of the current camera frame is sent. The cover keeps the frame and
    /// judges its age; a frame it could not use is sealed as
    /// `WholeFrameCover` (`CoverInput::drew_solid_instead`). A frozen
    /// frame can show a face, or part of one, that its own frame did not
    /// cover (ADR-0004).
    Freeze,
}

/// The longest a kept frame may be sent again under
/// [`FaceLostSetting::Freeze`], measured in capture time from the kept
/// frame to the frame being drawn, both ends included; after it the solid
/// whole-frame cover is drawn (maintainer, 2026-12-02).
pub const FREEZE_BOUND: Duration = Duration::from_secs(60);

/// The health-mask style's standing picture stands for at most this long
/// after the last live plan while one face is shown masked or trusted
/// (under the setting that holds the last covered frame still, the same
/// frame may go on being sent up to that setting's own bound, counted from
/// that frame's capture; ADR-0004). The value is the next whole second
/// above the longest stand that ended by itself on recordings of ordinary
/// use (the coordinator under the maintainer's delegation, 2026-12-06;
/// ADR-0004's amendment, the paragraph of that date).
pub(crate) const STAND_ALONE: Duration = Duration::from_secs(11);
/// The same bound while two or more faces are shown masked or trusted
/// (rule 2: "at most 1 second when there are others").
pub(crate) const STAND_WITH_OTHERS: Duration = Duration::from_secs(1);
/// A stand, once begun, lasts at least this long within its bound, so trust
/// that flickers does not flicker the picture (Garim's own value; the plan's
/// precedent paragraph: OBS's noise gate hold, WebRTC's VAD hangover).
pub(crate) const MINIMUM_STAND: Duration = Duration::from_millis(300);
/// After a face shown masked lost its mask in a live plan, it gets no mask
/// slot and no landmark run for this long, so that its mask does not come
/// and go (Garim's own value, the same precedents: OBS's noise gate hold,
/// WebRTC's VAD hangover).
pub(crate) const MASK_OFF_DWELL: Duration = Duration::from_millis(300);

/// The cover policy's decision for one frame (ADR-0004).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PolicyOutput {
    /// Every detected face that counts is covered: its record is confirmed
    /// (the tracker confirmed its track, or it took confirmation by place
    /// from a remembered or held confirmed face), or it was made while the
    /// run's exemption was open: from the start, or from a capture silence,
    /// up to and including the frame in which a confirmed record is next
    /// detected; a silence does not give it to a record made before it
    /// (ADR-0004's second amendment of 2026-12-20). A detected face that
    /// does not count yet has no region.
    Covered,
    /// A face that counts was lost briefly; the cover is held at the
    /// predicted position, enlarged.
    Holding,
    /// A person is present but the face stayed lost; output follows the
    /// setting.
    FaceNotFound(FaceLostSetting),
    /// Nobody in the picture; the scene passes through with the background
    /// effect.
    NoPerson,
    /// The user has switched covering off ([`Covering::Off`]): no face is
    /// covered; the camera picture is sent with the background effect, if
    /// one is chosen. Never carries a region and is never kept, held or
    /// stood on.
    NotCovering,
    /// The neutral frame: start-up, device or size change, wake, timeout or
    /// any error.
    Neutral,
}

/// The policy's timing limits. The only public constructor is
/// [`Default`], so no crate outside `garim-core` can lengthen a limit; tests
/// get other values from `test_support::policy_config`.
///
/// ```compile_fail
/// use std::time::Duration;
/// let _ = garim_core::PolicyConfig {
///     max_plan_age: Duration::from_secs(60),
///     grace_period: Duration::from_secs(60),
/// };
/// ```
///
/// ```
/// let _ = garim_core::PolicyConfig::default().max_plan_age();
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PolicyConfig {
    pub(crate) max_plan_age: Duration,
    pub(crate) grace_period: Duration,
}

impl PolicyConfig {
    /// The oldest plan [`compose`](crate::compose) still applies, measured in
    /// capture time from the frame the plan was made for to the input frame.
    /// A plan older than this falls back to the neutral frame.
    ///
    /// 500 ms (15 frames at 30 fps, written as a time): a guard on
    /// [`compose`](crate::compose) for a caller that would reuse a plan.
    /// Garim's own pipeline never does: it composes each frame with the plan
    /// made for that frame, so the age there is zero. One limit serves every
    /// policy (decided by the coordinator under the maintainer's delegation,
    /// 2026-12-26; `docs/roadmap.md`).
    pub const fn max_plan_age(&self) -> Duration {
        self.max_plan_age
    }

    /// How long a lost face is held before it is remembered: up to and
    /// including this time since its last detection the policy keeps its
    /// enlarged region and the frame is never passed through; after it the
    /// face is remembered at its last position and, once no face is
    /// detected or held, the person signal and the face-lost setting
    /// decide the frame (ADR-0004, [`CoverPolicy`](crate::CoverPolicy)).
    /// The same length is the start-up wait and the neutral window after
    /// a frame refused for its tracks.
    ///
    /// 500 ms (`docs/roadmap.md`, section 9, A1a): edgefirst-tracker keeps
    /// a lost track for 500 ms by default (`track_extra_lifespan`), while
    /// ByteTrack keeps one for a frame count scaled by the frame rate
    /// (`frame_rate / 30 × track_buffer`), per
    /// `research_notes/가림 캠 필터 공개코드 조사/face_detection_tracking.md`.
    /// This period decides when holding ends; the tracker's lost-track
    /// buffer is longer by default, which `garim-vision`'s test
    /// `lost_track_buffer_outlives_the_cover_grace_period` pins.
    pub const fn grace_period(&self) -> Duration {
        self.grace_period
    }
}

impl Default for PolicyConfig {
    fn default() -> PolicyConfig {
        PolicyConfig {
            max_plan_age: Duration::from_millis(500),
            grace_period: Duration::from_millis(500),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_config_defaults_are_500_ms() {
        let config = PolicyConfig::default();
        assert_eq!(config.max_plan_age(), Duration::from_millis(500));
        assert_eq!(config.grace_period(), Duration::from_millis(500));
    }

    #[test]
    fn the_freeze_bound_is_60_seconds() {
        assert_eq!(FREEZE_BOUND, Duration::from_secs(60));
    }

    #[test]
    fn face_lost_setting_defaults_to_strong_blur() {
        assert_eq!(FaceLostSetting::default(), FaceLostSetting::StrongBlur);
    }
}
