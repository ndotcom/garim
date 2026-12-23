// SPDX-License-Identifier: GPL-3.0-or-later
//! The halo module's printed lines: one `h` line per measured frame and
//! candidate, one `hf` line per flicker pair and candidate, one `hh` line
//! per pooled histogram, each tab-separated, with their column headers.
//! Sums print in full (Rust's shortest round-trip form) so that pooling
//! is exact. The class is `still` or `moving` against the step before;
//! `-` holds a run's first step and the first step after the model
//! changed, neither at rest nor moving.

use super::numbers::{Histograms, INDICATORS, Numbers, p90};
use super::person::BAND_NAMES;

/// What leads a measured frame's lines.
pub(super) struct Head {
    pub(super) sequence: u64,
    pub(super) clip: u32,
    pub(super) matte_clip: u32,
    pub(super) age: u64,
    pub(super) class: &'static str,
    /// The model (`landscape` or `multiclass`): a multiclass run also has
    /// landscape steps, while the multiclass model is prepared.
    pub(super) kind: &'static str,
}

/// The units line and the three header lines.
pub(super) fn header() -> String {
    let mut columns = String::from("h seq clip matte_clip age class kind candidate");
    for indicator in INDICATORS {
        for band in BAND_NAMES {
            columns.push_str(&format!(
                " leak_{indicator}_{band}_sum leak_{indicator}_{band}_n"
            ));
        }
    }
    for source in ["in", "crossed"] {
        for tap in ["in", "crossed", "outside"] {
            columns.push_str(&format!(" table_{source}_{tap}"));
        }
    }
    columns.push_str(" rim_sum rim_n lost_sum lost_n");
    columns.push_str(" thin_0-1/16 thin_1/16-1/4 thin_1/4-1/2 thin_1/2-1 fallback_n fallback_sum");
    columns.push_str(" band_0-16_sum band_0-16_n band_16-48_sum band_16-48_n hole_px");
    format!(
        "# halo units: +N = N matte texels (5 px at 256 x 144 on 1280 x 720); \
         p-tile-N = N tiles (16 px)\n\
         # halo columns: {columns}\n\
         # halo flicker columns: hf seq next gap clip next_clip kind candidate sum n\n\
         # halo histogram columns: hh kind class candidate indicator band count p90 {}overflow\n",
        (0..64).map(|bin| format!("bin{bin} ")).collect::<String>()
    )
}

/// One candidate's `h` line.
pub(super) fn frame_line(head: &Head, candidate: &str, numbers: &Numbers) -> String {
    let mut line = format!(
        "h\t{}\t{}\t{}\t{}\t{}\t{}\t{candidate}",
        head.sequence, head.clip, head.matte_clip, head.age, head.class, head.kind
    );
    for (sums, counts) in numbers.leak_sum.iter().zip(&numbers.leak_count) {
        for (sum, count) in sums.iter().zip(counts) {
            line.push_str(&format!("\t{sum}\t{count}"));
        }
    }
    for cell in numbers.table.iter().flatten() {
        line.push_str(&format!("\t{cell}"));
    }
    let ((rim, rim_n), (lost, lost_n)) = (numbers.rim, numbers.lost);
    line.push_str(&format!("\t{rim}\t{rim_n}\t{lost}\t{lost_n}"));
    match numbers.thin {
        Some(bins) => bins.iter().for_each(|n| line.push_str(&format!("\t{n}"))),
        None => line.push_str("\t-\t-\t-\t-"),
    }
    match numbers.fallback {
        Some((n, sum)) => line.push_str(&format!("\t{n}\t{sum}")),
        None => line.push_str("\t-\t-"),
    }
    for (sum, count) in numbers.band {
        line.push_str(&format!("\t{sum}\t{count}"));
    }
    match numbers.hole {
        Some(n) => line.push_str(&format!("\t{n}\n")),
        None => line.push_str("\t-\n"),
    }
    line
}

/// One candidate's `hf` line for the pair (`first`, `second`), each a
/// (sequence, clip index), of the model `kind`; the gap is the difference
/// of the sequences.
pub(super) fn flicker_line(
    (first, second): ((u64, u32), (u64, u32)),
    kind: &str,
    candidate: &str,
    (sum, count): (f64, u64),
) -> String {
    let gap = second.0.saturating_sub(first.0);
    format!(
        "hf\t{}\t{}\t{gap}\t{}\t{}\t{kind}\t{candidate}\t{sum}\t{count}\n",
        first.0, second.0, first.1, second.1
    )
}

