// SPDX-License-Identifier: GPL-3.0-or-later
//! What is printed: the header, one row per sent frame, the totals and the
//! verdict, from what the reader and the feeder recorded. Pure: no clock,
//! no file.
//!
//! Standard output carries numbers and fixed words only: no path, no pixel
//! value, no landmark, no point. The tag's bytes are read here and only the
//! index they carry is printed.

use std::fmt::Write as _;
use std::time::Duration;

use garim_app::pipeline::{Limits, Status};
use garim_core::{
    CaptureErrorKind, FaceLostSetting, Fallback, PolicyOutput, Recovery, Stage, StageError,
    WholeFrameFill,
};

use crate::args::{Clock, Options};
pub(crate) use crate::tag::CORNER;
use crate::tag::{keeps_tag, read as read_tag, uniform_corner};

/// What the reader kept of one sent frame it could read: the record's
/// small fields and the tag's bytes, never the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Read {
    /// When the reader saw the send, since the run's start.
    pub(crate) seen_at: Duration,
    pub(crate) resent: bool,
    pub(crate) policy: PolicyOutput,
    pub(crate) fallback: Option<Fallback>,
    pub(crate) corner: [u8; CORNER],
}

/// One send, in order; `None` when the ring overwrote it before the reader
/// read it.
pub(crate) type Record = Option<Read>;

/// What a sent frame was, as far as its record and tag tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Sent again by the output thread.
    Again,
    /// Overwritten in the ring before it was read.
    Lost,
    Neutral,
    /// A capture frame shown for the first time.
    Live,
    /// A covered or held frame showing a frame already sent live.
    Stood,
    /// The freeze's held frame.
    Kept,
    /// The freeze's solid fill.
    Solid,
    /// A whole-frame blur or cover.
    Whole,
    /// A tag-keeping frame whose tag cannot be read.
    Unknown,
}

/// The capture frame a sent frame shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tag {
    /// The policy keeps no camera picture at the corner.
    None,
    /// The policy keeps it, but no delivered frame's tag is there.
    Unknown,
    Index(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) kind: Kind,
    pub(crate) tag: Tag,
    /// The policy, or `None` for a lost record.
    pub(crate) policy: Option<PolicyOutput>,
    /// Sent after the last live row.
    pub(crate) trailing: bool,
}

/// When frame `index` was delivered, since the run's start; `delivered`
/// holds nanoseconds + 1, 0 for a frame never delivered.
pub(crate) fn delivered_at(delivered: &[u64], index: usize) -> Option<Duration> {
    let stored = *delivered.get(index)?;
    (stored != 0).then(|| Duration::from_nanos(stored - 1))
}

/// The tag of `read`: only for policies that keep it, and only an index
/// delivered before the reader saw the send.
fn tag_of(read: &Read, delivered: &[u64]) -> Tag {
    if !keeps_tag(read.policy) {
        return Tag::None;
    }
    match read_tag(&read.corner) {
        Some(index)
            if delivered_at(delivered, usize::from(index)).is_some_and(|at| at <= read.seen_at) =>
        {
            Tag::Index(index)
        }
        _ => Tag::Unknown,
    }
}

/// Every row's kind, tag and trailing mark, in send order.
pub(crate) fn classify(records: &[Record], delivered: &[u64]) -> Vec<Row> {
    let mut highest_live: Option<u16> = None;
    let mut rows: Vec<Row> = records
        .iter()
        .map(|record| match record {
            None => Row {
                kind: Kind::Lost,
                tag: Tag::None,
                policy: None,
                trailing: false,
            },
            Some(read) => {
                let tag = tag_of(read, delivered);
                let kind = kind_of(read, tag, &mut highest_live);
                Row {
                    kind,
                    // The solid fill holds no camera pixel.
                    tag: if kind == Kind::Solid { Tag::None } else { tag },
                    policy: Some(read.policy),
                    trailing: false,
                }
            }
        })
        .collect();
    if let Some(last_live) = rows.iter().rposition(|row| row.kind == Kind::Live) {
        rows.iter_mut()
            .skip(last_live + 1)
            .for_each(|row| row.trailing = true);
    }
    rows
}

