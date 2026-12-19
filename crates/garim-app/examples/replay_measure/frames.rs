// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame section: for each clip frame from the start frame, how far it
//! got (delivered, put to the detector, composed, sent), and the totals
//! that partition the delivered frames by the furthest stage each reached.
//! Pure: built after the run from the feeder's delivery table, the detect
//! table's one copy, the compose table and the classified rows.
//!
//! The reason a frame went no further is not told per frame: what the
//! pipeline does between the stages is the product's, and only the
//! classes of reasons each column can hold are named in the notes. Numbers
//! and fixed words only: the detections column is a count, never a box.

use std::fmt::Write as _;
use std::time::Duration;

use crate::fault::FAULT_WORDS;
use crate::plan::{Compose, Detected, Detects, MOST_DETECTIONS};
use crate::rows::{Counts, delivered_at, ms};

/// The first send of a cover call's frame (its first row not sent again).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FirstSend {
    pub(crate) send: usize,
    /// The frame was refilled neutral after the cover drew (`CoverFailed`):
    /// drawn, not shown.
    pub(crate) refilled: bool,
}

/// Which cover call's plan was for a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Composed {
    No,
    Call {
        sequence: u64,
        sent: Option<FirstSend>,
    },
    /// Two calls name the frame; each pair is composed once, so the join
    /// cannot be trusted.
    Twice,
}

/// One clip frame's way through the pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FrameLine {
    pub(crate) frame: usize,
    delivered: Option<Duration>,
    late: Option<Duration>,
    detected: Option<Detected>,
    pub(crate) composed: Composed,
    /// The bits of the faults that fired on the frame (`fault.rs`); `None`
    /// when no fault flag was given, and then the column is not printed.
    faults: Option<u8>,
}

/// What the frame lines are built from.
pub(crate) struct FrameFacts<'a> {
    /// The first clip frame replayed.
    pub(crate) start_at: usize,
    /// By clip index, read through [`delivered_at`]; its length is the
    /// clip's.
    pub(crate) delivered: &'a [u64],
    /// Each replayed frame's target after the start frame's: `targets[0]`
    /// is frame `start_at`'s.
    pub(crate) targets: &'a [Duration],
    pub(crate) detects: &'a Detects,
    /// The cover calls that returned, in call order.
    pub(crate) composes: &'a [Compose],
    /// By index into `composes`.
    pub(crate) first_sends: &'a [Option<FirstSend>],
    /// The bits of the faults that fired, by clip index; `None` when no
    /// fault flag was given.
    pub(crate) faults: Option<&'a [u8]>,
}

/// The frame lines, and the cover calls that belong to none.
pub(crate) struct Section {
    pub(crate) lines: Vec<FrameLine>,
    /// Calls whose frame did not read, or is outside the replayed frames.
    pub(crate) composes_without_a_frame: u64,
    /// A fault flag was given: the lines carry the `faults` column.
    faulted: bool,
}

/// One line per clip frame from `start_at`; `late` is the delivery against
/// that same frame's target.
pub(crate) fn frame_lines(facts: &FrameFacts<'_>) -> Section {
    let (composed, composes_without_a_frame) = composed_by_frame(facts);
    let lines = composed
        .into_iter()
        .enumerate()
        .map(|(at, composed)| {
            let frame = facts.start_at + at;
            let delivered = delivered_at(facts.delivered, frame);
            let late = delivered
                .zip(facts.targets.get(at))
                .map(|(delivered, target)| delivered.saturating_sub(*target));
            FrameLine {
                frame,
                delivered,
                late,
                detected: facts.detects.of(frame),
                composed,
                faults: facts
                    .faults
                    .map(|faults| faults.get(frame).copied().unwrap_or(0)),
            }
        })
        .collect();
    Section {
        lines,
        composes_without_a_frame,
        faulted: facts.faults.is_some(),
    }
}

