// SPDX-License-Identifier: GPL-3.0-or-later
//! What is printed: the header, one row per sent frame, the totals and the
//! verdict, from what the reader, the feeder and the wrappers recorded.
//! The frame section and the frame totals are built in `frames.rs`. Pure:
//! no clock, no file.
//!
//! Standard output carries numbers and fixed words only: no path, no pixel
//! value, no landmark, no point, no box. The tags' and the mark's bytes are
//! read here and only the numbers they carry are printed; a track is a
//! per-run counter, printed as `detector_dump --track` prints it.

use std::fmt::Write as _;
use std::time::Duration;

use garim_app::pipeline::{Limits, NeutralCause, Status};
use garim_core::{
    CaptureErrorKind, CaptureTime, FaceLostSetting, Fallback, PolicyOutput, Recovery, Slot, Stage,
    StageError,
};
use garim_vision::CropSource;

use crate::args::{Clock, Mode, Options};
use crate::delay::{Delay, Delays, SleptByStage, SleptTotals};
use crate::export::{ExportResult, WriterEnd};
use crate::fault::{Fault, FaultPlan, FaultReport, Injected};
use crate::frames::{FirstSend, FrameCounts, frame_totals, frame_verdict, load_check};
use crate::matte::MatteReport;
use crate::plan::{Calls, Compose, Crops, Draw, Joined, RowFacts, Verdicts, join};
use crate::stands::{StandFacts, stand_totals};
use crate::tag::{Corners, Tags, keeps_tag, read_corners, read_mark};

/// What the reader kept of one sent frame it could read: the record's
/// small fields and the tags' bytes, never the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Read {
    /// When the reader saw the send, since the run's start.
    pub(crate) seen_at: Duration,
    pub(crate) resent: bool,
    pub(crate) policy: PolicyOutput,
    pub(crate) fallback: Option<Fallback>,
    /// `None` for a frame of another length than the pipeline's size.
    pub(crate) tags: Option<Tags>,
    /// Why this frame was a neutral frame with no fallback, only when the
    /// status copy the reader took for it named this very frame
    /// (`cause_for` in `main.rs`); `None` otherwise, never guessed.
    pub(crate) cause: Option<NeutralCause>,
    /// Whether the cover drew a `Mask` region of this frame as its blur
    /// (`Status::published_mask_blurred`), only when the status copy the
    /// reader took for it was exactly this row's (`mask_blurred_for` in
    /// `main.rs`); `None` otherwise: unknown, never guessed.
    pub(crate) mask_blurred: Option<bool>,
    /// Whether the cover left a face of this frame without its mask or
    /// blur, or the frame stood on a kept frame with such a face
    /// (`Status::published_unmasked`), under the same rule as
    /// `mask_blurred` (`unmasked_for` in `main.rs`); `None` otherwise. It
    /// counts only a face the cover had a region for: a face shown under
    /// "show as is", or one for which no region was planned, is not
    /// counted.
    pub(crate) unmasked: Option<bool>,
    /// Whether a matte was available for this frame
    /// (`Status::matte_available`), under the same rule as `mask_blurred`:
    /// `None` when the copy was not exactly this row's.
    pub(crate) matte_available: Option<bool>,
}

impl Read {
    fn facts(&self) -> RowFacts {
        RowFacts {
            resent: self.resent,
            policy: self.policy,
            fallback: self.fallback,
            mark: self.tags.and_then(|tags| read_mark(&tags.mark)),
        }
    }
}

/// One send, in order; `None` when the ring overwrote it before the reader
/// read it.
pub(crate) type Record = Option<Read>;

/// What the wrappers recorded during the run.
pub(crate) struct Plans<'a> {
    /// The cover calls that returned, in call order.
    pub(crate) composes: &'a [Compose],
    pub(crate) verdicts: &'a Verdicts,
    pub(crate) calls: Calls,
}

/// What a sent frame was, as far as its record, tags and mark tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Sent again by the output thread.
    Again,
    /// Overwritten in the ring before it was read.
    Lost,
    Neutral,
    /// The capture frame its plan was made for.
    Live,
    /// A covered or held frame showing another capture frame than its plan's.
    Stood,
    /// The freeze's held frame.
    Kept,
    /// A whole-frame blur or cover, the freeze's solid fallback included
    /// (the output seals it as the whole-frame cover).
    Whole,
    /// A frame whose tag, mark or plan cannot be read, or that shows a
    /// frame its policy does not allow.
    Unknown,
}

/// The capture frame a sent frame shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tag {
    /// The policy keeps no camera picture at the corners.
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
    /// What the corners said, for a policy that keeps the tag.
    pub(crate) corners: Option<Corners>,
    pub(crate) joined: Joined,
    /// The joined compose's plan carried a stand request.
    pub(crate) stand_asked: Option<bool>,
    /// The order rule (a covered frame whose tag is at most the highest live
    /// tag so far is stood) labels this composed row otherwise.
    pub(crate) order_differs: bool,
    /// A freeze row showing the very frame its plan was for.
    pub(crate) held_own: bool,
    /// Sent under another policy than its cover call's plan, beyond the two
    /// relabellings the output allows.
    pub(crate) policy_differs: bool,
    /// The sent frame was not of the pipeline's length.
    pub(crate) unreadable_frame: bool,
}

impl Row {
    fn lost() -> Row {
        Row {
            kind: Kind::Lost,
            tag: Tag::None,
            policy: None,
            trailing: false,
            corners: None,
            joined: Joined::None,
            stand_asked: None,
            order_differs: false,
            held_own: false,
            policy_differs: false,
            unreadable_frame: false,
        }
    }

    /// A send a cover call made, sent for the first time.
    fn composed(&self) -> bool {
        self.kind != Kind::Again && self.joined != Joined::None
    }
}

/// For each cover call (by index into the compose table, `composes` of
/// them), the first row it made: a composed row not sent again. A call
/// with no such row has none.
pub(crate) fn first_sends(rows: &[Row], composes: usize) -> Vec<Option<FirstSend>> {
    let mut first = vec![None; composes];
    for (send, row) in rows.iter().enumerate() {
        let Joined::Compose(index) = row.joined else {
            continue;
        };
        let slot = first.get_mut(index).filter(|slot| slot.is_none());
        if let (true, Some(slot)) = (row.composed(), slot) {
            // A neutral row with a cover call is one refilled after the
            // cover drew (`RowFacts::has_compose`).
            let refilled = row.policy == Some(PolicyOutput::Neutral);
            *slot = Some(FirstSend { send, refilled });
        }
    }
    first
}

/// When frame `index` was delivered, since the run's start; `delivered`
/// holds nanoseconds + 1, 0 for a frame never delivered.
pub(crate) fn delivered_at(delivered: &[u64], index: usize) -> Option<Duration> {
    let stored = *delivered.get(index)?;
    (stored != 0).then(|| Duration::from_nanos(stored - 1))
}

/// The tag a frame sent under `policy` shows: only for policies that keep
/// it, and only an index delivered before the reader saw the send.
fn tag_of(read: &Read, corners: Option<Corners>, delivered: &[u64]) -> Tag {
    if !keeps_tag(read.policy) {
        return Tag::None;
    }
    match corners {
        Some(Corners::Index { index, .. })
            if delivered_at(delivered, usize::from(index)).is_some_and(|at| at <= read.seen_at) =>
        {
            Tag::Index(index)
        }
        _ => Tag::Unknown,
    }
}

/// Every row's kind, tag, plan and trailing mark, in send order.
pub(crate) fn classify(records: &[Record], delivered: &[u64], plans: &Plans<'_>) -> Vec<Row> {
    let facts: Vec<Option<RowFacts>> = records
        .iter()
        .map(|record| record.as_ref().map(Read::facts))
        .collect();
    let joined = join(&facts, plans.composes, plans.calls.entered);
    let mut highest_live: Option<u16> = None;
    let mut rows: Vec<Row> = records
        .iter()
        .zip(joined)
        .map(|(record, joined)| match record {
            None => Row::lost(),
            Some(read) => row_of(read, joined, delivered, plans.composes, &mut highest_live),
        })
        .collect();
    if let Some(last_live) = rows.iter().rposition(|row| row.kind == Kind::Live) {
        rows.iter_mut()
            .skip(last_live + 1)
            .for_each(|row| row.trailing = true);
    }
    rows
}

fn row_of(
    read: &Read,
    joined: Joined,
    delivered: &[u64],
    composes: &[Compose],
    highest_live: &mut Option<u16>,
) -> Row {
    let corners = read
        .tags
        .filter(|_| keeps_tag(read.policy))
        .map(|tags| read_corners(&tags.patterns));
    let tag = tag_of(read, corners, delivered);
    let compose = match joined {
        Joined::Compose(index) => composes.get(index),
        Joined::None | Joined::Unknown => None,
    };
    let planned = compose.map(|compose| compose.planned);
    let kind = kind_of(read, tag, planned);
    let by_order = if read.resent {
        None
    } else {
        stood_by_order(read.policy, tag, highest_live)
    };
    let covering = matches!(read.policy, PolicyOutput::Covered | PolicyOutput::Holding);
    let marked = matches!(kind, Kind::Live | Kind::Stood);
    let held_own = read.policy == FREEZE
        && !read.resent
        && matches!((tag, planned), (Tag::Index(shown), Some(Some(planned))) if shown == planned);
    Row {
        kind,
        tag,
        policy: Some(read.policy),
        trailing: false,
        corners,
        joined,
        stand_asked: compose.map(|compose| compose.stand.is_some()),
        order_differs: covering
            && marked
            && by_order.is_some_and(|stood| stood != (kind == Kind::Stood)),
        held_own,
        policy_differs: compose.is_some_and(|compose| policy_differs(read, compose.policy)),
        unreadable_frame: read.tags.is_none(),
    }
}

const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
const SOLID_COVER: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);

/// Whether `read` was sent under another policy than its cover call's
/// plan (`planned`), beyond what `garim_core::compose` relabels: a frame
/// refilled neutral after the cover ran (`CoverFailed`), and a freeze the
/// cover could not honour, sealed as the solid whole-frame cover. Any other
/// difference means the row was joined to the wrong call.
fn policy_differs(read: &Read, planned: PolicyOutput) -> bool {
    let refilled = read.policy == PolicyOutput::Neutral
        && matches!(read.fallback, Some(Fallback::CoverFailed(_)));
    let solid_fallback = planned == FREEZE && read.policy == SOLID_COVER;
    read.policy != planned && !refilled && !solid_fallback
}

/// The kind, from what the frame shows (`tag`) against the frame its plan
/// was for (`planned`: `None` when no compose is joined, `Some(None)` when
/// the plan's frame did not read).
fn kind_of(read: &Read, tag: Tag, planned: Option<Option<u16>>) -> Kind {
    if read.tags.is_none() {
        return Kind::Unknown;
    }
    if read.resent {
        return Kind::Again;
    }
    if read.policy == PolicyOutput::Neutral {
        return Kind::Neutral;
    }
    if !keeps_tag(read.policy) {
        return Kind::Whole;
    }
    let (Tag::Index(shown), Some(Some(planned))) = (tag, planned) else {
        return Kind::Unknown;
    };
    match read.policy {
        // A held frame is an earlier frame; its own frame would break the
        // cover's contract, and is counted.
        FREEZE if shown != planned => Kind::Kept,
        FREEZE => Kind::Unknown,
        PolicyOutput::Covered | PolicyOutput::Holding if shown != planned => Kind::Stood,
        _ if shown == planned => Kind::Live,
        _ => Kind::Unknown,
    }
}

/// The order rule, kept as the cross-check: a covered frame whose tag is at
/// most the highest live tag so far is stood. `None` where the rule says
/// nothing (no tag, the freeze, a policy that keeps none).
fn stood_by_order(policy: PolicyOutput, tag: Tag, highest_live: &mut Option<u16>) -> Option<bool> {
    let Tag::Index(index) = tag else {
        return None;
    };
    if !keeps_tag(policy) || policy == FREEZE {
        return None;
    }
    let covering = matches!(policy, PolicyOutput::Covered | PolicyOutput::Holding);
    if covering && highest_live.is_some_and(|highest| index <= highest) {
        return Some(true);
    }
    *highest_live = Some(highest_live.map_or(index, |highest| highest.max(index)));
    Some(false)
}

pub(crate) fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Again => "again",
        Kind::Lost => "lost",
        Kind::Neutral => "neutral",
        Kind::Live => "live",
        Kind::Stood => "stood",
        Kind::Kept => "kept",
        Kind::Whole => "whole",
        Kind::Unknown => "?",
    }
}

pub(crate) fn policy_word(policy: PolicyOutput) -> &'static str {
    match policy {
        PolicyOutput::Covered => "covered",
        PolicyOutput::Holding => "holding",
        PolicyOutput::NoPerson => "no-person",
        PolicyOutput::NotCovering => "not-covering",
        PolicyOutput::Neutral => "neutral",
        PolicyOutput::FaceNotFound(setting) => match setting {
            FaceLostSetting::StrongBlur => "face-not-found/blur",
            FaceLostSetting::WholeFrameCover => "face-not-found/cover-solid",
            FaceLostSetting::ShowAsIs => "face-not-found/show-as-is",
            FaceLostSetting::Freeze => "face-not-found/freeze",
        },
    }
}

/// The face-lost setting alone, for the header.
fn setting_word(setting: FaceLostSetting) -> &'static str {
    match setting {
        FaceLostSetting::StrongBlur => "blur",
        FaceLostSetting::WholeFrameCover => "cover-solid",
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
            CaptureErrorKind::Other | CaptureErrorKind::ProcessNotStarted => "capture-other",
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
pub(crate) fn ms(duration: Duration) -> String {
    format!("{:.1}", duration.as_secs_f64() * 1e3)
}

/// One row, tab-separated: send, seen_ms, kind, policy, fallback, tag,
/// age_ms, planned, corners, stand, regions, plans, cause, cover_blurred,
/// cover_unmasked, mask_light, trailing.
pub(crate) fn row_line(
    send: usize,
    record: &Record,
    row: &Row,
    delivered: &[u64],
    plans: &Plans<'_>,
) -> String {
    let Some(read) = record else {
        return format!(
            "{send}\t-\tlost\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t{}",
            trailing_word(row)
        );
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
    let [planned, stand, regions, listed] = plan_columns(row.joined, plans);
    let light = light_column(row.joined, plans);
    format!(
        "{send}\t{}\t{}\t{}\t{}\t{tag}\t{age}\t{planned}\t{}\t{stand}\t{regions}\t{listed}\t{}\t{}\t{}\t{light}\t{}",
        ms(read.seen_at),
        kind_word(row.kind),
        policy_word(read.policy),
        fallback_word(read.fallback),
        corners_word(row.corners),
        read.cause.map_or("-", cause_word),
        cover_blurred_word(read),
        cover_unmasked_word(read),
        trailing_word(row)
    )
}

/// The `cover_blurred` column: `blurred` or `no` from the row's exact
/// status copy, `-` when the copy was not exactly this row's or the row is
/// a frame sent again (the status leaves the flag as it was then: the
/// report of the frame it repeats is on that frame's row).
fn cover_blurred_word(read: &Read) -> &'static str {
    match (read.resent, read.mask_blurred) {
        (false, Some(true)) => "blurred",
        (false, Some(false)) => "no",
        (true, _) | (false, None) => "-",
    }
}

/// The `# cover blurred a mask:` totals line: rows whose word is `blurred`,
/// and rows whose word is `-` (lost, sent again, or no exact status copy).
pub(crate) fn cover_blurred_line(records: &[Record]) -> String {
    let words = records
        .iter()
        .map(|record| record.as_ref().map_or("-", cover_blurred_word));
    let (blurred, unknown) = words.fold((0, 0), |(blurred, unknown), word| match word {
        "blurred" => (blurred + 1, unknown),
        "-" => (blurred, unknown + 1),
        _ => (blurred, unknown),
    });
    format!("# cover blurred a mask: {blurred} rows; unknown {unknown} rows")
}

/// The `cover_unmasked` column, by `cover_blurred_word`'s rule: `unmasked`
/// or `no` from the row's exact status copy, `-` when the copy was not
/// exactly this row's or the row is a frame sent again.
fn cover_unmasked_word(read: &Read) -> &'static str {
    match (read.resent, read.unmasked) {
        (false, Some(true)) => "unmasked",
        (false, Some(false)) => "no",
        (true, _) | (false, None) => "-",
    }
}

