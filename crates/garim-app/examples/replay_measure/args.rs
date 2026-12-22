// SPDX-License-Identifier: GPL-3.0-or-later
//! The command line, checked, and the frame list and times it names.
//! Modelled on `garim-vision`'s `gate_dump`, so frames exported for it can
//! be replayed here.

use std::fmt;
use std::num::NonZeroU32;
use std::time::Duration;

use garim_app::settings::FaceLost;
use garim_core::{FrameSize, Recovery};
use garim_render::{BackgroundEffect, MaskKind};
use garim_vision::SegmenterKind;

use crate::Failure;
use crate::delay::{Delay, Delays, MOST_JITTER};
use crate::fault::{Fault, FaultPlan};

/// The pipeline's frame size, as `WIDTH` and `HEIGHT` in
/// `crates/garim-app/src/source.rs` fix it. The capture crops and never
/// scales, so a frame of any other size would make every frame a capture
/// error and the whole run neutral.
pub(crate) const WIDTH: u32 = 1280;
/// See [`WIDTH`].
pub(crate) const HEIGHT: u32 = 720;

/// The tag holds a clip frame's index in 16 bits.
const MOST_FRAMES: usize = u16::MAX as usize;

/// How frame times are given.
#[derive(Debug, PartialEq)]
pub(crate) enum Clock {
    Fps(f64),
    Times(String),
}

/// One run's arguments, checked.
#[derive(Debug, PartialEq)]
pub(crate) struct Options {
    pub(crate) library: String,
    pub(crate) model: String,
    pub(crate) landmarks: String,
    pub(crate) size: FrameSize,
    pub(crate) clock: Clock,
    /// Frame paths given on the command line, or empty with `list`.
    pub(crate) paths: Vec<String>,
    pub(crate) list: Option<String>,
    /// The clip frame delivered first.
    pub(crate) start_at: usize,
    pub(crate) face_lost: FaceLost,
    /// `--frames`: print the frame section after the rows.
    pub(crate) frames: bool,
    /// The delays slept in the wrappers; all zero unless asked.
    pub(crate) delays: Delays,
    /// The faults injected in the wrappers; empty unless asked.
    pub(crate) faults: FaultPlan,
    /// `--export-dir` and `--export-max-frames`; `None` unless both given.
    pub(crate) export: Option<ExportAsk>,
    /// How frames are fed: at their recorded times, or in lockstep.
    pub(crate) mode: Mode,
    /// `--matte` and its three companions; `None` unless `--matte` given.
    pub(crate) matte: Option<MatteAsk>,
    /// `--background` and `--segmenter`; `None` unless both given.
    pub(crate) background: Option<BackgroundAsk>,
    /// `--mask-kind`: the mask shape the run's gate tests and its cover
    /// draws; the dental one unless asked.
    pub(crate) mask_kind: MaskKind,
}

/// What `--background` and `--segmenter` asked: the product's background
/// effect with the product's segmenter factory over the model given. Its
/// `Debug` leaves the model's path out, as [`MatteAsk`]'s does.
#[derive(PartialEq)]
pub(crate) struct BackgroundAsk {
    pub(crate) effect: BackgroundEffect,
    /// The segmenter's model file as given; read by the product's factory
    /// at each build, checked against the bundled model's digest.
    pub(crate) segmenter: String,
    /// `--multiclass`: the multiclass model's file as given; the run then
    /// starts at that model, built by the product's factory (CoreML where
    /// the library has it), and falls back to `segmenter`'s as the product
    /// does.
    pub(crate) multiclass: Option<String>,
}

impl fmt::Debug for BackgroundAsk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackgroundAsk")
            .field("effect", &self.effect)
            .finish_non_exhaustive()
    }
}

/// Both background flags or neither, with an effect of blur or image; never
/// with a matte flag (that measures another segmenter, beside the product's
/// cover) nor in lockstep (the matte runs on its own thread, so which
/// frame finds a matte depends on real time, as `--matte-thread own`'s
/// results do). `matte_given` is whether any matte flag was given.
fn background_ask(
    (effect, segmenter, multiclass): (Option<String>, Option<String>, Option<String>),
    matte_given: bool,
    lockstep: bool,
) -> Result<Option<BackgroundAsk>, String> {
    if effect.is_none() && segmenter.is_none() && multiclass.is_none() {
        return Ok(None);
    }
    if matte_given {
        return Err(
            "--background and --segmenter cannot be used with --matte, --matte-every, \
             --matte-thread or --composite: they run another segmenter"
                .to_owned(),
        );
    }
    if lockstep {
        return Err(
            "--background and --segmenter cannot run with --lockstep: their results depend on \
             real time"
                .to_owned(),
        );
    }
    if multiclass.is_some() {
        if effect.is_none() {
            return Err("--multiclass needs --background".to_owned());
        }
        if segmenter.is_none() {
            return Err("--multiclass needs --segmenter".to_owned());
        }
    }
    let (effect, segmenter) = match (effect, segmenter) {
        (Some(effect), Some(segmenter)) => (effect, segmenter),
        (Some(_), None) => return Err("--background needs --segmenter".to_owned()),
        (None, _) => return Err("--segmenter needs --background".to_owned()),
    };
    let effect = match effect.as_str() {
        "blur" => BackgroundEffect::Blur,
        "image" => BackgroundEffect::Picture,
        word => return Err(format!("--background must be blur or image, not {word:?}")),
    };
    Ok(Some(BackgroundAsk {
        effect,
        segmenter,
        multiclass,
    }))
}

/// What `--matte`, `--matte-every`, `--matte-thread` and `--composite`
/// asked. Its `Debug` leaves the model's path out, as [`ExportAsk`]'s does:
/// a path can carry a person's name, and `Options` is printed by tests.
#[derive(Clone, PartialEq)]
pub(crate) struct MatteAsk {
    /// The segmenter's model file as given; read once before the run.
    pub(crate) model: String,
    /// Segment on detect calls 0, n, 2n, ...
    pub(crate) every: NonZeroU32,
    pub(crate) thread: MatteThread,
    /// `--composite blur`: blend a whole-frame blur under the cover by the
    /// matte.
    pub(crate) composite: bool,
    /// `--segmenter-kind`: which model's sizes the `--matte` model has.
    pub(crate) kind: SegmenterKind,
}

impl fmt::Debug for MatteAsk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MatteAsk")
            .field("every", &self.every)
            .field("thread", &self.thread)
            .field("composite", &self.composite)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Where the matte model runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MatteThread {
    /// Inside the detector wrapper, on the pipeline's inference thread.
    Inference,
    /// On the tool's own `replay-matte` thread; the detector wrapper only
    /// downscales and posts.
    Own,
}

/// The words of the matte flags, before they are checked.
#[derive(Default)]
struct MatteWords {
    model: Option<String>,
    every: Option<String>,
    thread: Option<String>,
    composite: Option<String>,
    kind: Option<String>,
}

