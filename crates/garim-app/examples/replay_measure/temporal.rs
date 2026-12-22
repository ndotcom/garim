// SPDX-License-Identifier: GPL-3.0-or-later
//! MEASUREMENT ONLY (a measuring branch, never merged): the matte's
//! temporal step measured in process, with `--background`.
//!
//! The product's matte thread hands each step's raw probabilities and alpha
//! to [`on_step`] (`garim_app::pipeline::matte_measure`), which copies them
//! into a buffer from a pool made before the run and sends it to a worker
//! thread; the worker computes the measures against the previous step and a
//! shadow: `smoothstep(0.10, 0.50)` of the same raw probabilities, unblurred
//! (`Step::today` is always `None` on main's chain, so no temporal blend is
//! applied to it). The shadow is NOT main's chain, which blurs first: it is
//! step 1's candidate A. Nothing is written to disk; numbers only are
//! printed, after the report: one `m` line per step, one `a` line per
//! composed frame, and `# temporal` summary lines.
//!
//! Measures (alpha 0.5 is 128 of 255; "alpha" is `Step::alpha`, main's
//! matte: the blur, then the smoothstep):
//! - trail: alpha >= 0.5 where raw p < 0.10;
//! - late: alpha < 0.5 where raw p > 0.90;
//! - motion, at rest (pixels whose raw p changed by less than 0.05: their
//!   count, the sum of |alpha change| and how many crossed alpha 0.5): only
//!   when `Step::today` is set, which main's chain never does: `-` and 0;
//! - holes, as draft #728 counted them: inside the shadow's person (its
//!   alpha >= 0.5) deeper than 15 px of 1280x720 (distance to the nearest
//!   pixel outside it, `> 15`), where this run's alpha < 0.75 (`<= 191` of
//!   255); counted at the matte's resolution and scaled by the 1280x720
//!   pixels one matte pixel covers (#728 counted after the upsampling: an
//!   approximation);
//! - took: the product's blur and smoothstep, microseconds;
//! - shadow: pixels where main's alpha differs from the shadow's: the blur's
//!   doing, so not zero.

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread;

use garim_app::pipeline::matte_measure::{self, Step};
use garim_core::FrameStamp;
use garim_vision::{SEGMENT_MAX_LEN, SegmenterKind};

use crate::{bounds, edge, step1};

/// Buffers in flight between the matte thread and the worker.
const POOL: usize = 64;
const OUT_WIDTH: f32 = 1280.0;
const OUT_HEIGHT: f32 = 720.0;

struct Copied {
    sequence: u64,
    time_us: u64,
    kind: SegmenterKind,
    today: Option<f32>,
    took_us: u64,
    p: Vec<f32>,
    alpha: Vec<u8>,
}

enum Work {
    Step(Box<Copied>),
    Finish(SyncSender<String>),
}

struct Channels {
    work: SyncSender<Work>,
    free: Mutex<Receiver<Box<Copied>>>,
    dropped: std::sync::atomic::AtomicU64,
    ages: Mutex<Vec<(u64, Option<u64>)>>,
}

static CHANNELS: OnceLock<Channels> = OnceLock::new();

/// Each detected frame's capture sequence and clip index (its corner tag),
/// in order.
static FRAMES: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// With the edge stills asked: every step of the asked kind, its sequence, raw
/// probabilities and matte, kept by the measuring thread.
static KEPT: Mutex<Vec<KeptStep>> = Mutex::new(Vec::new());

/// One kept step of the edge stills: its sequence, raw probabilities and
/// matte.
type KeptStep = (u64, Vec<f32>, Vec<u8>);

/// With step 1 asked: every step of the asked kind, kept by the measuring
/// thread and measured after the run.
static STEP1: Mutex<Vec<step1::Kept>> = Mutex::new(Vec::new());