/// A stood frame is told from a live one by its tag alone: a stand shows
/// the kept frame, already sent live, so its tag is at most the highest
/// live tag so far (and is never sent again: the output thread's
/// `may_hold`).
fn kind_of(read: &Read, tag: Tag, highest_live: &mut Option<u16>) -> Kind {
    let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    if read.resent {
        return Kind::Again;
    }
    if read.policy == PolicyOutput::Neutral {
        return Kind::Neutral;
    }
    if !keeps_tag(read.policy) {
        return Kind::Whole;
    }
    if read.policy == freeze && uniform_corner(&read.corner) {
        return Kind::Solid;
    }
    let Tag::Index(index) = tag else {
        return Kind::Unknown;
    };
    let covering = matches!(read.policy, PolicyOutput::Covered | PolicyOutput::Holding);
    if read.policy == freeze {
        Kind::Kept
    } else if covering && highest_live.is_some_and(|highest| index <= highest) {
        Kind::Stood
    } else {
        *highest_live = Some(highest_live.map_or(index, |highest| highest.max(index)));
        Kind::Live
    }
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Again => "again",
        Kind::Lost => "lost",
        Kind::Neutral => "neutral",
        Kind::Live => "live",
        Kind::Stood => "stood",
        Kind::Kept => "kept",
        Kind::Solid => "solid",
        Kind::Whole => "whole",
        Kind::Unknown => "?",
    }
}

pub(crate) fn policy_word(policy: PolicyOutput) -> &'static str {
    match policy {
        PolicyOutput::Covered => "covered",
        PolicyOutput::Holding => "holding",
        PolicyOutput::NoPerson => "no-person",
        PolicyOutput::Neutral => "neutral",
        PolicyOutput::FaceNotFound(setting) => match setting {
            FaceLostSetting::StrongBlur => "face-not-found/blur",
            FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid) => "face-not-found/cover-solid",
            FaceLostSetting::WholeFrameCover(WholeFrameFill::Image) => "face-not-found/cover-image",
            FaceLostSetting::ShowAsIs => "face-not-found/show-as-is",
            FaceLostSetting::Freeze => "face-not-found/freeze",
        },
    }
}

/// The face-lost setting alone, for the header.
fn setting_word(setting: FaceLostSetting) -> &'static str {
    match setting {
        FaceLostSetting::StrongBlur => "blur",
        FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid) => "cover-solid",
        FaceLostSetting::WholeFrameCover(WholeFrameFill::Image) => "cover-image",
        FaceLostSetting::ShowAsIs => "show-as-is",
        FaceLostSetting::Freeze => "freeze",
    }
}

pub(crate) fn fallback_word(fallback: Option<Fallback>) -> String {
    let word = match fallback {
        None => "-",
        Some(Fallback::OverlappingBuffers) => "overlapping-buffers",
        Some(Fallback::NeutralPolicy) => "neutral-policy",
        Some(Fallback::PlanNeverBegun) => "plan-never-begun",
        Some(Fallback::PlanForAnotherFrame) => "plan-for-another-frame",
        Some(Fallback::PlanTooOld) => "plan-too-old",
        Some(Fallback::PlanFromTheFuture) => "plan-from-the-future",
        Some(Fallback::SizeMismatch) => "size-mismatch",
        Some(Fallback::NoRegions) => "no-regions",
        Some(Fallback::CoverFailed(error)) => {
            return format!("cover-failed/{}", error_words(error));
        }
    };
    word.to_owned()
}