/// Each replayed frame's cover call, and the count of calls naming none.
fn composed_by_frame(facts: &FrameFacts<'_>) -> (Vec<Composed>, u64) {
    let frames = facts.delivered.len().saturating_sub(facts.start_at);
    let mut composed = vec![Composed::No; frames];
    let mut without = 0;
    for (index, compose) in facts.composes.iter().enumerate() {
        let slot = compose
            .planned
            .and_then(|frame| usize::from(frame).checked_sub(facts.start_at))
            .and_then(|at| composed.get_mut(at));
        let Some(slot) = slot else {
            without += 1;
            continue;
        };
        *slot = match slot {
            Composed::No => Composed::Call {
                sequence: compose.sequence,
                sent: facts.first_sends.get(index).copied().flatten(),
            },
            Composed::Call { .. } | Composed::Twice => Composed::Twice,
        };
    }
    (composed, without)
}

/// `f`, frame, delivered_ms, late_ms, detected, detections, composed, sent,
/// and faults when a fault flag was given; tab-separated.
pub(crate) fn frame_line_text(line: &FrameLine) -> String {
    let mut text = stage_columns(line);
    if let Some(bits) = line.faults {
        text.push('\t');
        text.push_str(&fault_words(bits));
    }
    text
}

/// The fixed words of the faults in `bits`, comma-joined; `-` for none.
fn fault_words(bits: u8) -> String {
    let words: Vec<&str> = FAULT_WORDS
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, word)| *word)
        .collect();
    if words.is_empty() {
        return "-".to_owned();
    }
    words.join(",")
}

/// Every column but faults.
fn stage_columns(line: &FrameLine) -> String {
    let maybe_ms = |at: Option<Duration>| at.map_or("-".to_owned(), ms);
    let (detected, detections) = match line.detected {
        None => ("0", "-".to_owned()),
        Some(Detected::Entered) => ("panic", "-".to_owned()),
        Some(Detected::Error) => ("err", "-".to_owned()),
        Some(Detected::Count(n)) if n >= MOST_DETECTIONS => ("1", format!("{n}+")),
        Some(Detected::Count(n)) => ("1", n.to_string()),
    };
    let (call, sent) = match line.composed {
        Composed::No => ("-".to_owned(), "-".to_owned()),
        Composed::Twice => ("?".to_owned(), "-".to_owned()),
        Composed::Call { sequence, sent } => (
            sequence.to_string(),
            sent.map_or("-".to_owned(), |sent| {
                format!("{}{}", sent.send, if sent.refilled { "!" } else { "" })
            }),
        ),
    };
    format!(
        "f\t{}\t{}\t{}\t{detected}\t{detections}\t{call}\t{sent}",
        line.frame,
        maybe_ms(line.delivered),
        maybe_ms(line.late)
    )
}

const FRAME_COLUMNS: &str =
    "# frame columns: f frame delivered_ms late_ms detected detections composed sent";

/// The note on the faults column, printed when a fault flag was given.
const FAULTS_NOTE: &str = "# frame notes: faults lists the injected faults that fired on the frame (detect-error, detect-panic, landmark-error, landmark-panic, cover-error), - for none; a fault asked on a frame that never reached its stage did not fire\n";

/// What each column can and cannot say; printed with the section only.
const FRAME_NOTES: &str = "\
# frame notes: delivered_ms is when the feeder delivered the frame, - when it skipped it or could not read it; late_ms is that against the frame's own target
# frame notes: detected is 1 when detect returned, 0 when the frame was never put to the detector, err when detect returned an error, panic when it began and did not return; detections is the count detect returned after the detection rule (252+ means 252 or more)
# frame notes: not detected (0) holds frames replaced at the capture hand-off, dropped at the capture pool, taken by the inference thread with no detector at that time (being built, failed to build, panicked while being built, in back-off after an error, or fatal), frames of another size, and frames on which a landmarker build failed
# frame notes: detected and not composed holds pairs replaced at the second hand-off, too old when taken, under a forced neutral, the start's own neutral, a cover that could not be built or is in back-off after a failed build, any refusal of compose (a Neutral plan included), pairs planned while the loop was stopping, a panic after detect returned on the inference thread (landmarker, gate, tracker or policy), and a cover call that panicked (the run is then not valid)
# frame notes: composed is the number of the cover call whose plan was for the frame, ? when two calls name it (not valid); sent is that call's first send, <send>! when its frame was refilled neutral after the cover drew (drawn, not shown); composed counts those too
# frame notes: composed and not sent first is 0 on every valid run; the measured losses at the second hand-off are detected and not composed
";