/// Step 1's lines, after [`finish`]: one `s` line per kept step, then the
/// bounds' lines (`bounds.rs`), and the pair's and the gap stills' lines
/// when their directories were given. Empty without the asking variable.
///
/// # Panics
///
/// When the named pair (0.10, 0.50) differs from C on a step: the two are
/// one candidate made by one function, so a difference means the tool is
/// wrong and none of its numbers may be read; the message names the step.
pub(crate) fn step1_lines(paths: &[String]) -> String {
    let Some(asked) = step1::asked() else {
        return String::new();
    };
    let kept = STEP1.lock().unwrap_or_else(PoisonError::into_inner);
    let mut text = format!(
        "# step1: kind {:?}, kept steps {}\n",
        asked.kind,
        kept.len()
    );
    let (s_text, c_groups) = step1::s_lines(&kept, asked.kind);
    text.push_str(&s_text);
    let frames = FRAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let index_of = |sequence: u64| frames.iter().rev().find(|f| f.0 == sequence).map(|f| f.1);
    let bounds = bounds::bounds_lines(&kept, asked.kind, index_of);
    text.push_str(&bounds.text);
    text.push_str(&format!(
        "# step1 sequences with two clip indices: {}\n",
        sequences_with_two_indices(&frames)
    ));
    if let Some(sequence) = bounds::first_mismatch(&c_groups, &bounds.today) {
        panic!(
            "step1 self-check: the named pair (0.10, 0.50) differs from C at sequence {sequence}"
        );
    }
    let stills = (asked.stills_dir.as_deref(), asked.stills.as_deref());
    let stills_wanted = stills.0.is_some() && stills.1.is_some();
    let wanted = asked.pair_dir.is_some() || asked.gaps_dir.is_some() || stills_wanted;
    let background = match (&asked.background, wanted) {
        (Some(value), true) => match step1::Backdrop::read(value, edge::background) {
            Ok(background) => Some(background),
            Err(why) => {
                text.push_str(&format!("# step1: {why}\n"));
                None
            }
        },
        (None, true) => {
            text.push_str("# step1: no background named\n");
            None
        }
        _ => None,
    };
    let frame_of = |sequence: u64| {
        let index = frames.iter().rev().find(|f| f.0 == sequence)?.1;
        edge::capture_frame(paths.get(index as usize)?).ok()
    };
    let frame_at = |index: u32| edge::capture_frame(paths.get(index as usize)?).ok();
    if let Some(backdrop) = background {
        if let Some(dir) = &asked.pair_dir {
            match backdrop.picture("pair") {
                Ok(picture) => {
                    text.push_str(&step1::pair(&kept, asked.kind, dir, frame_of, picture));
                }
                Err(line) => text.push_str(&line),
            }
        }
        if let Some(dir) = &asked.gaps_dir {
            match backdrop.picture("gaps") {
                Ok(picture) => text.push_str(&step1::gap_stills(
                    &kept, asked.kind, dir, frame_of, picture,
                )),
                Err(line) => text.push_str(&line),
            }
        }
        text.push_str(&bounds::stills(
            &kept, asked.kind, stills, &backdrop, index_of, frame_at,
        ));
    }
    text
}

/// How many capture sequences `frames` notes with more than one clip
/// index. The bounds' lines take a sequence's last index; with none such,
/// that choice cannot matter. Expected 0: the detector sees each frame once.
pub(crate) fn sequences_with_two_indices(frames: &[(u64, u32)]) -> usize {
    let mut pairs = frames.to_vec();
    pairs.sort_unstable();
    pairs.dedup();
    pairs
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|same| same.len() > 1)
        .count()
}

/// Records frame `sequence` as clip frame `index` (`u32::MAX`: no tag read).
pub(crate) fn note_frame(sequence: u64, index: u32) {
    FRAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((sequence, index));
}

/// The edge stills of the step whose matte drew the sent frame the reader
/// saw last at or before the asked time (`edge.rs`), after [`finish`]: the
/// lines say which step and frame were taken and how many stills were
/// written. Empty without the asking variables.
pub(crate) fn edge_lines(report: &str, paths: &[String], start_at: usize) -> String {
    let Some(asked) = edge::asked() else {
        return String::new();
    };
    match edge_stills(&asked, report, paths, start_at) {
        Ok(lines) => lines,
        Err(why) => format!("# edge: {why}\n"),
    }
}