/// One candidate's `hh` lines for one model and class (`still`, `moving`
/// or `-`), one per indicator and band: the count, the 90th percentile
/// (`-` when empty, `over` in the overflow) and the bins.
pub(super) fn histogram_lines(
    (kind, class): (&str, &str),
    candidate: &str,
    histograms: &Histograms,
) -> String {
    let mut text = String::new();
    for (indicator, bands) in INDICATORS.iter().zip(histograms) {
        for (band, histogram) in BAND_NAMES.iter().zip(bands) {
            let count: u64 = histogram.iter().sum();
            let p90 = match p90(histogram) {
                None => "-".to_owned(),
                Some(p) if p.is_infinite() => "over".to_owned(),
                Some(p) => format!("{p:.2}"),
            };
            text.push_str(&format!(
                "hh\t{kind}\t{class}\t{candidate}\t{indicator}\t{band}\t{count}\t{p90}"
            ));
            histogram
                .iter()
                .for_each(|n| text.push_str(&format!("\t{n}")));
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns_of(header: &str, prefix: &str) -> usize {
        let line = header.lines().find(|l| l.starts_with(prefix)).unwrap();
        line[prefix.len()..].split(' ').count()
    }

    /// Every line has as many fields as its header names, `-` standing for
    /// the normalised forms' columns on the other candidates.
    #[test]
    fn the_h_line_has_the_headers_columns() {
        let header = header();
        let head = Head {
            sequence: 7,
            clip: 70,
            matte_clip: 69,
            age: 1,
            class: "still",
            kind: "multiclass",
        };
        let plain = Numbers {
            band: [(1.5, 6), (2.5, 7)],
            ..Numbers::default()
        };
        let normalised = Numbers {
            thin: Some([1, 2, 3, 4]),
            fallback: Some((5, 0.25)),
            ..Numbers::default()
        };
        let today = Numbers {
            hole: Some(42),
            ..Numbers::default()
        };
        let wanted = columns_of(&header, "# halo columns: ");
        assert!(header.contains("# halo columns: h seq clip matte_clip age class kind candidate "));
        assert!(header.contains(
            " fallback_n fallback_sum band_0-16_sum band_0-16_n band_16-48_sum band_16-48_n \
             hole_px\n"
        ));
        assert!(header.contains(
            "# halo units: +N = N matte texels (5 px at 256 x 144 on 1280 x 720); \
             p-tile-N = N tiles (16 px)\n"
        ));
        let line = frame_line(&head, "today", &today);
        assert!(line.ends_with("\t0\t0\t0\t0\t42\n"), "{line}");
        assert_eq!(line.trim_end().split('\t').count(), wanted, "{line}");
        for numbers in [&plain, &normalised] {
            let line = frame_line(&head, "nc-pixel", numbers);
            assert!(
                line.starts_with("h\t7\t70\t69\t1\tstill\tmulticlass\tnc-pixel\t"),
                "{line}"
            );
            assert_eq!(line.trim_end().split('\t').count(), wanted, "{line}");
        }
        let plain = frame_line(&head, "cf-tile", &plain);
        assert!(
            plain.ends_with("\t-\t-\t-\t-\t-\t-\t1.5\t6\t2.5\t7\t-\n"),
            "{plain}"
        );
        let thin = frame_line(&head, "nc-pixel", &normalised);
        assert!(
            thin.ends_with("\t1\t2\t3\t4\t5\t0.25\t0\t0\t0\t0\t-\n"),
            "{thin}"
        );
        let flicker = flicker_line(((7, 70), (9, 72)), "landscape", "today", (1.5, 3));
        assert_eq!(flicker, "hf\t7\t9\t2\t70\t72\tlandscape\ttoday\t1.5\t3\n");
        assert_eq!(columns_of(&header, "# halo flicker columns: "), 10);
    }

    /// 21 lines (three indicators by seven bands), each led by its model
    /// and class, with its count, its 90th percentile and the 65 bins.
    #[test]
    fn the_histogram_lines_give_p90_and_every_bin() {
        let mut histograms = [[[0; 65]; 7]; 3];
        (
            histograms[1][2][0],
            histograms[1][2][3],
            histograms[1][2][10],
        ) = (5, 4, 1);
        let text = histogram_lines(("multiclass", "moving"), "cf-tile", &histograms);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 21);
        let header = header();
        assert!(header.contains("# halo histogram columns: hh kind class candidate indicator "));
        let wanted = columns_of(&header, "# halo histogram columns: ");
        assert!(lines.iter().all(|l| l.split('\t').count() == wanted));
        let lead = "hh\tmulticlass\tmoving\tcf-tile";
        let line = lines
            .iter()
            .find(|l| l.starts_with(&format!("{lead}\tt2\t16-32\t")))
            .unwrap();
        assert!(
            line.starts_with(&format!("{lead}\tt2\t16-32\t10\t0.04\t5\t0\t0\t4\t")),
            "{line}"
        );
        assert!(
            lines[0].starts_with(&format!("{lead}\tt1\t0-8\t0\t-\t0\t")),
            "{}",
            lines[0]
        );
    }
}