/// The notes and one line per frame; only with `--frames`.
pub(crate) fn frame_section(out: &mut String, section: &Section) {
    out.push_str(FRAME_COLUMNS);
    out.push_str(if section.faulted { " faults\n" } else { "\n" });
    out.push_str(FRAME_NOTES);
    if section.faulted {
        out.push_str(FAULTS_NOTE);
    }
    for line in &section.lines {
        out.push_str(&frame_line_text(line));
        out.push('\n');
    }
}

/// The frame totals. The first five classes after `delivered` partition
/// the delivered frames; `unaccounted` is what is left (non-zero only when
/// a frame the feeder never delivered reached the detector).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameCounts {
    pub(crate) delivered: u64,
    pub(crate) not_detected: u64,
    pub(crate) detect_panics: u64,
    pub(crate) detect_errors: u64,
    pub(crate) not_composed: u64,
    pub(crate) composed: u64,
    pub(crate) refilled: u64,
    pub(crate) not_sent_first: u64,
    pub(crate) two_calls: u64,
    pub(crate) without_frame: u64,
    /// Frames a cover call names on which no detect returned; the
    /// pipeline composes only pairs whose detect returned.
    pub(crate) composed_without_detect: u64,
    pub(crate) pool_dropped: u64,
    pub(crate) unrecorded: u64,
    pub(crate) twice: u64,
}

impl FrameCounts {
    pub(crate) fn unaccounted(&self) -> i128 {
        let classes = self.not_detected
            + self.detect_panics
            + self.detect_errors
            + self.not_composed
            + self.composed;
        i128::from(self.delivered) - i128::from(classes)
    }

    fn add(&mut self, line: &FrameLine) {
        let delivered = line.delivered.is_some();
        self.delivered += u64::from(delivered);
        let class = match line.detected {
            // A frame never delivered was never meant to reach the detector.
            None if delivered => Some(&mut self.not_detected),
            None => None,
            Some(Detected::Entered) => Some(&mut self.detect_panics),
            Some(Detected::Error) => Some(&mut self.detect_errors),
            Some(Detected::Count(_)) if line.composed == Composed::No => {
                Some(&mut self.not_composed)
            }
            Some(Detected::Count(_)) => Some(&mut self.composed),
        };
        if let Some(class) = class {
            *class += 1;
        }
        let returned = matches!(line.detected, Some(Detected::Count(_)));
        self.composed_without_detect += u64::from(line.composed != Composed::No && !returned);
        match line.composed {
            Composed::Call { sent: None, .. } => self.not_sent_first += 1,
            Composed::Call {
                sent: Some(FirstSend { refilled: true, .. }),
                ..
            } => self.refilled += 1,
            Composed::Twice => self.two_calls += 1,
            Composed::No | Composed::Call { .. } => {}
        }
    }
}

/// The totals of `section`, with the detect table's faults and the
/// capture pool's drops.
pub(crate) fn count_frames(section: &Section, detects: &Detects, pool_dropped: u64) -> FrameCounts {
    let mut counts = FrameCounts {
        without_frame: section.composes_without_a_frame,
        pool_dropped,
        unrecorded: detects.unrecorded,
        twice: detects.twice,
        ..FrameCounts::default()
    };
    section.lines.iter().for_each(|line| counts.add(line));
    counts
}