/// The `# cover left a face unmasked:` totals line: rows whose word is
/// `unmasked`, and rows whose word is `-` (lost, sent again, or no exact
/// status copy).
pub(crate) fn cover_unmasked_line(records: &[Record]) -> String {
    let words = records
        .iter()
        .map(|record| record.as_ref().map_or("-", cover_unmasked_word));
    let (unmasked, unknown) = words.fold((0, 0), |(unmasked, unknown), word| match word {
        "unmasked" => (unmasked + 1, unknown),
        "-" => (unmasked, unknown + 1),
        _ => (unmasked, unknown),
    });
    format!("# cover left a face unmasked: {unmasked} rows; unknown {unknown} rows")
}

/// The word a row and the totals print for a cause. Exhaustive, so a cause
/// the product adds fails the build here until it has a word.
pub(crate) fn cause_word(cause: NeutralCause) -> &'static str {
    match cause {
        NeutralCause::StartUp => "start-up",
        NeutralCause::NewFeed => "new-feed",
        NeutralCause::AfterSendError => "after-send-error",
        NeutralCause::TooOldAtOutputLimit => "too-old-output-limit",
        NeutralCause::TooOldAtHoldBound => "too-old-hold-bound",
        NeutralCause::HoldEnded => "hold-ended",
        NeutralCause::NoPairInTime => "no-pair-in-time",
        NeutralCause::CaptureTimeout => "capture-timeout",
        NeutralCause::CaptureError => "capture-error",
        NeutralCause::CoverUnavailable => "cover-unavailable",
    }
}

/// How many corners read: `-` where the tag is not read, `?` where they
/// disagree.
fn corners_word(corners: Option<Corners>) -> String {
    match corners {
        None => "-".to_owned(),
        Some(Corners::Index { readable, .. }) => readable.to_string(),
        Some(Corners::Unreadable) => "0".to_owned(),
        Some(Corners::Disagree) => "?".to_owned(),
    }
}

/// planned, stand, regions and plans: `-` for a send no cover call made,
/// `?` for one whose call cannot be told.
pub(crate) fn plan_columns(joined: Joined, plans: &Plans<'_>) -> [String; 4] {
    let compose = match joined {
        Joined::None => return ["-"; 4].map(str::to_owned),
        Joined::Unknown => None,
        Joined::Compose(index) => plans.composes.get(index),
    };
    let Some(compose) = compose else {
        return ["?"; 4].map(str::to_owned);
    };
    [
        compose
            .planned
            .map_or("?".to_owned(), |index| index.to_string()),
        if compose.stand.is_some() { "1" } else { "0" }.to_owned(),
        compose.regions.to_string(),
        plans_text(compose, plans.verdicts),
    ]
}

/// The `mask_light` column: the scene light's value the joined cover call
/// read through `CoverInput::mask_light`, four decimals; `-` for a send no
/// cover call made, `?` for one whose call cannot be told.
fn light_column(joined: Joined, plans: &Plans<'_>) -> String {
    match joined {
        Joined::None => "-".to_owned(),
        Joined::Unknown => "?".to_owned(),
        Joined::Compose(index) => plans.composes.get(index).map_or("?".to_owned(), |compose| {
            format!("{:.4}", compose.mask_light)
        }),
    }
}

/// One `<track|->:<mask1|mask2|blur|style>[:ready|:keep|:uncovered|:no][:detection|:tracked]`
/// per listed region, comma-joined, then `+<n>` for regions beyond those
/// listed; `none` for a plan without regions. The verdict word is the
/// product's gate's answer for that track in the planned frame: `ready` it
/// may be put on, `keep` it may only stay, `uncovered` neither because the
/// mask's nose-and-mouth test refused a face `mask_ready` alone would have
/// kept or let start, `no` neither because `mask_ready` refused it (a word
/// that is no prefix of another, so a reader can match `:no` alone); the
/// last word is where that gate call's landmark crop came from, when it was
/// paired with a run.
fn plans_text(compose: &Compose, verdicts: &Verdicts) -> String {
    if compose.regions == 0 {
        return "none".to_owned();
    }
    let mut text = String::new();
    let mut listed = 0;
    for region in compose.listed.iter().flatten() {
        if listed > 0 {
            text.push(',');
        }
        listed += 1;
        let _ = match region.track {
            Some(track) => write!(text, "{track}"),
            None => write!(text, "-"),
        };
        text.push_str(match region.draw {
            Draw::Mask(Slot::First) => ":mask1",
            Draw::Mask(Slot::Second) => ":mask2",
            Draw::Blur => ":blur",
            Draw::AsStyle => ":style",
        });
        let verdict = compose
            .planned
            .zip(region.track)
            .and_then(|(frame, track)| verdicts.of(frame, track));
        if let Some((readiness, nose_refused, source)) = verdict {
            text.push_str(
                match (readiness.ready_to_start, readiness.ready, nose_refused) {
                    (true, _, _) => ":ready",
                    (false, true, _) => ":keep",
                    (false, false, true) => ":uncovered",
                    (false, false, false) => ":no",
                },
            );
            text.push_str(match source {
                Some(CropSource::Detection) => ":detection",
                Some(CropSource::Tracked) => ":tracked",
                None => "",
            });
        }
    }
    let beyond = u32::from(compose.regions).saturating_sub(listed);
    if beyond > 0 {
        let _ = write!(text, ",+{beyond}");
    }
    text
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
    /// What the feeder waits after its last frame.
    pub(crate) end_wait: Duration,
    /// The face-lost setting as the product's mapping resolved it.
    pub(crate) face_lost: FaceLostSetting,
    /// Whether the build has debug assertions.
    pub(crate) debug: bool,
    /// Gaps between replayed frames longer than the capture timeout;
    /// printed in lockstep only.
    pub(crate) clip_gaps: usize,
}

/// One stage's delay as `<base> ms + 0..<jitter> ms`: whole milliseconds,
/// as they were asked.
fn delay_words(delay: Delay) -> String {
    format!(
        "{} ms + 0..{} ms",
        delay.base.as_millis(),
        delay.jitter.as_millis()
    )
}

fn delays_line(delays: &Delays) -> String {
    format!(
        "# delays asked: detect {}, landmarks {}, cover {}; seed {}; generator splitmix64 keyed by stage, frame and run",
        delay_words(delays.detect),
        delay_words(delays.landmarks),
        delay_words(delays.cover),
        delays.seed
    )
}

/// The frames of `faults` that `pick` chooses, comma-joined, `:restart`
/// shown; `-` for none. The user's own frame numbers.
fn fault_frames(faults: &[(u16, Fault)], pick: fn(Fault) -> bool) -> String {
    let words: Vec<String> = faults
        .iter()
        .filter(|(_, fault)| pick(*fault))
        .map(|(frame, fault)| match fault {
            Fault::Error(Recovery::Restart) => format!("{frame}:restart"),
            _ => frame.to_string(),
        })
        .collect();
    or_dash(words)
}

fn or_dash(words: Vec<String>) -> String {
    if words.is_empty() {
        return "-".to_owned();
    }
    words.join(",")
}

fn faults_line(plan: &FaultPlan) -> String {
    let errors = |fault| matches!(fault, Fault::Error(_));
    let panics = |fault| fault == Fault::Panic;
    format!(
        "# faults asked: detect errors {}, detect panics {}, landmark errors {}, landmark panics {}, cover errors {}",
        fault_frames(&plan.detect, errors),
        fault_frames(&plan.detect, panics),
        fault_frames(&plan.landmarks, errors),
        fault_frames(&plan.landmarks, panics),
        or_dash(plan.cover.iter().map(u16::to_string).collect())
    )
}

/// What the injected faults are, printed only when a fault flag was given.
const FAULT_CAVEATS: &str = "\
# a detect or landmark fault is returned in place of the real call, with the product's own error value; a landmark fault fails the first landmark run of its frame; a cover fault is the real cover's own refusal of an output of another size (the product's refused-before-drawing failure; a failure in the middle of a draw is not imitated); each injected panic prints the panic hook's line on standard error
# after an injected detect restart the detector waits a capture timeout before it is rebuilt, and after a panic in either stage the detector is rebuilt with a model load; frames meanwhile count in the load check as never reaching the detector, and faults named in that window are asked, not delivered
# after an injected landmark restart only the landmark stage waits: its frames are still detected and are covered without landmarks
# a call that fired a fault slept no delay, so a stage's delays slept can be fewer than its calls
# disturbance: per detect call, per first landmark run of a frame and per cover call one binary search in that stage's fault table, and one atomic swap on a frame it names
";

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
        delays_line(&options.delays),
        match options.mode {
            Mode::Paced => format!("# end wait: {} ms", ms(facts.end_wait)),
            Mode::Lockstep => "# end wait: none in lockstep".to_owned(),
        },
        faults_line(&options.faults),
        format!("# face lost: {}", setting_word(facts.face_lost)),
        "# mask hold: forced on (development)".to_owned(),
        format!("# build: {}", if facts.debug { "debug" } else { "release" }),
    ];
    for (at, line) in lines.iter().enumerate() {
        let _ = writeln!(out, "{line}");
        if at == 0 && options.mode == Mode::Lockstep {
            lockstep_mode_lines(out, facts.clip_gaps);
        }
    }
    if options.faults.given() {
        match options.mode {
            Mode::Paced => out.push_str(FAULT_CAVEATS),
            Mode::Lockstep => {
                out.push_str(&FAULT_CAVEATS.replace(PACED_BACK_OFF_WORDS, LOCKSTEP_BACK_OFF_WORDS));
            }
        }
    }
    if let Some(ask) = &options.export {
        export_header(out, ask.max_frames);
    }
    match options.mode {
        Mode::Paced => out.push_str(CAVEATS),
        Mode::Lockstep => lockstep_caveats(out),
    }
    cause_column_lines(out, options);
}

/// Where [`FAULT_CAVEATS`] says the frames of a back-off are counted in a
/// paced run, and where a lockstep run counts them instead.
pub(crate) const PACED_BACK_OFF_WORDS: &str =
    "frames meanwhile count in the load check as never reaching the detector";
const LOCKSTEP_BACK_OFF_WORDS: &str = "frames meanwhile count on the # lockstep: delivered \
     frames that never reached the detector line";

/// What a lockstep header says of its mode, after its first line.
fn lockstep_mode_lines(out: &mut String, clip_gaps: usize) {
    let _ = writeln!(
        out,
        "# mode lockstep\n\
         # lockstep: each clip frame is stamped with its recorded time on the tool's clock and the next is \
         delivered once the reader has finished the row of the one before (or a stage panicked on it): the rule on \
         every frame, what the product decides on a machine that never falls behind; a paced run measures what a \
         given machine does\n\
         # late pairs, hold bound, output limit: not exercised in lockstep\n\
         # clip gaps longer than the capture timeout: {clip_gaps} (not replayed as capture timeouts; the \
         follower's gap rule, in capture time, still applies to them)"
    );
}

/// The paced caveats that do not hold in lockstep, by their first words.
pub(crate) const PACED_ONLY_CAVEATS: [&str; 8] = [
    "# a capture timeout makes the policy drop the hold",
    "# a run is a statement about the pipeline under the machine's load",
    "# the feed starts at once after the pipeline's start",
    "# inexact: seen_ms is when the reader saw the send",
    "# disturbance: the reader copies each sent frame",
    "# a delay is slept in the wrapper",
    "# a cover delay makes a frame late",
    "# capture timeouts before the first delivery",
];

/// What a lockstep run does not measure, and disturbs, in place of the
/// paced caveats it replaces.
const LOCKSTEP_CAVEATS: &str = "\
# lockstep: seen_ms, age_ms, the f lines' delivered_ms and the stand lines' times are on the tool's clock, which stands at the delivered frame's recorded time until the next delivery; the capture is closed after the last row, so no tail after the last frame is sent
# lockstep disturbance: the reader copies each sent frame once under the fake camera's lock, and copies the status under its lock until the copy has counted the row (at most 60 s), so each row's status copy is its own; it then reports the row under one more lock, which the feeder waits on; the reader copies on the # ring: line and the cause waits on the # neutral causes: line depend on real time only and print -
# lockstep: a delay is slept in the wrapper before the real call, after the frame is marked entered; it only slows the run: the next frame waits for it, the capture pool drops nothing and no pair turns late
# lockstep: no capture timeout comes from a gap in the clip, from the start or from the end: the loop waits 30 s of real time for a frame and the next frame comes as soon as the row before is read; a capture timeout counted is the stall of a stage, and makes the policy drop the hold and every face's mask state
";