/// A stage error as `<stage>/<recovery>`, in fixed words.
pub(crate) fn error_words(error: StageError) -> String {
    let stage = match error.stage {
        Stage::Capture(kind) => match kind {
            CaptureErrorKind::Permission => "capture-permission",
            CaptureErrorKind::NoCamera => "capture-no-camera",
            CaptureErrorKind::NotFound => "capture-not-found",
            CaptureErrorKind::Busy => "capture-busy",
            CaptureErrorKind::FormatNotOffered => "capture-format-not-offered",
            CaptureErrorKind::Timeout => "capture-timeout",
            CaptureErrorKind::Other => "capture-other",
        },
        Stage::Detect => "detect",
        Stage::Track => "track",
        Stage::Segment => "segment",
        Stage::Pose => "pose",
        Stage::Render => "render",
        Stage::Output => "output",
    };
    let recovery = match error.recovery {
        Recovery::Retry => "retry",
        Recovery::Restart => "restart",
        Recovery::WaitForUser => "wait-for-user",
        Recovery::WaitForDevice => "wait-for-device",
        Recovery::Fatal => "fatal",
    };
    format!("{stage}/{recovery}")
}

/// Milliseconds with one decimal.
fn ms(duration: Duration) -> String {
    format!("{:.1}", duration.as_secs_f64() * 1e3)
}

/// One row, tab-separated: send, seen_ms, kind, policy, fallback, tag,
/// age_ms, trailing.
pub(crate) fn row_line(send: usize, record: &Record, row: &Row, delivered: &[u64]) -> String {
    let Some(read) = record else {
        return format!("{send}\t-\tlost\t-\t-\t-\t-\t{}", trailing_word(row));
    };
    let (tag, age) = match row.tag {
        Tag::None => ("-".to_owned(), "-".to_owned()),
        Tag::Unknown => ("?".to_owned(), "-".to_owned()),
        Tag::Index(index) => (
            index.to_string(),
            delivered_at(delivered, usize::from(index))
                .map_or("-".to_owned(), |at| ms(read.seen_at.saturating_sub(at))),
        ),
    };
    format!(
        "{send}\t{}\t{}\t{}\t{}\t{tag}\t{age}\t{}",
        ms(read.seen_at),
        kind_word(row.kind),
        policy_word(read.policy),
        fallback_word(read.fallback),
        trailing_word(row)
    )
}

fn trailing_word(row: &Row) -> &'static str {
    if row.trailing { "trailing" } else { "-" }
}

/// What the header says of one run.
pub(crate) struct Header<'a> {
    pub(crate) options: &'a Options,
    /// Frames in the clip.
    pub(crate) frames: usize,
    pub(crate) limits: Limits,
    /// The face-lost setting as the product's mapping resolved it.
    pub(crate) face_lost: FaceLostSetting,
    /// Whether the build has debug assertions.
    pub(crate) debug: bool,
}

/// The header: every line starts with `#`. Never a path: a real clip's
/// path can carry a person's name.
pub(crate) fn header(out: &mut String, facts: &Header<'_>) {
    if facts.debug {
        out.push_str("# WARNING: a debug build; its drops and late frames are the debug build's\n");
    }
    let options = facts.options;
    let clock = match options.clock {
        Clock::Fps(fps) => format!("fps {fps}"),
        Clock::Times(_) => "times from a file".to_owned(),
    };
    let lines = [
        "# replay_measure".to_owned(),
        format!(
            "# clip: {} frames, start at {}, {clock}",
            facts.frames, options.start_at
        ),
        format!(
            "# size: {}x{} BGRA",
            options.size.width(),
            options.size.height()
        ),
        format!(
            "# limits: capture timeout {} ms, output limit {} ms",
            ms(facts.limits.capture_timeout),
            ms(facts.limits.output_limit)
        ),
        format!("# face lost: {}", setting_word(facts.face_lost)),
        "# mask hold: forced on (development)".to_owned(),
        format!("# build: {}", if facts.debug { "debug" } else { "release" }),
    ];
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
    out.push_str(CAVEATS);
}