/// The frame totals line; printed with or without `--frames`.
pub(crate) fn frame_totals(out: &mut String, frames: &FrameCounts, counts: &Counts) {
    let _ = writeln!(
        out,
        "# frame totals: delivered {}, not detected {}, detect panics {}, detect errors {}, \
         detected and not composed {}, composed {}, unaccounted {}; composed and refilled neutral {}, \
         composed and not sent first {}, frames with two cover calls {}, composes without a frame {}, \
         composed without a returned detect {}; \
         dropped at the capture pool {}; detect calls begun {} returned {}, unrecorded {}, recorded twice {}",
        frames.delivered,
        frames.not_detected,
        frames.detect_panics,
        frames.detect_errors,
        frames.not_composed,
        frames.composed,
        frames.unaccounted(),
        frames.refilled,
        frames.not_sent_first,
        frames.two_calls,
        frames.without_frame,
        frames.composed_without_detect,
        frames.pool_dropped,
        counts.detect_entered,
        counts.detect_returned,
        frames.unrecorded,
        frames.twice
    );
}

/// The load check: how late the feeder delivered (`late_mean`,
/// `late_max`) and how many delivered frames never reached the detector.
/// Numbers only: a run is read against the load it ran under, and the
/// line passes no judgement on it.
pub(crate) fn load_check(late_mean: Duration, late_max: Duration, frames: &FrameCounts) -> String {
    format!(
        "# load check: fed late by {} ms on average (max {} ms), {} of {} delivered frames never reached the detector",
        ms(late_mean),
        ms(late_max),
        frames.not_detected,
        frames.delivered
    )
}

/// The first reason the frame records cannot be trusted. A detect that
/// panicked is not one: it loses its frame cleanly, through the pipeline's
/// restart path.
pub(crate) fn frame_verdict(frames: &FrameCounts) -> Option<String> {
    if frames.unrecorded > 0 {
        return Some(format!(
            "# NOT VALID: {} detect calls were not recorded",
            frames.unrecorded
        ));
    }
    if frames.twice > 0 {
        return Some(format!(
            "# NOT VALID: {} frames were put to the detector twice",
            frames.twice
        ));
    }
    if frames.two_calls > 0 {
        return Some(format!(
            "# NOT VALID: {} frames have two cover calls",
            frames.two_calls
        ));
    }
    if frames.without_frame > 0 {
        return Some(format!(
            "# NOT VALID: {} cover calls name no frame",
            frames.without_frame
        ));
    }
    if frames.composed_without_detect > 0 {
        return Some(format!(
            "# NOT VALID: {} composed frames have no returned detect",
            frames.composed_without_detect
        ));
    }
    (frames.unaccounted() != 0).then(|| "# NOT VALID: the frame totals do not add up".to_owned())
}

#[cfg(test)]
mod tests {
    use garim_core::PolicyOutput;

    use super::*;
    use crate::plan::{DetectTable, MOST_REGIONS};
    use crate::rows::Counts;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// The feeder's table: frame `i` delivered at `at[i]` ms, or never.
    fn delivered(at: &[Option<u64>]) -> Vec<u64> {
        at.iter()
            .map(|at| at.map_or(0, |at| at * 1_000_000 + 1))
            .collect()
    }

    /// A detect table copy with `outcomes` by frame; `Entered` is a detect
    /// that never returned.
    fn detects(frames: usize, outcomes: &[(u32, Detected)]) -> Detects {
        let table = DetectTable::with_frames(frames);
        for &(frame, outcome) in outcomes {
            table.enter(frame);
            if outcome != Detected::Entered {
                table.finish(frame, outcome);
            }
        }
        table.copy()
    }

    fn compose(sequence: u64, planned: Option<u16>) -> Compose {
        Compose {
            sequence,
            planned,
            policy: PolicyOutput::Covered,
            stand: None,
            regions: 0,
            listed: [None; MOST_REGIONS],
            inner_error: false,
            matte: None,
            mask_light: 0.0,
        }
    }

    fn sent(send: usize) -> Option<FirstSend> {
        Some(FirstSend {
            send,
            refilled: false,
        })
    }

