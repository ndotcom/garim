// SPDX-License-Identifier: GPL-3.0-or-later
//! The stills, only with `--halo-stills`: the run's frames most worth a
//! look, for a fixed list of candidates (TODAY and the product forms),
//! composited by the product's own blend over the product's own backdrop
//! bytes with the product's alpha, and
//! written as raw BGRA by the example's guarded writer into the directory
//! the user named, which `export::checked_dir` checked at the start (empty,
//! outside any git work tree; files created, never overwritten). The clip
//! frames carry no face cover: they are not the product's frames.

use std::path::PathBuf;

use super::blur::{Grid, product_backdrop, product_blur};
use super::planes::CANDIDATES;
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

/// The candidates the stills show, a fixed list: every square of a panel is
/// then the product's own bytes.
const STILL_NAMES: [&str; 4] = ["today", "p-tile", "p-tile-1", "p-tile-2"];

/// The fixed list's indices in [`CANDIDATES`] (TODAY first).
pub(super) fn still_candidates() -> Vec<usize> {
    STILL_NAMES
        .iter()
        .filter_map(|name| CANDIDATES.iter().position(|c| c.name == *name))
        .collect()
}

/// The stills, of the fixed list's candidates only: the two frames of
/// largest TODAY leak with each of them; then for each but TODAY its worst
/// frame by thin support, by lost blur and by flicker (both frames of the
/// pair), each with TODAY's and that candidate's backdrop. A worst of zero
/// shows nothing and is not taken. Deduplicated by (clip index,
/// candidate), at most [`MOST_STILLS`]; with how many were cut by that.
pub(super) fn choose(frames: &[Facts], flickers: &[FlickerFacts]) -> (Vec<Pick>, usize) {
    let fixed = still_candidates();
    let mut by_leak: Vec<&Facts> = frames.iter().collect();
    by_leak.sort_by(|a, b| b.leak48.total_cmp(&a.leak48));
    let mut picks: Vec<Pick> = by_leak
        .iter()
        .take(2)
        .flat_map(|f| {
            fixed.iter().map(|&candidate| Pick {
                shot: f.shot,
                candidate,
            })
        })
        .collect();
    let with_today =
        |shot: Shot, candidate: usize| [Pick { shot, candidate: 0 }, Pick { shot, candidate }];
    for candidate in fixed.into_iter().filter(|&c| c != 0) {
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
/// [`MOST_STILLS`]; with how many distinct picks the cut left out.
fn deduplicated(picks: Vec<Pick>) -> (Vec<Pick>, usize) {
    let mut kept: Vec<Pick> = Vec::new();
    let mut cut = 0;
    for pick in picks {
        let seen = kept
            .iter()
            .any(|k| (k.shot.clip, k.candidate) == (pick.shot.clip, pick.candidate));
        match (seen, kept.len() < MOST_STILLS) {
            (true, _) => {}
            (false, true) => kept.push(pick),
            (false, false) => cut += 1,
        }
    }
    (kept, cut)
}

/// `frame` over the product's own backdrop bytes for the candidate
/// (TODAY: `strong_blur`; p-tile-N: `weighted_backdrop` with grow N under
/// `matte`) by the product's frame-size `alpha`, with the product's blend;
/// `None` for a candidate off the fixed list, when the product refuses, or
/// when the lengths do not fit.
pub(super) fn composite(
    grid: &Grid,
    frame: &[u8],
    matte: (&[u8], usize, usize),
    alpha: &[u8],
    candidate: usize,
) -> Option<Vec<u8>> {
    let candidate = CANDIDATES.get(candidate)?;
    if !STILL_NAMES.contains(&candidate.name) {
        return None;
    }
    let backdrop = match candidate.grow {
        None if candidate.name == "today" => product_blur(grid, frame)?,
        None => return None,
        Some(grow) => product_backdrop(grid, frame, matte, grow)?,
    };
    let mut out = vec![0; frame.len()];
    garim_render::blend_by_alpha(frame, &backdrop, alpha, &mut out)?;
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

    /// The fixed list's indices: today 0, p-tile 11, p-tile-1 12,
    /// p-tile-2 13.
    #[test]
    fn the_stills_candidates_are_the_fixed_list() {
        assert_eq!(still_candidates(), [0, 11, 12, 13]);
    }

    /// Four frames of TODAY leak 1, 5, 3, 4: frames 1 and 3 with the four
    /// candidates of the fixed list only. p-tile (11) is worst by lost blur
    /// at frame 0; p-tile-2 (13) by flicker on the pair (0, 2), whose
    /// TODAY stills are then taken once. cf-pixel (2) is worst by lost blur
    /// at frame 2 and nc-pixel (5) by thin support there: neither is on
    /// the list, so frame 2 enters only through the flicker pair.
    #[test]
    fn the_stills_take_only_the_fixed_list() {
        let mut frames: Vec<Facts> = [1.0, 5.0, 3.0, 4.0]
            .into_iter()
            .enumerate()
            .map(|(clip, leak)| facts(clip as u32, leak))
            .collect();
        frames[0].lost[11] = Some(9.0);
        frames[2].lost[2] = Some(9.0);
        frames[2].thin[5] = Some(7);
        let mut mean = [None; CANDIDATES.len()];
        mean[13] = Some(2.0);
        mean[6] = Some(5.0);
        let flickers = [FlickerFacts {
            shots: [shot(0), shot(2)],
            mean,
        }];
        let fixed = [0, 11, 12, 13];
        let mut expected: Vec<Pick> = fixed.map(|c| pick(1, c)).to_vec();
        expected.extend(fixed.map(|c| pick(3, c)));
        expected.extend([
            pick(0, 0),
            pick(0, 11),
            pick(0, 13),
            pick(2, 0),
            pick(2, 13),
        ]);
        assert_eq!(choose(&frames, &flickers), (expected, 0));
    }

    /// 101 picks of which one repeats: 100 distinct, 80 kept, 20 cut (the
    /// repeat is not counted as cut).
    #[test]
    fn the_stills_are_deduplicated_and_bounded_at_eighty_and_say_the_cut() {
        let mut picks: Vec<Pick> = (0..100).map(|clip| pick(clip, 11)).collect();
        picks.insert(1, pick(0, 11));
        let (kept, cut) = deduplicated(picks);
        assert_eq!((kept.len(), cut), (MOST_STILLS, 20));
        assert_eq!(kept[..2], [pick(0, 11), pick(1, 11)]);
    }

    /// The product's 160 x 90 grid (80 x 45 tiles of 2 px) with a 256 x 144
    /// matte. A frame of one colour comes back that colour from the
    /// product's blur and backdrop (every rounding keeps a constant: a tile
    /// mean of c is c, a weighted pass gives (1275 c + 127) / 255 = 5 c,
    /// the finish 5^8 c / 5^8, the upscale c) and the blend of c over c is
    /// c; under a matte of all 255 the still is the frame itself. Each
    /// square is the frame over the product's own bytes by the product's
    /// alpha: TODAY over `strong_blur`, p-tile-N over `weighted_backdrop`
    /// with grow N. A candidate off the list gives no still.
    #[test]
    fn a_still_is_the_frame_over_the_products_bytes() {
        let grid = Grid::product(160, 90);
        let one: Vec<u8> = [10, 20, 30, 0xFF].repeat(grid.pixels());
        let half = vec![128u8; 256 * 144];
        let alpha_of = |m: &[u8]| super::super::planes::scaled_alpha(&grid, (m, 256, 144)).unwrap();
        for candidate in still_candidates() {
            let still = composite(&grid, &one, (&half, 256, 144), &alpha_of(&half), candidate);
            assert_eq!(still.unwrap(), one, "{candidate}");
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
        let all = vec![255u8; 256 * 144];
        let still = composite(&grid, &frame, (&all, 256, 144), &alpha_of(&all), 13);
        assert_eq!(still.unwrap(), frame);

        let matte = super::super::planes::block_matte(96..=127, 32..=63, true);
        let alpha = alpha_of(&matte);
        let field = (&matte[..], 256, 144);
        let over = |backdrop: Vec<u8>| {
            let mut out = vec![0; frame.len()];
            garim_render::blend_by_alpha(&frame, &backdrop, &alpha, &mut out).unwrap();
            out
        };
        let today = super::super::blur::product_blur(&grid, &frame).unwrap();
        assert_eq!(
            composite(&grid, &frame, field, &alpha, 0),
            Some(over(today))
        );
        for (grow, candidate) in [11, 12, 13].into_iter().enumerate() {
            let bytes = super::super::blur::product_backdrop(&grid, &frame, field, grow).unwrap();
            let still = composite(&grid, &frame, field, &alpha, candidate);
            assert_eq!(still, Some(over(bytes)), "{candidate}");
        }
        assert_eq!(composite(&grid, &frame, field, &alpha, 1), None);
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
