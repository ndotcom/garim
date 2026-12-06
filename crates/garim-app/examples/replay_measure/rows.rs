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

use garim_app::pipeline::{Limits, Status};
use garim_core::{
    CaptureErrorKind, CaptureTime, FaceLostSetting, Fallback, PolicyOutput, Recovery, Slot, Stage,
    StageError, WholeFrameFill,
};
use garim_vision::CropSource;

use crate::args::{Clock, Options};
use crate::delay::{Delay, Delays, SleptByStage, SleptTotals};
use crate::fault::{Fault, FaultPlan, FaultReport, Injected};
use crate::frames::{FirstSend, FrameCounts, frame_totals, frame_verdict, load_check};
use crate::plan::{Calls, Compose, Crops, Draw, Joined, RowFacts, Verdicts, join};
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
const SOLID_COVER: PolicyOutput =
    PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid));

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

fn kind_word(kind: Kind) -> &'static str {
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
pub(crate) fn ms(duration: Duration) -> String {
    format!("{:.1}", duration.as_secs_f64() * 1e3)
}

/// One row, tab-separated: send, seen_ms, kind, policy, fallback, tag,
/// age_ms, planned, corners, stand, regions, plans, trailing.
pub(crate) fn row_line(
    send: usize,
    record: &Record,
    row: &Row,
    delivered: &[u64],
    plans: &Plans<'_>,
) -> String {
    let Some(read) = record else {
        return format!(
            "{send}\t-\tlost\t-\t-\t-\t-\t-\t-\t-\t-\t-\t{}",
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
    format!(
        "{send}\t{}\t{}\t{}\t{}\t{tag}\t{age}\t{planned}\t{}\t{stand}\t{regions}\t{listed}\t{}",
        ms(read.seen_at),
        kind_word(row.kind),
        policy_word(read.policy),
        fallback_word(read.fallback),
        corners_word(row.corners),
        trailing_word(row)
    )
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
fn plan_columns(joined: Joined, plans: &Plans<'_>) -> [String; 4] {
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

/// One `<track|->:<mask1|mask2|blur|style>[:ready|:keep|:no][:detection|:tracked]`
/// per listed region, comma-joined, then `+<n>` for regions beyond those
/// listed; `none` for a plan without regions. The verdict word is the
/// gate's answer for that track in the planned frame: `ready` it may be put
/// on, `keep` it may only stay, `no` neither; the last word is where that
/// gate call's landmark crop came from, when it was paired with a run.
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
        if let Some((readiness, source)) = verdict {
            text.push_str(match (readiness.ready_to_start, readiness.ready) {
                (true, _) => ":ready",
                (false, true) => ":keep",
                (false, false) => ":no",
            });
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
        format!("# end wait: {} ms", ms(facts.end_wait)),
        faults_line(&options.faults),
        format!("# face lost: {}", setting_word(facts.face_lost)),
        "# mask hold: forced on (development)".to_owned(),
        format!("# build: {}", if facts.debug { "debug" } else { "release" }),
    ];
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
    if options.faults.given() {
        out.push_str(FAULT_CAVEATS);
    }
    out.push_str(CAVEATS);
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
# disturbance: the reader copies each sent frame once under the fake camera's lock and takes the status lock once per row
# disturbance: per cover call one short lock, 4 x 12 bytes read and 12 written; per detect four atomic writes (the current index, the frame's landmark run count, entered, the outcome), two counters and one short lock (the landmark runs kept are cleared); per landmark run one atomic read and one write beside its counters, and one short lock once it returned; per gate call one short lock; a stage with no delay asked adds one branch per call
# a delay is slept in the wrapper before the real call, after the frame is marked entered; its jitter 0..<j> ms includes <j> (inclusive); a frame held through a delay makes the one-slot capture pool drop the frames that arrive meanwhile
# a cover delay makes a frame late against its plan's age limit (the output limit for a stand or freeze plan, one second otherwise); while the cover sleeps the output thread sends nothing again, so gaps in the rows are then the output thread's
# the panic counts include calls that had not returned at the stop (asleep in a delay or panicked; a call shorter than the stop's own wait for the inference thread returns before the counts are read)
# trailing: sent after the last live row; a stand that ends the clip is marked trailing too
# a capture timeout makes the policy drop the hold and every face's mask state; a frame with no face after it plans neutral for one grace period; it fires when the next delivery comes more than the capture timeout after the inference thread finished the frame before, and once more for each further capture timeout
# capture timeouts before the first delivery come from the tool's start, and those after the last delivery from the tool's end wait (the capture stays open), not from the clip
# a neutral row with no fallback has one of these causes, which the row does not tell apart: start-up; the neutral owed after a new feed or after a send error; a pair too old when taken; the end of a hold at the hold bound; the wait timing out at the output limit; a capture timeout, a capture error, the closed feed; a cover that cannot be built or is in back-off; only a frame that turned late while drawn is named (cover-failed/output/retry)
# a neutral row the policy planned prints neutral-policy; a plan that compose refused prints its own word; neither is in this list
# plans: <track|->:<mask1|mask2|blur|style>[:ready|:keep|:no][:detection|:tracked] per region, +<n> beyond four, none for no region; ready may be put on, keep may only stay, no neither (the gate in the planned frame)
# mask1, mask2: the mask slot the region holds, a seat given and freed by the policy (for example a loss past grace, a track that ends, a face that leaves trust under a live plan, a mask a stand plan never sent, every neutral cause, a capture timeout, a new generation, a restart); the word mask alone is not printed
# detection: the landmark run's crop for that track in the planned frame was made from the track's box; tracked: from the face's landmarks in the last frame it was followed; printed only where the gate was asked, found by pairing the frame's landmark runs whose presence logit was above 0, in order, with its gate calls, in order (a gate call with nothing to pair with makes the run not valid)
# the slot and the crop's source are printed with no flag: mask1 or mask2 stands where the word mask stood, and the source is a last word on a region whose track the gate was asked about; nothing else in a row changed with them
# stand: one line per stand that sent a kept frame: consecutive stood rows that show one kept frame, again and lost rows skipped; any other row ends the line, a neutral row too even when the policy stands on; a ? row whose plan asked a stand ends it and is counted (stand rows whose kept frame did not read); a stand drawn from start to finish has no line (stand rows drawn live)
# why a stand ended is read from the row after it, not proven: trust back (the face masked again with a ready verdict) ends a stand only after the minimum stand of 300 ms from its first frame; the bound is counted from the last live frame before the stand, 11 s while one face is masked or trusted and 1 s with more; a track is gone only past its grace; a neutral cause, a capture timeout, face-not-found and no-person also end a stand; two stands with no live row sent between them read as one line
# then send <c>: that row's kind, policy, stand flag and plans; a live row with stand 1 after a stand: the kept frame no longer fitted and the policy's stand goes on, drawn (the cover, once it draws a request plan, draws every request plan until a live one arrives)
# faces: drawn mask in this row, or drawn mask in the last live row before the stand and still present; this is the policy's count unless a live plan was not sent or a held face lost its track id
# after send <p> at <ms>: the last live frame sent before the stand, and its frame's capture time in ms since the run's start; the policy counts its bound from its last live plan, which is this frame or a later one that was not sent, so a stand may run past <p>'s capture time plus the bound, never end before it
# not before: the stand request's time on the stand's first and last row, in ms since the run's start on the capture clock, <0 before it; the policy moves it on almost every frame of a stand
# columns: send seen_ms kind policy fallback tag age_ms planned corners stand regions plans trailing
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
    counts_totals(out, run);
    slept_totals(out, &run.slept);
    fault_totals(out, run.faults, run.calls.refusal_failed);
    let unsent_own = own_row_not_sent(run.rows, run.composes, run.first_sends, run.clip_frames);
    plan_totals(out, run.rows, &run.calls, unsent_own);
    frame_totals(out, &run.frames, &run.counts);
    // Before the warnings and notes, which stay just above the load check.
    run_stands(out, run);
    if let Some(warning) = landmark_warning(&run.counts) {
        let _ = writeln!(out, "{warning}");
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
    // The last line before the verdict, where a reader looks first.
    let _ = writeln!(
        out,
        "{}",
        load_check(run.feed.late_mean(), run.feed.late_max, &run.frames)
    );
    let _ = writeln!(
        out,
        "{}",
        verdict(
            run.rows,
            run.status.sent,
            &run.counts,
            &run.feed,
            &run.calls,
            &run.frames
        )
    );
}

fn feed_totals(out: &mut String, feed: &Feed) {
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
        "# gate: asked {}, ready {}, ready_to_start {}, verdicts unrecorded {}",
        counts.gate_calls, counts.gate_ready, counts.gate_ready_to_start, run.verdicts_unrecorded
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

/// One stand that sent a kept frame: consecutive stood rows that show one
/// kept frame, by send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stand {
    first: usize,
    last: usize,
    kept: u16,
    rows: usize,
    /// The last live row before it.
    before: Option<usize>,
    /// The first row after it that is not `again` or `lost`.
    after: Option<usize>,
}

/// The stands, and the stand rows no stand line shows.
#[derive(Debug, Default)]
struct Stands {
    stands: Vec<Stand>,
    /// Live rows whose plan carried a stand request.
    drawn_live: usize,
    /// Rows of kind `?` whose plan carried a stand request.
    unreadable: usize,
}

/// A row's compose, when it is joined to one.
fn joined_compose(joined: Joined, composes: &[Compose]) -> Option<&Compose> {
    match joined {
        Joined::Compose(index) => composes.get(index),
        Joined::None | Joined::Unknown => None,
    }
}

/// Groups the stood rows by their kept frame alone: the policy moves a
/// stand's `not_before` on almost every frame (`policy/hold.rs` in
/// `garim-core`), so it cannot be part of the key. `again` and `lost` rows
/// are skipped; any other row ends a group.
fn stands(rows: &[Row], composes: &[Compose]) -> Stands {
    let mut found = Stands::default();
    let mut open: Option<Stand> = None;
    let mut last_live = None;
    for (send, row) in rows.iter().enumerate() {
        if matches!(row.kind, Kind::Again | Kind::Lost) {
            continue;
        }
        let kept = match (row.kind, row.tag) {
            (Kind::Stood, Tag::Index(kept)) => Some(kept),
            _ => None,
        };
        if let (Some(kept), Some(stand)) = (kept, open.as_mut())
            && stand.kept == kept
        {
            stand.last = send;
            stand.rows += 1;
            continue;
        }
        found.stands.extend(open.take().map(|stand| Stand {
            after: Some(send),
            ..stand
        }));
        let asked = joined_compose(row.joined, composes).is_some_and(|c| c.stand.is_some());
        match (kept, row.kind) {
            (Some(kept), _) => open = Some(Stand::opened(send, kept, last_live)),
            (None, Kind::Live) => {
                last_live = Some(send);
                found.drawn_live += usize::from(asked);
            }
            (None, Kind::Unknown) => found.unreadable += usize::from(asked),
            (None, _) => {}
        }
    }
    found.stands.extend(open);
    found
}

impl Stand {
    fn opened(send: usize, kept: u16, before: Option<usize>) -> Stand {
        Stand {
            first: send,
            last: send,
            kept,
            rows: 1,
            before,
            after: None,
        }
    }
}

/// What the stand lines are read from.
pub(crate) struct StandFacts<'a> {
    pub(crate) rows: &'a [Row],
    pub(crate) records: &'a [Record],
    pub(crate) delivered: &'a [u64],
    pub(crate) plans: &'a Plans<'a>,
    /// The run's start on the capture clock.
    pub(crate) t0: CaptureTime,
}

impl StandFacts<'_> {
    fn compose(&self, send: usize) -> Option<&Compose> {
        let row = self.rows.get(send)?;
        joined_compose(row.joined, self.plans.composes)
    }

    fn seen_at(&self, send: usize) -> Option<Duration> {
        let read = self.records.get(send)?.as_ref()?;
        Some(read.seen_at)
    }

    /// The faces the stand is about in the plan of `send`, as the policy
    /// picks its bound: regions drawn mask in that row, and regions whose
    /// track was drawn mask in the last live row `before` (a face no longer
    /// trusted is drawn blur during the stand).
    fn faces(&self, send: usize, before: Option<&Compose>) -> String {
        let masked_before = |track: u32| {
            before.is_some_and(|live| {
                live.listed.iter().flatten().any(|region| {
                    region.track == Some(track) && matches!(region.draw, Draw::Mask(_))
                })
            })
        };
        self.compose(send).map_or("?".to_owned(), |compose| {
            let regions = compose.listed.iter().flatten();
            let faces = regions.filter(|region| {
                matches!(region.draw, Draw::Mask(_)) || region.track.is_some_and(masked_before)
            });
            faces.count().to_string()
        })
    }

    /// The stand request's `not_before` of `send`, in ms since `t0`; `<0`
    /// before it, `-` for a plan without a request.
    fn not_before(&self, send: usize) -> String {
        let request = self.compose(send).and_then(|compose| compose.stand);
        request.map_or("-".to_owned(), |request| {
            request
                .not_before
                .checked_duration_since(self.t0)
                .map_or("<0".to_owned(), ms)
        })
    }

    /// `<p> at <ms>`: the live row and its frame's capture time (the
    /// feeder's delivery), since the bound runs on the capture clock.
    fn live_before(&self, before: Option<usize>) -> String {
        let Some(send) = before else {
            return "-".to_owned();
        };
        let captured = match self.rows.get(send).map(|row| row.tag) {
            Some(Tag::Index(frame)) => delivered_at(self.delivered, usize::from(frame)),
            _ => None,
        };
        format!("{send} at {}", captured.map_or("?".to_owned(), ms))
    }

    /// `send <c>: <kind> <policy> stand <flag> <plans>`, or `end of run`.
    fn following(&self, after: Option<usize>) -> String {
        let Some((send, row)) = after.and_then(|send| Some((send, self.rows.get(send)?))) else {
            return "end of run".to_owned();
        };
        let [_, stand, _, plans] = plan_columns(row.joined, self.plans);
        format!(
            "send {send}: {} {} stand {stand} {plans}",
            kind_word(row.kind),
            row.policy.map_or("-", policy_word)
        )
    }

    fn line(&self, stand: &Stand) -> String {
        let duration = match (self.seen_at(stand.first), self.seen_at(stand.last)) {
            (Some(first), Some(last)) => ms(last.saturating_sub(first)),
            _ => "?".to_owned(),
        };
        let before = stand.before.and_then(|send| self.compose(send));
        format!(
            "# stand: sends {}-{}, {duration} ms, kept frame {}, rows {}, faces {}..{}, \
             not before {}..{} ms, after send {}; then {}",
            stand.first,
            stand.last,
            stand.kept,
            stand.rows,
            self.faces(stand.first, before),
            self.faces(stand.last, before),
            self.not_before(stand.first),
            self.not_before(stand.last),
            self.live_before(stand.before),
            self.following(stand.after)
        )
    }
}

/// The stand lines of a run's totals.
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

/// `# stands:` with the stand rows no line shows, then one `# stand:` line
/// per stand that sent a kept frame.
fn stand_totals(out: &mut String, facts: &StandFacts<'_>) {
    let found = stands(facts.rows, facts.plans.composes);
    let _ = writeln!(
        out,
        "# stands: {}, stand rows drawn live {}, stand rows whose kept frame did not read {}",
        found.stands.len(),
        found.drawn_live,
        found.unreadable
    );
    for stand in &found.stands {
        let _ = writeln!(out, "{}", facts.line(stand));
    }
}

#[cfg(test)]
mod tests {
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

    const COVERED: PolicyOutput = PolicyOutput::Covered;
    const HOLDING: PolicyOutput = PolicyOutput::Holding;
    /// A stand request whose time does not matter to the test.
    const ASKED: Option<StandRequest> = Some(StandRequest {
        not_before: CaptureTime::from_duration(Duration::ZERO),
    });

    /// Frame `i` delivered at `i` x 10 ms after the run's start.
    fn table(frames: u64) -> Vec<u64> {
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
        }
    }

    /// Sent records and the cover calls behind them, built in order.
    struct Run {
        records: Vec<Record>,
        composes: Vec<Compose>,
        verdicts: Verdicts,
        entered: u64,
    }

    impl Run {
        fn new() -> Run {
            Run {
                records: Vec::new(),
                composes: Vec::new(),
                verdicts: Verdicts::with_frames(10),
                entered: 0,
            }
        }

        /// A composed row showing `tag`, planned for `planned`.
        fn composed(&mut self, policy: PolicyOutput, tag: Option<u16>, planned: u16, seen: u64) {
            let sequence = self.entered;
            self.entered += 1;
            self.composes.push(compose(sequence, policy, Some(planned)));
            let mark = u16::try_from(sequence).ok();
            self.records.push(Some(read(policy, tags(tag, mark), seen)));
        }

        /// A row no cover call made.
        fn bare(&mut self, policy: PolicyOutput, fallback: Option<Fallback>, seen: u64) {
            let mut sent = read(policy, tags(None, None), seen);
            sent.fallback = fallback;
            self.records.push(Some(sent));
        }

        fn again(&mut self) {
            let last = self.records.last().cloned().flatten();
            self.records.push(last.map(|read| Read {
                resent: true,
                ..read
            }));
        }

        fn plans(&self) -> Plans<'_> {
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

        fn rows(&self) -> Vec<Row> {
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

        /// The last cover call's plan asks to stand, not before
        /// `not_before_ms` on the capture clock.
        fn ask(&mut self, not_before_ms: u64) {
            let not_before = CaptureTime::from_duration(Duration::from_millis(not_before_ms));
            self.composes.last_mut().unwrap().stand = Some(StandRequest { not_before });
        }

        /// A stood row: showing `kept`, planned for `planned`, its plan
        /// asking to stand not before `not_before_ms`.
        fn stood(&mut self, kept: u16, planned: u16, seen: u64, not_before_ms: u64) {
            self.composed(HOLDING, Some(kept), planned, seen);
            self.ask(not_before_ms);
        }

        /// The stand lines of the totals, with the run's start at `t0_ms`.
        fn stand_lines(&self, t0_ms: u64) -> Vec<String> {
            let (rows, plans, delivered) = (self.rows(), self.plans(), table(10));
            let mut out = String::new();
            stand_totals(
                &mut out,
                &StandFacts {
                    rows: &rows,
                    records: &self.records,
                    delivered: &delivered,
                    plans: &plans,
                    t0: CaptureTime::from_duration(Duration::from_millis(t0_ms)),
                },
            );
            out.lines().map(str::to_owned).collect()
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
        assert_eq!(&line.split('\t').collect::<Vec<_>>()[7..], ["-"; 6]);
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
        assert_eq!(line.split('\t').count(), 13);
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
        run.verdicts
            .record(2, 3, answer(true, true), Some(CropSource::Detection));
        run.verdicts
            .record(2, 5, answer(false, false), Some(CropSource::Tracked));
        // A verdict in another frame than the planned one is not printed.
        run.verdicts
            .record(1, 4, answer(true, true), Some(CropSource::Tracked));
        assert_eq!(
            run.line(0),
            "0\t100.0\tlive\tcovered\t-\t2\t80.0\t2\t4\t1\t5\t3:mask1:ready:detection,-:blur,4:style,5:mask2:no:tracked,+1\t-"
        );
        run.verdicts = Verdicts::with_frames(10);
        // A gate call that had no run to pair with has a verdict and no
        // source.
        run.verdicts.record(2, 4, answer(true, false), None);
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
        run.verdicts.record(1, 8, answer(false, false), tracked);
        run.verdicts
            .record(1, 7, answer(true, true), Some(CropSource::Detection));
        run.verdicts.record(0, 9, answer(true, true), tracked);
        assert_eq!(
            field(&run.line(0), 11),
            "7:mask1:ready:detection,8:mask2:no:tracked,-:blur"
        );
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
            "# plans: <track|->:<mask1|mask2|blur|style>[:ready|:keep|:no][:detection|:tracked] per region",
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
            frames: false,
            delays,
            faults,
        };
        let mut text = String::new();
        header(
            &mut text,
            &Header {
                options: &options,
                frames: 12,
                limits: crate::LIMITS,
                end_wait,
                face_lost: FaceLostSetting::StrongBlur,
                debug: true,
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
            lines[at..at + 4],
            [
                "# a capture timeout makes the policy drop the hold and every face's mask state; \
                 a frame with no face after it plans neutral for one grace period; it fires when the next delivery comes more than the capture timeout after the inference thread \
                 finished the frame before, and once more for each further capture timeout",
                "# capture timeouts before the first delivery come from the tool's start, and those after the last \
                 delivery from the tool's end wait (the capture stays open), not from the clip",
                "# a neutral row with no fallback has one of these causes, which the row does not tell apart: \
                 start-up; the neutral owed after a new feed or after a send error; a pair too old when taken; \
                 the end of a hold at the hold bound; the wait timing out at the output limit; \
                 a capture timeout, a capture error, the closed feed; a cover that cannot be built or is in back-off; \
                 only a frame that turned late while drawn is named (cover-failed/output/retry)",
                "# a neutral row the policy planned prints neutral-policy; \
                 a plan that compose refused prints its own word; neither is in this list",
            ]
        );
    }

    #[test]
    fn the_header_says_what_is_exact_and_names_the_mark() {
        let text = header_text();
        for fact in [
            "# exact for composed rows: planned, stood (unless all four corners are covered: kind ?)",
            "in its four corners, three pixels each, 12 pixels in all (the tag)",
            "in pixels 3 to 5 of its first row (the mark)",
            "the preview picture would show it",
            "per cover call one short lock, 4 x 12 bytes read and 12 written; per detect four atomic writes (the current index, the frame's landmark run count, entered, the outcome), two counters and one short lock (the landmark runs kept are cleared); per landmark run one atomic read and one write beside its counters, and one short lock once it returned; per gate call one short lock; a stage with no delay asked adds one branch per call",
            "# columns: send seen_ms kind policy fallback tag age_ms planned corners stand regions plans trailing",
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

    /// Two live rows (clip frames 2 and 5), as the start of every stand
    /// test: the last live row before a stand is send 1, its frame
    /// delivered at 50 ms.
    fn two_live() -> Run {
        let mut run = Run::new();
        run.composed(COVERED, Some(2), 2, 100);
        run.composed(COVERED, Some(5), 5, 110);
        run
    }

    #[test]
    fn a_run_of_stood_rows_on_one_kept_frame_is_one_stand_with_its_duration_and_what_followed() {
        let mut run = two_live();
        run.stood(5, 6, 120, 5);
        run.stood(5, 7, 150, 5);
        run.composed(COVERED, Some(8), 8, 160);
        assert_eq!(
            run.stand_lines(0),
            [
                "# stands: 1, stand rows drawn live 0, stand rows whose kept frame did not read 0",
                "# stand: sends 2-3, 30.0 ms, kept frame 5, rows 2, faces 0..0, not before 5.0..5.0 ms, \
                 after send 1 at 50.0; then send 4: live covered stand 0 none",
            ]
        );
    }

    #[test]
    fn a_stand_whose_not_before_moves_every_row_is_one_stand() {
        // The policy asks "now minus the bound" once a face has been
        // masked longer than the bound, so `not_before` moves every frame.
        let mut run = two_live();
        run.stood(5, 6, 120, 5);
        run.stood(5, 7, 130, 15);
        run.stood(5, 8, 140, 25);
        let lines = run.stand_lines(0);
        assert_eq!(lines[0].split(',').next(), Some("# stands: 1"));
        assert!(
            lines[1].contains(", rows 3, faces 0..0, not before 5.0..25.0 ms,"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn two_stands_on_different_kept_frames_are_two() {
        let mut run = two_live();
        run.stood(2, 6, 120, 0);
        run.stood(5, 7, 130, 0);
        run.composed(COVERED, Some(8), 8, 140);
        let lines = run.stand_lines(0);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("# stands: 2,"));
        assert!(
            lines[1].starts_with("# stand: sends 2-2, 0.0 ms, kept frame 2, rows 1,"),
            "{}",
            lines[1]
        );
        assert!(
            lines[1].ends_with("after send 1 at 50.0; then send 3: stood holding stand 1 none"),
            "{}",
            lines[1]
        );
        assert!(lines[2].starts_with("# stand: sends 3-3, 0.0 ms, kept frame 5,"));
        assert!(lines[2].ends_with("after send 1 at 50.0; then send 4: live covered stand 0 none"));
    }

    #[test]
    fn an_unreadable_row_with_a_stand_request_ends_the_stand_and_is_counted() {
        let mut run = two_live();
        run.stood(5, 6, 120, 0);
        // The stood frame's tags do not read: kind ?, not stood.
        run.composed(HOLDING, None, 7, 130);
        run.ask(0);
        run.stood(5, 8, 140, 0);
        // A ? row whose plan asked no stand is not counted.
        run.composed(HOLDING, None, 9, 150);
        assert_eq!(run.rows()[3].kind, Kind::Unknown);
        let lines = run.stand_lines(0);
        assert_eq!(
            lines[0],
            "# stands: 2, stand rows drawn live 0, stand rows whose kept frame did not read 1"
        );
        assert!(
            lines[1].ends_with("; then send 3: ? holding stand 1 none"),
            "{}",
            lines[1]
        );
        assert!(lines[2].starts_with("# stand: sends 4-4,"), "{}", lines[2]);
        assert!(lines[2].ends_with("; then send 5: ? holding stand 0 none"));
    }

    #[test]
    fn a_stand_that_turns_to_drawn_rows_prints_the_following_rows_stand_flag() {
        let mut run = two_live();
        run.stood(5, 6, 120, 0);
        // The kept frame no longer fits: the cover draws the request plan.
        run.composed(HOLDING, Some(7), 7, 130);
        run.ask(0);
        let lines = run.stand_lines(0);
        assert_eq!(
            lines[0],
            "# stands: 1, stand rows drawn live 1, stand rows whose kept frame did not read 0"
        );
        assert!(
            lines[1].ends_with("; then send 3: live holding stand 1 none"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_neutral_row_between_stood_rows_on_one_kept_frame_ends_the_group() {
        let mut run = two_live();
        run.stood(5, 6, 120, 0);
        run.bare(PolicyOutput::Neutral, None, 130);
        run.stood(5, 7, 140, 0);
        let lines = run.stand_lines(0);
        assert_eq!(lines.len(), 3);
        assert!(
            lines[1].ends_with("; then send 3: neutral neutral stand - -"),
            "{}",
            lines[1]
        );
        // The neutral row is not live: the second stand's live row is
        // still send 1.
        assert!(lines[2].starts_with("# stand: sends 4-4,"));
        assert!(lines[2].ends_with("after send 1 at 50.0; then end of run"));
    }

    #[test]
    fn a_stand_that_ends_the_run_has_no_following_row() {
        let mut run = two_live();
        run.stood(5, 6, 120, 0);
        run.stood(5, 7, 130, 0);
        let lines = run.stand_lines(0);
        assert!(lines[1].ends_with("; then end of run"), "{}", lines[1]);
    }

    #[test]
    fn a_stand_interrupted_by_resends_is_one_stand() {
        // A guard only: a stood frame is never sent again (the output sends
        // again only a frame it composed live), so in a real run no again
        // row sits between stood rows; if one ever did, it is skipped.
        let mut run = two_live();
        run.stood(5, 6, 120, 0);
        run.again();
        run.stood(5, 7, 140, 0);
        run.again();
        run.composed(COVERED, Some(8), 8, 160);
        let lines = run.stand_lines(0);
        assert_eq!(lines.len(), 2);
        assert!(
            lines[1].starts_with("# stand: sends 2-4, 20.0 ms, kept frame 5, rows 2,"),
            "{}",
            lines[1]
        );
        assert!(lines[1].ends_with("; then send 6: live covered stand 0 none"));
    }

    #[test]
    fn a_not_before_earlier_than_t0_prints_as_such() {
        let mut run = two_live();
        run.stood(5, 6, 120, 500);
        run.stood(5, 7, 130, 1500);
        let lines = run.stand_lines(1000);
        assert!(
            lines[1].contains(", not before <0..500.0 ms,"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn the_faces_count_masks_and_the_last_live_rows_masked_faces_still_present() {
        let mut run = two_live();
        let region = |track, draw| Some(RegionPlan { track, draw });
        // The last live row before the stand: faces 7 and 8 masked.
        run.composes[1].regions = 2;
        run.composes[1].listed = [
            region(Some(7), Draw::Mask(Slot::First)),
            region(Some(8), Draw::Mask(Slot::Second)),
            None,
            None,
        ];
        run.stood(5, 6, 120, 0);
        // Face 7 lapsing, drawn blur: counted; face 8 has no region: not;
        // face 9 drawn mask: counted.
        run.composes[2].regions = 2;
        run.composes[2].listed = [
            region(Some(7), Draw::Blur),
            region(Some(9), Draw::Mask(Slot::Second)),
            None,
            None,
        ];
        run.stood(5, 7, 130, 0);
        // A blurred face not masked in the live row is not counted.
        run.composes[3].regions = 3;
        run.composes[3].listed = [
            region(Some(7), Draw::Blur),
            region(Some(10), Draw::Blur),
            region(None, Draw::Blur),
            None,
        ];
        let lines = run.stand_lines(0);
        assert!(lines[1].contains(", faces 2..1, "), "{}", lines[1]);
    }

    #[test]
    fn after_send_names_the_last_live_row_and_its_capture_time_or_a_dash() {
        let mut run = Run::new();
        run.bare(PolicyOutput::Neutral, None, 90);
        // A stand with no live row before it.
        run.stood(3, 4, 100, 0);
        run.composed(COVERED, Some(6), 6, 110);
        run.stood(6, 7, 120, 0);
        let lines = run.stand_lines(0);
        assert!(
            lines[1].contains(", after send -; then send 2: live covered stand 0 none"),
            "{}",
            lines[1]
        );
        // The capture time of the live row's frame (6, delivered at 60 ms),
        // not when the reader saw it.
        assert!(
            lines[2].contains(", after send 2 at 60.0; then end of run"),
            "{}",
            lines[2]
        );
    }

    #[test]
    fn the_header_explains_the_stand_lines() {
        let text = header_text().replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.starts_with("# stand: one line"))
            .unwrap();
        assert_eq!(
            lines[at..at + 6],
            [
                "# stand: one line per stand that sent a kept frame: consecutive stood rows that show one kept frame, \
                 again and lost rows skipped; any other row ends the line, a neutral row too even when the policy \
                 stands on; a ? row whose plan asked a stand ends it and is counted (stand rows whose kept frame \
                 did not read); a stand drawn from start to finish has no line (stand rows drawn live)",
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
                "# after send <p> at <ms>: the last live frame sent before the stand, and its frame's capture time \
                 in ms since the run's start; the policy counts its bound from its last live plan, which is this \
                 frame or a later one that was not sent, so a stand may run past <p>'s capture time plus the bound, \
                 never end before it",
                "# not before: the stand request's time on the stand's first and last row, in ms since the run's \
                 start on the capture clock, <0 before it; the policy moves it on almost every frame of a stand",
            ]
        );
    }

    fn field(line: &str, index: usize) -> &str {
        line.split('\t').nth(index).unwrap()
    }
}