/// What the run does not measure exactly, and what it disturbs.
const CAVEATS: &str = "\
# the feed starts at once after the pipeline's start: the first delivered frames may be dropped while the models are built
# frames are delivered as BGRA: the product's capture converts from the camera's format on the capture thread, not timed here
# each frame carries its clip index in its first three pixels (the tag), a small change the detector sees
# inexact: stood is inferred from the tag
# inexact: late at the take is not recorded
# inexact: seen_ms is when the reader saw the send; a reader that falls behind gives several rows one time
# inexact: a stand whose kept frame's own live row was sent as the late neutral frame, or overwritten, reads live (status late bounds the first)
# inexact: a held frame whose corner a region blurred can read solid
# disturbance: the reader copies each sent frame once under the fake camera's lock and takes the status lock once per row
# trailing: sent after the last live row; a stand that ends the clip is marked trailing too
# columns: send seen_ms kind policy fallback tag age_ms trailing
";

/// The landmark stage's counters, and the gate's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) gate_calls: u64,
    pub(crate) gate_ready: u64,
    pub(crate) gate_ready_to_start: u64,
    /// Landmark runs begun.
    pub(crate) landmark_entered: u64,
    /// Landmark runs that returned; the rest panicked.
    pub(crate) landmark_returned: u64,
    pub(crate) landmark_errors: u64,
    pub(crate) landmark_builds: u64,
    pub(crate) landmark_failed_builds: u64,
}

impl Counts {
    /// Runs that ended in an error or a panic (begun, never returned).
    fn landmark_run_failures(&self) -> u64 {
        let panics = self.landmark_entered.saturating_sub(self.landmark_returned);
        self.landmark_errors + panics
    }

    fn landmark_failures(&self) -> u64 {
        self.landmark_run_failures() + self.landmark_failed_builds
    }
}

/// Three failures can close the landmark stage; "may", since a failure
/// after a stable stretch is forgiven.
pub(crate) fn landmark_warning(counts: &Counts) -> Option<String> {
    let failures = counts.landmark_failures();
    (failures >= 3)
        .then(|| format!("# WARNING: the landmark stage may have closed ({failures} failures)"))
}

/// The last line: the first reason the run is not valid, or `# valid`.
pub(crate) fn verdict(rows: &[Row], sent: u64, counts: &Counts, feed: &Feed) -> String {
    let lost = rows.iter().filter(|row| row.kind == Kind::Lost).count();
    if lost > 0 {
        return format!("# NOT VALID: {lost} records were overwritten before they were read");
    }
    if rows.len() as u64 != sent {
        return format!("# NOT VALID: {} rows for {sent} sends", rows.len());
    }
    // A run that skipped frames it could not read, or delivered none,
    // replayed another clip than the one named.
    if feed.unreadable > 0 {
        return format!(
            "# NOT VALID: {} frame files could not be read during the run",
            feed.unreadable
        );
    }
    if feed.delivered == 0 {
        return "# NOT VALID: no frame was delivered".to_owned();
    }
    let covering = rows.iter().any(|row| {
        matches!(
            row.policy,
            Some(PolicyOutput::Covered | PolicyOutput::Holding)
        )
    });
    if covering && counts.gate_calls == 0 {
        let cause = if counts.landmark_entered == 0 {
            "the landmark model never ran"
        } else if counts.landmark_run_failures() >= counts.landmark_entered {
            "every landmark run failed"
        } else {
            "the landmark model found no face"
        };
        return format!("# NOT VALID: the gate was never asked: {cause}");
    }
    "# valid".to_owned()
}

/// What the feeder measured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Feed {
    pub(crate) delivered: u64,
    pub(crate) skipped: u64,
    pub(crate) late_max: Duration,
    pub(crate) late_sum: Duration,
    /// Deliveries more than one mean frame period late.
    pub(crate) late_over_period: u64,
    /// Frame files that could not be read during the run (not delivered).
    pub(crate) unreadable: u64,
}

