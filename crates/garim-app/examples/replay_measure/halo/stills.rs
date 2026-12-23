// SPDX-License-Identifier: GPL-3.0-or-later
//! The stills, only with `--halo-stills`: the run's frames most worth a
//! look, composited by the product's own blend over each chosen
//! candidate's backdrop (rounded to bytes) with the product's alpha, and
//! written as raw BGRA by the example's guarded writer into the directory
//! the user named, which `export::checked_dir` checked at the start (empty,
//! outside any git work tree; files created, never overwritten). The clip
//! frames carry no face cover: they are not the product's frames.

use std::path::PathBuf;

use super::blur::{Grid, Up};
use super::planes::{CANDIDATES, Weights};
use crate::export;

/// The most files one run writes.
pub(super) const MOST_STILLS: usize = 80;

/// A measured frame: its clip index and its step's and matte's indices
/// among the kept steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shot {
    pub(super) clip: u32,
    pub(super) step: usize,
    pub(super) matte: usize,
}

/// What the choice reads of one measured frame, per candidate in
/// [`CANDIDATES`]' order.
pub(super) struct Facts {
    pub(super) shot: Shot,
    /// TODAY's seen leak of T1 in the bands under 48 px.
    pub(super) leak48: f64,
    /// The count of texels with `D` under 1/16 (normalised forms only).
    pub(super) thin: [Option<u64>; CANDIDATES.len()],
    /// The lost blur's mean (sum over count; `None` with no texel).
    pub(super) lost: [Option<f64>; CANDIDATES.len()],
}

/// A flicker pair and its mean per candidate (`None` with no pixel).
pub(super) struct FlickerFacts {
    pub(super) shots: [Shot; 2],
    pub(super) mean: [Option<f64>; CANDIDATES.len()],
}

/// One still to write: a frame and a candidate's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pick {
    pub(super) shot: Shot,
    pub(super) candidate: usize,
}

/// The stills: the two frames of largest TODAY leak with every candidate;
/// then for each other candidate its worst frame by thin support, by lost
/// blur and by flicker (both frames of the pair), each with TODAY's and
/// that candidate's backdrop. A worst of zero shows nothing and is not
/// taken. Deduplicated by (clip index, candidate), at most
/// [`MOST_STILLS`].
pub(super) fn choose(frames: &[Facts], flickers: &[FlickerFacts]) -> Vec<Pick> {
    let mut by_leak: Vec<&Facts> = frames.iter().collect();
    by_leak.sort_by(|a, b| b.leak48.total_cmp(&a.leak48));
    let mut picks: Vec<Pick> = by_leak
        .iter()
        .take(2)
        .flat_map(|f| {
            (0..CANDIDATES.len()).map(|candidate| Pick {
                shot: f.shot,
                candidate,
            })
        })
        .collect();
    let with_today =
        |shot: Shot, candidate: usize| [Pick { shot, candidate: 0 }, Pick { shot, candidate }];
    for candidate in 1..CANDIDATES.len() {
        let thin = worst(frames, |f| f.thin[candidate].map(|n| n as f64));
        let lost = worst(frames, |f| f.lost[candidate]);
        for facts in [thin, lost].into_iter().flatten() {
            picks.extend(with_today(facts.shot, candidate));
        }
        if let Some(pair) = worst(flickers, |f| f.mean[candidate]) {
            picks.extend(
                pair.shots
                    .iter()
                    .flat_map(|&shot| with_today(shot, candidate)),
            );
        }
    }
    deduplicated(picks)
}

/// The item of the largest value above zero, the first on a tie.
fn worst<T>(items: &[T], value: impl Fn(&T) -> Option<f64>) -> Option<&T> {
    let mut found: Option<(&T, f64)> = None;
    for item in items {
        match value(item) {
            Some(v) if v > 0.0 && found.is_none_or(|(_, best)| v > best) => found = Some((item, v)),
            _ => {}
        }
    }
    found.map(|(item, _)| item)
}

/// `picks` without a repeated (clip index, candidate), in order, cut at
/// [`MOST_STILLS`].
fn deduplicated(picks: Vec<Pick>) -> Vec<Pick> {
    let mut kept: Vec<Pick> = Vec::new();
    for pick in picks {
        let seen = kept
            .iter()
            .any(|k| (k.shot.clip, k.candidate) == (pick.shot.clip, pick.candidate));
        if !seen && kept.len() < MOST_STILLS {
            kept.push(pick);
        }
    }
    kept
}

/// `frame` over the candidate's backdrop (rounded to bytes) by the
/// product's alpha, with the product's blend; `None` when the lengths do
/// not fit.
pub(super) fn composite(
    grid: &Grid,
    frame: &[u8],
    weights: &Weights,
    candidate: usize,
) -> Option<Vec<u8>> {
    let candidate = CANDIDATES.get(candidate)?;
    let up = Up::new(grid);
    let smalls: Vec<Vec<f64>> = (0..3)
        .map(|c| {
            candidate
                .run(grid, weights, &super::blur::channel(frame, c))
                .values
        })
        .collect();
    let mut backdrop = Vec::with_capacity(grid.pixels() * 4);
    for p in 0..grid.pixels() {
        let (x, y) = (p % grid.width, p / grid.width);
        for small in &smalls {
            backdrop.push(up.at(small, x, y).round().clamp(0.0, 255.0) as u8);
        }
        backdrop.push(0xFF);
    }
    let mut out = vec![0; frame.len()];
    garim_render::blend_by_alpha(frame, &backdrop, &weights.alpha, &mut out)?;
    Some(out)
}