fn edge_stills(
    asked: &edge::Asked,
    report: &str,
    paths: &[String],
    start_at: usize,
) -> Result<String, String> {
    let (seen, frame) =
        edge::planned_frame_at(report, asked.at_ms).ok_or("no row at or before the time")?;
    let frames = FRAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let sequence_of = |index: u32| frames.iter().rev().find(|f| f.1 == index).map(|f| f.0);
    let index_of = |sequence: u64| frames.iter().rev().find(|f| f.0 == sequence).map(|f| f.1);
    let mut text = format!(
        "# edge: the send seen at {seen} ms (last at or before {} ms) was planned for clip frame {frame}\n",
        asked.at_ms
    );
    for index in frame.saturating_sub(1)..=frame + 1 {
        if let Some(sequence) = sequence_of(index) {
            text.push_str(&format!(
                "# edge: clip frame {index}: capture sequence {sequence}; index - start_at = {}\n",
                i64::from(index) - start_at as i64
            ));
        }
    }
    let frame_sequence = sequence_of(frame).ok_or("the planned frame was not detected")?;
    let channels = CHANNELS.get().ok_or("not started")?;
    let matte = channels
        .ages
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .rev()
        .find(|age| age.0 == frame_sequence)
        .ok_or("no matte record for the frame")?
        .1
        .ok_or("the frame was composed with no matte")?;
    let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let (_, p, alpha) = kept
        .iter()
        .find(|k| k.0 == matte)
        .ok_or("the matte's step was not kept (another kind?)")?;
    let matte_index = index_of(matte).ok_or("the matte's frame was not detected")?;
    text.push_str(&format!(
        "# edge: frame sequence {frame_sequence} drawn with the matte of sequence {matte} (clip frame {matte_index})\n"
    ));
    let path = paths
        .get(matte_index as usize)
        .ok_or("the matte's clip frame has no file")?;
    let capture = edge::capture_frame(path)?;
    let background = edge::background(&asked.background)?;
    let step = edge::Kept {
        probabilities: p,
        alpha,
    };
    let (planes, share) = edge::planes(&step, asked.kind).ok_or("the planes could not be made")?;
    let size = (asked.kind.width(), asked.kind.height());
    let (across, down) = edge::jitsi_steps(size);
    text.push_str(&format!(
        "# edge: kind {:?}, matte {}x{}; J's taps {across} texels apart across, {down} down\n",
        asked.kind, size.0, size.1
    ));
    let written = edge::write_stills(&asked.dir, &capture, &background, &planes)?;
    text.push_str(&format!(
        "# edge: share of matte pixels with A's alpha strictly between 0 and 255: {share:.4}\n\
         # edge: stills written: {written} of {}\n",
        edge::STILLS.len()
    ));
    for (n, (name, what)) in edge::STILLS.iter().enumerate() {
        text.push_str(&format!("# edge still {n:06}: {name}: {what}\n"));
    }
    Ok(text)
}

/// Starts the worker and sets the product's hooks; call once before the
/// pipeline starts.
pub(crate) fn start() {
    let (work_tx, work_rx) = sync_channel::<Work>(POOL + 1);
    let (free_tx, free_rx) = sync_channel::<Box<Copied>>(POOL);
    for _ in 0..POOL {
        let copied = Box::new(Copied {
            sequence: 0,
            time_us: 0,
            kind: SegmenterKind::Landscape,
            today: None,
            took_us: 0,
            p: vec![0.0; SEGMENT_MAX_LEN],
            alpha: vec![0; SEGMENT_MAX_LEN],
        });
        let _ = free_tx.send(copied);
    }
    let channels = Channels {
        work: work_tx,
        free: Mutex::new(free_rx),
        dropped: std::sync::atomic::AtomicU64::new(0),
        ages: Mutex::new(Vec::with_capacity(1 << 16)),
    };
    if CHANNELS.set(channels).is_err() {
        return;
    }
    let spawned = thread::Builder::new()
        .name("replay-temporal".to_owned())
        .spawn(move || worker(&work_rx, &free_tx));
    if spawned.is_ok() {
        matte_measure::set_hooks(on_step, on_age);
    }
}

