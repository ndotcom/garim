// SPDX-License-Identifier: GPL-3.0-or-later
//! Signals into and decisions out of the cover policy (ADR-0004).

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

/// What a whole-frame cover shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WholeFrameFill {
    /// A solid frame; the default.
    #[default]
    Solid,
    /// An image the user chose; no pixel of the camera picture.
    Image,
}

/// The user setting for a person present whose face stays lost after the
/// grace period (ADR-0004).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FaceLostSetting {
    /// Strong blur of the whole frame; the default.
    #[default]
    StrongBlur,
    /// A whole-frame cover.
    WholeFrameCover(WholeFrameFill),
    /// The frame as it is, bare face included; the status line says so while
    /// it happens.
    ShowAsIs,
}

/// The cover policy's decision for one frame (ADR-0004).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PolicyOutput {
    /// Every detected face is covered.
    Covered,
    /// A face was lost briefly; the cover is held at the predicted position,
    /// enlarged.
    Holding,
    /// A person is present but the face stayed lost; output follows the
    /// setting.
    FaceNotFound(FaceLostSetting),
    /// Nobody in the picture; the scene passes through with the background
    /// effect.
    NoPerson,
    /// The neutral frame: start-up, device or size change, wake, timeout or
    /// any error.
    Neutral,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_lost_setting_defaults_to_strong_blur() {
        assert_eq!(FaceLostSetting::default(), FaceLostSetting::StrongBlur);
    }

    #[test]
    fn whole_frame_fill_defaults_to_solid() {
        assert_eq!(WholeFrameFill::default(), WholeFrameFill::Solid);
    }
}
