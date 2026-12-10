// SPDX-License-Identifier: GPL-3.0-or-later
//! What the report prints of the matte, only with `--matte`: header and
//! legend lines, the row columns appended after `trailing`, the totals and
//! the warnings. Numbers and fixed words only: no path, no weight.

use std::fmt::Write as _;
use std::time::Duration;

use crate::args::{MatteAsk, MatteThread};
use crate::delay::SleptTotals;
use crate::plan::{Compose, Joined};
use crate::rows::{Kind, Plans, Record, Row, ms};

use super::{Composited, MatteRead, MatteReport, MatteUse};

/// The legend's column names added after `trailing`.
pub(crate) const MATTE_COLUMNS: &str =
    " matte matte_age_frames matte_age_ms segment_ms hand-over_ms";
/// The two more with `--composite blur`.
pub(crate) const COMPOSITE_COLUMNS: &str = " composite composite_ms";

/// The header's matte lines, each starting `# matte` or `# composite`,
/// printed before the `# columns:` line.
pub(crate) fn header_lines(out: &mut String, ask: &MatteAsk) {
    let thread = match ask.thread {
        MatteThread::Inference => "inference thread",
        MatteThread::Own => {
            "own thread (raised as the inference thread; downscale on the detector thread: an assumption)"
        }
    };
    let composite = if ask.composite { "blur" } else { "none" };
    let _ = writeln!(
        out,
        "# matte: every {} detect calls, {thread}, composite {composite}",
        ask.every
    );
    out.push_str(MATTE_LEGEND);
    if ask.composite {
        out.push_str(COMPOSITE_LEGEND);
    }
}

const MATTE_LEGEND: &str = "\
# matte caveat: a measurement through garim-vision's test hook, not the feature: the matte reaches neither the product's policy nor its cover; a run with a WARNING line about the matte or the composite is thrown out by the measuring procedure; the verdict line does not cover the matte: the line # matte verdict: discard this run or # matte verdict: ok after the warnings does (a segmenter panic, a runner or compositor that could not be built, a matte thread that panicked or did not stop, a composite panic, no run or every run failed each discard it)
# matte columns: matte is used (a matte captured at or before the frame, in its capture generation, was found), none (none was ever put), evicted (one was, and had left the table of 32), stood (the output carries an earlier frame: a stand or a freeze), unknown (corners unreadable, or no planned index), whole (a whole-frame policy); - on a row sent again, refilled neutral, lost or joined to no cover call
# matte columns: matte_age_frames and matte_age_ms are the frame's capture sequence and time minus the matte's, only where matte is used; segment_ms is that matte's run (inline: with the downscale), hand-over_ms the downscale and the post on the detector thread (own thread only); a matte used by several frames repeats both, so take their medians from the totals; segment_ms and hand-over_ms print - in lockstep (real time)
# matte totals: counted per cover call that returned, not per row
";

const COMPOSITE_LEGEND: &str = "\
# composite caveat: drawn after the product's cover, the reverse of the feature's order: a whole-frame strong blur of the camera frame by a second cover of the product's, blended under the drawn frame by the matte, the corner tags written back; its time is an upper estimate of the feature's; no picture is judged for looks, and none is exported
# composite columns: composite is drawn, blur-error (the blur or the blend could not be drawn: the frame is left as far as it got, its corners written back) or panicked (caught: the frame may be partly composited); - where matte is not used; composite_ms runs from before the matte's lookup to after the corners were written back; - unless drawn, and - in lockstep (real time)
";

/// The columns a row appends: five with `--matte`, seven with
/// `--composite`, each led by a tab. Real-time columns print `-` in
/// lockstep.
pub(crate) fn row_columns(
    record: &Record,
    row: &Row,
    plans: &Plans<'_>,
    composite: bool,
    lockstep: bool,
) -> String {
    let count = if composite { 7 } else { 5 };
    let Some(used) = use_of(record, row, plans) else {
        return "\t-".repeat(count);
    };
    let real = |duration: Duration| {
        if lockstep {
            "-".to_owned()
        } else {
            ms(duration)
        }
    };
    let (word, aged) = match used.matte {
        MatteRead::Used(aged) => ("used", Some(aged)),
        MatteRead::None => ("none", None),
        MatteRead::Evicted => ("evicted", None),
        MatteRead::Stood => ("stood", None),
        MatteRead::Unknown => ("unknown", None),
        MatteRead::Whole => ("whole", None),
    };
    let or_dash = |value: Option<String>| value.unwrap_or_else(|| "-".to_owned());
    let mut text = format!(
        "\t{word}\t{}\t{}\t{}\t{}",
        or_dash(aged.map(|aged| aged.frames.to_string())),
        or_dash(aged.map(|aged| ms(aged.age))),
        or_dash(aged.map(|aged| real(aged.segment))),
        or_dash(aged.and_then(|aged| aged.handover).map(real))
    );
    if composite {
        let (word, took) = match used.composite {
            Some(Composited::Drawn(took)) => ("drawn", real(took)),
            Some(Composited::BlurError) => ("blur-error", "-".to_owned()),
            Some(Composited::Panicked) => ("panicked", "-".to_owned()),
            None => ("-", "-".to_owned()),
        };
        let _ = write!(text, "\t{word}\t{took}");
    }
    text
}