fn on_step(step: &Step<'_>) {
    let Some(channels) = CHANNELS.get() else {
        return;
    };
    let free = channels.free.lock().unwrap_or_else(PoisonError::into_inner);
    let Ok(mut copied) = free.try_recv() else {
        drop(free);
        channels
            .dropped
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return;
    };
    drop(free);
    let length = step.probabilities.len().min(SEGMENT_MAX_LEN);
    copied.sequence = step.stamp.sequence();
    copied.time_us = micros(step.stamp);
    copied.kind = step.kind;
    copied.today = step.today;
    copied.took_us = u64::try_from(step.took.as_micros()).unwrap_or(u64::MAX);
    copied.p[..length].copy_from_slice(&step.probabilities[..length]);
    copied.alpha[..length].copy_from_slice(&step.alpha[..length]);
    let _ = channels.work.send(Work::Step(copied));
}

fn on_age(frame: FrameStamp, matte: Option<FrameStamp>) {
    if let Some(channels) = CHANNELS.get() {
        let mut ages = channels.ages.lock().unwrap_or_else(PoisonError::into_inner);
        ages.push((frame.sequence(), matte.map(FrameStamp::sequence)));
    }
}

/// Capture time in microseconds since the clock's origin, for ordering.
fn micros(stamp: FrameStamp) -> u64 {
    let since = stamp.time().as_duration();
    u64::try_from(since.as_micros()).unwrap_or(u64::MAX)
}

/// What the `m` lines and the edge stills mean on this branch, printed with
/// them: the hook's alpha is main's matte, made after the blur (it was
/// unblurred where the 12-18 tables were made); the step-1 `s` lines do not
/// read it (A, C and J are recomputed from raw p). The hook's clock runs
/// over the blur and the smoothstep. `Step::today` is never set, so the
/// columns made only when it is carry nothing.
const STEP_ALPHA_NOTE: &str = "# note: Step.alpha is main's alpha after the blur \
    (blur_probabilities, then smoothstep); on measure/matte-temporal it was unblurred: \
    the m lines and the edge stills' main plane read it, the step1 s lines do not; \
    the m lines' took_us includes the blur; Step.today is always None here, so the m \
    lines' reset is always 1, motion is -, rest_n, rest_dalpha_sum and rest_cross are 0, \
    and no o line is printed; the shadow is the unblurred smoothstep (0.10, 0.50), not \
    main's chain, so shadow_diff is not 0\n";

/// The lines measured so far, after the pipeline stopped: `m` lines, `a`
/// lines and the summary. Empty when [`start`] was not called.
pub(crate) fn finish() -> String {
    let Some(channels) = CHANNELS.get() else {
        return String::new();
    };
    let (tx, rx) = sync_channel(1);
    if channels.work.send(Work::Finish(tx)).is_err() {
        return "# temporal: the measuring thread ended\n".to_owned();
    }
    let mut text = rx.recv().unwrap_or_default();
    let ages = channels.ages.lock().unwrap_or_else(PoisonError::into_inner);
    let mut counts = [0u64; 4];
    for &(frame, matte) in ages.iter() {
        let age = matte.map(|matte| frame.saturating_sub(matte));
        text.push_str(&match age {
            Some(age) => format!("a\t{frame}\t{age}\n"),
            None => format!("a\t{frame}\tnone\n"),
        });
        let slot = match age {
            Some(0) => 0,
            Some(1) => 1,
            Some(_) => 2,
            None => 3,
        };
        counts[slot] += 1;
    }
    let config = matte_measure::config();
    text.push_str(STEP_ALPHA_NOTE);
    text.push_str(&format!(
        "# temporal ages: age0 {} age1 {} older {} none {}\n# temporal config (read, not \
         applied: main's chain has no temporal rule): {:?} bounds {:?}\n\
         # temporal dropped steps: {}\n",
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        config.rule,
        config.bounds,
        channels.dropped.load(std::sync::atomic::Ordering::Relaxed)
    ));
    text
}

/// The worker's state between steps.
struct State {
    previous: Option<(SegmenterKind, Vec<f32>, Vec<u8>)>,
    /// The raw p of the step before `previous` (for one-step holes).
    before: Option<(SegmenterKind, Vec<f32>)>,
    previous_seq: u64,
    /// `previous` was not a reset, so it continues from `before`.
    previous_continues: bool,
    shadow: Vec<f32>,
    shadow_alpha: Vec<u8>,
    inside: Vec<f32>,
    scratch: Vec<f32>,
    lines: String,
}