/// Writes each `(n, bytes)` as `<n as six digits>.bgra` into `dir` through
/// the guarded writer (after `step1::write_all` on the branch
/// `measure/matte-bounds`), and says how many were written; an error, in
/// fixed words and an error kind, when the writer stopped on one. A full
/// queue is offered again for at most about five seconds.
pub(super) fn write_all(
    dir: PathBuf,
    stills: impl Iterator<Item = (u64, Vec<u8>)>,
) -> Result<u64, String> {
    let (exporter, writer) =
        export::start(dir, u64::MAX).map_err(|e| format!("writer: {}", e.kind()))?;
    let mut stayed_full = false;
    'stills: for (n, bytes) in stills {
        for _ in 0..5000 {
            match exporter.offer(n, bytes.clone()) {
                export::Offered::Queued => continue 'stills,
                export::Offered::Full => std::thread::sleep(std::time::Duration::from_millis(1)),
                export::Offered::Closed | export::Offered::PastLimit => break 'stills,
            }
        }
        stayed_full = true;
        break;
    }
    drop(exporter);
    let finished = writer.finish();
    match finished.end {
        export::WriterEnd::Drained if stayed_full => {
            Err("the writer's queue stayed full".to_owned())
        }
        export::WriterEnd::Drained => Ok(finished.written),
        export::WriterEnd::Failed(kind) => Err(format!("a write failed ({kind})")),
        export::WriterEnd::Panicked => Err("the writer panicked".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::blur::Form;
    use super::*;

    fn shot(clip: u32) -> Shot {
        Shot {
            clip,
            step: clip as usize,
            matte: clip as usize,
        }
    }

    fn facts(clip: u32, leak48: f64) -> Facts {
        Facts {
            shot: shot(clip),
            leak48,
            thin: CANDIDATES.map(|c| (c.form == Form::Normalised).then_some(0)),
            lost: [None; CANDIDATES.len()],
        }
    }

    fn pick(clip: u32, candidate: usize) -> Pick {
        Pick {
            shot: shot(clip),
            candidate,
        }
    }

    /// Four frames of TODAY leak 1, 5, 3, 4: frames 1 and 3 with every
    /// candidate. cf-pixel (2) is worst by lost blur at frame 0; nc-pixel (5)
    /// by thin support at frame 2; nc-pixel+1 (6) by flicker on the pair
    /// (0, 2), whose TODAY stills are already taken.
    #[test]
    fn the_stills_take_the_two_worst_today_frames_whole_and_one_worst_per_candidate() {
        let mut frames: Vec<Facts> = [1.0, 5.0, 3.0, 4.0]
            .into_iter()
            .enumerate()
            .map(|(clip, leak)| facts(clip as u32, leak))
            .collect();
        frames[0].lost[2] = Some(9.0);
        frames[2].thin[5] = Some(7);
        let mut mean = [None; CANDIDATES.len()];
        mean[6] = Some(2.0);
        let flickers = [FlickerFacts {
            shots: [shot(0), shot(2)],
            mean,
        }];
        let all = 0..CANDIDATES.len();
        let mut expected: Vec<Pick> = all.clone().map(|c| pick(1, c)).collect();
        expected.extend(all.map(|c| pick(3, c)));
        expected.extend([
            pick(0, 0),
            pick(0, 2),
            pick(2, 0),
            pick(2, 5),
            pick(0, 6),
            pick(2, 6),
        ]);
        assert_eq!(choose(&frames, &flickers), expected);
    }

    #[test]
    fn the_stills_are_deduplicated_and_bounded_at_eighty() {
        let mut picks: Vec<Pick> = (0..100).map(|clip| pick(clip, 3)).collect();
        picks.insert(1, pick(0, 3));
        let kept = deduplicated(picks);
        assert_eq!(kept.len(), MOST_STILLS);
        assert_eq!(kept[..2], [pick(0, 3), pick(1, 3)]);
    }

    /// A frame of one colour is that colour over any matte; under a matte
    /// of all 255 the still is the frame itself.
    #[test]
    fn a_still_is_the_frame_over_the_backdrop_by_the_products_alpha() {
        let grid = Grid::new(40, 24, 4);
        let one: Vec<u8> = [10, 20, 30, 0xFF].repeat(grid.pixels());
        let half = Weights::new(&grid, (&[128; 48], 8, 6)).unwrap();
        for candidate in 0..CANDIDATES.len() {
            assert_eq!(composite(&grid, &one, &half, candidate).unwrap(), one);
        }
        let frame: Vec<u8> = (0..grid.pixels() * 4)
            .map(|i| {
                if i % 4 == 3 {
                    0xFF
                } else {
                    (i * 7 % 256) as u8
                }
            })
            .collect();
        let all = Weights::new(&grid, (&[255; 48], 8, 6)).unwrap();
        assert_eq!(composite(&grid, &frame, &all, 5).unwrap(), frame);
    }

    /// Two stills into an empty directory: two files, numbered, as given;
    /// the same numbers again are refused (the writer's first error ends
    /// it), in words without the path, and the files are left as they were.
    #[test]
    fn the_stills_writer_creates_numbered_files_and_never_overwrites() {
        let scratch = crate::export::tests::Scratch::new();
        let dir = scratch.path().to_path_buf();
        let stills = |byte: u8| [(0, vec![byte; 8]), (1, vec![byte + 1; 8])].into_iter();
        assert_eq!(write_all(dir.clone(), stills(1)), Ok(2));
        let again = write_all(dir.clone(), stills(7));
        assert!(
            again
                .as_ref()
                .is_err_and(|why| !why.contains(&scratch.name())),
            "{again:?}"
        );
        let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
        assert_eq!(
            (read("000000.bgra"), read("000001.bgra")),
            (vec![1; 8], vec![2; 8])
        );
    }
}