impl MatteWords {
    /// The slot of `flag`, if it is a matte flag.
    fn slot(&mut self, flag: &str) -> Option<&mut Option<String>> {
        Some(match flag {
            "--matte" => &mut self.model,
            "--matte-every" => &mut self.every,
            "--matte-thread" => &mut self.thread,
            "--composite" => &mut self.composite,
            "--segmenter-kind" => &mut self.kind,
            _ => return None,
        })
    }

    /// The companions need `--matte`; the own thread is refused in
    /// lockstep, whose results promise no real time.
    fn ask(self, lockstep: bool) -> Result<Option<MatteAsk>, String> {
        let Some(model) = self.model else {
            let given = [
                (self.every.is_some(), "--matte-every"),
                (self.thread.is_some(), "--matte-thread"),
                (self.composite.is_some(), "--composite"),
                (self.kind.is_some(), "--segmenter-kind"),
            ];
            return match given.iter().find(|(given, _)| *given) {
                Some((_, flag)) => Err(format!("{flag} needs --matte")),
                None => Ok(None),
            };
        };
        let every = self.every.map_or(Ok(NonZeroU32::MIN), |word| {
            word.parse()
                .map_err(|_| "--matte-every must be a whole number of at least 1".to_owned())
        })?;
        let thread = match self.thread.as_deref() {
            None | Some("inference") => MatteThread::Inference,
            Some("own") if lockstep => {
                return Err(
                    "--matte-thread own cannot run in lockstep: its results depend on real time"
                        .to_owned(),
                );
            }
            Some("own") => MatteThread::Own,
            Some(word) => {
                return Err(format!(
                    "--matte-thread must be inference or own, not {word:?}"
                ));
            }
        };
        let composite = match self.composite.as_deref() {
            None => false,
            Some("blur") => true,
            Some(word) => return Err(format!("--composite must be blur, not {word:?}")),
        };
        let kind = match self.kind.as_deref() {
            None | Some("landscape") => SegmenterKind::Landscape,
            Some("multiclass") => SegmenterKind::Multiclass,
            Some(word) => {
                return Err(format!(
                    "--segmenter-kind must be landscape or multiclass, not {word:?}"
                ));
            }
        };
        Ok(Some(MatteAsk {
            model,
            every,
            thread,
            composite,
            kind,
        }))
    }
}

/// How the feeder hands frames to the pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    /// At each frame's recorded time on the real capture clock: what a
    /// given machine does.
    #[default]
    Paced,
    /// `--lockstep`: each frame stamped with its recorded time on a clock
    /// the tool drives, the next one only once the frame before is
    /// finished: the rule on every frame.
    Lockstep,
}

/// What `--export-dir` and `--export-max-frames` asked. Its `Debug` prints
/// the limit only: a directory's name can carry a person's name, and
/// `Options` is printed by tests.
#[derive(PartialEq)]
pub(crate) struct ExportAsk {
    /// The directory as given; only `export::checked_dir` reads it.
    pub(crate) dir: String,
    /// Sends numbered below this are written.
    pub(crate) max_frames: u64,
}

impl fmt::Debug for ExportAsk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportAsk")
            .field("max_frames", &self.max_frames)
            .finish_non_exhaustive()
    }
}

/// Every word that starts with `--export` and is not one of the two flags
/// gets this, with nothing of the word echoed: such a word is most likely a
/// flag glued to its directory (`--export-dir=/home/...`).
pub(crate) const EXPORT_UNKNOWN: &str = "an option starting with --export is not known: the flags are \
                              --export-dir <directory> and --export-max-frames <n>, each with \
                              its value as the next argument";

/// Both export flags or neither; a directory that is not empty text; a
/// limit of at least 1. The limit's value is not echoed: it may be a
/// directory given in the wrong place.
fn export_ask(dir: Option<String>, max: Option<String>) -> Result<Option<ExportAsk>, String> {
    let (dir, max) = match (dir, max) {
        (None, None) => return Ok(None),
        (Some(_), None) => return Err("--export-dir needs --export-max-frames".to_owned()),
        (None, Some(_)) => return Err("--export-max-frames needs --export-dir".to_owned()),
        (Some(dir), Some(max)) => (dir, max),
    };
    if dir.is_empty() {
        return Err("--export-dir needs a directory".to_owned());
    }
    let max_frames = max
        .parse::<u64>()
        .ok()
        .filter(|&max| max >= 1)
        .ok_or_else(|| "--export-max-frames must be a whole number of at least 1".to_owned())?;
    Ok(Some(ExportAsk { dir, max_frames }))
}

/// An unknown option, echoed only up to its first `=`. GNU getopt echoes
/// the whole word; the cut is a privacy choice, since the part after `=`
/// is a value and may be a path.
fn unknown_option(word: &str) -> String {
    if word.starts_with("--export") {
        return EXPORT_UNKNOWN.to_owned();
    }
    let name = word.split_once('=').map_or(word, |(name, _)| name);
    format!("unknown option {name:?}")
}

/// The words of the delay flags, before they are checked.
#[derive(Default)]
struct DelayWords {
    detect: Option<String>,
    detect_jitter: Option<String>,
    landmarks: Option<String>,
    landmarks_jitter: Option<String>,
    cover: Option<String>,
    cover_jitter: Option<String>,
    seed: Option<String>,
}

impl DelayWords {
    /// The slot of `flag`, if it is a delay flag.
    fn slot(&mut self, flag: &str) -> Option<&mut Option<String>> {
        Some(match flag {
            "--detect-delay" => &mut self.detect,
            "--detect-jitter" => &mut self.detect_jitter,
            "--landmark-delay" => &mut self.landmarks,
            "--landmark-jitter" => &mut self.landmarks_jitter,
            "--cover-delay" => &mut self.cover,
            "--cover-jitter" => &mut self.cover_jitter,
            "--seed" => &mut self.seed,
            _ => return None,
        })
    }

    fn delays(self) -> Result<Delays, String> {
        let seed = self.seed.map_or(Ok(0), |word| {
            word.parse()
                .map_err(|_| format!("--seed must be a whole number, not {word:?}"))
        })?;
        Ok(Delays {
            detect: delay(self.detect, self.detect_jitter, "--detect")?,
            landmarks: delay(self.landmarks, self.landmarks_jitter, "--landmark")?,
            cover: delay(self.cover, self.cover_jitter, "--cover")?,
            seed,
        })
    }
}

/// The words of the fault flags, before they are checked.
#[derive(Default)]
struct FaultWords {
    detect_errors: Option<String>,
    detect_panics: Option<String>,
    landmark_errors: Option<String>,
    landmark_panics: Option<String>,
    cover_errors: Option<String>,
}

impl FaultWords {
    /// The slot of `flag`, if it is a fault flag.
    fn slot(&mut self, flag: &str) -> Option<&mut Option<String>> {
        Some(match flag {
            "--detect-error-at" => &mut self.detect_errors,
            "--detect-panic-at" => &mut self.detect_panics,
            "--landmark-error-at" => &mut self.landmark_errors,
            "--landmark-panic-at" => &mut self.landmark_panics,
            "--cover-error-at" => &mut self.cover_errors,
            _ => return None,
        })
    }