fn worker(work: &Receiver<Work>, free: &SyncSender<Box<Copied>>) {
    let edge_kind = edge::asked().map(|asked| asked.kind);
    let step1_kind = step1::asked().map(|asked| asked.kind);
    let mut state = State {
        previous: None,
        before: None,
        previous_seq: 0,
        previous_continues: false,
        shadow: vec![0.0; SEGMENT_MAX_LEN],
        shadow_alpha: vec![0; SEGMENT_MAX_LEN],
        inside: vec![0.0; SEGMENT_MAX_LEN],
        scratch: vec![0.0; SEGMENT_MAX_LEN],
        lines: String::from(
            "# temporal m columns: seq time_us kind reset motion trail late rest_n \
             rest_dalpha_sum rest_cross holes took_us shadow_diff shown_over_person_720p \
             old_place_covered_720p\n\
             # temporal o columns (the step before the next): seq one_step_holes_720p \
             one_step_specks_720p\n",
        ),
    };
    while let Ok(item) = work.recv() {
        match item {
            Work::Step(copied) => {
                // With step 1 asked, the steps are only kept here and
                // measured after the run, so the run stays light.
                if step1_kind.is_none() {
                    measure_step(&mut state, &copied);
                }
                if step1_kind == Some(copied.kind) {
                    let n = copied.kind.len();
                    STEP1
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(step1::Kept {
                            sequence: copied.sequence,
                            time_us: copied.time_us,
                            p: copied.p[..n].to_vec(),
                        });
                }
                if edge_kind == Some(copied.kind) {
                    let n = copied.kind.len();
                    KEPT.lock().unwrap_or_else(PoisonError::into_inner).push((
                        copied.sequence,
                        copied.p[..n].to_vec(),
                        copied.alpha[..n].to_vec(),
                    ));
                }
                let _ = free.send(copied);
            }
            Work::Finish(reply) => {
                let _ = reply.send(std::mem::take(&mut state.lines));
            }
        }
    }
}