/// The paced caveats that hold in lockstep, then [`LOCKSTEP_CAVEATS`].
fn lockstep_caveats(out: &mut String) {
    for line in CAVEATS.lines() {
        if !PACED_ONLY_CAVEATS
            .iter()
            .any(|start| line.starts_with(start))
        {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str(LOCKSTEP_CAVEATS);
}

/// The bytes of one exported file: one BGRA frame at the pipeline's size.
const EXPORT_FILE_BYTES: u128 = crate::FRAME_BYTES as u128;

/// What the export writes and what its files can hold; never the directory.
/// The byte count is computed in `u128`, so no limit overflows it.
pub(crate) fn export_header(out: &mut String, max_frames: u64) {
    let bytes = u128::from(max_frames) * EXPORT_FILE_BYTES;
    let _ = writeln!(
        out,
        "# export: sends numbered below {max_frames} are written as raw BGRA {}x{} files named by send \
         number into the directory given: at most {max_frames} files, {bytes} bytes; a frame sent again \
         is a send and a file",
        crate::args::WIDTH,
        crate::args::HEIGHT
    );
    out.push_str(
        "# export: a file can hold the camera picture unchanged where the policy sent it (nobody in \
         view, or \"show as is\"); the row's policy column tells which. Remove the directory when \
         the work is done\n\
         # export: the directory was found empty with no .git entry at it or above; keeping it \
         outside a git work tree the tool cannot see is the user's\n\
         # export: fixed positions of this tool's own marks in every file: corner tags at x 0..2 \
         and 1277..1279 of rows 0 and 719; the call mark at x 3..5 of row 0\n",
    );
}

/// Said wherever the writer stopped on an error or a panic: the first
/// failure ends all writing and nothing is removed, so the file it was
/// writing may be short.
fn partial_words(export: &ExportResult) -> String {
    if export.end == WriterEnd::Drained {
        return String::new();
    }
    format!(
        "; this run leaves at most one partial file, the highest-numbered one it wrote: a file \
         shorter than {EXPORT_FILE_BYTES} bytes is not a frame"
    )
}

/// The export's counts, which add up to the rows. "Written" is what the
/// system took: nothing is synced, so a later failure of the disk is not
/// seen here.
pub(crate) fn export_totals(out: &mut String, export: &ExportResult, rows: u64) {
    let _ = writeln!(
        out,
        "# export: {} written (handed to the system, not synced), {} not written, {} past the limit{}",
        export.written,
        export.not_written(rows),
        export.past_limit,
        partial_words(export)
    );
}

/// The verdict, with a partial export as its first reason, so a partial
/// export is never taken for a whole one; another reason the run is not
/// valid is named after it.
pub(crate) fn verdict_line(export: Option<&ExportResult>, rows: u64, verdict: String) -> String {
    let Some((export, cause)) = export.and_then(|export| Some((export, export.cause(rows)?)))
    else {
        return verdict;
    };
    let mut line = format!(
        "# NOT VALID: export: {cause}; {} written, {} not written{}",
        export.written,
        export.not_written(rows),
        partial_words(export)
    );
    if let Some(other) = verdict.strip_prefix("# NOT VALID: ") {
        line.push_str("; also not valid: ");
        line.push_str(other);
    }
    line
}

/// What the run does not measure exactly, and what it disturbs.
const CAVEATS: &str = "\
# a run is a statement about the pipeline under the machine's load at that time: read the load check before the rows
# the feed starts at once after the pipeline's start: the first delivered frames may be dropped while the models are built
# frames are delivered as BGRA: the product's capture converts from the camera's format on the capture thread, not timed here
# each frame carries its clip index in its four corners, three pixels each, 12 pixels in all (the tag), a small change the detector sees
# each composed frame carries its cover call's number in pixels 3 to 5 of its first row (the mark), written after the cover drew; the preview picture would show it, nothing reads the preview here
# exact for composed rows: planned, stood (unless all four corners are covered: kind ?)
# inexact: late at the take is not recorded
# inexact: seen_ms is when the reader saw the send; a reader that falls behind gives several rows one time
# inexact: the order rule (cross-check only) reads a stand as live when its kept frame's own live row was not seen
# disturbance: the reader copies each sent frame once under the fake camera's lock, and copies the status under its lock at least once per row, before the frame, and again after a yield while the copy has not counted the row (bounded: see the cause column); the reader copies sum and max on the # ring: line time the frame copy only, and the # neutral causes: line counts the extra status copies as cause waits
# disturbance: per cover call one short lock, 4 x 12 bytes read and 12 written; per detect four atomic writes (the current index, the frame's landmark run count, entered, the outcome), two counters and one short lock (the landmark runs kept are cleared); per landmark run one atomic read and one write beside its counters, and one short lock once it returned; per gate call one short lock and one more mask_ready beside the product's gate (one more face pose); a stage with no delay asked adds one branch per call
# a delay is slept in the wrapper before the real call, after the frame is marked entered; its jitter 0..<j> ms includes <j> (inclusive); a frame held through a delay makes the one-slot capture pool drop the frames that arrive meanwhile
# a cover delay makes a frame late against its plan's age limit (the output limit for a stand or freeze plan, one second otherwise); while the cover sleeps the output thread sends nothing again, so gaps in the rows are then the output thread's
# the panic counts include calls that had not returned at the stop (asleep in a delay or panicked; a call shorter than the stop's own wait for the inference thread returns before the counts are read)
# trailing: sent after the last live row; a stand that ends the clip is marked trailing too
# a capture timeout makes the policy drop the hold and every face's mask state; a frame with no face detected or held plans neutral for one grace period from the next processed frame; it fires when the next delivery comes more than the capture timeout after the inference thread finished the frame before, and once more for each further capture timeout
# capture timeouts before the first delivery come from the tool's start, and those after the last delivery from the tool's end wait (the capture stays open), not from the clip
# plans column: <track|->:<mask1|mask2|blur|style>[:ready|:keep|:uncovered|:no][:detection|:tracked] per region, +<n> beyond four, none for no region; ready may be put on, keep may only stay, uncovered neither because the mask's nose-and-mouth test refused a face mask_ready alone would have kept, no neither because mask_ready refused it (the product's gate, MaskReady, in the planned frame)
# mask1, mask2: the mask slot the region holds, a seat given and freed by the policy (for example a loss past grace, a track that ends, a face that leaves trust under a live plan, a mask a stand plan never sent, every neutral cause, a capture timeout, a new generation, a restart); the word mask alone is not printed
# detection: the landmark run's crop for that track in the planned frame was made from the track's box; tracked: from the face's landmarks in the last frame it was followed; printed only where the gate was asked, found by pairing the frame's landmark runs whose presence logit was above 0, in order, with its gate calls, in order (a gate call with nothing to pair with makes the run not valid)
# the slot and the crop's source are printed with no flag: mask1 or mask2 stands where the word mask stood, and the source is a last word on a region whose track the gate was asked about; nothing else in a row changed with them
# stand lines: one line per stand that sent a kept frame: consecutive stood rows that show one kept frame, again and lost rows skipped; a lost row is skipped, so it can hide the row that ended a stand; any other row ends the line, a neutral row too even when the policy stands on; a ? row whose plan asked a stand ends it and is counted (stand rows whose kept frame did not read); a stand drawn from start to finish has no line (its rows are counted on the plans line as stand asked and drawn live)
# why a stand ended is read from the row after it, not proven: trust back (the face masked again with a ready verdict) ends a stand only after the minimum stand of 300 ms from its first frame; the bound is counted from the last live frame before the stand, 11 s while one face is masked or trusted and 1 s with more; a track is gone only past its grace; a neutral cause, a capture timeout, face-not-found and no-person also end a stand; two stands with no live row sent between them read as one line
# then send <c>: that row's kind, policy, stand flag and plans; a live row with stand 1 after a stand: the kept frame no longer fitted and the policy's stand goes on, drawn (the cover, once it draws a request plan, draws every request plan until a live one arrives)
# faces: drawn mask in this row, or drawn mask in the last live row before the stand and still present; this is the policy's count unless a live plan was not sent or a held face lost its track id
# after send <p> at <ms>: the last live frame sent before the stand (a live row whose plan asked a stand is not one), and its frame's capture time in ms since the run's start; the policy counts its bound from its last live plan, which is this frame or a later one that was not sent, so a stand may run past <p>'s capture time plus the bound, never end before it
# not before: the stand request's time on the stand's first and last row, in ms since the run's start on the capture clock, <0 before it, - for a plan without a request; the policy moves it on almost every frame of a stand
# cause: why a neutral row with no fallback was sent, as the pipeline's status named that very frame: start-up (the loop's first frame), new-feed (owed after a start that opened a new feed), after-send-error (owed after a failed send), too-old-output-limit (a pair older than the output limit when taken, whose plan may show a kept frame or was made under other settings), too-old-hold-bound (any other pair older than the hold bound when taken), hold-ended (the frame sent again reached the hold bound), no-pair-in-time (no pair within the output limit and nothing to send again), capture-timeout (the pair's frame is the capture's timeout), capture-error (any other capture error, the closed feed's included), cover-unavailable (the cover cannot be built or is in back-off); a frame that turned late while drawn has the fallback cover-failed/output/retry and no cause
# a neutral row the policy planned prints neutral-policy, and a plan that compose refused prints its own word: both have a fallback and no cause
";

/// The last header lines: what the cause column promises, which names the
/// reader's bound, the matte's lines with `--matte`, then the column names.
fn cause_column_lines(out: &mut String, options: &Options) {
    // What bounds the reader's status copy for a row.
    let copies = match options.mode {
        Mode::Paced => format!(
            "the copy no longer held, or after {} copies more did not yet hold",
            crate::CAUSE_TRIES
        ),
        Mode::Lockstep => {
            "the copy, repeated until it had counted the row (at most 60 s), did not hold"
                .to_owned()
        }
    };
    let _ = writeln!(
        out,
        "# cause column: a word is exact (the status copy the reader took for that row named that very sent frame); \
         - on a neutral row with no fallback means {copies}, \
         that row's cause: unknown, never guessed; on every other row - is the only value; the totals' neutral causes \
         come from the final status, not from the reader; the totals' capture-timeout rows named can be fewer than \
         the capture-timeout count when rows went unnamed; with --frames each of them also gets a t line (t, a tab, \
         seen_ms) after the f lines"
    );
    out.push_str(
        "# cover_blurred column: blurred when the cover drew a mask region of that frame as its blur (no pose, \
         no shape, or the mask refused), no when it did not, both from the status copy the reader took for that \
         row when it was exactly that row's (it had counted that frame and none after it); - otherwise, on a lost \
         row and on a frame sent again: unknown, never guessed\n",
    );
    out.push_str(
        "# cover_unmasked column: unmasked when the cover left a face of that frame without its mask or blur \
         (the health-mask style after the hold's first mask; also a standing picture kept with such a face), no \
         when it did not, both from the status copy the reader took for that row when it was exactly that row's \
         (it had counted that frame and none after it); - otherwise, on a lost row and on a frame sent again: \
         unknown, never guessed; it counts only a face the cover had a region for: a face shown under \
         \"show as is\", or one for which no region was planned, is not counted; in --lockstep the unknown \
         count must be 0; otherwise the count is incomplete and the run is not used\n",
    );
    out.push_str(
        "# mask_light column: the scene light's value the cover call drew that frame's masks with, as the \
         plan gave it to the cover (0 before the light's first contribution, for a plan with no mask pose and \
         for a late plan), four decimals; - for a send no cover call made, ? where the call cannot be told\n",
    );
    if let Some(ask) = &options.matte {
        crate::matte::text::header_lines(out, ask);
    }
    out.push_str(
        "# columns: send seen_ms kind policy fallback tag age_ms planned corners stand regions plans cause \
         cover_blurred cover_unmasked mask_light trailing",
    );
    if let Some(ask) = &options.matte {
        out.push_str(crate::matte::text::MATTE_COLUMNS);
        if ask.composite {
            out.push_str(crate::matte::text::COMPOSITE_COLUMNS);
        }
    }
    out.push('\n');
}

/// The landmark stage's counters, and the gate's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) gate_calls: u64,
    pub(crate) gate_ready: u64,
    pub(crate) gate_ready_to_start: u64,
    /// Gate calls `mask_ready` would have kept or started and the
    /// product's gate refused: its nose-and-mouth test.
    pub(crate) gate_nose_refused: u64,
    /// Landmark runs begun.
    pub(crate) landmark_entered: u64,
    /// Landmark runs that returned; the rest panicked.
    pub(crate) landmark_returned: u64,
    pub(crate) landmark_errors: u64,
    pub(crate) landmark_builds: u64,
    pub(crate) landmark_failed_builds: u64,
    /// Detect calls begun.
    pub(crate) detect_entered: u64,
    /// Detect calls that returned; the rest panicked.
    pub(crate) detect_returned: u64,
    /// The injected faults that fired among these, copied once after the
    /// run; `None` when no fault flag was given.
    pub(crate) faults: Option<Injected>,
    /// The gate calls' crop sources, copied once after the run.
    pub(crate) crops: Crops,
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
/// after a stable stretch is forgiven. With a fault flag given it says how
/// many of them were injected.
pub(crate) fn landmark_warning(counts: &Counts) -> Option<String> {
    let failures = counts.landmark_failures();
    let injected = counts.faults.map_or(String::new(), |faults| {
        format!(", {} injected", faults.landmark_failures())
    });
    (failures >= 3).then(|| {
        format!("# WARNING: the landmark stage may have closed ({failures} failures{injected})")
    })
}

const EVERY_RUN_FAILED: &str = "every landmark run failed";

/// Why the gate was never asked in a run that sent covered or holding
/// rows; `None` when it was asked or nothing was covered.
fn gate_never_asked(rows: &[Row], counts: &Counts) -> Option<&'static str> {
    let covering = rows.iter().any(|row| {
        matches!(
            row.policy,
            Some(PolicyOutput::Covered | PolicyOutput::Holding)
        )
    });
    if !covering || counts.gate_calls > 0 {
        return None;
    }
    Some(if counts.landmark_entered == 0 {
        "the landmark model never ran"
    } else if counts.landmark_run_failures() >= counts.landmark_entered {
        EVERY_RUN_FAILED
    } else {
        "the landmark model found no face"
    })
}

/// Every landmark run failed, and each failure was an injected one: the
/// hold not engaging is then what the run measures, not a fault of it.
fn every_failure_injected(rows: &[Row], counts: &Counts) -> bool {
    gate_never_asked(rows, counts) == Some(EVERY_RUN_FAILED)
        && counts
            .faults
            .is_some_and(|faults| faults.landmark_failures() == counts.landmark_run_failures())
}

/// The note that replaces the not-valid reason when every landmark run
/// failed on purpose.
pub(crate) fn gate_note(rows: &[Row], counts: &Counts) -> Option<String> {
    every_failure_injected(rows, counts).then(|| {
        format!("# note: the gate was never asked: {EVERY_RUN_FAILED}, all of them injected")
    })
}

/// The last line: the first reason the run is not valid, or `# valid`.
pub(crate) fn verdict(
    rows: &[Row],
    sent: u64,
    counts: &Counts,
    feed: &Feed,
    calls: &Calls,
    frames: &FrameCounts,
) -> String {
    // First: the rows of a lockstep run that ended early are not the clip's.
    if let Some(end) = feed.lockstep_end {
        return format!("# NOT VALID: {}", end.words());
    }
    // In lockstep every delivered frame waits for the one before, so only
    // the back-off after a detect error leaves one undetected (a panic's
    // rebuild comes before the next frame); otherwise such a frame says
    // frames and rows went out of step.
    if feed.lockstep && frames.not_detected > 0 && frames.detect_errors == 0 {
        return format!(
            "# NOT VALID: lockstep: {} delivered frames never reached the detector",
            frames.not_detected
        );
    }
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
    if let Some(cause) = gate_never_asked(rows, counts)
        && !every_failure_injected(rows, counts)
    {
        return format!("# NOT VALID: the gate was never asked: {cause}");
    }
    // The crops' sources rest on the order of runs and gate calls; a call
    // with no run to pair with says that order did not hold.
    if counts.crops.unpaired > 0 {
        return format!(
            "# NOT VALID: {} gate calls had no landmark run to pair with",
            counts.crops.unpaired
        );
    }
    plan_verdict(rows, calls)
        .or_else(|| frame_verdict(frames))
        .unwrap_or_else(|| "# valid".to_owned())
}

/// The reasons the join of rows to cover calls cannot be trusted. Every
/// cover call that returned must be one composed row (a call whose frame
/// was not sent, or a call that panicked, breaks the count), each row must
/// be sent under its call's policy (`policy_differs`), and a held or stood
/// frame must keep the cover's contract.
fn plan_verdict(rows: &[Row], calls: &Calls) -> Option<String> {
    let count = |test: fn(&Row) -> bool| rows.iter().filter(|row| test(row)).count();
    // First: such a run's cover-error rows are not what the faults asked.
    if calls.refusal_failed > 0 {
        return Some(format!(
            "# NOT VALID: {} injected cover errors were not refused by the cover",
            calls.refusal_failed
        ));
    }
    if calls.overflow > 0 {
        return Some("# NOT VALID: the compose table overflowed".to_owned());
    }
    let composed = count(Row::composed) as u64;
    if composed != calls.returned || calls.returned != calls.entered {
        return Some(format!(
            "# NOT VALID: {composed} composed rows for {} cover calls ({} begun)",
            calls.returned, calls.entered
        ));
    }
    let unmarked = count(|row| row.joined == Joined::Unknown);
    if unmarked > 0 {
        return Some(format!(
            "# NOT VALID: {unmarked} composed rows carry no readable mark"
        ));
    }
    let differs = count(|row| row.policy_differs);
    if differs > 0 {
        return Some(format!(
            "# NOT VALID: {differs} rows were sent under another policy than their cover call's"
        ));
    }
    if count(|row| row.held_own) > 0 {
        return Some("# NOT VALID: a held frame shows its own capture frame".to_owned());
    }
    let unasked = count(stood_unasked);
    (unasked > 0).then(|| format!("# NOT VALID: {unasked} rows stood without a stand asked"))
}

fn stood_unasked(row: &Row) -> bool {
    row.kind == Kind::Stood && row.stand_asked == Some(false)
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
    /// The pipeline's capture timeouts as read once after the delivery
    /// loop, before the end wait; `None` when no frame was delivered.
    pub(crate) timeouts_at_last_delivery: Option<u64>,
    /// Why a lockstep run ended before its last frame; always `None` in a
    /// paced run.
    pub(crate) lockstep_end: Option<crate::lockstep::LockstepEnd>,
    /// The lockstep feeder fed the run: its totals print no real time.
    pub(crate) lockstep: bool,
}

impl Feed {
    /// The mean lateness of the deliveries; zero when none was made.
    fn late_mean(&self) -> Duration {
        u32::try_from(self.delivered)
            .ok()
            .and_then(|n| self.late_sum.checked_div(n))
            .unwrap_or_default()
    }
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
    /// Status copies the reader took beyond one per row, waiting for a copy
    /// that counted the row.
    pub(crate) cause_waits: u64,
    pub(crate) counts: Counts,
    pub(crate) stopped: Option<StageError>,
    pub(crate) calls: Calls,
    /// Gate verdicts the table had no room for.
    pub(crate) verdicts_unrecorded: u64,
    pub(crate) frames: FrameCounts,
    pub(crate) delays: Delays,
    pub(crate) slept: SleptByStage,
    /// The cover calls that returned, in call order.
    pub(crate) composes: &'a [Compose],
    /// By index into `composes` ([`first_sends`]).
    pub(crate) first_sends: &'a [Option<FirstSend>],
    /// Frames in the clip.
    pub(crate) clip_frames: usize,
    pub(crate) faults: &'a FaultReport,
    /// What the stand lines read beside the rows and the cover calls.
    pub(crate) records: &'a [Record],
    pub(crate) delivered: &'a [u64],
    pub(crate) verdicts: &'a Verdicts,
    /// The run's start on the capture clock.
    pub(crate) t0: CaptureTime,
    /// What the export did; `None` without `--export-dir`.
    pub(crate) export: Option<ExportResult>,
    /// The matte's counts and whether `--composite` was given; `None`
    /// without `--matte`.
    pub(crate) matte: Option<(MatteReport, bool)>,
}

/// The totals, the warnings, and the verdict as the last line.
pub(crate) fn totals(out: &mut String, run: &Totals<'_>) {
    let count = |kind: Kind| run.rows.iter().filter(|row| row.kind == kind).count();
    let _ = writeln!(
        out,
        "# sends {}: again {}, live {}, stood {}, kept {}, neutral {}, whole {}, lost {}, ? {}",
        run.rows.len(),
        count(Kind::Again),
        count(Kind::Live),
        count(Kind::Stood),
        count(Kind::Kept),
        count(Kind::Neutral),
        count(Kind::Whole),
        count(Kind::Lost),
        count(Kind::Unknown)
    );
    feed_totals(out, &run.feed);
    status_totals(out, &run.status);
    capture_timeouts_totals(
        out,
        run.status.capture_timeouts,
        run.feed.timeouts_at_last_delivery,
    );
    let causes = NeutralCause::ALL.map(|cause| run.status.neutral_causes.of(cause));
    let _ = writeln!(
        out,
        "{}",
        // In lockstep the reader waits until the status counted each row:
        // how often it looked depends on real time only.
        neutral_causes_line(
            causes,
            run.records,
            (!run.feed.lockstep).then_some(run.cause_waits)
        )
    );
    let _ = writeln!(out, "{}", cover_blurred_line(run.records));
    let _ = writeln!(out, "{}", cover_unmasked_line(run.records));
    counts_totals(out, run);
    slept_totals(out, &run.slept);
    if let Some((matte, composite)) = &run.matte {
        crate::matte::text::totals_lines(out, matte, run.composes, *composite, run.feed.lockstep);
    }
    fault_totals(out, run.faults, run.calls.refusal_failed);
    let unsent_own = own_row_not_sent(run.rows, run.composes, run.first_sends, run.clip_frames);
    plan_totals(out, run.rows, &run.calls, unsent_own);
    frame_totals(out, &run.frames, &run.counts);
    // Before the warnings and notes, which stay just above the load check.
    run_stands(out, run);
    if let Some(warning) = landmark_warning(&run.counts) {
        let _ = writeln!(out, "{warning}");
    }
    if let Some((matte, _)) = &run.matte {
        crate::matte::text::warnings(out, matte, run.composes);
    }
    if let Some(error) = run.stopped {
        let _ = writeln!(out, "# stopped: {}", error_words(error));
    }
    if let Some(note) = not_returned_note(&run.counts, &run.delays) {
        let _ = writeln!(out, "{note}");
    }
    if let Some(note) = gate_note(run.rows, &run.counts) {
        let _ = writeln!(out, "{note}");
    }
    let rows = run.rows.len() as u64;
    if let Some(export) = &run.export {
        export_totals(out, export, rows);
    }
    // The last line before the verdict, where a reader looks first.
    if run.feed.lockstep {
        let _ = writeln!(
            out,
            "# load check: not applicable in lockstep\n\
             # lockstep: delivered frames that never reached the detector: {}",
            run.frames.not_detected
        );
    } else {
        let _ = writeln!(
            out,
            "{}",
            load_check(run.feed.late_mean(), run.feed.late_max, &run.frames)
        );
    }
    let verdict = verdict(
        run.rows,
        run.status.sent,
        &run.counts,
        &run.feed,
        &run.calls,
        &run.frames,
    );
    let _ = writeln!(out, "{}", verdict_line(run.export.as_ref(), rows, verdict));
}

fn feed_totals(out: &mut String, feed: &Feed) {
    if feed.lockstep {
        let _ = writeln!(
            out,
            "# feed: delivered {}, skipped {}, unreadable {}, late -",
            feed.delivered, feed.skipped, feed.unreadable
        );
        return;
    }
    let mean = feed.late_mean();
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

/// The final count of capture timeouts and how many came after the
/// feeder's read at its last delivery: those come from the tool's end
/// wait, not from the clip. The read is taken after the last delivery
/// returned, so a timeout that fired just before it may still be counted
/// after it. Saturating: the final copy is taken later than the read.
fn capture_timeouts_totals(out: &mut String, total: u64, at_last_delivery: Option<u64>) {
    let _ = match at_last_delivery {
        Some(read) => writeln!(
            out,
            "# capture timeouts: {total} ({} after the last delivery; the first of them may have ended just before it)",
            total.saturating_sub(read)
        ),
        None => writeln!(out, "# capture timeouts: {total} (no frame delivered)"),
    };
}

/// The final status's count of each cause (`counts`, in
/// `NeutralCause::ALL`'s order), then how many of the bare neutral rows
/// read have a cause word, the reader's extra status copies, and how many
/// rows are named `capture-timeout` (each gets a `t` line under `--frames`). A bare row is one sent for
/// the first time, neutral with no fallback: the frames the status counts
/// by cause, so with no record overwritten the two totals agree.
pub(crate) fn neutral_causes_line(
    counts: [u64; 10],
    records: &[Record],
    cause_waits: Option<u64>,
) -> String {
    let cause_waits = cause_waits.map_or("-".to_owned(), |waits| waits.to_string());
    let words: Vec<String> = NeutralCause::ALL
        .iter()
        .zip(counts)
        .map(|(cause, count)| format!("{} {count}", cause_word(*cause)))
        .collect();
    let read = || records.iter().flatten();
    let bare = read()
        .filter(|read| {
            !read.resent && read.policy == PolicyOutput::Neutral && read.fallback.is_none()
        })
        .count();
    let named = read().filter(|read| read.cause.is_some()).count();
    let timeouts = read()
        .filter(|read| read.cause == Some(NeutralCause::CaptureTimeout))
        .count();
    format!(
        "# neutral causes: {}; rows named {named} of {bare} bare neutral rows read; cause waits {cause_waits}; capture-timeout rows named {timeouts}",
        words.join(", ")
    )
}

fn counts_totals(out: &mut String, run: &Totals<'_>) {
    let counts = &run.counts;
    // Real time: not printed in lockstep.
    let real_ms = |duration| match run.feed.lockstep {
        false => ms(duration),
        true => "-".to_owned(),
    };
    let _ = writeln!(
        out,
        "# ring: overwritten {}; reader copies: sum {} ms, max {} ms",
        run.ring_overwritten,
        real_ms(run.copies.sum),
        real_ms(run.copies.max)
    );
    let _ = writeln!(
        out,
        "# gate: asked {}, ready {}, ready_to_start {}, nose test refused {}, verdicts unrecorded {}",
        counts.gate_calls,
        counts.gate_ready,
        counts.gate_ready_to_start,
        counts.gate_nose_refused,
        run.verdicts_unrecorded
    );
    crops_totals(out, &counts.crops);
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

fn crops_totals(out: &mut String, crops: &Crops) {
    let _ = writeln!(
        out,
        "# crops: detection {}, tracked {}, unrecorded {}, unpaired {}",
        crops.detection, crops.tracked, crops.unrecorded, crops.unpaired
    );
}

/// What each stage's delay slept: calls, then min, mean and max (`-` for
/// a stage with no call).
fn slept_totals(out: &mut String, slept: &SleptByStage) {
    let stage = |totals: &SleptTotals| {
        let or_dash =
            |value: Option<Duration>| value.map_or("-".to_owned(), |at| format!("{} ms", ms(at)));
        let max = (totals.calls > 0).then_some(totals.max);
        format!(
            "{} calls, min {}, mean {}, max {}",
            totals.calls,
            or_dash(totals.min),
            or_dash(totals.mean()),
            or_dash(max)
        )
    };
    let _ = writeln!(
        out,
        "# delays slept: detect {}; landmarks {}; cover {}",
        stage(&slept.detect),
        stage(&slept.landmarks),
        stage(&slept.cover)
    );
}

/// What each kind of fault asked and fired, the injected cover errors the
/// cover did not refuse, and the frames asked whose fault never fired
/// (their stage was not reached on them): the user's own frame numbers.
fn fault_totals(out: &mut String, faults: &FaultReport, refusal_failed: u64) {
    let [
        detect_errors,
        detect_panics,
        landmark_errors,
        landmark_panics,
        cover_errors,
    ] = faults
        .kinds
        .map(|(asked, fired)| format!("asked {asked} fired {fired}"));
    let [detect, landmarks, cover] = faults
        .not_delivered
        .each_ref()
        .map(|frames| or_dash(frames.iter().map(u16::to_string).collect()));
    let _ = writeln!(
        out,
        "# faults: detect errors {detect_errors}, detect panics {detect_panics}, \
         landmark errors {landmark_errors}, landmark panics {landmark_panics}, \
         cover errors {cover_errors}, refusals failed {refusal_failed}; \
         asked, not delivered: detect {detect}; landmarks {landmarks}; cover {cover}"
    );
}

/// Detect calls and landmark runs begun and not returned when the counts
/// were read, in a run with any delay asked. The counts cannot tell a call
/// asleep in a delay from one that panicked, so the note gives both
/// stages' real differences and names both causes; each reads as a panic
/// in the counts and on its frame line.
fn not_returned_note(counts: &Counts, delays: &Delays) -> Option<String> {
    let asked = [delays.detect, delays.landmarks, delays.cover];
    if asked.iter().all(|delay| delay.is_zero()) {
        return None;
    }
    // An injected panic that fired is a known panic, not a call asleep.
    let injected = counts.faults.unwrap_or_default();
    let detect = counts
        .detect_entered
        .saturating_sub(counts.detect_returned)
        .saturating_sub(injected.detect_panics);
    let landmarks = counts
        .landmark_entered
        .saturating_sub(counts.landmark_returned)
        .saturating_sub(injected.landmark_panics);
    (detect > 0 || landmarks > 0).then(|| {
        format!(
            "# note: at the stop {detect} detect calls and {landmarks} landmark runs had not returned \
             (asleep in a delay or panicked; they read as panics in the counts; \
             the counts are read once and can lag a detached call by one)"
        )
    })
}

/// Rows of kind `kept` or `stood` whose shown frame K had no row of its
/// own sent: no cover call was planned for K, or the first send of the
/// call planned for K was refilled neutral (drawn covered, then refused as
/// late), or that call made no row. The call is found by its `planned`,
/// read from the capture input before any draw, so a frame whose own row
/// was sent but read `?` is not counted. No verdict: the output may hold a
/// frame it drew and did not send (ADR-0004's amendment of 2026-12-05).
pub(crate) fn own_row_not_sent(
    rows: &[Row],
    composes: &[Compose],
    first_sends: &[Option<FirstSend>],
    frames: usize,
) -> usize {
    // The first call planned for each clip frame.
    let mut call_of = vec![None; frames];
    for (index, compose) in composes.iter().enumerate() {
        let slot = compose
            .planned
            .and_then(|frame| call_of.get_mut(usize::from(frame)));
        if let Some(slot @ None) = slot {
            *slot = Some(index);
        }
    }
    let own_sent = |frame: u16| {
        let call = call_of.get(usize::from(frame)).copied().flatten();
        let first = call.and_then(|call| first_sends.get(call).copied().flatten());
        first.is_some_and(|first| !first.refilled)
    };
    rows.iter()
        .filter(|row| matches!(row.kind, Kind::Kept | Kind::Stood))
        .filter(|row| matches!(row.tag, Tag::Index(frame) if !own_sent(frame)))
        .count()
}

/// The corners, the cover calls, and the plans against what was shown;
/// `unsent_own` is [`own_row_not_sent`].
fn plan_totals(out: &mut String, rows: &[Row], calls: &Calls, unsent_own: usize) {
    let count = |test: &dyn Fn(&Row) -> bool| rows.iter().filter(|row| test(row)).count();
    let read = |n: u8| {
        count(&|row| match row.corners {
            Some(Corners::Index { readable, .. }) => readable == n,
            Some(Corners::Unreadable) => n == 0,
            None | Some(Corners::Disagree) => false,
        })
    };
    let _ = writeln!(
        out,
        "# corners read: 4 {}, 3 {}, 2 {}, 1 {}, 0 {}, disagree {}, unreadable frames {}",
        read(4),
        read(3),
        read(2),
        read(1),
        read(0),
        count(&|row| row.corners == Some(Corners::Disagree)),
        count(&|row| row.unreadable_frame)
    );
    let _ = writeln!(
        out,
        "# cover calls: begun {}, returned {}, inner errors {}, overflow {}",
        calls.entered, calls.returned, calls.inner_errors, calls.overflow
    );
    let covering = |row: &Row| {
        matches!(
            row.policy,
            Some(PolicyOutput::Covered | PolicyOutput::Holding)
        )
    };
    let _ = writeln!(
        out,
        "# plans: composed rows {}, unmarked {}, policy differs {}, stand asked and drawn live {}, stood without a stand asked {}, order rule differs {}, held or stood frames that show a frame whose own row was not sent {unsent_own}",
        count(&Row::composed),
        count(&|row| row.joined == Joined::Unknown),
        count(&|row| row.policy_differs),
        count(&|row| covering(row) && row.kind == Kind::Live && row.stand_asked == Some(true)),
        count(&stood_unasked),
        count(&|row| row.order_differs)
    );
}

/// The stand lines of a run's totals (`stands.rs`).
fn run_stands(out: &mut String, run: &Totals<'_>) {
    let plans = Plans {
        composes: run.composes,
        verdicts: run.verdicts,
        calls: run.calls,
    };
    stand_totals(
        out,
        &StandFacts {
            rows: run.rows,
            records: run.records,
            delivered: run.delivered,
            plans: &plans,
            t0: run.t0,
        },
    );
}

#[cfg(test)]
pub(crate) mod tests {
    use garim_app::pipeline::Readiness;
    use garim_core::{
        FaceLostSetting, PolicyOutput, Recovery, Slot, Stage, StageError, StandRequest,
    };
    use garim_vision::CropSource;

    use super::*;
    use crate::delay::Slept;
    use crate::fault::Faults;
    use crate::plan::{MOST_REGIONS, RegionPlan};
    use crate::tag::{PATTERN, write_mark};

    /// The lockstep header drops paced caveats by their first words and
    /// changes one phrase of the fault caveats: a rewording of the paced
    /// text must not silently bring a paced statement into lockstep.
    #[test]
    fn every_paced_only_prefix_names_exactly_one_caveat() {
        for prefix in PACED_ONLY_CAVEATS {
            let lines = CAVEATS
                .lines()
                .filter(|line| line.starts_with(prefix))
                .count();
            assert_eq!(lines, 1, "{prefix}");
        }
        assert_eq!(FAULT_CAVEATS.matches(PACED_BACK_OFF_WORDS).count(), 1);
    }

    const COVERED: PolicyOutput = PolicyOutput::Covered;
    const HOLDING: PolicyOutput = PolicyOutput::Holding;
    /// A stand request whose time does not matter to the test.
    const ASKED: Option<StandRequest> = Some(StandRequest {
        not_before: CaptureTime::from_duration(Duration::ZERO),
    });

    /// Frame `i` delivered at `i` x 10 ms after the run's start.
    pub(crate) fn table(frames: u64) -> Vec<u64> {
        (0..frames).map(|i| i * 10_000_000 + 1).collect()
    }

    /// Tags whose four corners carry `tag` (uniform where `None`) and
    /// whose mark carries `mark`.
    fn tags(tag: Option<u16>, mark: Option<u16>) -> Tags {
        let mut corner = [0x80; PATTERN];
        if let Some(tag) = tag {
            crate::tag::write_tags(&mut corner, 3, 1, tag);
        }
        let mut row = [0x80; 2 * PATTERN];
        if let Some(mark) = mark {
            write_mark(&mut row, mark);
        }
        Tags {
            patterns: [corner; 4],
            mark: *row[PATTERN..].first_chunk().unwrap(),
        }
    }

    fn read(policy: PolicyOutput, tags: Tags, seen_ms: u64) -> Read {
        Read {
            seen_at: Duration::from_millis(seen_ms),
            resent: false,
            policy,
            fallback: None,
            tags: Some(tags),
            cause: None,
            mask_blurred: None,
            unmasked: None,
            matte_available: None,
        }
    }

    fn compose(sequence: u64, policy: PolicyOutput, planned: Option<u16>) -> Compose {
        Compose {
            sequence,
            planned,
            policy,
            stand: None,
            regions: 0,
            listed: [None; MOST_REGIONS],
            inner_error: false,
            matte: None,
            mask_light: 0.0,
        }
    }

    /// Sent records and the cover calls behind them, built in order; the
    /// stand tests (`stands.rs`) build on it too.
    pub(crate) struct Run {
        pub(crate) records: Vec<Record>,
        pub(crate) composes: Vec<Compose>,
        verdicts: Verdicts,
        entered: u64,
    }

    impl Run {
        pub(crate) fn new() -> Run {
            Run {
                records: Vec::new(),
                composes: Vec::new(),
                verdicts: Verdicts::with_frames(10),
                entered: 0,
            }
        }

        /// A composed row showing `tag`, planned for `planned`.
        pub(crate) fn composed(
            &mut self,
            policy: PolicyOutput,
            tag: Option<u16>,
            planned: u16,
            seen: u64,
        ) {
            let sequence = self.entered;
            self.entered += 1;
            self.composes.push(compose(sequence, policy, Some(planned)));
            let mark = u16::try_from(sequence).ok();
            self.records.push(Some(read(policy, tags(tag, mark), seen)));
        }

        /// A row no cover call made.
        pub(crate) fn bare(&mut self, policy: PolicyOutput, fallback: Option<Fallback>, seen: u64) {
            let mut sent = read(policy, tags(None, None), seen);
            sent.fallback = fallback;
            self.records.push(Some(sent));
        }

        /// A bare neutral row whose status copy named `cause`.
        fn named(&mut self, cause: NeutralCause, seen: u64) {
            self.bare(PolicyOutput::Neutral, None, seen);
            if let Some(Some(read)) = self.records.last_mut() {
                read.cause = Some(cause);
            }
        }

        pub(crate) fn again(&mut self) {
            let last = self.records.last().cloned().flatten();
            self.records.push(last.map(|read| Read {
                resent: true,
                cause: None,
                ..read
            }));
        }

        pub(crate) fn plans(&self) -> Plans<'_> {
            Plans {
                composes: &self.composes,
                verdicts: &self.verdicts,
                calls: self.calls(),
            }
        }

        fn calls(&self) -> Calls {
            Calls {
                entered: self.entered,
                returned: self.composes.len() as u64,
                ..Calls::default()
            }
        }

        pub(crate) fn rows(&self) -> Vec<Row> {
            classify(&self.records, &table(10), &self.plans())
        }

        fn kinds(&self) -> Vec<Kind> {
            self.rows().iter().map(|row| row.kind).collect()
        }

        fn line(&self, send: usize) -> String {
            let rows = self.rows();
            row_line(
                send,
                &self.records[send],
                &rows[send],
                &table(10),
                &self.plans(),
            )
        }

        fn verdict(&self) -> String {
            verdict(
                &self.rows(),
                self.records.len() as u64,
                &counts(1, 1, 0),
                &fed(),
                &self.calls(),
                &FrameCounts::default(),
            )
        }
    }

    #[test]
    fn the_first_send_of_a_call_is_its_first_non_resent_row() {
        let failed = Fallback::CoverFailed(StageError {
            stage: Stage::Render,
            recovery: Recovery::Retry,
        });
        let mut run = Run::new();
        run.bare(PolicyOutput::Neutral, None, 90);
        run.composed(COVERED, Some(0), 0, 100);
        run.again();
        // Call 1 drew, then its frame was refilled neutral.
        run.entered += 1;
        run.composes.push(compose(1, COVERED, Some(1)));
        run.bare(PolicyOutput::Neutral, Some(failed), 110);
        run.composed(COVERED, Some(2), 2, 120);
        let first = first_sends(&run.rows(), run.composes.len());
        let expected = [(1, false), (3, true), (4, false)]
            .map(|(send, refilled)| Some(FirstSend { send, refilled }));
        assert_eq!(first, expected);
        // A call with no row has no first send.
        assert_eq!(first_sends(&run.rows()[..2], 3)[1..], [None, None]);
    }

    #[test]
    fn a_frame_reason_is_named_only_after_the_join_reasons() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let rows = run.rows();
        let unrecorded = FrameCounts {
            unrecorded: 2,
            ..FrameCounts::default()
        };
        let check = |calls: Calls| verdict(&rows, 1, &counts(1, 1, 0), &fed(), &calls, &unrecorded);
        assert_eq!(
            check(run.calls()),
            "# NOT VALID: 2 detect calls were not recorded"
        );
        let overflow = Calls {
            overflow: 1,
            ..run.calls()
        };
        assert_eq!(check(overflow), "# NOT VALID: the compose table overflowed");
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
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.again();
        assert_eq!(run.kinds(), [Kind::Live, Kind::Again]);
        assert_eq!(run.rows()[1].joined, Joined::Compose(0));
    }

    #[test]
    fn a_row_is_stood_when_it_shows_another_frame_than_its_plans() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.composed(COVERED, Some(1), 1, 110);
        run.composed(HOLDING, Some(1), 2, 120);
        run.composed(FREEZE, Some(1), 3, 130);
        // Sealed as Freeze, four uniform corners are not a solid fill (that
        // is sealed as the whole-frame cover): a held frame whose tag does
        // not read.
        run.composed(FREEZE, None, 4, 140);
        assert_eq!(
            run.kinds(),
            [
                Kind::Live,
                Kind::Live,
                Kind::Stood,
                Kind::Kept,
                Kind::Unknown
            ]
        );
        let line = run.line(2);
        assert_eq!((field(&line, 5), field(&line, 7)), ("1", "2"));
        assert_eq!(run.rows()[4].tag, Tag::Unknown);
    }

    #[test]
    fn the_freezes_solid_fallback_is_a_whole_frame_row() {
        let mut run = Run::new();
        run.composed(SOLID_COVER, None, 4, 140);
        run.composes[0].policy = FREEZE;
        assert_eq!(run.kinds(), [Kind::Whole]);
        assert_eq!(field(&run.line(0), 3), "face-not-found/cover-solid");
        assert_eq!(run.verdict(), "# valid");
    }

    #[test]
    fn a_row_sent_under_another_policy_than_its_cover_calls_is_not_valid() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.composed(HOLDING, Some(1), 1, 110);
        run.composes[1].policy = COVERED;
        run.again();
        let differs: Vec<bool> = run.rows().iter().map(|row| row.policy_differs).collect();
        // The resend is compared with its original's call too.
        assert_eq!(differs, [false, true, true]);
        assert_eq!(
            run.verdict(),
            "# NOT VALID: 2 rows were sent under another policy than their cover call's"
        );
        let mut text = String::new();
        plan_totals(&mut text, &run.rows(), &run.calls(), 0);
        assert!(text.contains("policy differs 2"), "{text}");
    }

    #[test]
    fn the_order_rule_agrees_with_the_mark_on_an_ordinary_stand() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.composed(COVERED, Some(1), 1, 110);
        run.composed(COVERED, Some(2), 2, 120);
        run.composed(HOLDING, Some(0), 3, 130);
        run.composes[3].stand = ASKED;
        run.composed(COVERED, Some(4), 4, 140);
        let rows = run.rows();
        let kinds: Vec<Kind> = rows.iter().map(|row| row.kind).collect();
        assert_eq!(
            kinds,
            [Kind::Live, Kind::Live, Kind::Live, Kind::Stood, Kind::Live]
        );
        assert!(rows.iter().all(|row| !row.order_differs));
    }

    #[test]
    fn rising_tags_are_live() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.composed(HOLDING, Some(1), 1, 110);
        run.composed(PolicyOutput::NoPerson, Some(2), 2, 120);
        run.composed(COVERED, Some(4), 4, 130);
        assert_eq!(run.kinds(), [Kind::Live; 4]);
    }

    #[test]
    fn a_no_person_row_showing_another_frame_is_unknown() {
        let mut run = Run::new();
        run.composed(PolicyOutput::NoPerson, Some(2), 3, 120);
        let show = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
        run.composed(show, Some(3), 4, 130);
        assert_eq!(run.kinds(), [Kind::Unknown; 2]);
    }

    #[test]
    fn a_held_frame_showing_its_own_capture_frame_is_not_valid() {
        let mut run = Run::new();
        run.composed(FREEZE, Some(3), 3, 130);
        assert_eq!(run.kinds(), [Kind::Unknown]);
        assert_eq!(
            run.verdict(),
            "# NOT VALID: a held frame shows its own capture frame"
        );
    }

    #[test]
    fn a_cover_failed_compose_is_a_neutral_row_never_live() {
        let failed = Fallback::CoverFailed(StageError {
            stage: Stage::Render,
            recovery: Recovery::Retry,
        });
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        // Call 1 drew, then its frame was refilled neutral: no mark.
        run.entered += 1;
        run.composes.push(compose(1, COVERED, Some(1)));
        run.bare(PolicyOutput::Neutral, Some(failed), 110);
        run.composed(COVERED, Some(2), 2, 120);
        let rows = run.rows();
        assert_eq!(rows[1].kind, Kind::Neutral);
        assert_eq!(rows[1].joined, Joined::Compose(1));
        let line = run.line(1);
        assert_eq!((field(&line, 2), field(&line, 7)), ("neutral", "1"));
        assert_eq!(run.verdict(), "# valid");
    }

    #[test]
    fn a_neutral_and_a_whole_frame_row_have_no_tag() {
        let blur = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        let mut run = Run::new();
        run.bare(PolicyOutput::Neutral, None, 100);
        run.composed(blur, Some(1), 1, 110);
        let rows = run.rows();
        assert_eq!(rows[0].kind, Kind::Neutral);
        assert_eq!(rows[1].kind, Kind::Whole);
        assert!(rows.iter().all(|row| row.tag == Tag::None));
        let line = run.line(1);
        assert_eq!((field(&line, 5), field(&line, 6)), ("-", "-"));
        assert_eq!((field(&line, 7), field(&line, 8)), ("1", "-"));
        let line = run.line(0);
        assert_eq!(&line.split('\t').collect::<Vec<_>>()[7..], ["-"; 10]);
    }

    #[test]
    fn cause_word_names_every_cause_once() {
        let words = NeutralCause::ALL.map(cause_word);
        assert_eq!(
            words,
            [
                "start-up",
                "new-feed",
                "after-send-error",
                "too-old-output-limit",
                "too-old-hold-bound",
                "hold-ended",
                "no-pair-in-time",
                "capture-timeout",
                "capture-error",
                "cover-unavailable",
            ]
        );
        let mut unique = words.to_vec();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), NeutralCause::ALL.len());
    }

    #[test]
    fn a_row_prints_its_cause_before_trailing() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 90);
        run.named(NeutralCause::CaptureTimeout, 100);
        assert_eq!(
            run.line(1),
            "1\t100.0\tneutral\tneutral\t-\t-\t-\t-\t-\t-\t-\t-\tcapture-timeout\t-\t-\t-\ttrailing"
        );
    }

    #[test]
    fn a_row_without_a_cause_prints_a_dash() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 90);
        run.bare(PolicyOutput::Neutral, None, 100);
        run.named(NeutralCause::StartUp, 110);
        run.again();
        assert_eq!(field(&run.line(0), 12), "-");
        assert_eq!(field(&run.line(1), 12), "-");
        // A frame sent again does not inherit the cause of the frame it
        // repeats: the status names only the frame it counted.
        assert_eq!(field(&run.line(3), 12), "-");
    }

    #[test]
    fn a_lost_row_has_as_many_columns_as_a_read_row() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 90);
        run.records.push(None);
        let (read, lost) = (run.line(0), run.line(1));
        assert_eq!(read.split('\t').count(), 17);
        assert_eq!(lost.split('\t').count(), 17);
        assert_eq!(field(&lost, 12), "-");
        assert_eq!(field(&lost, 13), "-");
        assert_eq!(field(&lost, 14), "-");
    }

    /// The `mask_light` column, between `cover_unmasked` and `trailing`: the
    /// light the joined cover call read through `CoverInput::mask_light`,
    /// four decimals; `-` for a row no cover call made and a lost row.
    #[test]
    fn the_mask_light_column_prints_the_cover_calls_value_or_a_dash() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 90);
        run.composes[0].mask_light = -0.123_44;
        run.composed(COVERED, Some(1), 1, 100);
        run.bare(PolicyOutput::Neutral, None, 110);
        run.records.push(None);
        let words: Vec<String> = (0..run.records.len())
            .map(|n| field(&run.line(n), 15).to_owned())
            .collect();
        assert_eq!(words, ["-0.1234", "0.0000", "-", "-"]);
        assert_eq!(field(&run.line(0), 16), "-");
    }

    /// The `cover_blurred` column, between `cause` and `cover_unmasked`: the
    /// word of the row's exact status copy, `-` without one, on a frame
    /// sent again and on a lost row.
    #[test]
    fn the_cover_blurred_column_prints_blurred_no_or_a_dash() {
        let mut run = Run::new();
        for flag in [Some(true), Some(false), None] {
            run.composed(COVERED, Some(0), 0, 90);
            if let Some(Some(read)) = run.records.last_mut() {
                read.mask_blurred = flag;
            }
        }
        run.again();
        run.records.push(None);
        let words: Vec<String> = (0..run.records.len())
            .map(|n| field(&run.line(n), 13).to_owned())
            .collect();
        assert_eq!(words, ["blurred", "no", "-", "-", "-"]);
        assert_eq!(
            cover_blurred_line(&run.records),
            "# cover blurred a mask: 1 rows; unknown 3 rows"
        );
    }

    /// The `cover_unmasked` column, right after `cover_blurred`: the word
    /// of the row's exact status copy, `-` without one, on a frame sent
    /// again and on a lost row.
    #[test]
    fn the_cover_unmasked_column_prints_unmasked_no_or_a_dash() {
        let mut run = Run::new();
        for flag in [Some(true), Some(false), None] {
            run.composed(COVERED, Some(0), 0, 90);
            if let Some(Some(read)) = run.records.last_mut() {
                read.unmasked = flag;
            }
        }
        run.again();
        run.records.push(None);
        let words: Vec<String> = (0..run.records.len())
            .map(|n| field(&run.line(n), 14).to_owned())
            .collect();
        assert_eq!(words, ["unmasked", "no", "-", "-", "-"]);
        assert_eq!(
            cover_unmasked_line(&run.records),
            "# cover left a face unmasked: 1 rows; unknown 3 rows"
        );
    }

    /// Each cover column reads its own flag: with the two flags opposite,
    /// the two words are opposite too, either way round.
    #[test]
    fn the_two_cover_columns_read_different_flags() {
        let mut run = Run::new();
        for (blurred, unmasked) in [(false, true), (true, false)] {
            run.composed(COVERED, Some(0), 0, 90);
            if let Some(Some(read)) = run.records.last_mut() {
                read.mask_blurred = Some(blurred);
                read.unmasked = Some(unmasked);
            }
        }
        let columns = |n| {
            let line = run.line(n);
            (field(&line, 13).to_owned(), field(&line, 14).to_owned())
        };
        assert_eq!(columns(0), ("no".to_owned(), "unmasked".to_owned()));
        assert_eq!(columns(1), ("blurred".to_owned(), "no".to_owned()));
    }

    /// A frame sent again keeps the flag of the frame it repeats in its
    /// record; its row still prints `-`, as the status says nothing of it.
    #[test]
    fn a_resent_row_prints_a_dash_even_with_the_flag_set() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 90);
        if let Some(Some(read)) = run.records.last_mut() {
            read.unmasked = Some(true);
        }
        run.again();
        assert!(
            matches!(&run.records[1], Some(read) if read.resent && read.unmasked == Some(true))
        );
        assert_eq!(field(&run.line(1), 14), "-");
    }

    /// The totals line counts the `unmasked` rows, and as unknown every `-`
    /// row: a frame sent again and a lost row alike.
    #[test]
    fn the_cover_unmasked_line_counts_rows_and_unknowns() {
        let mut run = Run::new();
        for flag in [true, false] {
            run.composed(COVERED, Some(0), 0, 90);
            if let Some(Some(read)) = run.records.last_mut() {
                read.unmasked = Some(flag);
            }
        }
        run.again();
        run.records.push(None);
        assert_eq!(
            cover_unmasked_line(&run.records),
            "# cover left a face unmasked: 1 rows; unknown 2 rows"
        );
    }

    /// Distinct counts, so the order of the ten shows.
    const COUNTS: [u64; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

    #[test]
    fn the_neutral_causes_line_prints_all_ten_in_order_and_the_rows_named() {
        let mut run = Run::new();
        run.named(NeutralCause::StartUp, 0);
        run.composed(COVERED, Some(0), 0, 10);
        run.named(NeutralCause::CaptureTimeout, 20);
        run.again();
        run.bare(PolicyOutput::Neutral, None, 30);
        run.bare(PolicyOutput::Neutral, Some(Fallback::NeutralPolicy), 40);
        run.records.push(None);
        assert_eq!(
            neutral_causes_line(COUNTS, &run.records, Some(7)),
            "# neutral causes: start-up 1, new-feed 2, after-send-error 3, too-old-output-limit 4, \
             too-old-hold-bound 5, hold-ended 6, no-pair-in-time 7, capture-timeout 8, capture-error 9, \
             cover-unavailable 10; rows named 2 of 3 bare neutral rows read; cause waits 7; capture-timeout rows named 1"
        );
    }

    #[test]
    fn the_bare_rows_read_equal_the_status_total_when_no_row_was_overwritten() {
        // Three bare neutral frames counted by the status, one of them sent
        // again (a send again is not counted by cause), one neutral frame
        // with a fallback (not bare), one live frame.
        let mut counts = [0; 10];
        counts[NeutralCause::ALL.len() - 1] = 1;
        counts[0] = 2;
        let mut run = Run::new();
        run.named(NeutralCause::StartUp, 0);
        run.again();
        run.composed(COVERED, Some(0), 0, 10);
        run.bare(PolicyOutput::Neutral, None, 20);
        run.named(NeutralCause::CoverUnavailable, 30);
        run.bare(PolicyOutput::Neutral, Some(Fallback::NeutralPolicy), 40);
        let total: u64 = counts.iter().sum();
        let line = neutral_causes_line(counts, &run.records, Some(0));
        assert!(
            line.contains(&format!(
                "; rows named 2 of {total} bare neutral rows read;"
            )),
            "{line}"
        );
    }

    #[test]
    fn a_tag_of_an_undelivered_or_skipped_index_is_unknown() {
        let mut delivered = table(10);
        delivered[5] = 0;
        let mut run = Run::new();
        run.composed(COVERED, Some(5), 5, 100);
        run.composed(COVERED, Some(99), 99, 110);
        run.composed(COVERED, None, 1, 120);
        let rows = classify(&run.records, &delivered, &run.plans());
        for row in &rows {
            assert_eq!((row.kind, row.tag), (Kind::Unknown, Tag::Unknown));
        }
        let line = row_line(0, &run.records[0], &rows[0], &delivered, &run.plans());
        assert_eq!(field(&line, 5), "?");
    }

    #[test]
    fn an_overwritten_record_is_lost_and_the_run_is_not_valid() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.records.push(None);
        let rows = run.rows();
        assert_eq!(rows[1].kind, Kind::Lost);
        let line = run.line(1);
        assert_eq!(field(&line, 2), "lost");
        assert_eq!(line.split('\t').count(), 17);
        assert_eq!(
            run.verdict(),
            "# NOT VALID: 1 records were overwritten before they were read"
        );
    }

    #[test]
    fn an_unreadable_frame_or_no_delivery_makes_the_run_not_valid() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let unreadable = Feed {
            unreadable: 2,
            ..fed()
        };
        let rows = run.rows();
        assert_eq!(
            verdict(
                &rows,
                1,
                &counts(1, 1, 0),
                &unreadable,
                &run.calls(),
                &FrameCounts::default()
            ),
            "# NOT VALID: 2 frame files could not be read during the run"
        );
        let mut run = Run::new();
        run.bare(PolicyOutput::Neutral, None, 100);
        let rows = run.rows();
        let none = Calls::default();
        assert_eq!(
            verdict(
                &rows,
                1,
                &counts(0, 0, 0),
                &Feed::default(),
                &none,
                &FrameCounts::default()
            ),
            "# NOT VALID: no frame was delivered"
        );
        assert_eq!(
            verdict(
                &rows,
                1,
                &counts(0, 0, 0),
                &fed(),
                &none,
                &FrameCounts::default()
            ),
            "# valid"
        );
    }

    #[test]
    fn a_frame_of_another_length_is_unknown_and_counted() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        if let Some(Some(read)) = run.records.last_mut() {
            read.tags = None;
        }
        let rows = run.rows();
        assert_eq!(rows[0].kind, Kind::Unknown);
        assert!(rows[0].unreadable_frame);
    }

    #[test]
    fn a_tag_delivered_after_the_send_was_seen_is_unknown() {
        let mut run = Run::new();
        run.composed(COVERED, Some(5), 5, 40);
        let rows = run.rows();
        assert_eq!((rows[0].kind, rows[0].tag), (Kind::Unknown, Tag::Unknown));
        let mut run = Run::new();
        run.composed(COVERED, Some(5), 5, 50);
        assert_eq!(run.rows()[0].tag, Tag::Index(5));
    }

    #[test]
    fn the_age_is_seen_minus_the_shown_frames_delivery() {
        let mut run = Run::new();
        run.composed(COVERED, Some(2), 2, 35);
        let line = run.line(0);
        assert_eq!(field(&line, 1), "35.0");
        assert_eq!(field(&line, 6), "15.0");
    }

    #[test]
    fn rows_after_the_last_live_row_are_trailing() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.composed(COVERED, Some(1), 1, 110);
        run.bare(PolicyOutput::Neutral, None, 120);
        run.again();
        let trailing: Vec<bool> = run.rows().iter().map(|row| row.trailing).collect();
        assert_eq!(trailing, [false, false, true, true]);
    }

    #[test]
    fn the_last_frames_own_live_row_is_not_trailing() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.composed(COVERED, Some(9), 9, 200);
        assert!(run.rows().iter().all(|row| !row.trailing));
        assert_eq!(field(&run.line(1), 12), "-");
    }

    #[test]
    fn a_row_prints_its_plan_exactly() {
        let mut run = Run::new();
        run.composed(COVERED, Some(2), 2, 100);
        let region = |track, draw| Some(RegionPlan { track, draw });
        run.composes[0] = Compose {
            stand: ASKED,
            regions: 5,
            listed: [
                region(Some(3), Draw::Mask(Slot::First)),
                region(None, Draw::Blur),
                region(Some(4), Draw::AsStyle),
                region(Some(5), Draw::Mask(Slot::Second)),
            ],
            ..run.composes[0]
        };
        let answer = |ready, ready_to_start| Readiness {
            ready,
            ready_to_start,
        };
        let (detection, tracked) = (Some(CropSource::Detection), Some(CropSource::Tracked));
        run.verdicts
            .record(2, 3, answer(true, true), false, detection);
        run.verdicts
            .record(2, 5, answer(false, false), false, tracked);
        // A verdict in another frame than the planned one is not printed.
        run.verdicts
            .record(1, 4, answer(true, true), false, tracked);
        assert_eq!(
            run.line(0),
            "0\t100.0\tlive\tcovered\t-\t2\t80.0\t2\t4\t1\t5\t3:mask1:ready:detection,-:blur,4:style,5:mask2:no:tracked,+1\t-\t-\t-\t0.0000\t-"
        );
        run.verdicts = Verdicts::with_frames(10);
        // A gate call that had no run to pair with has a verdict and no
        // source.
        run.verdicts.record(2, 4, answer(true, false), false, None);
        assert!(run.line(0).contains(",4:style:keep,"));
        run.composes[0].regions = 0;
        run.composes[0].listed = [None; MOST_REGIONS];
        assert_eq!(field(&run.line(0), 11), "none");
    }

    #[test]
    fn a_two_face_row_puts_each_verdict_on_its_own_track() {
        let mut run = Run::new();
        run.composed(HOLDING, Some(1), 1, 100);
        let region = |track, draw| Some(RegionPlan { track, draw });
        run.composes[0].regions = 3;
        run.composes[0].listed = [
            region(Some(7), Draw::Mask(Slot::First)),
            region(Some(8), Draw::Mask(Slot::Second)),
            region(None, Draw::Blur),
            None,
        ];
        let answer = |ready, ready_to_start| Readiness {
            ready,
            ready_to_start,
        };
        let tracked = Some(CropSource::Tracked);
        run.verdicts
            .record(1, 8, answer(false, false), false, tracked);
        let detection = Some(CropSource::Detection);
        run.verdicts
            .record(1, 7, answer(true, true), false, detection);
        run.verdicts
            .record(0, 9, answer(true, true), false, tracked);
        assert_eq!(
            field(&run.line(0), 11),
            "7:mask1:ready:detection,8:mask2:no:tracked,-:blur"
        );
    }

    /// A face the product's gate refused is `uncovered` when `mask_ready`
    /// alone would have kept it (the nose-and-mouth test refused it) and
    /// `no` when `mask_ready` refused it; neither word begins the other.
    #[test]
    fn a_nose_refusal_prints_uncovered_and_a_mask_ready_refusal_no() {
        let mut run = Run::new();
        run.composed(HOLDING, Some(1), 1, 100);
        let region = |track| {
            Some(RegionPlan {
                track: Some(track),
                draw: Draw::Blur,
            })
        };
        run.composes[0].regions = 2;
        run.composes[0].listed = [region(7), region(8), None, None];
        let refused = Readiness {
            ready: false,
            ready_to_start: false,
        };
        run.verdicts.record(1, 7, refused, true, None);
        run.verdicts.record(1, 8, refused, false, None);
        assert_eq!(field(&run.line(0), 11), "7:blur:uncovered,8:blur:no");
    }

    #[test]
    fn a_masked_region_prints_its_slot() {
        let mut run = Run::new();
        run.composed(COVERED, Some(1), 1, 100);
        let region = |track, draw| Some(RegionPlan { track, draw });
        run.composes[0].regions = 2;
        run.composes[0].listed = [
            region(Some(2), Draw::Mask(Slot::Second)),
            region(Some(1), Draw::Mask(Slot::First)),
            None,
            None,
        ];
        // No gate call: no verdict and no source, the slot alone.
        assert_eq!(field(&run.line(0), 11), "2:mask2,1:mask1");
    }

    #[test]
    fn the_crops_totals_line_prints_each_count() {
        let mut out = String::new();
        crops_totals(
            &mut out,
            &Crops {
                detection: 4,
                tracked: 30,
                unrecorded: 2,
                unpaired: 1,
            },
        );
        assert_eq!(
            out,
            "# crops: detection 4, tracked 30, unrecorded 2, unpaired 1\n"
        );
    }

    #[test]
    fn a_gate_call_without_a_run_to_pair_with_makes_the_run_not_valid() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let unpaired = Counts {
            crops: Crops {
                unpaired: 2,
                ..Crops::default()
            },
            ..counts(1, 1, 0)
        };
        let verdict_of = |counts: &Counts| {
            verdict(
                &run.rows(),
                1,
                counts,
                &fed(),
                &run.calls(),
                &FrameCounts::default(),
            )
        };
        assert_eq!(
            verdict_of(&unpaired),
            "# NOT VALID: 2 gate calls had no landmark run to pair with"
        );
        assert_eq!(verdict_of(&counts(1, 1, 0)), "# valid");
    }

    #[test]
    fn the_header_explains_the_slot_and_the_crops_source() {
        let text = header_text();
        for fact in [
            "# plans column: <track|->:<mask1|mask2|blur|style>[:ready|:keep|:uncovered|:no][:detection|:tracked] per region",
            "uncovered neither because the mask's nose-and-mouth test refused a face mask_ready alone would have kept, no neither because mask_ready refused it (the product's gate, MaskReady, in the planned frame)",
            "# mask1, mask2: the mask slot the region holds, a seat given and freed by the policy (for example a loss past grace, a track that ends, a face that leaves trust under a live plan, a mask a stand plan never sent, every neutral cause, a capture timeout, a new generation, a restart); the word mask alone is not printed",
            "# detection: the landmark run's crop for that track in the planned frame was made from the track's box; tracked: from the face's landmarks in the last frame it was followed",
            "printed only where the gate was asked",
            "pairing the frame's landmark runs whose presence logit was above 0, in order, with its gate calls, in order",
            "printed with no flag",
        ] {
            assert!(text.contains(fact), "{fact}");
        }
        assert!(!text.contains("<mask|"));
    }

    #[test]
    fn the_order_rule_and_the_mark_rule_are_compared_in_the_totals() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        // Stood by the mark (planned 2, shows 1); live by the order rule
        // (1 is above the highest live tag, 0).
        run.composed(COVERED, Some(1), 2, 120);
        run.composes[1].stand = ASKED;
        let rows = run.rows();
        assert_eq!(rows[1].kind, Kind::Stood);
        assert!(rows[1].order_differs);
        let mut text = String::new();
        plan_totals(&mut text, &rows, &run.calls(), 0);
        assert!(text.contains("order rule differs 1"), "{text}");
        assert!(text.contains("# corners read: 4 2, 3 0"), "{text}");
        assert_eq!(run.verdict(), "# valid");
    }

    #[test]
    fn each_reason_the_join_cannot_be_trusted_makes_the_run_not_valid() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.composed(COVERED, Some(1), 1, 110);
        let check = |run: &Run, calls: Calls, expected: &str| {
            let rows = run.rows();
            assert_eq!(
                verdict(
                    &rows,
                    rows.len() as u64,
                    &counts(1, 1, 0),
                    &fed(),
                    &calls,
                    &FrameCounts::default()
                ),
                expected
            );
        };
        // A composed frame that was never sent (status not_sent).
        let not_sent = Calls {
            entered: 3,
            returned: 3,
            ..run.calls()
        };
        check(
            &run,
            not_sent,
            "# NOT VALID: 2 composed rows for 3 cover calls (3 begun)",
        );
        // A cover call that panicked.
        let panicked = Calls {
            entered: 3,
            ..run.calls()
        };
        check(
            &run,
            panicked,
            "# NOT VALID: 2 composed rows for 2 cover calls (3 begun)",
        );
        let overflow = Calls {
            overflow: 1,
            ..run.calls()
        };
        check(&run, overflow, "# NOT VALID: the compose table overflowed");
        let mut unmarked = Run::new();
        unmarked.composed(COVERED, Some(0), 0, 100);
        if let Some(Some(read)) = unmarked.records.last_mut() {
            read.tags = Some(tags(Some(0), None));
        }
        check(
            &unmarked,
            unmarked.calls(),
            "# NOT VALID: 1 composed rows carry no readable mark",
        );
        let mut unasked = Run::new();
        unasked.composed(COVERED, Some(0), 0, 100);
        unasked.composed(COVERED, Some(0), 1, 110);
        check(
            &unasked,
            unasked.calls(),
            "# NOT VALID: 1 rows stood without a stand asked",
        );
    }

    #[test]
    fn a_held_or_stood_frame_whose_own_row_was_not_sent_is_counted_and_stays_valid() {
        let failed = Fallback::CoverFailed(StageError {
            stage: Stage::Render,
            recovery: Recovery::Retry,
        });
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        // Call 1, for frame 1, drew and was refilled neutral as late.
        run.entered += 1;
        run.composes.push(compose(1, COVERED, Some(1)));
        run.bare(PolicyOutput::Neutral, Some(failed), 110);
        // A stand showing frame 1, whose own row was not sent: counted.
        run.composed(HOLDING, Some(1), 2, 120);
        run.composes[2].stand = ASKED;
        // A freeze showing frame 5, which no cover call drew: counted.
        run.composed(FREEZE, Some(5), 3, 130);
        // A stand showing frame 0, whose own row was sent live: not counted.
        run.composed(HOLDING, Some(0), 4, 140);
        run.composes[4].stand = ASKED;
        let rows = run.rows();
        let kinds: Vec<Kind> = rows.iter().map(|row| row.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Live,
                Kind::Neutral,
                Kind::Stood,
                Kind::Kept,
                Kind::Stood
            ]
        );
        let first = first_sends(&rows, run.composes.len());
        assert_eq!(own_row_not_sent(&rows, &run.composes, &first, 10), 2);
        let mut text = String::new();
        plan_totals(&mut text, &rows, &run.calls(), 2);
        assert!(
            text.ends_with(
                ", held or stood frames that show a frame whose own row was not sent 2\n"
            ),
            "{text}"
        );
        assert_eq!(run.verdict(), "# valid");
        // A tag at or beyond the clip's frame count has no call of its own
        // in the table: counted, even frame 0 whose own row was sent live.
        assert_eq!(own_row_not_sent(&rows, &run.composes, &first, 1), 2);
        assert_eq!(own_row_not_sent(&rows, &run.composes, &first, 0), 3);
        // A cover call for the shown frame that made no row counts too.
        let mut first = first;
        first[1] = None;
        assert_eq!(own_row_not_sent(&rows, &run.composes, &first, 10), 2);
        first[0] = None;
        assert_eq!(own_row_not_sent(&rows, &run.composes, &first, 10), 3);
    }

    #[test]
    fn a_stood_frame_whose_own_row_read_unknown_is_not_counted() {
        let mut run = Run::new();
        // Frame 1's own row was sent, but its four corners were covered.
        run.composed(COVERED, None, 1, 110);
        run.composed(HOLDING, Some(1), 2, 120);
        run.composes[1].stand = ASKED;
        let rows = run.rows();
        assert_eq!((rows[0].kind, rows[1].kind), (Kind::Unknown, Kind::Stood));
        let first = first_sends(&rows, run.composes.len());
        assert_eq!(own_row_not_sent(&rows, &run.composes, &first, 10), 0);
    }

    #[test]
    fn the_delays_slept_line_prints_each_stage() {
        let record = |durations: &[Duration]| {
            let slept = Slept::default();
            durations
                .iter()
                .for_each(|&slept_for| slept.record(slept_for));
            slept.snapshot()
        };
        let ms = Duration::from_millis;
        let slept = SleptByStage {
            detect: record(&[ms(30), ms(10), ms(50)]),
            landmarks: record(&[]),
            cover: record(&[ms(400) + Duration::from_micros(500)]),
        };
        let mut text = String::new();
        slept_totals(&mut text, &slept);
        assert_eq!(
            text,
            "# delays slept: detect 3 calls, min 10.0 ms, mean 30.0 ms, max 50.0 ms; \
             landmarks 0 calls, min -, mean -, max -; \
             cover 1 calls, min 400.5 ms, mean 400.5 ms, max 400.5 ms\n"
        );
    }

    #[test]
    fn the_header_prints_the_delays_asked_and_the_end_wait() {
        let ms = Duration::from_millis;
        let delay = |base, jitter| Delay {
            base: ms(base),
            jitter: ms(jitter),
        };
        let delays = Delays {
            detect: delay(50, 40),
            landmarks: delay(30, 0),
            cover: delay(400, 10_000),
            seed: 7,
        };
        let text = header_with(delays, ms(1573)).replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let limits = lines
            .iter()
            .position(|line| line.starts_with("# limits:"))
            .unwrap();
        assert_eq!(
            lines[limits + 1..limits + 3],
            [
                "# delays asked: detect 50 ms + 0..40 ms, landmarks 30 ms + 0..0 ms, cover 400 ms + 0..10000 ms; \
                 seed 7; generator splitmix64 keyed by stage, frame and run",
                "# end wait: 1573.0 ms",
            ]
        );
        let none = header_with(Delays::default(), ms(433));
        assert!(none.contains(
            "# delays asked: detect 0 ms + 0..0 ms, landmarks 0 ms + 0..0 ms, cover 0 ms + 0..0 ms; \
             seed 0; generator splitmix64 keyed by stage, frame and run\n# end wait: 433.0 ms\n"
        ));
        for caveat in [
            "# a delay is slept in the wrapper before the real call, after the frame is marked entered; \
             its jitter 0..<j> ms includes <j> (inclusive); \
             a frame held through a delay makes the one-slot capture pool drop the frames that arrive meanwhile\n",
            "# a cover delay makes a frame late against its plan's age limit (the output limit for a stand or freeze plan, \
             one second otherwise); while the cover sleeps the output thread sends nothing again, so gaps in the rows are then the output thread's\n",
            "# the panic counts include calls that had not returned at the stop (asleep in a delay or panicked; \
             a call shorter than the stop's own wait for the inference thread returns before the counts are read)\n",
        ] {
            assert!(text.contains(caveat), "{caveat}");
        }
    }

    fn header_text() -> String {
        header_with(crate::delay::Delays::default(), crate::LIMITS.output_limit)
    }

    fn header_with(delays: Delays, end_wait: Duration) -> String {
        header_of(delays, end_wait, FaultPlan::default())
    }

    fn header_of(delays: Delays, end_wait: Duration, faults: FaultPlan) -> String {
        header_for(&header_options(delays, faults), end_wait)
    }

    fn header_options(delays: Delays, faults: FaultPlan) -> Options {
        crate::args::Options {
            library: "/lib/onnxruntime.dylib".into(),
            model: "/models/yunet.onnx".into(),
            landmarks: "/models/landmarks.onnx".into(),
            size: garim_core::FrameSize::new(1280, 720).unwrap(),
            clock: crate::args::Clock::Times("/clips/person-name/times.txt".into()),
            paths: Vec::new(),
            list: Some("/clips/person-name/list.txt".into()),
            start_at: 4,
            face_lost: garim_app::settings::FaceLost::Blur,
            frames: false,
            delays,
            faults,
            export: None,
            mode: crate::args::Mode::Paced,
            matte: None,
            background: None,
            mask_kind: garim_render::MaskKind::Dental,
        }
    }

    fn header_for(options: &Options, end_wait: Duration) -> String {
        let mut text = String::new();
        header(
            &mut text,
            &Header {
                options,
                frames: 12,
                limits: crate::LIMITS,
                end_wait,
                face_lost: FaceLostSetting::StrongBlur,
                debug: true,
                clip_gaps: 0,
            },
        );
        text
    }

    #[test]
    fn the_header_names_the_inexact_facts_and_no_path() {
        let text = header_text();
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
        assert_eq!(inexact, 3);
        for fact in [
            "# inexact: late at the take is not recorded",
            "# inexact: seen_ms is when the reader saw the send",
            "# inexact: the order rule (cross-check only) reads a stand as live when its kept frame's own live row was not seen\n",
            "# trailing: sent after the last live row; a stand that ends the clip is marked trailing too",
            "# a run is a statement about the pipeline under the machine's load at that time: read the load check before the rows\n",
        ] {
            assert!(text.contains(fact), "{fact}");
        }
        assert!(!text.contains("stood is inferred from the tag"));
        assert!(!text.contains("can read solid"));
        assert!(!text.contains("sent as the late neutral frame"));
        assert!(text.contains("mask hold: forced on (development)"));
        // No path: the only `/` are those of the one fallback token the
        // causes caveat quotes.
        assert_eq!(text.matches("cover-failed/output/retry").count(), 1);
        assert!(
            !text.replace("cover-failed/output/retry", "").contains('/'),
            "{text}"
        );
        assert!(!text.contains("person-name"));
    }

    #[test]
    fn the_header_lists_the_causes_a_bare_neutral_row_can_have() {
        let text = header_text().replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.starts_with("# a capture timeout "))
            .unwrap();
        assert_eq!(
            lines[at..at + 2],
            [
                "# a capture timeout makes the policy drop the hold and every face's mask state; \
                 a frame with no face detected or held plans neutral for one grace period from the next processed frame; \
                 it fires when the next delivery comes more than the capture timeout after the inference thread \
                 finished the frame before, and once more for each further capture timeout",
                "# capture timeouts before the first delivery come from the tool's start, and those after the last \
                 delivery from the tool's end wait (the capture stays open), not from the clip",
            ]
        );
        assert!(!text.contains("which the row does not tell apart"));
        let at = lines
            .iter()
            .position(|line| line.starts_with("# cause: "))
            .unwrap();
        assert_eq!(
            lines[at..at + 7],
            [
                "# cause: why a neutral row with no fallback was sent, as the pipeline's status named that very \
                 frame: start-up (the loop's first frame), new-feed (owed after a start that opened a new feed), \
                 after-send-error (owed after a failed send), too-old-output-limit (a pair older than the output \
                 limit when taken, whose plan may show a kept frame or was made under other settings), \
                 too-old-hold-bound (any other pair older than the hold bound when taken), hold-ended (the frame \
                 sent again reached the hold bound), no-pair-in-time (no pair within the output limit and nothing \
                 to send again), capture-timeout (the pair's frame is the capture's timeout), capture-error (any \
                 other capture error, the closed feed's included), cover-unavailable (the cover cannot be built or \
                 is in back-off); a frame that turned late while drawn has the fallback cover-failed/output/retry \
                 and no cause",
                "# a neutral row the policy planned prints neutral-policy, and a plan that compose refused prints \
                 its own word: both have a fallback and no cause",
                "# cause column: a word is exact (the status copy the reader took for that row named that very \
                 sent frame); - on a neutral row with no fallback means the copy no longer held, or after 1000 \
                 copies more did not yet hold, that row's cause: unknown, never guessed; on every other row - is \
                 the only value; the totals' neutral causes come from the final status, not from the reader; the \
                 totals' capture-timeout rows named can be fewer than the capture-timeout count when rows went \
                 unnamed; with --frames each of them also gets a t line (t, a tab, seen_ms) after the f lines",
                "# cover_blurred column: blurred when the cover drew a mask region of that frame as its blur (no \
                 pose, no shape, or the mask refused), no when it did not, both from the status copy the reader \
                 took for that row when it was exactly that row's (it had counted that frame and none after it); \
                 - otherwise, on a lost row and on a frame sent again: unknown, never guessed",
                "# cover_unmasked column: unmasked when the cover left a face of that frame without its mask or \
                 blur (the health-mask style after the hold's first mask; also a standing picture kept with such \
                 a face), no when it did not, both from the status copy the reader took for that row when it was \
                 exactly that row's (it had counted that frame and none after it); - otherwise, on a lost row and \
                 on a frame sent again: unknown, never guessed; it counts only a face the cover had a region \
                 for: a face shown under \"show as is\", or one for which no region was planned, is not counted; \
                 in --lockstep the unknown count must be 0; otherwise the count is incomplete and the run is not \
                 used",
                "# mask_light column: the scene light's value the cover call drew that frame's masks with, as \
                 the plan gave it to the cover (0 before the light's first contribution, for a plan with no mask \
                 pose and for a late plan), four decimals; - for a send no cover call made, ? where the call \
                 cannot be told",
                "# columns: send seen_ms kind policy fallback tag age_ms planned corners stand regions plans cause \
                 cover_blurred cover_unmasked mask_light trailing",
            ]
        );
        // Every cause word is in the legend.
        for cause in NeutralCause::ALL {
            assert!(lines[at].contains(&format!(" {} (", cause_word(cause))));
        }
    }

    #[test]
    fn the_header_says_what_is_exact_and_names_the_mark() {
        let text = header_text();
        for fact in [
            "# exact for composed rows: planned, stood (unless all four corners are covered: kind ?)",
            "in its four corners, three pixels each, 12 pixels in all (the tag)",
            "in pixels 3 to 5 of its first row (the mark)",
            "the preview picture would show it",
            "per cover call one short lock, 4 x 12 bytes read and 12 written; per detect four atomic writes (the current index, the frame's landmark run count, entered, the outcome), two counters and one short lock (the landmark runs kept are cleared); per landmark run one atomic read and one write beside its counters, and one short lock once it returned; per gate call one short lock and one more mask_ready beside the product's gate (one more face pose); a stage with no delay asked adds one branch per call",
            "# columns: send seen_ms kind policy fallback tag age_ms planned corners stand regions plans cause cover_blurred cover_unmasked mask_light trailing\n",
            "# disturbance: the reader copies each sent frame once under the fake camera's lock, and copies the status under its lock at least once per row, before the frame, and again after a yield while the copy has not counted the row (bounded: see the cause column); the reader copies sum and max on the # ring: line time the frame copy only, and the # neutral causes: line counts the extra status copies as cause waits\n",
        ] {
            assert!(text.contains(fact), "{fact}");
        }
    }

    fn injected(
        detect_panics: u64,
        landmark_errors: u64,
        landmark_panics: u64,
    ) -> Option<Injected> {
        Some(Injected {
            detect_panics,
            landmark_errors,
            landmark_panics,
        })
    }

    /// Frame 0 composed and sent live with the gate asked, as every run
    /// below starts; frame 1 is the faulted one.
    fn faulted_run() -> (Run, Counts) {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let counts = Counts {
            gate_calls: 1,
            landmark_entered: 1,
            landmark_returned: 1,
            detect_entered: 2,
            detect_returned: 2,
            faults: injected(0, 0, 0),
            ..Counts::default()
        };
        (run, counts)
    }

    fn two_frames(frames: FrameCounts) -> FrameCounts {
        FrameCounts {
            delivered: 2,
            composed: 1,
            ..frames
        }
    }

    fn run_verdict(run: &Run, counts: &Counts, frames: &FrameCounts) -> String {
        let rows = run.rows();
        verdict(
            &rows,
            rows.len() as u64,
            counts,
            &fed(),
            &run.calls(),
            frames,
        )
    }

    #[test]
    fn an_injected_detect_error_run_is_valid() {
        // Detect returned `Err`: no compose, the neutral frame at once.
        let (mut run, counts) = faulted_run();
        run.bare(PolicyOutput::Neutral, None, 110);
        let frames = two_frames(FrameCounts {
            detect_errors: 1,
            ..FrameCounts::default()
        });
        assert_eq!(run_verdict(&run, &counts, &frames), "# valid");
    }

    #[test]
    fn an_injected_detect_panic_run_is_valid() {
        // Detect began and never returned: the frame reads `Entered`.
        let (mut run, mut counts) = faulted_run();
        run.bare(PolicyOutput::Neutral, None, 110);
        counts.detect_returned = 1;
        counts.faults = injected(1, 0, 0);
        let frames = two_frames(FrameCounts {
            detect_panics: 1,
            ..FrameCounts::default()
        });
        assert_eq!(run_verdict(&run, &counts, &frames), "# valid");
    }

    #[test]
    fn an_injected_landmark_error_run_is_valid() {
        // Detect returned, the first landmark run failed: no compose.
        let (mut run, mut counts) = faulted_run();
        run.bare(PolicyOutput::Neutral, None, 110);
        counts.landmark_entered = 2;
        counts.landmark_returned = 2;
        counts.landmark_errors = 1;
        counts.faults = injected(0, 1, 0);
        let frames = two_frames(FrameCounts {
            not_composed: 1,
            ..FrameCounts::default()
        });
        assert_eq!(run_verdict(&run, &counts, &frames), "# valid");
    }

    #[test]
    fn an_injected_landmark_panic_run_is_valid() {
        let (mut run, mut counts) = faulted_run();
        run.bare(PolicyOutput::Neutral, None, 110);
        counts.landmark_entered = 2;
        counts.faults = injected(0, 0, 1);
        let frames = two_frames(FrameCounts {
            not_composed: 1,
            ..FrameCounts::default()
        });
        assert_eq!(run_verdict(&run, &counts, &frames), "# valid");
    }

    #[test]
    fn an_injected_cover_error_run_is_valid() {
        // The real cover refused: an inner error, an unmarked neutral
        // `CoverFailed` row joined by position.
        let (mut run, counts) = faulted_run();
        run.entered += 1;
        run.composes.push(Compose {
            inner_error: true,
            ..compose(1, COVERED, Some(1))
        });
        let refused = Fallback::CoverFailed(StageError {
            stage: Stage::Render,
            recovery: Recovery::Restart,
        });
        run.bare(PolicyOutput::Neutral, Some(refused), 110);
        assert_eq!(run.rows()[1].joined, Joined::Compose(1));
        let calls = Calls {
            inner_errors: 1,
            ..run.calls()
        };
        let rows = run.rows();
        let frames = FrameCounts {
            delivered: 2,
            composed: 2,
            refilled: 1,
            ..FrameCounts::default()
        };
        assert_eq!(
            verdict(&rows, 2, &counts, &fed(), &calls, &frames),
            "# valid"
        );
    }

    #[test]
    fn a_refusal_that_failed_is_the_first_join_reason() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let calls = Calls {
            refusal_failed: 2,
            overflow: 1,
            ..run.calls()
        };
        let rows = run.rows();
        assert_eq!(
            verdict(
                &rows,
                1,
                &counts(1, 1, 0),
                &fed(),
                &calls,
                &FrameCounts::default()
            ),
            "# NOT VALID: 2 injected cover errors were not refused by the cover"
        );
    }

    #[test]
    fn the_gate_never_asked_is_a_note_only_when_every_failure_was_injected() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let rows = run.rows();
        let all_injected = Counts {
            faults: injected(0, 2, 1),
            landmark_returned: 2,
            ..counts(0, 3, 2)
        };
        let check = |counts: &Counts| {
            verdict(
                &rows,
                1,
                counts,
                &fed(),
                &run.calls(),
                &FrameCounts::default(),
            )
        };
        assert_eq!(check(&all_injected), "# valid");
        assert_eq!(
            gate_note(&rows, &all_injected).as_deref(),
            Some(
                "# note: the gate was never asked: every landmark run failed, all of them injected"
            )
        );
        // The same failures without a fault flag: not valid, no note.
        let real = Counts {
            faults: None,
            ..all_injected
        };
        assert_eq!(
            check(&real),
            "# NOT VALID: the gate was never asked: every landmark run failed"
        );
        assert_eq!(gate_note(&rows, &real), None);
        // The landmark model never ran: not valid whatever was asked.
        let never = Counts {
            faults: injected(0, 0, 0),
            ..counts(0, 0, 0)
        };
        assert_eq!(
            check(&never),
            "# NOT VALID: the gate was never asked: the landmark model never ran"
        );
        assert_eq!(gate_note(&rows, &never), None);
        // A gate that was asked: no note.
        assert_eq!(gate_note(&rows, &counts(1, 3, 0)), None);
    }

    #[test]
    fn the_gate_never_asked_stays_not_valid_when_a_real_panic_hides_among_injected_errors() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let rows = run.rows();
        // Three runs: two injected errors and one real panic.
        let hidden_panic = Counts {
            landmark_returned: 2,
            faults: injected(0, 2, 0),
            ..counts(0, 3, 2)
        };
        assert_eq!(
            verdict(
                &rows,
                1,
                &hidden_panic,
                &fed(),
                &run.calls(),
                &FrameCounts::default()
            ),
            "# NOT VALID: the gate was never asked: every landmark run failed"
        );
        assert_eq!(gate_note(&rows, &hidden_panic), None);
    }

    #[test]
    fn the_gate_never_asked_stays_not_valid_when_a_failure_was_not_injected() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let rows = run.rows();
        let one_real = Counts {
            faults: injected(0, 2, 0),
            ..counts(0, 3, 3)
        };
        assert_eq!(
            verdict(
                &rows,
                1,
                &one_real,
                &fed(),
                &run.calls(),
                &FrameCounts::default()
            ),
            "# NOT VALID: the gate was never asked: every landmark run failed"
        );
        assert_eq!(gate_note(&rows, &one_real), None);
    }

    #[test]
    fn the_landmark_warning_names_the_injected_failures() {
        // Detect panics are not landmark failures: only 2 + 1 count.
        let three = Counts {
            faults: injected(5, 2, 1),
            landmark_returned: 2,
            ..counts(1, 3, 2)
        };
        assert_eq!(
            landmark_warning(&three).as_deref(),
            Some("# WARNING: the landmark stage may have closed (3 failures, 3 injected)")
        );
        let without_flags = Counts {
            faults: None,
            ..three
        };
        assert_eq!(
            landmark_warning(&without_flags).as_deref(),
            Some("# WARNING: the landmark stage may have closed (3 failures)")
        );
    }

    #[test]
    fn the_faults_header_lists_the_frames_asked() {
        let restart = Fault::Error(Recovery::Restart);
        let faults = FaultPlan {
            detect: vec![(30, restart), (31, Fault::Error(Recovery::Retry))],
            landmarks: vec![(4, Fault::Panic)],
            cover: vec![2, 9],
        };
        let text = header_of(Delays::default(), Duration::ZERO, faults).replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.starts_with("# faults asked:"))
            .unwrap();
        assert_eq!(
            lines[at],
            "# faults asked: detect errors 30:restart,31, detect panics -, landmark errors -, \
             landmark panics 4, cover errors 2,9"
        );
        assert!(lines[at - 1].starts_with("# end wait:"), "{text}");
        for caveat in [
            "# a detect or landmark fault is returned in place of the real call, with the product's own error value; \
             a landmark fault fails the first landmark run of its frame; \
             a cover fault is the real cover's own refusal of an output of another size \
             (the product's refused-before-drawing failure; a failure in the middle of a draw is not imitated); \
             each injected panic prints the panic hook's line on standard error\n",
            "# after an injected detect restart the detector waits a capture timeout before it is rebuilt, \
             and after a panic in either stage the detector is rebuilt with a model load; \
             frames meanwhile count in the load check as never reaching the detector, \
             and faults named in that window are asked, not delivered\n",
            "# after an injected landmark restart only the landmark stage waits: \
             its frames are still detected and are covered without landmarks\n",
            "# a call that fired a fault slept no delay, so a stage's delays slept can be fewer than its calls\n",
            "# disturbance: per detect call, per first landmark run of a frame and per cover call \
             one binary search in that stage's fault table, and one atomic swap on a frame it names\n",
        ] {
            assert!(text.contains(caveat), "{caveat}");
        }
        let none = header_text().replace("\r\n", "\n");
        assert!(none.contains(
            "\n# faults asked: detect errors -, detect panics -, landmark errors -, landmark panics -, cover errors -\n"
        ));
        assert!(!none.contains("in place of the real call"), "{none}");
        assert!(!none.contains("fired a fault"), "{none}");
        assert!(!none.contains("fault table"), "{none}");
    }

    #[test]
    fn the_faults_totals_list_what_was_not_delivered() {
        let faults = Faults::new(&FaultPlan {
            detect: vec![
                (30, Fault::Error(Recovery::Retry)),
                (31, Fault::Error(Recovery::Retry)),
            ],
            landmarks: vec![(4, Fault::Panic), (7, Fault::Panic)],
            cover: vec![2],
        });
        faults.detect.fire(Some(30));
        faults.cover.fire(Some(2));
        let mut text = String::new();
        fault_totals(&mut text, &faults.report(40), 1);
        assert_eq!(
            text,
            "# faults: detect errors asked 2 fired 1, detect panics asked 0 fired 0, \
             landmark errors asked 0 fired 0, landmark panics asked 2 fired 0, \
             cover errors asked 1 fired 1, refusals failed 1; \
             asked, not delivered: detect 31; landmarks 4,7; cover -\n"
        );
        let mut none = String::new();
        fault_totals(&mut none, &Faults::new(&FaultPlan::default()).report(4), 0);
        assert_eq!(
            none,
            "# faults: detect errors asked 0 fired 0, detect panics asked 0 fired 0, \
             landmark errors asked 0 fired 0, landmark panics asked 0 fired 0, \
             cover errors asked 0 fired 0, refusals failed 0; \
             asked, not delivered: detect -; landmarks -; cover -\n"
        );
    }

    #[test]
    fn a_run_whose_gate_was_never_asked_is_not_valid() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        let rows = run.rows();
        let calls = run.calls();
        let never = "# NOT VALID: the gate was never asked";
        let verdict_of =
            |counts: &Counts| verdict(&rows, 1, counts, &fed(), &calls, &FrameCounts::default());
        assert_eq!(
            verdict_of(&counts(0, 0, 0)),
            format!("{never}: the landmark model never ran")
        );
        assert_eq!(
            verdict_of(&counts(0, 5, 5)),
            format!("{never}: every landmark run failed")
        );
        let panicked = Counts {
            landmark_returned: 0,
            ..counts(0, 5, 0)
        };
        assert_eq!(
            verdict_of(&panicked),
            format!("{never}: every landmark run failed")
        );
        assert_eq!(
            verdict_of(&counts(0, 5, 0)),
            format!("{never}: the landmark model found no face")
        );
        assert_eq!(verdict_of(&counts(1, 5, 0)), "# valid");
        let mut neutral = Run::new();
        neutral.bare(PolicyOutput::Neutral, None, 100);
        let rows = neutral.rows();
        assert_eq!(
            verdict(
                &rows,
                1,
                &counts(0, 0, 0),
                &fed(),
                &neutral.calls(),
                &FrameCounts::default()
            ),
            "# valid"
        );
    }

    #[test]
    fn rows_fewer_than_the_status_sent_count_make_the_run_not_valid() {
        let mut run = Run::new();
        run.composed(COVERED, Some(0), 0, 100);
        run.composed(COVERED, Some(1), 1, 110);
        assert_eq!(
            verdict(
                &run.rows(),
                3,
                &counts(1, 1, 0),
                &fed(),
                &run.calls(),
                &FrameCounts::default()
            ),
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

    #[test]
    fn the_header_explains_the_stand_lines() {
        let text = header_text().replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.starts_with("# stand lines: one line"))
            .unwrap();
        assert_eq!(
            lines[at..at + 6],
            [
                "# stand lines: one line per stand that sent a kept frame: consecutive stood rows that show one kept \
                 frame, again and lost rows skipped; a lost row is skipped, so it can hide the row that ended a stand; \
                 any other row ends the line, a neutral row too even when the policy stands on; a ? row whose plan \
                 asked a stand ends it and is counted (stand rows whose kept frame did not read); a stand drawn from \
                 start to finish has no line (its rows are counted on the plans line as stand asked and drawn live)",
                "# why a stand ended is read from the row after it, not proven: trust back (the face masked again \
                 with a ready verdict) ends a stand only after the minimum stand of 300 ms from its first frame; \
                 the bound is counted from the last live frame before the stand, 11 s while one face is masked or \
                 trusted and 1 s with more; a track is gone only past its grace; a neutral cause, a capture timeout, \
                 face-not-found and no-person also end a stand; two stands with no live row sent between them read \
                 as one line",
                "# then send <c>: that row's kind, policy, stand flag and plans; a live row with stand 1 after a \
                 stand: the kept frame no longer fitted and the policy's stand goes on, drawn (the cover, once it \
                 draws a request plan, draws every request plan until a live one arrives)",
                "# faces: drawn mask in this row, or drawn mask in the last live row before the stand and still \
                 present; this is the policy's count unless a live plan was not sent or a held face lost its track id",
                "# after send <p> at <ms>: the last live frame sent before the stand (a live row whose plan asked a \
                 stand is not one), and its frame's capture time in ms since the run's start; the policy counts its bound from its last live plan, which is this \
                 frame or a later one that was not sent, so a stand may run past <p>'s capture time plus the bound, \
                 never end before it",
                "# not before: the stand request's time on the stand's first and last row, in ms since the run's \
                 start on the capture clock, <0 before it, - for a plan without a request; the policy moves it on \
                 almost every frame of a stand",
            ]
        );
    }

    #[test]
    fn no_header_line_begins_with_a_totals_prefix() {
        // A reader keyed on a totals line's prefix must not take a header
        // line for it; with a fault asked the fault caveats are in too.
        let faults = FaultPlan {
            cover: vec![5],
            ..FaultPlan::default()
        };
        let text = header_of(Delays::default(), crate::LIMITS.output_limit, faults);
        let text = text.replace("\r\n", "\n");
        let prefixes = [
            "# stand: ",
            "# stands:",
            "# capture timeouts:",
            "# neutral causes:",
            "# frame totals:",
            "# crops:",
            "# faults:",
            "# plans:",
            "# gate:",
            "# landmarks:",
            "# ring:",
            "# status:",
            "# feed:",
            "# sends ",
            "# delays slept:",
            "# load check:",
            "# corners read:",
            "# cover calls:",
        ];
        for line in text.lines() {
            for prefix in prefixes {
                assert!(!line.starts_with(prefix), "{line}");
            }
        }
    }

    fn field(line: &str, index: usize) -> &str {
        line.split('\t').nth(index).unwrap()
    }

    fn exported(written: u64, past_limit: u64, end: WriterEnd) -> ExportResult {
        ExportResult {
            written,
            past_limit,
            full: 0,
            lost: 0,
            end,
        }
    }

    const PARTIAL: &str = "this run leaves at most one partial file, the highest-numbered one it \
                           wrote: a file shorter than 3686400 bytes is not a frame";

    #[test]
    fn without_the_flag_the_report_has_no_export_line() {
        let text = header_text();
        assert!(!text.contains("export"), "{text}");
        let verdict = "# NOT VALID: no frame was delivered".to_owned();
        assert_eq!(verdict_line(None, 3, verdict.clone()), verdict);
        assert_eq!(verdict_line(None, 3, "# valid".to_owned()), "# valid");
    }

    #[test]
    fn the_header_gives_the_limit_in_bytes_and_the_mark_positions() {
        let mut text = String::new();
        export_header(&mut text, 400);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "# export: sends numbered below 400 are written as raw BGRA 1280x720 files named by send \
                 number into the directory given: at most 400 files, 1474560000 bytes; a frame sent again \
                 is a send and a file",
                "# export: a file can hold the camera picture unchanged where the policy sent it (nobody in \
                 view, or \"show as is\"); the row's policy column tells which. Remove the directory when \
                 the work is done",
                "# export: the directory was found empty with no .git entry at it or above; keeping it \
                 outside a git work tree the tool cannot see is the user's",
                "# export: fixed positions of this tool's own marks in every file: corner tags at x 0..2 \
                 and 1277..1279 of rows 0 and 719; the call mark at x 3..5 of row 0",
            ]
        );
        // The byte count is computed wide: the largest limit does not
        // overflow.
        let mut text = String::new();
        export_header(&mut text, u64::MAX);
        let bytes = u128::from(u64::MAX) * 3_686_400;
        assert!(text.contains(&format!(", {bytes} bytes;")), "{text}");
    }

    #[test]
    fn the_totals_add_up_to_the_rows() {
        let mut text = String::new();
        export_totals(&mut text, &exported(5, 3, WriterEnd::Drained), 10);
        assert_eq!(
            text,
            "# export: 5 written (handed to the system, not synced), 2 not written, 3 past the limit\n"
        );
        let mut text = String::new();
        let failed = exported(5, 0, WriterEnd::Failed(std::io::ErrorKind::StorageFull));
        export_totals(&mut text, &failed, 10);
        assert_eq!(
            text,
            format!(
                "# export: 5 written (handed to the system, not synced), 5 not written, 0 past the limit; \
                 {PARTIAL}\n"
            )
        );
    }

    #[test]
    fn a_partial_export_is_the_first_reason_of_the_verdict_with_its_cause_and_counts() {
        let failed = exported(3, 0, WriterEnd::Failed(std::io::ErrorKind::StorageFull));
        assert_eq!(
            verdict_line(Some(&failed), 10, "# valid".to_owned()),
            format!(
                "# NOT VALID: export: a write failed (no storage space); 3 written, 7 not written; \
                 {PARTIAL}"
            )
        );
        let full = ExportResult {
            full: 2,
            ..exported(8, 0, WriterEnd::Drained)
        };
        assert_eq!(
            verdict_line(Some(&full), 10, "# valid".to_owned()),
            "# NOT VALID: export: 2 frames found the queue full; 8 written, 2 not written"
        );
    }

    #[test]
    fn a_partial_export_and_another_invalidity_are_both_named() {
        let panicked = exported(1, 0, WriterEnd::Panicked);
        let other = "# NOT VALID: 2 records were overwritten before they were read".to_owned();
        assert_eq!(
            verdict_line(Some(&panicked), 4, other),
            format!(
                "# NOT VALID: export: the writer panicked; 1 written, 3 not written; {PARTIAL}; \
                 also not valid: 2 records were overwritten before they were read"
            )
        );
    }

    #[test]
    fn sends_past_the_limit_leave_the_run_valid() {
        let export = exported(4, 6, WriterEnd::Drained);
        assert_eq!(export.cause(10), None);
        assert_eq!(
            verdict_line(Some(&export), 10, "# valid".to_owned()),
            "# valid"
        );
        let other = "# NOT VALID: no frame was delivered".to_owned();
        assert_eq!(verdict_line(Some(&export), 10, other.clone()), other);
    }

    #[test]
    fn no_export_line_holds_a_path_separator_or_the_directory() {
        let mut options = header_options(Delays::default(), FaultPlan::default());
        options.export = Some(crate::args::ExportAsk {
            dir: "/clips/person-name/out".to_owned(),
            max_frames: 400,
        });
        let header = header_for(&options, crate::LIMITS.output_limit);
        let header: Vec<&str> = header
            .lines()
            .filter(|line| line.starts_with("# export"))
            .collect();
        assert_eq!(header.len(), 4);
        let failed = exported(
            3,
            0,
            WriterEnd::Failed(std::io::ErrorKind::PermissionDenied),
        );
        let mut totals = String::new();
        export_totals(&mut totals, &failed, 10);
        let verdict = verdict_line(Some(&failed), 10, "# valid".to_owned());
        for line in header
            .into_iter()
            .chain([totals.as_str(), verdict.as_str()])
        {
            assert!(!line.contains('/') && !line.contains('\\'), "{line}");
            assert!(!line.contains("person-name"), "{line}");
        }
    }
}