    /// What one run recorded, owned.
    struct Fixture {
        start_at: usize,
        delivered: Vec<u64>,
        targets: Vec<Duration>,
        detects: Detects,
        composes: Vec<Compose>,
        first_sends: Vec<Option<FirstSend>>,
        /// The faults that fired, by clip frame; `None` without a fault flag.
        faults: Option<Vec<u8>>,
    }

    impl Fixture {
        /// `frames` frames from 0, frame `i` targeted and delivered at
        /// `i` x 10 ms, nothing detected or composed.
        fn new(frames: usize) -> Fixture {
            let at: Vec<Option<u64>> = (0..frames as u64).map(|i| Some(i * 10)).collect();
            Fixture {
                start_at: 0,
                delivered: delivered(&at),
                targets: (0..frames as u64).map(|i| ms(i * 10)).collect(),
                detects: detects(frames, &[]),
                composes: Vec::new(),
                first_sends: Vec::new(),
                faults: None,
            }
        }

        fn section(&self) -> Section {
            frame_lines(&FrameFacts {
                start_at: self.start_at,
                delivered: &self.delivered,
                targets: &self.targets,
                detects: &self.detects,
                composes: &self.composes,
                first_sends: &self.first_sends,
                faults: self.faults.as_deref(),
            })
        }

        fn texts(&self) -> Vec<String> {
            self.section().lines.iter().map(frame_line_text).collect()
        }

        fn counts(&self, pool_dropped: u64) -> FrameCounts {
            count_frames(&self.section(), &self.detects, pool_dropped)
        }
    }

    #[test]
    fn a_frame_line_prints_each_stage_it_reached() {
        let mut run = Fixture::new(1);
        run.delivered = delivered(&[Some(40)]);
        run.targets = vec![ms(33)];
        run.detects = detects(1, &[(0, Detected::count(2))]);
        run.composes = vec![compose(0, Some(0))];
        run.first_sends = vec![sent(3)];
        assert_eq!(run.texts(), ["f\t0\t40.0\t7.0\t1\t2\t0\t3"]);
    }

    #[test]
    fn the_frame_line_marks_an_injected_fault_and_lists_it() {
        use crate::fault::{
            COVER_ERROR, DETECT_ERROR, DETECT_PANIC, LANDMARK_ERROR, LANDMARK_PANIC,
        };
        let mut run = Fixture::new(4);
        run.detects = detects(
            4,
            &[
                (0, Detected::Error),
                (1, Detected::Entered),
                (2, Detected::count(1)),
                (3, Detected::count(1)),
            ],
        );
        run.composes = vec![compose(0, Some(3))];
        run.first_sends = vec![Some(FirstSend {
            send: 2,
            refilled: true,
        })];
        run.faults = Some(vec![
            DETECT_ERROR,
            DETECT_PANIC,
            LANDMARK_ERROR | LANDMARK_PANIC,
            COVER_ERROR,
        ]);
        // `err` and `panic` keep their meaning: no mark of their own.
        assert_eq!(
            run.texts(),
            [
                "f\t0\t0.0\t0.0\terr\t-\t-\t-\tdetect-error",
                "f\t1\t10.0\t0.0\tpanic\t-\t-\t-\tdetect-panic",
                "f\t2\t20.0\t0.0\t1\t1\t-\t-\tlandmark-error,landmark-panic",
                "f\t3\t30.0\t0.0\t1\t1\t0\t2!\tcover-error",
            ]
        );
        // A frame with no fault, and one beyond the table, read `-`.
        run.faults = Some(vec![0, 0]);
        assert!(run.texts().iter().all(|text| text.ends_with("\t-")));
        let mut section = String::new();
        frame_section(&mut section, &run.section());
        let section = section.replace("\r\n", "\n");
        assert!(section.lines().any(|line| line
            == "# frame columns: f frame delivered_ms late_ms detected detections composed sent faults"));
        assert!(
            section
                .lines()
                .any(|line| line.starts_with("# frame notes: faults "))
        );
    }