fn measure_step(state: &mut State, c: &Copied) {
    let (width, height) = (c.kind.width(), c.kind.height());
    let n = width * height;
    let (p, alpha) = (&c.p[..n], &c.alpha[..n]);
    // The shadow on the same probabilities: with `today` never set on
    // main's chain, the copy of raw p, then the smoothstep, no blur.
    let shadow = &mut state.shadow[..n];
    match c.today {
        Some(kept)
            if state
                .previous
                .as_ref()
                .is_some_and(|(k, _, _)| *k == c.kind) =>
        {
            for (s, &v) in shadow.iter_mut().zip(p) {
                *s = (1.0 - kept) * v + kept * *s;
            }
        }
        _ => shadow.copy_from_slice(p),
    }
    let shadow_alpha = &mut state.shadow_alpha[..n];
    smoothstep_u8(shadow, shadow_alpha, (0.10, 0.50));
    let shadow_diff = alpha
        .iter()
        .zip(shadow_alpha.iter())
        .filter(|(a, b)| a != b)
        .count();
    let trail = p
        .iter()
        .zip(alpha)
        .filter(|&(&v, &a)| a >= 128 && v < 0.10)
        .count();
    let late = p
        .iter()
        .zip(alpha)
        .filter(|&(&v, &a)| a < 128 && v > 0.90)
        .count();
    // At the model's own 0.5: background shown over the person (p >= 0.5,
    // alpha < 0.5) and the person's old place still covered (p < 0.5,
    // alpha >= 0.5), in 1280x720 pixels.
    let scale = f64::from(OUT_WIDTH / width as f32 * (OUT_HEIGHT / height as f32));
    let shown_over_person = p
        .iter()
        .zip(alpha)
        .filter(|&(&v, &a)| v >= 0.5 && a < 128)
        .count() as f64
        * scale;
    let old_place_covered = p
        .iter()
        .zip(alpha)
        .filter(|&(&v, &a)| v < 0.5 && a >= 128)
        .count() as f64
        * scale;
    let (mut motion, mut rest_n, mut rest_sum, mut rest_cross) = (None, 0u64, 0f64, 0u64);
    if let Some((kind, prev_p, prev_a)) = &state.previous
        && *kind == c.kind
        && c.today.is_some()
    {
        let mut crossed = 0u64;
        for i in 0..n {
            if (p[i] >= 0.5) != (prev_p[i] >= 0.5) {
                crossed += 1;
            }
            if (p[i] - prev_p[i]).abs() < 0.05 {
                rest_n += 1;
                rest_sum += f64::from(alpha[i].abs_diff(prev_a[i])) / 255.0;
                if (alpha[i] >= 128) != (prev_a[i] >= 128) {
                    rest_cross += 1;
                }
            }
        }
        motion = Some(crossed);
    }
    let holes = holes(state, (width, height), alpha);
    let reset = u8::from(c.today.is_none());
    let kind = match c.kind {
        SegmenterKind::Landscape => "landscape",
        SegmenterKind::Multiclass => "multiclass",
    };
    let motion = motion.map_or_else(|| "-".to_owned(), |m| m.to_string());
    state.lines.push_str(&format!(
        "m\t{}\t{}\t{kind}\t{reset}\t{motion}\t{trail}\t{late}\t{rest_n}\t{rest_sum:.3}\t\
         {rest_cross}\t{holes:.0}\t{}\t{shadow_diff}\t{shown_over_person:.0}\t\
         {old_place_covered:.0}\n",
        c.sequence, c.time_us, c.took_us
    ));
    one_step_lines(state, c, p, scale);
    // Rotate: the previous step's p becomes the one before it.
    let (mut prev_p, mut prev_a) = match state.previous.take() {
        Some((kind, old_p, mut old_a)) => {
            let spare = match state.before.replace((kind, old_p)) {
                Some((_, mut spare)) => {
                    spare.clear();
                    spare
                }
                None => Vec::with_capacity(SEGMENT_MAX_LEN),
            };
            old_a.clear();
            (spare, old_a)
        }
        None => (
            Vec::with_capacity(SEGMENT_MAX_LEN),
            Vec::with_capacity(SEGMENT_MAX_LEN),
        ),
    };
    prev_p.extend_from_slice(p);
    prev_a.extend_from_slice(alpha);
    state.previous = Some((c.kind, prev_p, prev_a));
    state.previous_seq = c.sequence;
    state.previous_continues = c.today.is_some();
}

/// One-step holes and specks of the PREVIOUS step n, now that step n + 1
/// (`c`, raw `p`) is here, as an `o` line: alpha < 0.5 at n where raw
/// p ≥ 0.5 at n - 1 and n + 1, and alpha ≥ 0.5 at n where raw p < 0.5 at
/// both, in 1280x720 pixels. Only across three consecutive steps of one
/// kind with no reset between them.
fn one_step_lines(state: &mut State, c: &Copied, p: &[f32], scale: f64) {
    let (Some((kind_n, _, alpha_n)), Some((kind_b, p_before))) = (&state.previous, &state.before)
    else {
        return;
    };
    if c.today.is_none() || !state.previous_continues || *kind_n != c.kind || *kind_b != c.kind {
        return;
    }
    let (mut holes, mut specks) = (0u64, 0u64);
    for ((&a, &before), &after) in alpha_n.iter().zip(p_before).zip(p) {
        if before >= 0.5 && after >= 0.5 && a < 128 {
            holes += 1;
        } else if before < 0.5 && after < 0.5 && a >= 128 {
            specks += 1;
        }
    }
    state.lines.push_str(&format!(
        "o\t{}\t{:.0}\t{:.0}\n",
        state.previous_seq,
        holes as f64 * scale,
        specks as f64 * scale
    ));
}

/// The product's `matte_alpha`, written again here.
pub(crate) fn smoothstep_u8(state: &[f32], alpha: &mut [u8], (low, high): (f32, f32)) {
    for (a, &s) in alpha.iter_mut().zip(state) {
        *a = if s.is_nan() || s <= low {
            0
        } else if s >= high {
            255
        } else {
            let t = (s - low) / (high - low);
            (t * t * (3.0 - 2.0 * t) * 255.0).round() as u8
        };
    }
}

