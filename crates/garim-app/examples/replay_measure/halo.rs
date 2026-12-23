// SPDX-License-Identifier: GPL-3.0-or-later
//! MEASUREMENT ONLY (branch `measure/blur-halo`, never merged): the Blur
//! backdrop's own halo. The product's strong blur runs over the whole camera
//! frame, so the person's colours spread into the backdrop round the
//! outline; this module measures, offline after a replay, how much of the
//! person the candidate forms of that backdrop leave in what is seen.
//!
//! Switched on by `GARIM_MEASURE_HALO=1`, and only for a run whose effect
//! is `--background blur` (any other prints a refusal and measures
//! nothing). While the replay runs, the product's two measuring hooks
//! (`garim_app::pipeline::matte_measure`) hand this module each matte
//! step's raw probabilities and alpha (two allocations a step: it can move
//! the replay's timing slightly; candidates are compared within one run
//! only) and each sent composite's matte; the detector wrapper hands it
//! each detected frame's clip index. After the report, [`Halo::finish`]
//! measures (`run.rs`) and returns the lines to print. At most
//! `GARIM_MEASURE_HALO_MOST` frames are measured (700 unless set).
//!
//! With `--halo-stills <directory>` the stills of `stills.rs` (TODAY and the
//! product forms, from the product's own bytes) are written there, raw
//! BGRA, and their numbers, clip indices and candidates are printed. Nothing else is written; the lines carry numbers and fixed
//! words only.

mod blur;
mod lines;
mod numbers;
mod pairing;
mod person;
mod planes;
mod run;
mod stills;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use garim_app::pipeline::matte_measure::{self, Step};
use garim_core::{CaptureGeneration, FrameStamp};

use crate::args::{HEIGHT, WIDTH};
use crate::locked;
use blur::Grid;
use pairing::Kept;
use planes::CANDIDATES;

/// Kept steps at most (about 0.5 GB of multiclass planes); past it nothing
/// more is kept and the run is not read.
const MOST_STEPS: usize = 1500;
/// Measured frames at most, unless `GARIM_MEASURE_HALO_MOST` says.
const MOST_MEASURED: usize = 700;

static ON: AtomicBool = AtomicBool::new(false);
static CAPPED: AtomicBool = AtomicBool::new(false);
static NEW_GENERATION: AtomicBool = AtomicBool::new(false);
static GENERATION: OnceLock<CaptureGeneration> = OnceLock::new();
static STEPS: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
/// (frame sequence, matte sequence) of every sent blend, in order.
static BLENDS: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
/// (capture sequence, clip index) of every detected frame, in order.
static FRAMES: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// Whether the environment asks for the halo measurement.
pub(crate) fn asked() -> bool {
    std::env::var("GARIM_MEASURE_HALO").is_ok_and(|value| value == "1")
}

/// A started measurement, finished after the report.
pub(crate) struct Halo {
    refused: bool,
    stills: Option<PathBuf>,
    most: usize,
}

/// Starts the measurement before the replay: sets the product's hooks when
/// the run's effect is the blur (`blur`), else only remembers the refusal.
/// `stills` is the directory `export::checked_dir` resolved.
pub(crate) fn start(blur: bool, stills: Option<PathBuf>) -> Halo {
    if blur {
        ON.store(true, Ordering::Relaxed);
        matte_measure::set_hooks(on_step, on_blend);
    }
    let most = std::env::var("GARIM_MEASURE_HALO_MOST")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(MOST_MEASURED);
    Halo {
        refused: !blur,
        stills,
        most,
    }
}

/// Notes a detected frame's clip index (none when its tag did not read).
pub(crate) fn note_frame(sequence: u64, index: Option<u16>) {
    if let Some(index) = index.filter(|_| ON.load(Ordering::Relaxed)) {
        locked(&FRAMES).push((sequence, u32::from(index)));
    }
}

/// Marks the run unreadable when a stamp is of another capture generation
/// than the first one seen.
fn note_generation(stamp: FrameStamp) {
    let first = *GENERATION.get_or_init(|| stamp.generation());
    if first != stamp.generation() {
        NEW_GENERATION.store(true, Ordering::Relaxed);
    }
}

/// The step hook (the matte thread).
fn on_step(step: &Step<'_>) {
    note_generation(step.stamp);
    let mut steps = locked(&STEPS);
    if steps.len() >= MOST_STEPS {
        CAPPED.store(true, Ordering::Relaxed);
        return;
    }
    steps.push(Kept {
        sequence: step.stamp.sequence(),
        kind: step.kind,
        p: step.probabilities.to_vec(),
        alpha: step.alpha.to_vec(),
    });
}