    fn plan(self) -> Result<FaultPlan, String> {
        let cover = fault_list(self.cover_errors, "--cover-error-at", false)?;
        Ok(FaultPlan {
            detect: stage_faults(self.detect_errors, self.detect_panics, "--detect")?,
            landmarks: stage_faults(self.landmark_errors, self.landmark_panics, "--landmark")?,
            cover: cover.into_iter().map(|(frame, _)| frame).collect(),
        })
    }
}

/// One stage's errors and panics, sorted by frame; a frame named by both
/// is refused, since one call cannot both return and panic.
fn stage_faults(
    errors: Option<String>,
    panics: Option<String>,
    stage: &str,
) -> Result<Vec<(u16, Fault)>, String> {
    let errors = fault_list(errors, &format!("{stage}-error-at"), true)?;
    let panics = fault_list(panics, &format!("{stage}-panic-at"), false)?;
    let mut faults: Vec<(u16, Fault)> = errors
        .into_iter()
        .map(|(frame, recovery)| (frame, Fault::Error(recovery)))
        .chain(panics.into_iter().map(|(frame, _)| (frame, Fault::Panic)))
        .collect();
    faults.sort_unstable_by_key(|&(frame, _)| frame);
    if let Some(pair) = faults.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        return Err(format!(
            "frame {} is named by both {stage}-error-at and {stage}-panic-at",
            pair[0].0
        ));
    }
    Ok(faults)
}

/// A comma-separated list of clip frame numbers, sorted, each once; with
/// `recoveries`, an entry may end in `:retry` (the default) or `:restart`.
fn fault_list(
    word: Option<String>,
    flag: &str,
    recoveries: bool,
) -> Result<Vec<(u16, Recovery)>, String> {
    let Some(word) = word else {
        return Ok(Vec::new());
    };
    let mut faults = word
        .split(',')
        .map(|entry| fault_entry(entry, flag, recoveries))
        .collect::<Result<Vec<_>, _>>()?;
    faults.sort_unstable_by_key(|&(frame, _)| frame);
    if let Some(pair) = faults.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        return Err(format!("{flag} names frame {} twice", pair[0].0));
    }
    Ok(faults)
}

/// `<frame>`, or with `recoveries` `<frame>:retry` or `<frame>:restart`.
fn fault_entry(entry: &str, flag: &str, recoveries: bool) -> Result<(u16, Recovery), String> {
    let (frame, recovery) = match entry.split_once(':') {
        None => (entry, Recovery::Retry),
        Some((frame, "retry")) if recoveries => (frame, Recovery::Retry),
        Some((frame, "restart")) if recoveries => (frame, Recovery::Restart),
        Some(_) if recoveries => {
            return Err(format!(
                "{flag}: an entry is <frame>, <frame>:retry or <frame>:restart, not {entry:?}"
            ));
        }
        Some(_) => return Err(format!("{flag}: an entry is a frame number, not {entry:?}")),
    };
    let frame = frame
        .parse()
        .map_err(|_| format!("{flag}: {frame:?} is not a frame number"))?;
    Ok((frame, recovery))
}

/// Every fault names a replayed frame: at or after `start_at`, before the
/// clip's end.
pub(crate) fn check_faults(plan: &FaultPlan, frames: usize, start_at: usize) -> Result<(), String> {
    let named = plan
        .detect
        .iter()
        .chain(&plan.landmarks)
        .map(|&(frame, _)| frame)
        .chain(plan.cover.iter().copied());
    for frame in named {
        let at = usize::from(frame);
        if at >= frames || at < start_at {
            return Err(format!(
                "a fault names frame {frame}, outside the replayed frames {start_at} to {}",
                frames.saturating_sub(1)
            ));
        }
    }
    Ok(())
}

/// Whole milliseconds that fit 32 bits.
fn millis(word: Option<String>, flag: &str) -> Result<Duration, String> {
    word.map_or(Ok(Duration::ZERO), |word| {
        word.parse::<u32>()
            .map(|ms| Duration::from_millis(u64::from(ms)))
            .map_err(|_| format!("{flag} must be whole milliseconds, not {word:?}"))
    })
}

/// One stage's delay and jitter; a jitter above [`MOST_JITTER`] is refused,
/// so the bias of its draw stays below 2^-40 (`delay.rs`).
fn delay(base: Option<String>, jitter: Option<String>, stage: &str) -> Result<Delay, String> {
    let jitter_flag = format!("{stage}-jitter");
    let jitter = millis(jitter, &jitter_flag)?;
    if jitter > MOST_JITTER {
        return Err(format!("{jitter_flag} must be at most 10000 ms"));
    }
    Ok(Delay {
        base: millis(base, &format!("{stage}-delay"))?,
        jitter,
    })
}

/// Stores `value` in `slot`, refusing a flag given twice.
fn once(slot: &mut Option<String>, value: &str, flag: &str) -> Result<(), String> {
    if slot.replace(value.to_owned()).is_some() {
        return Err(format!("{flag} is given twice"));
    }
    Ok(())
}

/// MEASURING BRANCH, never merged: `--halo-stills <directory>` taken out
/// of the words, so the rest parse as before: the directory the halo
/// module writes its stills into (checked by `export::checked_dir` before
/// the run). Refused when given twice or without a non-empty value.
pub(crate) fn halo_stills(args: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let (mut rest, mut dir) = (Vec::with_capacity(args.len()), None);
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if word != "--halo-stills" {
            rest.push(word.clone());
            continue;
        }
        match words.next() {
            Some(value) if !value.is_empty() => once(&mut dir, value, word)?,
            _ => return Err("--halo-stills needs a directory".to_owned()),
        }
    }
    Ok((rest, dir))
}