/// What the reader measured of its own disturbance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Copies {
    pub(crate) sum: Duration,
    pub(crate) max: Duration,
}

/// Everything the totals print.
pub(crate) struct Totals<'a> {
    pub(crate) rows: &'a [Row],
    pub(crate) feed: Feed,
    pub(crate) status: Status,
    /// The ring's own count of records it no longer holds, read or not.
    pub(crate) ring_overwritten: u64,
    pub(crate) copies: Copies,
    pub(crate) counts: Counts,
    pub(crate) stopped: Option<StageError>,
}

/// The totals, the warnings, and the verdict as the last line.
pub(crate) fn totals(out: &mut String, run: &Totals<'_>) {
    let count = |kind: Kind| run.rows.iter().filter(|row| row.kind == kind).count();
    let _ = writeln!(
        out,
        "# sends {}: again {}, live {}, stood {}, kept {}, solid {}, neutral {}, whole {}, lost {}, ? {}",
        run.rows.len(),
        count(Kind::Again),
        count(Kind::Live),
        count(Kind::Stood),
        count(Kind::Kept),
        count(Kind::Solid),
        count(Kind::Neutral),
        count(Kind::Whole),
        count(Kind::Lost),
        count(Kind::Unknown)
    );
    feed_totals(out, &run.feed);
    status_totals(out, &run.status);
    counts_totals(out, run);
    if let Some(warning) = landmark_warning(&run.counts) {
        let _ = writeln!(out, "{warning}");
    }
    if let Some(error) = run.stopped {
        let _ = writeln!(out, "# stopped: {}", error_words(error));
    }
    let _ = writeln!(
        out,
        "{}",
        verdict(run.rows, run.status.sent, &run.counts, &run.feed)
    );
}

fn feed_totals(out: &mut String, feed: &Feed) {
    let mean = u32::try_from(feed.delivered)
        .ok()
        .and_then(|n| feed.late_sum.checked_div(n))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "# feed: delivered {}, skipped {}, unreadable {}, late max {} ms, late mean {} ms, late over a frame period {}",
        feed.delivered,
        feed.skipped,
        feed.unreadable,
        ms(feed.late_max),
        ms(mean),
        feed.late_over_period
    );
}

fn status_totals(out: &mut String, status: &Status) {
    let _ = writeln!(
        out,
        "# status: sent {}, neutral_sent {}, not_sent {}, dropped_pairs {}, late {}, composed_frames {}, resent {}, sent_late {}, late_sends {}",
        status.sent,
        status.neutral_sent,
        status.not_sent,
        status.dropped_pairs,
        status.late,
        status.composed_frames,
        status.timing.resent,
        status.timing.sent_late,
        status.timing.late_sends
    );
}

fn counts_totals(out: &mut String, run: &Totals<'_>) {
    let counts = &run.counts;
    let _ = writeln!(
        out,
        "# ring: overwritten {}; reader copies: sum {} ms, max {} ms",
        run.ring_overwritten,
        ms(run.copies.sum),
        ms(run.copies.max)
    );
    let _ = writeln!(
        out,
        "# gate: asked {}, ready {}, ready_to_start {}",
        counts.gate_calls, counts.gate_ready, counts.gate_ready_to_start
    );
    let _ = writeln!(
        out,
        "# landmarks: runs {}, returned {}, errors {}, builds {}, failed builds {}",
        counts.landmark_entered,
        counts.landmark_returned,
        counts.landmark_errors,
        counts.landmark_builds,
        counts.landmark_failed_builds
    );
}

#[cfg(test)]
mod tests {
    use garim_core::{FaceLostSetting, PolicyOutput, Recovery, Stage, StageError};

    use super::*;

    const COVERED: PolicyOutput = PolicyOutput::Covered;
    const HOLDING: PolicyOutput = PolicyOutput::Holding;

    /// Frame `i` delivered at `i` x 10 ms after the run's start.
    fn table(frames: u64) -> Vec<u64> {
        (0..frames).map(|i| i * 10_000_000 + 1).collect()
    }