/// The age hook (the output thread): a sent composite and its matte.
fn on_blend(frame: FrameStamp, matte: FrameStamp) {
    note_generation(frame);
    note_generation(matte);
    locked(&BLENDS).push((frame.sequence(), matte.sequence()));
}

impl Halo {
    /// The lines to print after the report: the measurement over what the
    /// run recorded, given the report's text and the clip's frame paths
    /// (a clip index is a path's index).
    pub(crate) fn finish(self, report: &str, paths: &[String]) -> String {
        if self.refused {
            return "# halo refused: the run's background effect is not blur\n".to_owned();
        }
        let steps = std::mem::take(&mut *locked(&STEPS));
        let blends = std::mem::take(&mut *locked(&BLENDS));
        let frames = std::mem::take(&mut *locked(&FRAMES));
        if NEW_GENERATION.load(Ordering::Relaxed) {
            return "# halo refused: a new capture generation\n".to_owned();
        }
        let input = run::Input {
            steps: &steps,
            blends: &blends,
            frames: &frames,
            report,
        };
        let read = |clip: u32| read_frame(paths, clip);
        let outcome = run::measure(&input, grid(), self.most, &read);
        let mut text = lines::header();
        text.push_str(&outcome.text);
        text.push_str(&format!("# halo steps kept {}\n", steps.len()));
        if CAPPED.load(Ordering::Relaxed) {
            text.push_str(&format!(
                "# halo steps cap reached ({MOST_STEPS}): the run is not read\n"
            ));
        }
        let twice = pairing::composed_with_two_mattes(&blends);
        text.push_str(&format!("# halo composed with two mattes {twice}\n"));
        text.push_str(
            "# halo note: the frames are the clip's files, without the sent frames' tag rows \
             or face covers\n\
             # halo note: pixels outside T1 where the matte is 255 (seen factor 0) are counted \
             in the leak's pixel counts and histograms, at 0\n\
             # halo note: the class - holds a run's first step and the first step after the \
             model changed; neither at rest nor moving\n",
        );
        if let Some(dir) = self.stills {
            text.push_str(&stills_text(dir, &outcome, &steps, paths));
        }
        text
    }
}

/// The product's frame size and blur grid.
fn grid() -> Grid {
    Grid::product(WIDTH as usize, HEIGHT as usize)
}

/// Clip frame `clip`'s raw BGRA bytes, when its file reads and holds one
/// frame (`edge::capture_frame` on the branch `measure/matte-bounds`).
fn read_frame(paths: &[String], clip: u32) -> Option<Vec<u8>> {
    let path = paths.get(usize::try_from(clip).ok()?)?;
    let bytes = std::fs::read(path).ok()?;
    let frame = (WIDTH as usize) * (HEIGHT as usize) * 4;
    (bytes.len() == frame).then_some(bytes)
}

/// Chooses, composites and writes the stills; one line per still (its
/// file number, clip index and candidate), one for a cut by the cap, and
/// one for the writer.
fn stills_text(dir: PathBuf, outcome: &run::Outcome, steps: &[Kept], paths: &[String]) -> String {
    let (picks, cut) = stills::choose(&outcome.facts, &outcome.flickers);
    let grid = grid();
    let mut text = String::new();
    for (n, pick) in picks.iter().enumerate() {
        let name = CANDIDATES[pick.candidate].name;
        text.push_str(&format!("# halo still {n:06} {} {name}\n", pick.shot.clip));
    }
    if cut > 0 {
        text.push_str(&format!("# halo stills cut {cut}\n"));
    }
    let made = picks.iter().zip(0u64..).filter_map(|(pick, n)| {
        let frame = read_frame(paths, pick.shot.clip)?;
        let matte = &steps[pick.shot.matte];
        let field = (&matte.alpha[..], matte.kind.width(), matte.kind.height());
        let alpha = planes::scaled_alpha(&grid, field)?;
        let still = stills::composite(&grid, &frame, field, &alpha, pick.candidate)?;
        Some((n, still))
    });
    match stills::write_all(dir, made) {
        Ok(written) => text.push_str(&format!(
            "# halo stills written {written} of {}\n",
            picks.len()
        )),
        Err(why) => text.push_str(&format!("# halo stills: {why}\n")),
    }
    text
}