/// The arguments after the program name, checked; no file is read.
pub(crate) fn parse_args(args: &[String]) -> Result<Options, String> {
    let [
        mut library,
        mut model,
        mut landmarks,
        mut size,
        mut fps,
        mut times,
        mut list,
    ] = [const { None }; 7];
    let [mut start_at, mut face_lost, mut mask_kind] = [const { None }; 3];
    let [mut export_dir, mut export_max] = [const { None }; 2];
    let [mut background, mut segmenter, mut multiclass] = [const { None }; 3];
    let mut paths = Vec::new();
    let [mut frame_section, mut lockstep] = [false; 2];
    let mut delay_words = DelayWords::default();
    let mut fault_words = FaultWords::default();
    let mut matte_words = MatteWords::default();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let slot = match word.as_str() {
            // The flags without a value: the word after one is read anew.
            "--frames" | "--lockstep" => {
                let flag = if word == "--frames" {
                    &mut frame_section
                } else {
                    &mut lockstep
                };
                if std::mem::replace(flag, true) {
                    return Err(format!("{word} is given twice"));
                }
                continue;
            }
            "--onnxruntime" => &mut library,
            "--model" => &mut model,
            "--landmarks" => &mut landmarks,
            "--size" => &mut size,
            "--fps" => &mut fps,
            "--times" => &mut times,
            "--list" => &mut list,
            "--start-at" => &mut start_at,
            "--face-lost" => &mut face_lost,
            "--mask-kind" => &mut mask_kind,
            "--export-dir" => &mut export_dir,
            "--export-max-frames" => &mut export_max,
            "--background" => &mut background,
            "--segmenter" => &mut segmenter,
            "--multiclass" => &mut multiclass,
            word => match delay_words
                .slot(word)
                .or(fault_words.slot(word))
                .or(matte_words.slot(word))
            {
                Some(slot) => slot,
                None if word.starts_with("--") => return Err(unknown_option(word)),
                None => {
                    check_frame_path(word)?;
                    paths.push(word.to_owned());
                    continue;
                }
            },
        };
        let value = words
            .next()
            .ok_or_else(|| format!("{word} needs a value"))?;
        once(slot, value, word)?;
    }
    let matte_given = [
        &matte_words.model,
        &matte_words.every,
        &matte_words.thread,
        &matte_words.composite,
        &matte_words.kind,
    ]
    .iter()
    .any(|word| word.is_some());
    let background = background_ask((background, segmenter, multiclass), matte_given, lockstep)?;
    let matte = matte_words.ask(lockstep)?;
    // Checked where the export is read: nothing this tool composites may
    // reach disk, so the pair is refused whichever export flag is given.
    if matte.as_ref().is_some_and(|ask| ask.composite)
        && (export_dir.is_some() || export_max.is_some())
    {
        return Err("--composite cannot be exported: its picture is not the product's".to_owned());
    }
    let missing = |flag: &str| format!("{flag} is required");
    Ok(Options {
        library: library.ok_or_else(|| missing("--onnxruntime"))?,
        model: model.ok_or_else(|| missing("--model"))?,
        landmarks: landmarks.ok_or_else(|| missing("--landmarks"))?,
        size: parse_size(&size.ok_or_else(|| missing("--size"))?)?,
        clock: clock(fps, times)?,
        list: frames(&paths, list)?,
        paths,
        start_at: start_at.map_or(Ok(0), |word| parse_start_at(&word))?,
        face_lost: face_lost.map_or(Ok(FaceLost::Blur), |word| parse_face_lost(&word))?,
        frames: frame_section,
        delays: delay_words.delays()?,
        faults: fault_words.plan()?,
        export: export_ask(export_dir, export_max)?,
        mode: if lockstep {
            Mode::Lockstep
        } else {
            Mode::Paced
        },
        matte,
        background,
        mask_kind: mask_kind.map_or(Ok(MaskKind::Dental), |word| parse_mask_kind(&word))?,
    })
}

/// Exactly one of `--fps` (finite, above 0) and `--times`.
fn clock(fps: Option<String>, times: Option<String>) -> Result<Clock, String> {
    match (fps, times) {
        (Some(fps), None) => match fps.parse::<f64>() {
            Ok(fps) if fps.is_finite() && fps > 0.0 => Ok(Clock::Fps(fps)),
            _ => Err(format!("--fps must be a number above 0, not {fps:?}")),
        },
        (None, Some(times)) => Ok(Clock::Times(times)),
        _ => Err("give exactly one of --fps and --times".to_owned()),
    }
}

/// Frame paths or `--list`, not both and not neither.
fn frames(paths: &[String], list: Option<String>) -> Result<Option<String>, String> {
    match (paths.is_empty(), list) {
        (true, Some(list)) => Ok(Some(list)),
        (false, None) => Ok(None),
        (false, Some(_)) => Err("give frame paths or --list, not both".to_owned()),
        (true, None) => Err("no frame given".to_owned()),
    }
}

/// A path holds no control character, so no line reader splits it.
fn check_frame_path(path: &str) -> Result<(), String> {
    if path.contains(char::is_control) {
        return Err(format!("a frame path holds a control character: {path:?}"));
    }
    Ok(())
}

/// `1280x720`, the pipeline's size, and nothing else.
fn parse_size(word: &str) -> Result<FrameSize, String> {
    let refused = || format!("--size must be the pipeline's size, {WIDTH}x{HEIGHT}, not {word:?}");
    if word != format!("{WIDTH}x{HEIGHT}") {
        return Err(refused());
    }
    FrameSize::new(WIDTH, HEIGHT).map_err(|_| refused())
}

fn parse_start_at(word: &str) -> Result<usize, String> {
    word.parse()
        .map_err(|_| format!("--start-at must be a frame index, not {word:?}"))
}

fn parse_face_lost(word: &str) -> Result<FaceLost, String> {
    match word {
        "blur" => Ok(FaceLost::Blur),
        "freeze" => Ok(FaceLost::Freeze),
        "cover" => Ok(FaceLost::Cover),
        "show" => Ok(FaceLost::AsIs),
        _ => Err(format!(
            "--face-lost must be blur, freeze, cover or show, not {word:?}"
        )),
    }
}

fn parse_mask_kind(word: &str) -> Result<MaskKind, String> {
    match word {
        "dental" => Ok(MaskKind::Dental),
        "three-panel" => Ok(MaskKind::ThreePanel),
        _ => Err(format!(
            "--mask-kind must be dental or three-panel, not {word:?}"
        )),
    }
}

/// A clip the tag can number, with `start_at` inside it.
pub(crate) fn check_clip(frames: usize, start_at: usize) -> Result<(), String> {
    if frames > MOST_FRAMES {
        return Err(format!(
            "{frames} frames; the tag numbers at most {MOST_FRAMES}"
        ));
    }
    if start_at >= frames {
        return Err(format!(
            "--start-at {start_at} is beyond the clip's {frames} frames"
        ));
    }
    Ok(())
}

/// A frame file holds exactly one 1280x720 BGRA frame.
pub(crate) fn check_frame_length(length: u64) -> Result<(), String> {
    let frame = u64::from(WIDTH) * u64::from(HEIGHT) * 4;
    if length != frame {
        return Err(format!(
            "a frame file holds {length} bytes, not {frame} ({WIDTH}x{HEIGHT} BGRA)"
        ));
    }
    Ok(())
}