    fn sent(policy: PolicyOutput, tag: Option<u16>, seen_ms: u64) -> Record {
        let mut corner = [0x80; CORNER];
        if let Some(tag) = tag {
            crate::tag::write(&mut corner, tag);
        }
        Some(Read {
            seen_at: Duration::from_millis(seen_ms),
            resent: false,
            policy,
            fallback: None,
            corner,
        })
    }

    fn again(record: Record) -> Record {
        record.map(|read| Read {
            resent: true,
            ..read
        })
    }

    fn kinds(records: &[Record]) -> Vec<Kind> {
        classify(records, &table(10))
            .iter()
            .map(|row| row.kind)
            .collect()
    }

    fn counts(gate_calls: u64, entered: u64, errors: u64) -> Counts {
        Counts {
            gate_calls,
            landmark_entered: entered,
            landmark_returned: entered,
            landmark_errors: errors,
            ..Counts::default()
        }
    }

    /// A feed that delivered every frame of a ten-frame clip.
    fn fed() -> Feed {
        Feed {
            delivered: 10,
            ..Feed::default()
        }
    }

    #[test]
    fn a_frame_sent_again_is_again() {
        let live = sent(COVERED, Some(0), 100);
        assert_eq!(
            kinds(&[live.clone(), again(live)]),
            [Kind::Live, Kind::Again]
        );
    }

    #[test]
    fn a_stand_right_after_its_kept_frame_is_stood() {
        let records = [
            sent(COVERED, Some(0), 100),
            sent(COVERED, Some(1), 110),
            sent(HOLDING, Some(1), 120),
        ];
        assert_eq!(kinds(&records), [Kind::Live, Kind::Live, Kind::Stood]);
    }

    #[test]
    fn a_stand_on_an_older_kept_frame_is_stood() {
        let records = [
            sent(COVERED, Some(0), 100),
            sent(COVERED, Some(1), 110),
            sent(COVERED, Some(2), 120),
            sent(HOLDING, Some(0), 130),
        ];
        assert_eq!(kinds(&records)[3], Kind::Stood);
    }

    #[test]
    fn rising_tags_are_live() {
        let records = [
            sent(COVERED, Some(0), 100),
            sent(HOLDING, Some(1), 110),
            sent(PolicyOutput::NoPerson, Some(2), 120),
            sent(COVERED, Some(4), 130),
        ];
        assert_eq!(kinds(&records), [Kind::Live; 4]);
    }

    #[test]
    fn a_neutral_and_a_whole_frame_row_have_no_tag() {
        let blur = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        let records = [
            sent(PolicyOutput::Neutral, Some(0), 100),
            sent(blur, Some(1), 110),
        ];
        let rows = classify(&records, &table(10));
        assert_eq!(rows[0].kind, Kind::Neutral);
        assert_eq!(rows[1].kind, Kind::Whole);
        assert!(rows.iter().all(|row| row.tag == Tag::None));
        let line = row_line(1, &records[1], &rows[1], &table(10));
        assert_eq!(field(&line, 5), "-");
        assert_eq!(field(&line, 6), "-");
    }

    #[test]
    fn a_freeze_row_with_a_uniform_corner_is_solid() {
        let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
        let records = [sent(freeze, None, 100), sent(freeze, Some(3), 110)];
        let rows = classify(&records, &table(10));
        assert_eq!((rows[0].kind, rows[0].tag), (Kind::Solid, Tag::None));
        assert_eq!((rows[1].kind, rows[1].tag), (Kind::Kept, Tag::Index(3)));
    }

    #[test]
    fn a_tag_of_an_undelivered_or_skipped_index_is_unknown() {
        let mut delivered = table(10);
        delivered[5] = 0;
        let records = [
            sent(COVERED, Some(5), 100),
            sent(COVERED, Some(99), 110),
            sent(COVERED, None, 120),
        ];
        let rows = classify(&records, &delivered);
        for row in &rows {
            assert_eq!((row.kind, row.tag), (Kind::Unknown, Tag::Unknown));
        }
        assert_eq!(
            field(&row_line(0, &records[0], &rows[0], &delivered), 5),
            "?"
        );
    }