    #[test]
    fn without_fault_flags_the_frame_line_has_no_faults_column() {
        let mut run = Fixture::new(1);
        run.detects = detects(1, &[(0, Detected::Error)]);
        assert_eq!(run.texts(), ["f\t0\t0.0\t0.0\terr\t-\t-\t-"]);
        let mut section = String::new();
        frame_section(&mut section, &run.section());
        assert!(!section.contains("faults"), "{section}");
    }

    #[test]
    fn a_frame_replaced_before_inference_is_delivered_and_not_detected() {
        let run = Fixture::new(2);
        assert_eq!(run.texts()[1], "f\t1\t10.0\t0.0\t0\t-\t-\t-");
        assert_eq!(run.counts(0).not_detected, 2);
    }

    #[test]
    fn a_detected_frame_without_a_cover_call_is_not_composed() {
        let mut run = Fixture::new(2);
        run.detects = detects(2, &[(1, Detected::count(1))]);
        assert_eq!(run.texts()[1], "f\t1\t10.0\t0.0\t1\t1\t-\t-");
        assert_eq!(run.counts(0).not_composed, 1);
    }

    #[test]
    fn a_frame_whose_call_was_refilled_neutral_names_that_row() {
        let mut run = Fixture::new(1);
        run.detects = detects(1, &[(0, Detected::count(1))]);
        run.composes = vec![compose(4, Some(0))];
        run.first_sends = vec![Some(FirstSend {
            send: 5,
            refilled: true,
        })];
        assert_eq!(run.texts(), ["f\t0\t0.0\t0.0\t1\t1\t4\t5!"]);
        assert_eq!(run.counts(0).refilled, 1);
    }

    #[test]
    fn a_skipped_or_unreadable_frame_has_no_delivery() {
        let mut run = Fixture::new(3);
        run.delivered = delivered(&[Some(0), Some(10), None]);
        assert_eq!(run.texts()[2], "f\t2\t-\t-\t0\t-\t-\t-");
        let counts = run.counts(0);
        assert_eq!((counts.delivered, counts.not_detected), (2, 2));
    }

    #[test]
    fn a_detect_error_prints_err_and_no_count() {
        let mut run = Fixture::new(1);
        run.detects = detects(1, &[(0, Detected::Error)]);
        assert_eq!(run.texts(), ["f\t0\t0.0\t0.0\terr\t-\t-\t-"]);
        assert_eq!(run.counts(0).detect_errors, 1);
    }

    #[test]
    fn a_detect_that_never_returned_prints_panic() {
        let mut run = Fixture::new(1);
        run.detects = detects(1, &[(0, Detected::Entered)]);
        assert_eq!(run.texts(), ["f\t0\t0.0\t0.0\tpanic\t-\t-\t-"]);
        assert_eq!(run.counts(0).detect_panics, 1);
        assert_eq!(frame_verdict(&run.counts(0)), None);
    }

    #[test]
    fn a_saturated_count_prints_252_plus() {
        let mut run = Fixture::new(1);
        run.detects = detects(1, &[(0, Detected::count(300))]);
        assert_eq!(run.texts(), ["f\t0\t0.0\t0.0\t1\t252+\t-\t-"]);
    }

    #[test]
    fn two_cover_calls_for_one_frame_are_not_valid() {
        let mut run = Fixture::new(2);
        run.detects = detects(2, &[(1, Detected::count(1))]);
        run.composes = vec![compose(0, Some(1)), compose(1, Some(1))];
        run.first_sends = vec![sent(0), sent(1)];
        assert_eq!(run.texts()[1], "f\t1\t10.0\t0.0\t1\t1\t?\t-");
        let counts = run.counts(0);
        assert_eq!((counts.two_calls, counts.composed), (1, 1));
        assert_eq!(
            frame_verdict(&counts).as_deref(),
            Some("# NOT VALID: 1 frames have two cover calls")
        );
    }

