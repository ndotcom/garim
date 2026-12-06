// SPDX-License-Identifier: GPL-3.0-or-later
//! The stand lines of the totals: one `# stand:` line per stand that sent a
//! kept frame, after a `# stands:` line that also counts the `?` rows whose
//! plan asked a stand. A stand is consecutive stood rows that show one kept
//! frame; `again` and `lost` rows are skipped (so a lost row can hide the
//! row that ended a stand) and any other row ends it. Each line carries the
//! evidence of why the stand ended (the row after it, the last live row
//! before it, the faces it is about); a reason is read from it, not proven.
//! Pure: no clock, no file; numbers and fixed words only.

use std::fmt::Write as _;
use std::time::Duration;

use garim_core::CaptureTime;

use crate::plan::{Compose, Draw, Joined};
use crate::rows::{
    Kind, Plans, Record, Row, Tag, delivered_at, kind_word, ms, plan_columns, policy_word,
};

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

/// The stands, and the `?` rows whose plan carried a stand request. Live
/// rows drawn under a request are counted on the `# plans:` line ("stand
/// asked and drawn live"), not here.
#[derive(Debug, Default)]
struct Stands {
    stands: Vec<Stand>,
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
/// are skipped; any other row ends a group. The last live row before a
/// stand is a live row whose plan carried no request: a row drawn under a
/// request is the policy's stand going on, not a live plan it counts its
/// bound from.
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
            (None, Kind::Live) if !asked => last_live = Some(send),
            (None, Kind::Unknown) => found.unreadable += usize::from(asked),
            (None, _) => {}
        }
    }
    found.stands.extend(open);
    found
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

/// `# stands:` with the `?` rows that asked a stand, then one `# stand:`
/// line per stand that sent a kept frame.
pub(crate) fn stand_totals(out: &mut String, facts: &StandFacts<'_>) {
    let found = stands(facts.rows, facts.plans.composes);
    let _ = writeln!(
        out,
        "# stands: {}, stand rows whose kept frame did not read {}",
        found.stands.len(),
        found.unreadable
    );
    for stand in &found.stands {
        let _ = writeln!(out, "{}", facts.line(stand));
    }
}

#[cfg(test)]
mod tests {
    use garim_core::{PolicyOutput, Slot, StandRequest};

    use super::*;
    use crate::plan::RegionPlan;
    use crate::rows::tests::{Run, table};

    const COVERED: PolicyOutput = PolicyOutput::Covered;
    const HOLDING: PolicyOutput = PolicyOutput::Holding;
    const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(garim_core::FaceLostSetting::Freeze);

    impl Run {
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
                "# stands: 1, stand rows whose kept frame did not read 0",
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
            "# stands: 2, stand rows whose kept frame did not read 1"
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
        // A live row drawn under a request is counted on the plans line
        // ("stand asked and drawn live"), not here.
        assert_eq!(
            lines[0],
            "# stands: 1, stand rows whose kept frame did not read 0"
        );
        assert!(
            lines[1].ends_with("; then send 3: live holding stand 1 none"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_live_row_drawn_under_a_stand_request_is_not_the_last_live_row_before_a_stand() {
        let mut run = two_live();
        // Drawn under a request: not "the last live frame sent before the
        // stand", which stays the plain live row, send 1.
        run.composed(HOLDING, Some(6), 6, 120);
        run.ask(0);
        run.stood(5, 7, 130, 0);
        let lines = run.stand_lines(0);
        assert!(
            lines[1].contains(", after send 1 at 50.0; then end of run"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_lost_row_inside_a_stand_is_skipped() {
        let mut run = two_live();
        run.stood(5, 6, 120, 0);
        // Overwritten in the ring before it was read.
        run.records.push(None);
        run.stood(5, 7, 140, 0);
        let lines = run.stand_lines(0);
        assert_eq!(lines.len(), 2);
        assert!(
            lines[1].starts_with("# stand: sends 2-4, 20.0 ms, kept frame 5, rows 2,"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_stand_followed_by_a_kept_freeze_row_prints_it() {
        let mut run = two_live();
        run.stood(5, 6, 120, 0);
        run.composed(FREEZE, Some(5), 7, 130);
        let lines = run.stand_lines(0);
        assert!(
            lines[1].ends_with("; then send 3: kept face-not-found/freeze stand 0 none"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_stood_row_whose_plan_asked_no_stand_prints_a_dash_in_not_before() {
        let mut run = two_live();
        // Stood without a stand asked (the verdict calls the run not valid).
        run.composed(HOLDING, Some(5), 6, 120);
        run.stood(5, 7, 130, 5);
        let lines = run.stand_lines(0);
        assert!(
            lines[1].contains(", rows 2, faces 0..0, not before -..5.0 ms,"),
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
}