    #[test]
    fn an_overwritten_record_is_lost_and_the_run_is_not_valid() {
        let records = [sent(COVERED, Some(0), 100), None];
        let rows = classify(&records, &table(10));
        assert_eq!(rows[1].kind, Kind::Lost);
        assert_eq!(
            field(&row_line(1, &records[1], &rows[1], &table(10)), 2),
            "lost"
        );
        assert_eq!(
            verdict(&rows, 2, &counts(1, 1, 0), &fed()),
            "# NOT VALID: 1 records were overwritten before they were read"
        );
    }

    #[test]
    fn an_unreadable_frame_or_no_delivery_makes_the_run_not_valid() {
        let rows = classify(&[sent(COVERED, Some(0), 100)], &table(10));
        let unreadable = Feed {
            unreadable: 2,
            ..fed()
        };
        assert_eq!(
            verdict(&rows, 1, &counts(1, 1, 0), &unreadable),
            "# NOT VALID: 2 frame files could not be read during the run"
        );
        let rows = classify(&[sent(PolicyOutput::Neutral, None, 100)], &table(10));
        assert_eq!(
            verdict(&rows, 1, &counts(0, 0, 0), &Feed::default()),
            "# NOT VALID: no frame was delivered"
        );
        assert_eq!(verdict(&rows, 1, &counts(0, 0, 0), &fed()), "# valid");
    }

    #[test]
    fn a_tag_delivered_after_the_send_was_seen_is_unknown() {
        let early = [sent(COVERED, Some(5), 40)];
        let rows = classify(&early, &table(10));
        assert_eq!((rows[0].kind, rows[0].tag), (Kind::Unknown, Tag::Unknown));
        let at_delivery = [sent(COVERED, Some(5), 50)];
        assert_eq!(classify(&at_delivery, &table(10))[0].tag, Tag::Index(5));
    }

    #[test]
    fn the_age_is_seen_minus_the_shown_frames_delivery() {
        let records = [sent(COVERED, Some(2), 35)];
        let rows = classify(&records, &table(10));
        let line = row_line(0, &records[0], &rows[0], &table(10));
        assert_eq!(field(&line, 1), "35.0");
        assert_eq!(field(&line, 6), "15.0");
    }

    #[test]
    fn rows_after_the_last_live_row_are_trailing() {
        let records = [
            sent(COVERED, Some(0), 100),
            sent(COVERED, Some(1), 110),
            sent(PolicyOutput::Neutral, None, 120),
            again(sent(COVERED, Some(1), 130)),
        ];
        let trailing: Vec<bool> = classify(&records, &table(10))
            .iter()
            .map(|row| row.trailing)
            .collect();
        assert_eq!(trailing, [false, false, true, true]);
    }

    #[test]
    fn the_last_frames_own_live_row_is_not_trailing() {
        let records = [sent(COVERED, Some(0), 100), sent(COVERED, Some(9), 200)];
        let rows = classify(&records, &table(10));
        assert!(rows.iter().all(|row| !row.trailing));
        assert_eq!(
            field(&row_line(1, &records[1], &rows[1], &table(10)), 7),
            "-"
        );
    }