    #[test]
    fn a_compose_without_a_readable_frame_is_on_no_line_and_not_valid() {
        let mut run = Fixture::new(2);
        run.detects = detects(2, &[(0, Detected::count(1)), (1, Detected::count(1))]);
        // A frame index the corners did not read, and one past the clip.
        run.composes = vec![compose(0, None), compose(1, Some(7))];
        run.first_sends = vec![sent(0), sent(1)];
        let section = run.section();
        assert!(
            section
                .lines
                .iter()
                .all(|line| line.composed == Composed::No)
        );
        let counts = run.counts(0);
        assert_eq!((counts.without_frame, counts.not_composed), (2, 2));
        assert_eq!(
            frame_verdict(&counts).as_deref(),
            Some("# NOT VALID: 2 cover calls name no frame")
        );
    }

    #[test]
    fn the_frame_section_starts_at_the_start_frame() {
        let mut run = Fixture::new(5);
        run.start_at = 2;
        run.targets = vec![ms(0), ms(10), ms(20)];
        let frames: Vec<usize> = run.section().lines.iter().map(|line| line.frame).collect();
        assert_eq!(frames, [2, 3, 4]);
        assert!(run.texts()[0].starts_with("f\t2\t"));
    }

    #[test]
    fn late_is_measured_against_the_target_of_the_same_frame_when_start_at_is_not_zero() {
        let mut run = Fixture::new(4);
        run.start_at = 2;
        run.delivered = delivered(&[None, None, Some(1), Some(50)]);
        run.targets = vec![ms(0), ms(40)];
        assert_eq!(run.texts()[1], "f\t3\t50.0\t10.0\t0\t-\t-\t-");
    }

    #[test]
    fn the_frame_lines_use_targets_relative_to_start_at() {
        let mut run = Fixture::new(5);
        run.start_at = 2;
        run.delivered = delivered(&[None, None, Some(1), Some(12), Some(40)]);
        run.targets = vec![ms(0), ms(10), ms(35)];
        let late: Vec<String> = run
            .texts()
            .iter()
            .map(|text| text.split('\t').nth(3).unwrap().to_owned())
            .collect();
        assert_eq!(late, ["1.0", "2.0", "5.0"]);
    }

    /// Seven frames, one of each kind, and two cover calls.
    fn every_kind() -> Fixture {
        let mut run = Fixture::new(7);
        run.delivered[2] = 0;
        run.detects = detects(
            7,
            &[
                (0, Detected::count(1)),
                (3, Detected::Error),
                (4, Detected::Entered),
                (5, Detected::count(0)),
                (6, Detected::count(1)),
            ],
        );
        run.composes = vec![compose(0, Some(0)), compose(1, Some(6))];
        run.first_sends = vec![
            Some(FirstSend {
                send: 0,
                refilled: true,
            }),
            None,
        ];
        run
    }

    #[test]
    fn the_frame_totals_count_each_column() {
        let run = every_kind();
        let mut text = String::new();
        let counts = Counts {
            detect_entered: 5,
            detect_returned: 4,
            ..Counts::default()
        };
        frame_totals(&mut text, &run.counts(3), &counts);
        assert_eq!(
            text,
            "# frame totals: delivered 6, not detected 1, detect panics 1, detect errors 1, \
             detected and not composed 1, composed 2, unaccounted 0; composed and refilled neutral 1, \
             composed and not sent first 1, frames with two cover calls 0, composes without a frame 0, \
             composed without a returned detect 0; \
             dropped at the capture pool 3; detect calls begun 5 returned 4, unrecorded 0, recorded twice 0\n"
        );
        assert_eq!(frame_verdict(&run.counts(3)), None);
    }

    #[test]
    fn a_composed_frame_that_detect_did_not_return_on_is_not_valid() {
        let mut run = Fixture::new(1);
        run.composes = vec![compose(0, Some(0))];
        run.first_sends = vec![sent(0)];
        let counts = run.counts(0);
        assert_eq!(counts.composed_without_detect, 1);
        assert_eq!(
            frame_verdict(&counts).as_deref(),
            Some("# NOT VALID: 1 composed frames have no returned detect")
        );
        let mut text = String::new();
        frame_totals(&mut text, &counts, &Counts::default());
        assert!(
            text.contains(", composed without a returned detect 1;"),
            "{text}"
        );
    }