/// The matte record of the cover call that made this row's first send; a
/// row sent again, refilled neutral, lost or not joined has none.
fn use_of(record: &Record, row: &Row, plans: &Plans<'_>) -> Option<MatteUse> {
    record.as_ref()?;
    if matches!(row.kind, Kind::Again | Kind::Neutral | Kind::Lost) {
        return None;
    }
    let Joined::Compose(index) = row.joined else {
        return None;
    };
    plans.composes.get(index)?.matte
}

/// `<calls> calls, min <ms>, mean <ms>, max <ms>`, `-` for none and for
/// every time in lockstep.
fn timed(totals: &SleptTotals, lockstep: bool) -> String {
    let shown = |value: Option<Duration>| match (lockstep, value) {
        (false, Some(at)) => format!("{} ms", ms(at)),
        _ => "-".to_owned(),
    };
    let max = (totals.calls > 0).then_some(totals.max);
    format!(
        "{} calls, min {}, mean {}, max {}",
        totals.calls,
        shown(totals.min),
        shown(totals.mean()),
        shown(max)
    )
}

/// The totals' matte lines, after `# delays slept:`. Counts always print;
/// times print `-` in lockstep.
pub(crate) fn totals_lines(
    out: &mut String,
    report: &MatteReport,
    composes: &[Compose],
    composite: bool,
    lockstep: bool,
) {
    let _ = writeln!(
        out,
        "# matte: runs {}, errors {}, skipped by schedule {}, replaced in the mailbox {}, runner rebuild failed {}; segment {}; hand-over {}",
        report.runs,
        report.errors,
        report.skipped,
        report.replaced,
        report.rebuild_failed,
        timed(&report.segment, lockstep),
        timed(&report.handover, lockstep)
    );
    let uses: Vec<MatteUse> = composes
        .iter()
        .filter_map(|compose| compose.matte)
        .collect();
    let reads = |test: fn(MatteRead) -> bool| uses.iter().filter(|u| test(u.matte)).count();
    let _ = writeln!(
        out,
        "# matte per cover call: used {}, none {}, evicted {}, stood {}, unknown {}, whole {}",
        reads(|read| matches!(read, MatteRead::Used(_))),
        reads(|read| read == MatteRead::None),
        reads(|read| read == MatteRead::Evicted),
        reads(|read| read == MatteRead::Stood),
        reads(|read| read == MatteRead::Unknown),
        reads(|read| read == MatteRead::Whole)
    );
    if composite {
        composite_line(out, &uses, lockstep);
    }
}

fn composite_line(out: &mut String, uses: &[MatteUse], lockstep: bool) {
    let mut drawn = SleptTotals::default();
    let (mut errors, mut panicked) = (0, 0);
    for composite in uses.iter().filter_map(|u| u.composite) {
        match composite {
            Composited::Drawn(took) => {
                drawn.calls += 1;
                drawn.sum += took;
                drawn.min = Some(drawn.min.map_or(took, |min| min.min(took)));
                drawn.max = drawn.max.max(took);
            }
            Composited::BlurError => errors += 1,
            Composited::Panicked => panicked += 1,
        }
    }
    let _ = writeln!(
        out,
        "# composite per cover call: drawn {}, blur errors {errors}, panicked {panicked}; composite {}",
        drawn.calls,
        timed(&drawn, lockstep)
    );
}

/// The matte's warnings, each a reason the measuring procedure throws the
/// run out, then the one line a script reads for the matte: `# matte
/// verdict: discard this run` when any warning was printed, `# matte
/// verdict: ok` otherwise.
/// The tool's verdict line does not cover the matte.
pub(crate) fn warnings(out: &mut String, report: &MatteReport, composes: &[Compose]) {
    let before = out.len();
    if report.rebuild_failed > 0 {
        let _ = writeln!(
            out,
            "# WARNING: matte runner rebuild failed {}",
            report.rebuild_failed
        );
    }
    if report.segmenter_panicked > 0 {
        let _ = writeln!(
            out,
            "# WARNING: the segmenter panicked {}",
            report.segmenter_panicked
        );
    }
    if report.compositor_build_failed > 0 {
        let _ = writeln!(
            out,
            "# WARNING: compositor build failed {}",
            report.compositor_build_failed
        );
    }
    if report.thread_panicked {
        out.push_str("# WARNING: the matte thread panicked\n");
    }
    if report.thread_left {
        out.push_str("# WARNING: the matte thread did not stop; its last run was left\n");
    }
    let panicked = composes
        .iter()
        .filter_map(|compose| compose.matte?.composite)
        .filter(|composite| *composite == Composited::Panicked)
        .count();
    if panicked > 0 {
        let _ = writeln!(out, "# WARNING: the composite panicked {panicked}");
    }
    if report.runs == 0 {
        out.push_str("# WARNING: no matte run was made\n");
    } else if report.errors >= report.runs {
        out.push_str("# WARNING: every matte run failed\n");
    }
    out.push_str(if out.len() > before {
        "# matte verdict: discard this run\n"
    } else {
        "# matte verdict: ok\n"
    });
}