    #[test]
    fn the_header_names_the_inexact_facts_and_no_path() {
        let options = crate::args::Options {
            library: "/lib/onnxruntime.dylib".into(),
            model: "/models/yunet.onnx".into(),
            landmarks: "/models/landmarks.onnx".into(),
            size: garim_core::FrameSize::new(1280, 720).unwrap(),
            clock: crate::args::Clock::Times("/clips/person-name/times.txt".into()),
            paths: Vec::new(),
            list: Some("/clips/person-name/list.txt".into()),
            start_at: 4,
            face_lost: garim_app::settings::FaceLost::Blur,
        };
        let mut text = String::new();
        header(
            &mut text,
            &Header {
                options: &options,
                frames: 12,
                limits: crate::LIMITS,
                face_lost: FaceLostSetting::StrongBlur,
                debug: true,
            },
        );
        assert!(text.lines().all(|line| line.starts_with('#')));
        assert!(
            text.lines()
                .next()
                .unwrap()
                .starts_with("# WARNING: a debug build")
        );
        let inexact = text
            .lines()
            .filter(|line| line.starts_with("# inexact:"))
            .count();
        assert_eq!(inexact, 5);
        for fact in [
            "# inexact: stood is inferred from the tag",
            "# inexact: late at the take is not recorded",
            "# inexact: seen_ms is when the reader saw the send",
            "# inexact: a stand whose kept frame's own live row was sent as the late neutral frame, or overwritten, reads live",
            "# inexact: a held frame whose corner a region blurred can read solid",
            "# trailing: sent after the last live row; a stand that ends the clip is marked trailing too",
        ] {
            assert!(text.contains(fact), "{fact}");
        }
        assert!(text.contains("mask hold: forced on (development)"));
        assert!(!text.contains('/'), "{text}");
        assert!(!text.contains("person-name"));
    }

    #[test]
    fn a_run_whose_gate_was_never_asked_is_not_valid() {
        let rows = classify(&[sent(COVERED, Some(0), 100)], &table(10));
        let never = "# NOT VALID: the gate was never asked";
        assert_eq!(
            verdict(&rows, 1, &counts(0, 0, 0), &fed()),
            format!("{never}: the landmark model never ran")
        );
        assert_eq!(
            verdict(&rows, 1, &counts(0, 5, 5), &fed()),
            format!("{never}: every landmark run failed")
        );
        let panicked = Counts {
            landmark_returned: 0,
            ..counts(0, 5, 0)
        };
        assert_eq!(
            verdict(&rows, 1, &panicked, &fed()),
            format!("{never}: every landmark run failed")
        );
        assert_eq!(
            verdict(&rows, 1, &counts(0, 5, 0), &fed()),
            format!("{never}: the landmark model found no face")
        );
        assert_eq!(verdict(&rows, 1, &counts(1, 5, 0), &fed()), "# valid");
        let whole = sent(PolicyOutput::Neutral, None, 100);
        let rows = classify(&[whole], &table(10));
        assert_eq!(verdict(&rows, 1, &counts(0, 0, 0), &fed()), "# valid");
    }

    #[test]
    fn rows_fewer_than_the_status_sent_count_make_the_run_not_valid() {
        let records = [sent(COVERED, Some(0), 100), sent(COVERED, Some(1), 110)];
        let rows = classify(&records, &table(10));
        assert_eq!(
            verdict(&rows, 3, &counts(1, 1, 0), &fed()),
            "# NOT VALID: 2 rows for 3 sends"
        );
    }

    #[test]
    fn three_landmark_failures_warn_that_the_stage_may_have_closed() {
        let mut few = counts(1, 4, 1);
        few.landmark_failed_builds = 1;
        assert_eq!(landmark_warning(&few), None);
        few.landmark_returned = 3;
        assert_eq!(
            landmark_warning(&few).as_deref(),
            Some("# WARNING: the landmark stage may have closed (3 failures)")
        );
    }

    #[test]
    fn a_fallback_and_a_policy_print_as_fixed_words() {
        let failed = StageError {
            stage: Stage::Render,
            recovery: Recovery::Restart,
        };
        assert_eq!(
            fallback_word(Some(Fallback::CoverFailed(failed))),
            "cover-failed/render/restart"
        );
        assert_eq!(
            policy_word(PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs)),
            "face-not-found/show-as-is"
        );
    }

    fn field(line: &str, index: usize) -> &str {
        line.split('\t').nth(index).unwrap()
    }
}