/// The frame paths and each frame's time, strictly increasing; every frame
/// file has a frame's length and the clip passes [`check_clip`].
pub(crate) fn paths_and_times(options: &Options) -> Result<(Vec<String>, Vec<Duration>), Failure> {
    let read = |path: &str, what: &str| {
        std::fs::read_to_string(path)
            .map_err(|error| Failure::Setup(format!("cannot read {what} {path}: {error}")))
    };
    let paths = match &options.list {
        None => options.paths.clone(),
        Some(list) => read(list, "--list")?.lines().map(str::to_owned).collect(),
    };
    paths
        .iter()
        .try_for_each(|path| check_frame_path(path))
        .map_err(Failure::Usage)?;
    let times = match &options.clock {
        Clock::Fps(fps) => (0..paths.len()).map(|n| n as f64 / fps).collect(),
        Clock::Times(file) => seconds(&read(file, "--times")?, file)?,
    };
    let times = durations(&times, paths.len())?;
    check_clip(paths.len(), options.start_at).map_err(Failure::Usage)?;
    check_faults(&options.faults, paths.len(), options.start_at).map_err(Failure::Usage)?;
    paths.iter().try_for_each(|path| frame_file(path))?;
    Ok((paths, times))
}

/// One time in seconds per line.
fn seconds(text: &str, file: &str) -> Result<Vec<f64>, Failure> {
    text.lines()
        .map(|line| line.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|_| Failure::Usage(format!("--times {file} holds a line that is not a number")))
}

/// The times as durations: one per frame, strictly increasing.
fn durations(seconds: &[f64], frames: usize) -> Result<Vec<Duration>, Failure> {
    let times: Vec<Duration> = seconds
        .iter()
        .map(|s| Duration::try_from_secs_f64(*s))
        .collect::<Result<_, _>>()
        .map_err(|_| Failure::Usage("a frame time is negative or too large".to_owned()))?;
    if frames == 0 || times.len() != frames {
        return Err(Failure::Usage(format!(
            "{frames} frames and {} times",
            times.len()
        )));
    }
    if times.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(Failure::Usage(
            "the frame times are not strictly increasing".to_owned(),
        ));
    }
    Ok(times)
}