/// #728's holes for `alpha` against the shadow's person (the unblurred
/// smoothstep of raw p, not main's chain), scaled to 1280x720 pixels.
fn holes(state: &mut State, (width, height): (usize, usize), alpha: &[u8]) -> f64 {
    let n = width * height;
    let reference = &state.shadow_alpha[..n];
    let person = reference.iter().filter(|&&a| a >= 128).count();
    if person == 0 || person == n {
        return 0.0;
    }
    let (sx, sy) = (OUT_WIDTH / width as f32, OUT_HEIGHT / height as f32);
    let inside = &mut state.inside[..n];
    for (d, &a) in inside.iter_mut().zip(reference) {
        *d = if a >= 128 { f32::INFINITY } else { 0.0 };
    }
    squared_distance_2d(inside, (width, height), (sx, sy), &mut state.scratch);
    let count = inside
        .iter()
        .zip(alpha)
        .filter(|&(&d2, &a)| d2 > 15.0 * 15.0 && a <= 191)
        .count();
    count as f64 * f64::from(sx * sy)
}

/// Squared Euclidean distance to the nearest zero, in place, with pixel
/// spacings `(sx, sy)` (Felzenszwalb and Huttenlocher's two passes).
fn squared_distance_2d(
    f: &mut [f32],
    (width, height): (usize, usize),
    (sx, sy): (f32, f32),
    scratch: &mut [f32],
) {
    let mut line = vec![0.0f32; width.max(height)];
    for x in 0..width {
        for y in 0..height {
            line[y] = f[y * width + x];
        }
        distance_1d(&line[..height], sy, &mut scratch[..height]);
        for y in 0..height {
            f[y * width + x] = scratch[y];
        }
    }
    for y in 0..height {
        line[..width].copy_from_slice(&f[y * width..(y + 1) * width]);
        distance_1d(&line[..width], sx, &mut scratch[..width]);
        f[y * width..(y + 1) * width].copy_from_slice(&scratch[..width]);
    }
}