    #[test]
    fn the_load_check_prints_the_feeds_lateness_and_the_frames_never_detected() {
        let counts = every_kind().counts(0);
        assert_eq!(
            load_check(ms(3) + Duration::from_micros(500), ms(12), &counts),
            "# load check: fed late by 3.5 ms on average (max 12.0 ms), 1 of 6 delivered frames never reached the detector"
        );
    }

    #[test]
    fn the_notes_say_that_252_plus_means_252_or_more() {
        assert!(FRAME_NOTES.contains("(252+ means 252 or more)"));
        let mut run = Fixture::new(1);
        run.detects = detects(1, &[(0, Detected::count(252))]);
        assert_eq!(run.texts(), ["f\t0\t0.0\t0.0\t1\t252+\t-\t-"]);
    }

    #[test]
    fn the_frame_totals_print_the_capture_pool_drops() {
        let mut text = String::new();
        frame_totals(&mut text, &Fixture::new(1).counts(4), &Counts::default());
        assert!(text.contains("; dropped at the capture pool 4;"), "{text}");
    }

    #[test]
    fn the_frame_totals_partition_the_delivered_frames() {
        let run = every_kind();
        let counts = run.counts(0);
        let classes = counts.not_detected
            + counts.detect_panics
            + counts.detect_errors
            + counts.not_composed
            + counts.composed;
        assert_eq!((counts.delivered, classes, counts.unaccounted()), (6, 6, 0));
        // A frame the feeder never delivered that reached the detector; no
        // cover call, so only the remainder can say it.
        let mut stray = every_kind();
        stray.detects = detects(7, &[(2, Detected::count(0))]);
        stray.composes = Vec::new();
        stray.first_sends = Vec::new();
        let counts = stray.counts(0);
        assert_eq!(counts.unaccounted(), -1);
        assert_eq!(
            frame_verdict(&counts).as_deref(),
            Some("# NOT VALID: the frame totals do not add up")
        );
    }

    #[test]
    fn unrecorded_or_twice_recorded_detects_are_not_valid() {
        let mut run = Fixture::new(2);
        let table = DetectTable::with_frames(2);
        table.enter(u32::MAX);
        run.detects = table.copy();
        assert_eq!(
            frame_verdict(&run.counts(0)).as_deref(),
            Some("# NOT VALID: 1 detect calls were not recorded")
        );
        let table = DetectTable::with_frames(2);
        table.enter(1);
        table.enter(1);
        run.detects = table.copy();
        assert_eq!(
            frame_verdict(&run.counts(0)).as_deref(),
            Some("# NOT VALID: 1 frames were put to the detector twice")
        );
    }

    #[test]
    fn the_frame_header_and_the_frame_totals_have_different_prefixes() {
        let run = Fixture::new(2);
        let mut section = String::new();
        frame_section(&mut section, &run.section());
        let mut totals = String::new();
        frame_totals(&mut totals, &run.counts(0), &Counts::default());
        let section = section.replace("\r\n", "\n");
        let columns: Vec<&str> = section
            .lines()
            .filter(|line| line.starts_with("# frame columns:"))
            .collect();
        assert_eq!(
            columns,
            ["# frame columns: f frame delivered_ms late_ms detected detections composed sent"]
        );
        assert!(
            section
                .lines()
                .all(|line| !line.starts_with("# frame totals:"))
        );
        assert!(
            section
                .lines()
                .all(|line| line.starts_with("# frame ") || line.starts_with("f\t"))
        );
        assert_eq!(
            section
                .lines()
                .filter(|line| line.starts_with("f\t"))
                .count(),
            2
        );
        let totals = totals.replace("\r\n", "\n");
        assert_eq!(totals.lines().count(), 1);
        assert!(
            totals
                .lines()
                .all(|line| line.starts_with("# frame totals: "))
        );
    }
}