/// A frame file exists and has a frame's length.
fn frame_file(path: &str) -> Result<(), Failure> {
    let length = std::fs::metadata(path)
        .map_err(|error| Failure::Setup(format!("cannot read {path}: {error}")))?
        .len();
    check_frame_length(length).map_err(|reason| Failure::Setup(format!("{path}: {reason}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    /// MEASURING BRANCH: `--halo-stills` and its value leave the words;
    /// the rest keep their order.
    #[test]
    fn the_halo_stills_argument_is_taken_out_of_the_words() {
        let words = owned(&["--fps", "30", "--halo-stills", "/x/y", "a.bgra"]);
        let (rest, dir) = halo_stills(&words).unwrap();
        assert_eq!(
            (rest, dir),
            (owned(&["--fps", "30", "a.bgra"]), Some("/x/y".to_owned()))
        );
        let none = owned(&["--fps", "30"]);
        assert_eq!(halo_stills(&none).unwrap(), (none.clone(), None));
        for bad in [
            &["--halo-stills"][..],
            &["--halo-stills", ""],
            &["--halo-stills", "/a", "--halo-stills", "/b"],
        ] {
            assert!(halo_stills(&owned(bad)).is_err(), "{bad:?}");
        }
    }

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    const MODELS: &str = "--onnxruntime /ort --model y.onnx --landmarks l.onnx";

    #[test]
    fn the_arguments_parse_with_their_defaults() {
        let options = parse_args(&args(&format!("{MODELS} --size 1280x720 --fps 30 a b"))).unwrap();
        assert_eq!(options.clock, Clock::Fps(30.0));
        assert_eq!(options.paths, ["a", "b"]);
        assert_eq!((options.start_at, options.face_lost), (0, FaceLost::Blur));
        let options = parse_args(&args(&format!(
            "{MODELS} --size 1280x720 --times t --list l --start-at 7 --face-lost freeze"
        )))
        .unwrap();
        assert_eq!((options.start_at, options.face_lost), (7, FaceLost::Freeze));
        for refused in ["--face-lost mosaic", "--start-at -1", "--pixels yes"] {
            let line = format!("{MODELS} --size 1280x720 --fps 30 {refused} a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
    }

    #[test]
    fn the_mask_kind_option_is_read_and_an_unknown_value_refused() {
        let base = format!("{MODELS} --size 1280x720 --fps 30");
        let kind = |flags: &str| parse_args(&args(&format!("{base} {flags} a")));
        assert_eq!(kind("").unwrap().mask_kind, MaskKind::Dental);
        assert_eq!(
            kind("--mask-kind dental").unwrap().mask_kind,
            MaskKind::Dental
        );
        assert_eq!(
            kind("--mask-kind three-panel").unwrap().mask_kind,
            MaskKind::ThreePanel
        );
        for refused in [
            "--mask-kind three_panel",
            "--mask-kind",
            "--mask-kind dental --mask-kind dental",
        ] {
            assert!(kind(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn the_lockstep_flag_takes_no_value_and_is_refused_twice() {
        let base = format!("{MODELS} --size 1280x720 --fps 30");
        assert_eq!(
            parse_args(&args(&format!("{base} a"))).unwrap().mode,
            Mode::Paced
        );
        let options = parse_args(&args(&format!("{base} --lockstep a --frames"))).unwrap();
        assert_eq!((options.mode, options.frames), (Mode::Lockstep, true));
        assert_eq!(options.paths, ["a"]);
        let twice = parse_args(&args(&format!("{base} --lockstep --lockstep a")));
        assert_eq!(twice, Err("--lockstep is given twice".to_owned()));
    }

    #[test]
    fn the_frames_flag_takes_no_value_and_is_refused_twice() {
        let base = format!("{MODELS} --size 1280x720 --fps 30");
        assert!(!parse_args(&args(&format!("{base} a"))).unwrap().frames);
        // The word after --frames is a frame path, not its value.
        let options = parse_args(&args(&format!("{base} --frames a"))).unwrap();
        assert!(options.frames);
        assert_eq!(options.paths, ["a"]);
        let options = parse_args(&args(&format!("{base} a --frames"))).unwrap();
        assert!(options.frames);
        let twice = parse_args(&args(&format!("{base} --frames --frames a")));
        assert_eq!(twice, Err("--frames is given twice".to_owned()));
    }

    #[test]
    fn the_delay_flags_parse_in_milliseconds() {
        let base = format!("{MODELS} --size 1280x720 --fps 30");
        let line = format!(
            "{base} --detect-delay 50 --detect-jitter 40 --landmark-delay 30 \
             --landmark-jitter 0 --cover-delay 400 --cover-jitter 10000 --seed 7 a"
        );
        let delays = parse_args(&args(&line)).unwrap().delays;
        let ms = Duration::from_millis;
        let delay = |base, jitter| Delay {
            base: ms(base),
            jitter: ms(jitter),
        };
        assert_eq!(
            delays,
            Delays {
                detect: delay(50, 40),
                landmarks: delay(30, 0),
                cover: delay(400, 10_000),
                seed: 7,
            }
        );
        // A jitter without a delay is a delay of 0 plus the jitter.
        let delays = parse_args(&args(&format!("{base} --landmark-jitter 5 a")))
            .unwrap()
            .delays;
        assert_eq!(delays.landmarks, delay(0, 5));
        for refused in [
            "--detect-delay -1",
            "--detect-delay 1.5",
            "--cover-delay 4294967296",
            "--seed x",
            "--detect-delay 1 --detect-delay 2",
            "--seed 1 --seed 1",
        ] {
            let line = format!("{base} {refused} a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
    }

    #[test]
    fn a_jitter_above_ten_seconds_is_refused() {
        let base = format!("{MODELS} --size 1280x720 --fps 30");
        for flag in ["--detect-jitter", "--landmark-jitter", "--cover-jitter"] {
            assert!(parse_args(&args(&format!("{base} {flag} 10000 a"))).is_ok());
            let line = format!("{base} {flag} 10001 a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
    }

    #[test]
    fn the_seed_defaults_to_zero() {
        let options = parse_args(&args(&format!("{MODELS} --size 1280x720 --fps 30 a"))).unwrap();
        assert_eq!(options.delays, Delays::default());
        assert_eq!(options.delays.seed, 0);
        let line = format!("{MODELS} --size 1280x720 --fps 30 --seed 18446744073709551615 a");
        assert_eq!(parse_args(&args(&line)).unwrap().delays.seed, u64::MAX);
    }

    fn faults_of(flags: &str) -> Result<FaultPlan, String> {
        parse_args(&args(&format!(
            "{MODELS} --size 1280x720 --fps 30 {flags} a"
        )))
        .map(|options| options.faults)
    }

    #[test]
    fn the_fault_lists_parse_sorted_with_their_recoveries() {
        let plan = faults_of(
            "--detect-error-at 31,30:restart,90:retry --detect-panic-at 7 \
             --landmark-error-at 4:restart --landmark-panic-at 5,3 --cover-error-at 30,2",
        )
        .unwrap();
        let error = |recovery| Fault::Error(recovery);
        assert_eq!(
            plan,
            FaultPlan {
                detect: vec![
                    (7, Fault::Panic),
                    (30, error(Recovery::Restart)),
                    (31, error(Recovery::Retry)),
                    (90, error(Recovery::Retry)),
                ],
                landmarks: vec![
                    (3, Fault::Panic),
                    (4, error(Recovery::Restart)),
                    (5, Fault::Panic),
                ],
                cover: vec![2, 30],
            }
        );
        // One frame named by several stages is allowed.
        let plan =
            faults_of("--detect-error-at 3 --landmark-panic-at 3 --cover-error-at 3").unwrap();
        assert_eq!(
            (plan.detect.len(), plan.landmarks.len(), plan.cover),
            (1, 1, vec![3])
        );
        assert_eq!(faults_of("").unwrap(), FaultPlan::default());
    }

    #[test]
    fn a_frame_named_twice_or_an_empty_entry_is_refused() {
        for refused in [
            "--detect-error-at 3,3",
            "--cover-error-at 3,4,3",
            "--landmark-panic-at 3,,4",
            "--detect-panic-at ,3",
            "--detect-panic-at 3,",
            "--cover-error-at x",
            "--cover-error-at 65536",
            "--cover-error-at -1",
            "--detect-error-at 3:fatal",
            "--detect-error-at 3:restart:restart",
            "--detect-error-at 3 --detect-error-at 4",
        ] {
            assert!(faults_of(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn an_error_and_a_panic_of_one_stage_on_one_frame_are_refused() {
        assert!(faults_of("--detect-error-at 3 --detect-panic-at 3").is_err());
        assert!(faults_of("--landmark-error-at 3:restart --landmark-panic-at 3").is_err());
        assert!(faults_of("--detect-error-at 3 --detect-panic-at 4").is_ok());
    }

    #[test]
    fn restart_is_refused_for_panics_and_for_the_cover() {
        for refused in [
            "--detect-panic-at 3:restart",
            "--landmark-panic-at 3:restart",
            "--cover-error-at 3:restart",
            "--cover-error-at 3:retry",
        ] {
            assert!(faults_of(refused).is_err(), "{refused}");
        }
        assert!(faults_of("--landmark-error-at 3:restart").is_ok());
    }

    #[test]
    fn a_fault_beyond_the_clip_or_before_the_start_is_refused() {
        let plan = faults_of("--detect-panic-at 2 --cover-error-at 9").unwrap();
        assert!(check_faults(&plan, 10, 2).is_ok());
        assert!(
            check_faults(&plan, 9, 0).is_err(),
            "frame 9 of a 9-frame clip"
        );
        assert!(
            check_faults(&plan, 10, 3).is_err(),
            "frame 2 before --start-at 3"
        );
        let landmarks = faults_of("--landmark-error-at 12").unwrap();
        assert!(check_faults(&landmarks, 12, 0).is_err());
        assert!(check_faults(&FaultPlan::default(), 1, 0).is_ok());
    }

    #[test]
    fn the_size_other_than_1280x720_is_refused() {
        for size in ["1920x1080", "640x480", "1280x721", "1280", "x"] {
            let line = format!("{MODELS} --size {size} --fps 30 a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
        let missing = format!("{MODELS} --fps 30 a");
        assert!(parse_args(&args(&missing)).is_err());
    }

    #[test]
    fn both_or_neither_of_fps_and_times_is_refused() {
        for clock in ["", "--fps 30 --times t", "--fps 0", "--fps nan"] {
            let line = format!("{MODELS} --size 1280x720 {clock} a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
    }

    #[test]
    fn start_at_beyond_the_clip_is_refused() {
        assert!(check_clip(10, 9).is_ok());
        assert!(check_clip(10, 10).is_err());
        assert!(check_clip(10, 11).is_err());
    }

    #[test]
    fn more_than_65535_frames_are_refused() {
        assert!(check_clip(65_535, 0).is_ok());
        assert!(check_clip(65_536, 0).is_err());
    }

    const BASE: &str = "--size 1280x720 --fps 30";

    fn parsed(flags: &str) -> Result<Options, String> {
        parse_args(&args(&format!("{MODELS} {BASE} {flags} a")))
    }

    #[test]
    fn the_export_flags_are_read_together() {
        assert_eq!(parsed("").unwrap().export, None);
        let options = parsed("--export-dir out --export-max-frames 400").unwrap();
        let ask = ExportAsk {
            dir: "out".to_owned(),
            max_frames: 400,
        };
        assert_eq!(options.export, Some(ask));
        // Either order; the frame path stays a frame path.
        let options = parsed("--export-max-frames 1 --export-dir out").unwrap();
        assert_eq!(options.export.map(|ask| ask.max_frames), Some(1));
        assert_eq!(options.paths, ["a"]);
    }

    #[test]
    fn the_export_dir_given_twice_is_refused() {
        assert_eq!(
            parsed("--export-dir x --export-dir y --export-max-frames 3").err(),
            Some("--export-dir is given twice".to_owned())
        );
        assert_eq!(
            parsed("--export-dir x --export-max-frames 3 --export-max-frames 3").err(),
            Some("--export-max-frames is given twice".to_owned())
        );
    }

    #[test]
    fn an_empty_export_dir_value_is_refused() {
        let mut words = args(&format!("{MODELS} {BASE} --export-max-frames 3 a"));
        words.extend(["--export-dir".to_owned(), String::new()]);
        assert_eq!(
            parse_args(&words).err(),
            Some("--export-dir needs a directory".to_owned())
        );
    }

    #[test]
    fn export_dir_without_its_limit_is_refused_and_the_limit_alone_too() {
        assert_eq!(
            parsed("--export-dir out").err(),
            Some("--export-dir needs --export-max-frames".to_owned())
        );
        assert_eq!(
            parsed("--export-max-frames 3").err(),
            Some("--export-max-frames needs --export-dir".to_owned())
        );
    }

    #[test]
    fn a_limit_that_is_not_a_number_of_at_least_one_is_refused_without_its_value() {
        for value in [
            "0",
            "-1",
            "1.5",
            "x-secret",
            "18446744073709551616",
            "/home/x",
        ] {
            let error = parsed(&format!("--export-dir out --export-max-frames {value}"))
                .err()
                .unwrap();
            assert_eq!(
                error,
                "--export-max-frames must be a whole number of at least 1"
            );
            assert!(!error.contains(value), "{value}");
        }
        let max = parsed("--export-dir out --export-max-frames 18446744073709551615");
        assert_eq!(
            max.unwrap().export.map(|ask| ask.max_frames),
            Some(u64::MAX)
        );
    }

    #[test]
    fn an_unknown_option_is_echoed_only_up_to_its_equals_sign() {
        assert_eq!(
            parsed("--pixels=/home/person-name/x").err(),
            Some("unknown option \"--pixels\"".to_owned())
        );
        assert_eq!(
            parsed("--pixels").err(),
            Some("unknown option \"--pixels\"".to_owned())
        );
    }

    #[test]
    fn an_export_flag_glued_to_its_value_is_not_echoed() {
        for word in [
            "--export-dir/x",
            "--export-dir:/x",
            "--export-dir=/x",
            "--export_dir=/x",
            "--export",
        ] {
            let error = parsed(&format!("{word} --export-max-frames 3"))
                .err()
                .unwrap();
            assert_eq!(
                error,
                "an option starting with --export is not known: the flags are \
                 --export-dir <directory> and --export-max-frames <n>, each with \
                 its value as the next argument",
                "{word}"
            );
            assert!(!error.contains("/x"), "{word}");
        }
    }

    #[test]
    fn the_options_debug_text_does_not_hold_the_directory() {
        let options = parsed("--export-dir /home/person-name/out --export-max-frames 7").unwrap();
        let text = format!("{options:?}");
        assert!(!text.contains("person-name"), "{text}");
        assert!(text.contains("max_frames: 7"), "{text}");
    }

    #[test]
    fn the_matte_flags_parse_with_their_defaults() {
        assert_eq!(parsed("").unwrap().matte, None);
        let ask = parsed("--matte seg.onnx").unwrap().matte.unwrap();
        assert_eq!(ask.model, "seg.onnx");
        assert_eq!(
            (ask.every.get(), ask.thread, ask.composite),
            (1, MatteThread::Inference, false)
        );
        let ask = parsed("--matte-every 3 --composite blur --matte s --matte-thread own")
            .unwrap()
            .matte
            .unwrap();
        assert_eq!(
            (ask.every.get(), ask.thread, ask.composite),
            (3, MatteThread::Own, true)
        );
        let ask = parsed("--matte s --matte-thread inference").unwrap().matte;
        assert_eq!(ask.map(|ask| ask.thread), Some(MatteThread::Inference));
        for twice in [
            "--matte s --matte t",
            "--matte s --matte-every 2 --matte-every 2",
            "--matte s --matte-thread own --matte-thread own",
            "--matte s --composite blur --composite blur",
        ] {
            assert!(
                parsed(twice).unwrap_err().ends_with("is given twice"),
                "{twice}"
            );
        }
    }

    #[test]
    fn the_segmenter_kind_parses_with_landscape_by_default() {
        let kind = |line: &str| parsed(line).unwrap().matte.map(|ask| ask.kind);
        assert_eq!(kind("--matte s"), Some(SegmenterKind::Landscape));
        let given = kind("--matte s --segmenter-kind landscape");
        assert_eq!(given, Some(SegmenterKind::Landscape));
        let given = kind("--segmenter-kind multiclass --matte s");
        assert_eq!(given, Some(SegmenterKind::Multiclass));
        let twice = "--matte s --segmenter-kind multiclass --segmenter-kind multiclass";
        assert!(parsed(twice).unwrap_err().ends_with("is given twice"));
    }

    #[test]
    fn the_segmenter_kind_refuses_other_values_and_needs_matte() {
        assert_eq!(
            parsed("--matte s --segmenter-kind square").err(),
            Some("--segmenter-kind must be landscape or multiclass, not \"square\"".to_owned())
        );
        assert_eq!(
            parsed("--segmenter-kind multiclass").err(),
            Some("--segmenter-kind needs --matte".to_owned())
        );
    }

    #[test]
    fn matte_every_thread_or_composite_without_matte_is_refused() {
        for (flags, error) in [
            ("--matte-every 2", "--matte-every needs --matte"),
            ("--matte-thread own", "--matte-thread needs --matte"),
            ("--composite blur", "--composite needs --matte"),
        ] {
            assert_eq!(parsed(flags).err(), Some(error.to_owned()), "{flags}");
        }
    }

    #[test]
    fn matte_every_must_be_a_whole_number_of_at_least_one() {
        for value in ["0", "-1", "1.5", "x", "4294967296", ""] {
            let mut words = args(&format!("{MODELS} {BASE} --matte s a"));
            words.extend(["--matte-every".to_owned(), value.to_owned()]);
            assert_eq!(
                parse_args(&words).err(),
                Some("--matte-every must be a whole number of at least 1".to_owned()),
                "{value:?}"
            );
        }
        let ask = parsed("--matte s --matte-every 4294967295").unwrap().matte;
        assert_eq!(ask.map(|ask| ask.every.get()), Some(u32::MAX));
    }

    #[test]
    fn matte_thread_and_composite_refuse_other_values() {
        assert_eq!(
            parsed("--matte s --matte-thread output").err(),
            Some("--matte-thread must be inference or own, not \"output\"".to_owned())
        );
        assert_eq!(
            parsed("--matte s --composite image").err(),
            Some("--composite must be blur, not \"image\"".to_owned())
        );
    }

    #[test]
    fn composite_with_an_export_flag_is_refused() {
        let refused =
            Some("--composite cannot be exported: its picture is not the product's".to_owned());
        for export in [
            "--export-dir out --export-max-frames 3",
            "--export-dir out",
            "--export-max-frames 3",
        ] {
            let line = format!("--matte s --composite blur {export}");
            assert_eq!(parsed(&line).err(), refused, "{line}");
        }
        // The matte alone changes no picture: it may be exported.
        let options = parsed("--matte s --export-dir out --export-max-frames 3").unwrap();
        assert!(options.export.is_some() && options.matte.is_some());
    }

    #[test]
    fn own_thread_with_lockstep_is_refused() {
        assert_eq!(
            parsed("--lockstep --matte s --matte-thread own").err(),
            Some(
                "--matte-thread own cannot run in lockstep: its results depend on real time"
                    .to_owned()
            )
        );
        let inline = parsed("--lockstep --matte s --composite blur").unwrap();
        assert_eq!(inline.mode, Mode::Lockstep);
        assert_eq!(
            inline.matte.map(|ask| ask.thread),
            Some(MatteThread::Inference)
        );
    }

    #[test]
    fn the_matte_asks_debug_text_does_not_hold_the_model_path() {
        let options = parsed("--matte /home/person-name/seg.onnx --matte-every 2").unwrap();
        let text = format!("{options:?}");
        assert!(!text.contains("person-name"), "{text}");
        assert!(text.contains("every: 2"), "{text}");
    }

    #[test]
    fn the_background_flags_parse_their_values() {
        assert_eq!(parsed("").unwrap().background, None);
        for (word, effect) in [
            ("blur", BackgroundEffect::Blur),
            ("image", BackgroundEffect::Picture),
        ] {
            let line = format!("--background {word} --segmenter seg.onnx");
            let ask = parsed(&line).unwrap().background.unwrap();
            assert_eq!(ask.effect, effect, "{word}");
            assert_eq!(ask.segmenter, "seg.onnx", "{word}");
        }
        // Either order.
        let ask = parsed("--segmenter s --background blur")
            .unwrap()
            .background;
        assert_eq!(ask.map(|ask| ask.effect), Some(BackgroundEffect::Blur));
        for twice in [
            "--background blur --background blur --segmenter s",
            "--background blur --segmenter s --segmenter s",
        ] {
            assert!(
                parsed(twice).unwrap_err().ends_with("is given twice"),
                "{twice}"
            );
        }
    }

    #[test]
    fn a_background_other_than_blur_or_image_is_refused() {
        for word in ["plain", "none", "picture", ""] {
            let mut words = args(&format!("{MODELS} {BASE} --segmenter s a"));
            words.extend(["--background".to_owned(), word.to_owned()]);
            assert_eq!(
                parse_args(&words).err(),
                Some(format!("--background must be blur or image, not {word:?}")),
                "{word:?}"
            );
        }
    }

    #[test]
    fn background_or_segmenter_alone_is_refused() {
        assert_eq!(
            parsed("--background blur").err(),
            Some("--background needs --segmenter".to_owned())
        );
        assert_eq!(
            parsed("--segmenter s").err(),
            Some("--segmenter needs --background".to_owned())
        );
    }

    #[test]
    fn background_or_segmenter_with_a_matte_flag_is_refused() {
        let refused = Some(
            "--background and --segmenter cannot be used with --matte, --matte-every, \
             --matte-thread or --composite: they run another segmenter"
                .to_owned(),
        );
        for background in [
            "--background blur --segmenter s",
            "--background image",
            "--segmenter s",
        ] {
            for matte in [
                "--matte m",
                "--matte-every 2",
                "--matte-thread own",
                "--composite blur",
                "--matte m --composite blur",
            ] {
                let line = format!("{background} {matte}");
                assert_eq!(parsed(&line).err(), refused, "{line}");
            }
        }
    }

    #[test]
    fn background_or_segmenter_with_lockstep_is_refused() {
        let refused = Some(
            "--background and --segmenter cannot run with --lockstep: their results depend on \
             real time"
                .to_owned(),
        );
        for background in [
            "--background blur --segmenter s",
            "--background blur",
            "--segmenter s",
        ] {
            let line = format!("--lockstep {background}");
            assert_eq!(parsed(&line).err(), refused, "{line}");
        }
    }

    /// A line that is valid with the multiclass model.
    const MULTICLASS: &str = "--background blur --segmenter s --multiclass f";

    #[test]
    fn the_multiclass_file_parses_with_a_background_and_a_segmenter() {
        let ask = parsed(MULTICLASS).unwrap().background.unwrap();
        assert_eq!(ask.multiclass.as_deref(), Some("f"));
        assert_eq!(ask.segmenter, "s");
        let without = parsed("--background blur --segmenter s").unwrap();
        assert_eq!(without.background.unwrap().multiclass, None);
        assert!(
            parsed(&format!("{MULTICLASS} --multiclass f"))
                .unwrap_err()
                .ends_with("is given twice")
        );
    }

    #[test]
    fn the_multiclass_file_is_refused_without_a_background() {
        for line in ["--segmenter s --multiclass f", "--multiclass f"] {
            assert_eq!(
                parsed(line).err(),
                Some("--multiclass needs --background".to_owned()),
                "{line}"
            );
        }
    }

    #[test]
    fn the_multiclass_file_is_refused_without_a_segmenter() {
        assert_eq!(
            parsed("--background blur --multiclass f").err(),
            Some("--multiclass needs --segmenter".to_owned())
        );
    }

    #[test]
    fn the_multiclass_file_is_refused_with_a_matte_flag() {
        let refused = Some(
            "--background and --segmenter cannot be used with --matte, --matte-every, \
             --matte-thread or --composite: they run another segmenter"
                .to_owned(),
        );
        for matte in ["--matte m", "--matte-every 2", "--composite blur"] {
            let line = format!("{MULTICLASS} {matte}");
            assert_eq!(parsed(&line).err(), refused, "{line}");
        }
    }

    #[test]
    fn the_multiclass_file_is_refused_with_lockstep() {
        assert_eq!(
            parsed(&format!("--lockstep {MULTICLASS}")).err(),
            Some(
                "--background and --segmenter cannot run with --lockstep: their results \
                 depend on real time"
                    .to_owned()
            )
        );
    }

    /// The multiclass path, as the model's, stays out of `Debug`.
    #[test]
    fn the_multiclass_path_is_not_in_the_debug_text() {
        let line = "--background blur --segmenter s --multiclass /home/person-name/mc.onnx";
        let text = format!("{:?}", parsed(line).unwrap());
        assert!(!text.contains("person-name"), "{text}");
    }

    #[test]
    fn the_background_asks_debug_text_does_not_hold_the_model_path() {
        let options = parsed("--background image --segmenter /home/person-name/seg.onnx").unwrap();
        let text = format!("{options:?}");
        assert!(!text.contains("person-name"), "{text}");
        assert!(text.contains("effect: Picture"), "{text}");
    }

    #[test]
    fn a_frame_file_length_other_than_1280x720x4_is_refused() {
        assert!(check_frame_length(1280 * 720 * 4).is_ok());
        for length in [0, 1280 * 720 * 4 - 1, 1280 * 720 * 4 + 1, 1920 * 1080 * 4] {
            assert!(check_frame_length(length).is_err(), "{length}");
        }
    }
}