/// One dimension: `out[q] = min_p f[p] + ((q - p) s)^2`.
fn distance_1d(f: &[f32], s: f32, out: &mut [f32]) {
    let n = f.len();
    let mut v = vec![0usize; n];
    let mut z = vec![0f32; n + 1];
    let mut k = 0usize;
    let pos = |q: usize| q as f32 * s;
    let Some(first) = f.iter().position(|v| v.is_finite()) else {
        out.fill(f32::INFINITY);
        return;
    };
    v[0] = first;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in first + 1..n {
        if !f[q].is_finite() {
            continue;
        }
        loop {
            let vk = v[k];
            let cross = ((f[q] + pos(q) * pos(q)) - (f[vk] + pos(vk) * pos(vk)))
                / (2.0 * (pos(q) - pos(vk)));
            if cross <= z[k] && k > 0 {
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = cross;
                z[k + 1] = f32::INFINITY;
                break;
            }
        }
    }
    let mut k = 0;
    for (q, o) in out.iter_mut().enumerate() {
        while z[k + 1] < pos(q) {
            k += 1;
        }
        let d = pos(q) - pos(v[k]);
        *o = d * d + f[v[k]];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sequence 1 noted twice as one frame counts not; 2 as frames 6 and 7
    /// counts once; 3 as 8, 9 and 10 counts once; 4 noted once not: 2.
    #[test]
    fn sequences_noted_with_two_clip_indices_are_counted_once_each() {
        let frames = [
            (3, 10),
            (1, 5),
            (2, 6),
            (1, 5),
            (3, 8),
            (2, 7),
            (4, 1),
            (3, 9),
        ];
        assert_eq!(sequences_with_two_indices(&frames), 2);
        assert_eq!(sequences_with_two_indices(&[]), 0);
    }

    #[test]
    fn the_distance_is_to_the_nearest_zero() {
        let inf = f32::INFINITY;
        let f = [0.0, inf, inf, inf, 0.0, inf];
        let mut out = [0.0; 6];
        distance_1d(&f, 2.0, &mut out);
        assert_eq!(out, [0.0, 4.0, 16.0, 4.0, 0.0, 4.0]);
    }

    #[test]
    fn the_uncertainty_is_one_in_the_middle_and_zero_at_the_ends() {
        assert!((matte_measure::uncertainty(0.5) - 1.0).abs() < 1e-6);
        assert_eq!(matte_measure::uncertainty(0.0), 0.0);
        assert_eq!(matte_measure::uncertainty(1.0), 0.0);
        assert!(matte_measure::uncertainty(0.9) < matte_measure::uncertainty(0.7));
    }

    use matte_measure::{entropy_squared as u, entropy2_step as step};

    #[test]
    fn the_squared_entropy_is_pinned_where_it_matters() {
        // H(0.1) = 0.46900 bits, H(0.02) = 0.14144 bits.
        assert!((u(0.5) - 1.0).abs() < 1e-6);
        assert!((u(0.1) - 0.21996).abs() < 1e-4, "{}", u(0.1));
        assert!((u(0.02) - 0.020005).abs() < 1e-5, "{}", u(0.02));
        assert_eq!((u(0.0), u(1.0)), (0.0, 0.0));
        // Told apart from the first measurement's 1 - (1 - H)^2 (0.72 at 0.1).
        assert!((matte_measure::uncertainty(0.1) - 0.718).abs() < 1e-3);
    }

    #[test]
    fn the_squared_entropy_is_symmetric() {
        for p in [0.01f32, 0.1, 0.25, 0.4, 0.49] {
            assert!((u(p) - u(1.0 - p)).abs() < 1e-5, "{p}");
        }
    }

    #[test]
    fn one_step_over_two_periods_is_two_steps_at_a_steady_p() {
        for (p, s, r) in [(0.3f32, 0.9f32, 0.7f32), (0.6, 0.1, 0.9), (0.5, 0.0, 0.5)] {
            let twice = step(p, step(p, s, r, 1.0), r, 1.0);
            assert!((twice - step(p, s, r, 2.0)).abs() < 1e-6, "{p} {s} {r}");
        }
    }

    #[test]
    fn p_outside_the_unit_range_or_nan_keeps_the_state_in_it() {
        // Clamped to 1 and 0: certain, so the state takes p; NaN reads as 0.
        assert_eq!(step(1.2, 0.5, 0.9, 1.0), 1.0);
        assert_eq!(step(-0.3, 0.5, 0.9, 1.0), 0.0);
        assert_eq!(step(f32::NAN, 0.5, 0.9, 1.0), 0.0);
        assert_eq!(u(f32::NAN), 0.0);
        for p in [-1.0f32, 0.2, 0.5, 0.8, 2.0, f32::NAN] {
            for previous in [0.0f32, 0.5, 1.0] {
                let s = step(p, previous, 0.9, 1.0);
                assert!((0.0..=1.0).contains(&s), "{p} {previous}: {s}");
            }
        }
    }

    #[test]
    fn the_variables_parse_and_fall_back_to_today() {
        assert_eq!(
            matte_measure::parse(Some("entropy2:0.7"), None).rule,
            matte_measure::Rule::Entropy2(0.7)
        );
        let today = matte_measure::parse(None, None);
        assert_eq!(today.bounds, (0.10, 0.50));
        assert_eq!(
            matte_measure::parse(Some("none"), None).rule,
            matte_measure::Rule::None
        );
        assert_eq!(
            matte_measure::parse(Some("uncertain:0.7"), None).rule,
            matte_measure::Rule::Uncertain(0.7)
        );
        assert_eq!(matte_measure::parse(Some("bogus"), None).rule, today.rule);
        assert_eq!(
            matte_measure::parse(None, Some("0.5,0.75")).bounds,
            (0.5, 0.75)
        );
        match matte_measure::parse(Some("ema:0.15"), None).rule {
            matte_measure::Rule::Ema { kept, exponent } => {
                assert_eq!(kept, 0.15);
                // 0.75^exponent == 0.15
                assert!((0.75f32.powf(exponent) - 0.15).abs() < 1e-5);
            }
            other => panic!("{other:?}"),
        }
    }
}
