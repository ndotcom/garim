// SPDX-License-Identifier: GPL-3.0-or-later
//! The matte table, the mailbox, the matte thread and the blend, with fake
//! segmenters: no model, no runtime, no sleep.

use std::sync::mpsc;

use garim_core::FrameBuffer;
use garim_vision::hooks::{MATTE_INPUT_LEN, MATTE_LEN, MATTE_WIDTH};

use super::*;

/// The bound the tests that expect a join pass: a correct thread joins at
/// once; a stalled CI runner must not turn `Joined` into `Left`.
pub(crate) const JOIN_BOUND: Duration = Duration::from_secs(60);

/// A frame stamp of generation `generation`, sequence `sequence`, captured
/// at `ms`.
pub(crate) fn stamp(generation: u64, sequence: u64, ms: u64) -> FrameStamp {
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(4, 4).unwrap()).unwrap();
    let time = CaptureTime::from_duration(Duration::from_millis(ms));
    buffer
        .frame(fixed_generation(generation), sequence, time)
        .stamp()
}

fn made(stamp: FrameStamp) -> Made {
    Made {
        stamp,
        segment: Duration::from_millis(3),
        handover: None,
    }
}

/// Weights all equal to `value`.
fn weights(value: f32) -> Vec<f32> {
    vec![value; MATTE_LEN]
}

fn found_stamp(lookup: Lookup) -> Option<FrameStamp> {
    match lookup {
        Lookup::Found(made) => Some(made.stamp),
        Lookup::None | Lookup::Evicted => None,
    }
}

#[test]
fn the_table_never_names_a_matte_captured_after_the_frame() {
    let table = MatteTable::new(SegmenterKind::Landscape);
    for (sequence, ms) in [(2, 66), (5, 165), (9, 297)] {
        table.put(made(stamp(1, sequence, ms)), &weights(sequence as f32));
    }
    let mut out = weights(-1.0);
    for (sequence, ms, expected) in [
        (0, 0, None),
        (1, 33, None),
        (2, 66, Some(2)),
        (4, 132, Some(2)),
        (5, 165, Some(5)),
        (8, 264, Some(5)),
        (12, 396, Some(9)),
    ] {
        let lookup = table.newest_for(stamp(1, sequence, ms), Some(&mut out));
        let named = found_stamp(lookup).map(FrameStamp::sequence);
        assert_eq!(named, expected, "frame {sequence}");
        if let Some(named) = named {
            // The weights copied are that very matte's.
            assert!(out.iter().all(|&w| w == named as f32), "frame {sequence}");
        }
    }
    // Equal capture times are ordered by sequence: never a later frame.
    table.put(made(stamp(1, 13, 400)), &weights(13.0));
    table.put(made(stamp(1, 14, 400)), &weights(14.0));
    let at_13 = table.newest_for(stamp(1, 13, 400), None);
    assert_eq!(found_stamp(at_13).map(FrameStamp::sequence), Some(13));
}

#[test]
fn the_table_drops_the_oldest_and_ignores_another_generation() {
    let table = MatteTable::new(SegmenterKind::Landscape);
    let slots = TABLE_SLOTS as u64;
    for sequence in 0..=slots {
        table.put(made(stamp(1, sequence, sequence * 33)), &weights(1.0));
    }
    // The oldest, frame 0, made room for frame 32; frame 1 is kept.
    let at = |sequence: u64| table.newest_for(stamp(1, sequence, sequence * 33), None);
    assert_eq!(found_stamp(at(1)).map(FrameStamp::sequence), Some(1));
    assert_eq!(
        found_stamp(at(slots)).map(FrameStamp::sequence),
        Some(slots)
    );
    // Another generation's frame finds nothing of this one's.
    let other = table.newest_for(stamp(2, slots, slots * 33), None);
    assert_eq!(other, Lookup::None);
    // Weights of another length are not put.
    table.put(made(stamp(3, 0, 0)), &[0.5; 3]);
    assert_eq!(table.newest_for(stamp(3, 0, 0), None), Lookup::None);
}

#[test]
fn a_matte_pushed_out_of_the_table_reads_evicted_not_none() {
    let table = MatteTable::new(SegmenterKind::Landscape);
    let slots = TABLE_SLOTS as u64;
    // Frames 10, 11, ... each a millisecond apart: frame 10 is pushed out.
    for k in 0..=slots {
        table.put(made(stamp(1, 10 + k, 100 + k)), &weights(1.0));
    }
    assert_eq!(table.newest_for(stamp(1, 10, 100), None), Lookup::Evicted);
    // Before the first matte ever put: none, not evicted.
    assert_eq!(table.newest_for(stamp(1, 9, 99), None), Lookup::None);
    assert_eq!(
        found_stamp(table.newest_for(stamp(1, 11, 101), None)).map(FrameStamp::sequence),
        Some(11)
    );
}

#[test]
fn the_tables_debug_text_prints_no_weight() {
    let table = MatteTable::new(SegmenterKind::Landscape);
    table.put(made(stamp(1, 0, 0)), &weights(0.123_456));
    let text = format!("{table:?}");
    assert!(!text.contains("0.12"), "{text}");
}

#[test]
fn the_mailbox_keeps_the_newest_input_and_counts_the_replaced() {
    let mailbox = Mailbox::new(SegmenterKind::Landscape);
    let began = Instant::now();
    for sequence in 0..3 {
        let mut input = vec![sequence as f32; MATTE_INPUT_LEN].into_boxed_slice();
        mailbox.post(stamp(1, sequence, sequence * 33), &mut input, began);
        // The poster gets a buffer back, never its own input.
        assert_eq!(input.len(), MATTE_INPUT_LEN);
    }
    assert_eq!(mailbox.replaced(), 2);
    let mut taken = vec![0.0; MATTE_INPUT_LEN].into_boxed_slice();
    let (newest, _) = mailbox.take(&mut taken).unwrap();
    assert_eq!(newest.sequence(), 2);
    assert!(taken.iter().all(|&value| value == 2.0));
    // Stopped with nothing waiting: the taker ends.
    mailbox.stop();
    assert_eq!(mailbox.take(&mut taken), None);
}

#[test]
fn a_stopped_mailbox_still_hands_over_the_input_waiting() {
    let mailbox = Mailbox::new(SegmenterKind::Landscape);
    let mut input = vec![7.0; MATTE_INPUT_LEN].into_boxed_slice();
    mailbox.post(stamp(1, 4, 132), &mut input, Instant::now());
    mailbox.stop();
    let mut taken = vec![0.0; MATTE_INPUT_LEN].into_boxed_slice();
    assert_eq!(mailbox.take(&mut taken).map(|(s, _)| s.sequence()), Some(4));
    assert_eq!(mailbox.take(&mut taken), None);
}

/// A sink with a new table and totals.
fn sink() -> MatteSink {
    sink_of(SegmenterKind::Landscape)
}

/// A sink with a new table of `kind`'s mattes and totals.
fn sink_of(kind: SegmenterKind) -> MatteSink {
    MatteSink {
        table: Arc::new(MatteTable::new(kind)),
        totals: Arc::new(MatteTotals::default()),
    }
}

/// A factory whose segmenter writes `value` into every weight; its first
/// run waits for `release` (dropping the sender releases it too).
fn held_factory(release: mpsc::Receiver<()>) -> SegmenterFactory {
    let release = Mutex::new(Some(release));
    Arc::new(move || {
        let mut wait = locked(&release).take();
        Ok(Box::new(move |_: &[f32], weights: &mut [f32]| {
            if let Some(release) = wait.take() {
                let _ = release.recv();
            }
            weights.fill(0.5);
            Ok(())
        }) as Segmenter)
    })
}

#[test]
fn the_own_thread_never_blocks_detect_and_every_matte_is_none_until_released() {
    let (release, held) = mpsc::channel();
    let mailbox = Arc::new(Mailbox::new(SegmenterKind::Landscape));
    let sink = sink();
    let worker =
        MatteWorker::start(held_factory(held), Arc::clone(&mailbox), sink.clone()).unwrap();
    let parts = SegmentingParts {
        every: std::num::NonZeroU32::MIN,
        calls: Arc::new(AtomicU64::new(0)),
        sink: sink.clone(),
        route: RouteParts::Mailbox(Arc::clone(&mailbox)),
    };
    let mut segmenting = parts.build().unwrap();
    let frames: Vec<FrameBuffer> = (0..5).map(|_| grey(64, 36, 0x80)).collect();
    // Every post returns while the thread is held in its first run.
    for (sequence, buffer) in frames.iter().enumerate() {
        let sequence = sequence as u64;
        let time = CaptureTime::from_duration(Duration::from_millis(sequence * 33));
        segmenting.segment(&buffer.frame(fixed_generation(1), sequence, time));
        let lookup = sink
            .table
            .newest_for(stamp(1, sequence, sequence * 33), None);
        assert_eq!(lookup, Lookup::None, "frame {sequence}");
    }
    release.send(()).unwrap();
    assert_eq!(worker.stop_within(JOIN_BOUND), Ok(Stopped::Joined));
    // The input waiting at the stop was run before the thread ended.
    let newest = sink.table.newest_for(stamp(1, 4, 132), None);
    assert_eq!(found_stamp(newest).map(FrameStamp::sequence), Some(4));
    let report = sink.totals.report(mailbox.replaced());
    assert_eq!((report.errors, report.handover.calls), (0, 5));
    assert!(matches!(newest, Lookup::Found(made) if made.handover.is_some()));
}

#[test]
fn a_matte_thread_whose_model_does_not_build_stops_the_start() {
    let refused: SegmenterFactory = Arc::new(|| {
        Err(StageError {
            stage: Stage::Segment,
            recovery: Recovery::Fatal,
        })
    });
    let started = MatteWorker::start(
        refused,
        Arc::new(Mailbox::new(SegmenterKind::Landscape)),
        sink(),
    );
    assert_eq!(
        started.err(),
        Some("the --matte model could not be built (segment/fatal)".to_owned())
    );
}

#[test]
fn a_matte_thread_that_does_not_stop_is_left_after_the_bound_and_reported() {
    let (release, held) = mpsc::channel();
    let mailbox = Arc::new(Mailbox::new(SegmenterKind::Landscape));
    let sink = sink();
    let worker =
        MatteWorker::start(held_factory(held), Arc::clone(&mailbox), sink.clone()).unwrap();
    let mut input = vec![0.0; MATTE_INPUT_LEN].into_boxed_slice();
    mailbox.post(stamp(1, 0, 0), &mut input, Instant::now());
    // The run is held until `release`, which is sent only after the stop:
    // with a bound of zero the stop cannot wait it out, and leaves it.
    assert_eq!(worker.stop_within(Duration::ZERO), Ok(Stopped::Left));
    // Whether the held run was counted yet depends on the thread's timing;
    // one run is set here so the only warning is the one under test.
    let left = MatteReport {
        thread_left: true,
        runs: 1,
        ..MatteReport::default()
    };
    let mut text = String::new();
    text::warnings(&mut text, &left, &[]);
    assert_eq!(
        text,
        "# WARNING: the matte thread did not stop; its last run was left\n\
         # matte verdict: discard this run\n"
    );
    // The thread left behind ends once released; nothing waits for it.
    release.send(()).unwrap();
}

#[test]
fn a_matte_thread_that_stops_in_time_is_joined() {
    let (release, held) = mpsc::channel::<()>();
    drop(release);
    let worker = MatteWorker::start(
        held_factory(held),
        Arc::new(Mailbox::new(SegmenterKind::Landscape)),
        sink(),
    )
    .unwrap();
    assert_eq!(worker.stop_within(JOIN_BOUND), Ok(Stopped::Joined));
}

#[test]
fn a_panic_on_the_matte_thread_is_caught_and_counted() {
    let panicking: SegmenterFactory = Arc::new(|| {
        Ok(
            Box::new(|_: &[f32], _: &mut [f32]| -> Result<(), StageError> {
                panic!("the matte model panicked")
            }) as Segmenter,
        )
    });
    let mailbox = Arc::new(Mailbox::new(SegmenterKind::Landscape));
    let sink = sink();
    let worker = MatteWorker::start(panicking, Arc::clone(&mailbox), sink.clone()).unwrap();
    let mut input = vec![0.0; MATTE_INPUT_LEN].into_boxed_slice();
    mailbox.post(stamp(1, 0, 0), &mut input, Instant::now());
    assert_eq!(worker.stop_within(JOIN_BOUND), Ok(Stopped::Joined));
    let report = sink.totals.report(0);
    assert!(report.thread_panicked);
    assert_eq!(sink.table.newest_for(stamp(1, 0, 0), None), Lookup::None);
}

/// A BGRA frame of one colour.
pub(crate) fn grey(width: u32, height: u32, value: u8) -> FrameBuffer {
    let size = FrameSize::new(width, height).unwrap();
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    buffer.frame_mut().plane_mut().0.fill(value);
    buffer
}

fn at(buffer: &FrameBuffer) -> Frame<'_> {
    buffer.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    )
}

#[test]
fn the_blend_keeps_the_cover_where_the_matte_is_1_and_the_blur_where_it_is_0() {
    // Cover 200 and blur 50: at w = 0.6 the mix is 140, far from a .5
    // rounding edge.
    let mut out = grey(1280, 720, 200);
    let blurred = grey(1280, 720, 50);
    // The left half of the matte is the person.
    let mut matte = vec![0.0; MATTE_LEN];
    for row in matte.as_chunks_mut::<MATTE_WIDTH>().0 {
        row[..MATTE_WIDTH / 2].fill(1.0);
    }
    assert!(blend(
        &mut out.frame_mut(),
        &at(&blurred),
        &matte,
        SegmenterKind::Landscape
    ));
    let frame = at(&out);
    for y in [0, 359, 719] {
        let row = frame.row(y).unwrap();
        let pixel = |x: usize| &row[4 * x..4 * x + 4];
        // x = 635 reads matte column 127 (1), x = 640 column 128 (0), and
        // x = 637 reads 127.4: w = 0.6.
        assert_eq!(pixel(635), [200, 200, 200, 200], "row {y}");
        assert_eq!(pixel(640), [50, 50, 50, 200], "row {y}");
        assert_eq!(pixel(637), [140, 140, 140, 200], "row {y}");
    }
}

/// A matte of 1 in rows `0..rows` and 0 below.
fn top_rows(rows: usize) -> Vec<f32> {
    let mut matte = vec![0.0; MATTE_LEN];
    matte[..rows * MATTE_WIDTH].fill(1.0);
    matte
}

/// Pixel (`x`, `y`) of `buffer`.
fn pixel_at(buffer: &FrameBuffer, x: usize, y: u32) -> [u8; 4] {
    let frame = at(buffer);
    let row = frame.row(y).unwrap();
    [row[4 * x], row[4 * x + 1], row[4 * x + 2], row[4 * x + 3]]
}

#[test]
fn the_blend_reads_matte_rows_by_the_inverse_vertical_mapping() {
    // 1280 x 720: v = 144 y / 720 = y / 5. Cover 200, blur 50: at w = 0.6
    // the mix is 140, far from a .5 rounding edge.
    let (mut out, blurred) = (grey(1280, 720, 200), grey(1280, 720, 50));
    assert!(blend(
        &mut out.frame_mut(),
        &at(&blurred),
        &top_rows(72),
        SegmenterKind::Landscape
    ));
    assert_eq!(pixel_at(&out, 640, 355), [200, 200, 200, 200]);
    assert_eq!(pixel_at(&out, 640, 360), [50, 50, 50, 200]);
    assert_eq!(pixel_at(&out, 640, 357), [140, 140, 140, 200]);
    // The last row and column read past the matte's last index (v = 143.8,
    // u = 255.8): the clamp keeps them on row 143 and column 255.
    let mut corner = vec![0.0; MATTE_LEN];
    corner[MATTE_LEN - 1] = 1.0;
    let mut out = grey(1280, 720, 200);
    assert!(blend(
        &mut out.frame_mut(),
        &at(&blurred),
        &corner,
        SegmenterKind::Landscape
    ));
    assert_eq!(pixel_at(&out, 1279, 719), [200, 200, 200, 200]);
    // 100 x 50, smaller than the matte, with unequal scales: v = 2.88 y,
    // u = 2.56 x. Row 24 reads matte row 69.12 (1), row 25 row 72 (0); the
    // last row and the last column are read without leaving the matte.
    let (mut small, under) = (grey(100, 50, 200), grey(100, 50, 50));
    assert!(blend(
        &mut small.frame_mut(),
        &at(&under),
        &top_rows(72),
        SegmenterKind::Landscape
    ));
    assert_eq!(pixel_at(&small, 0, 24), [200, 200, 200, 200]);
    assert_eq!(pixel_at(&small, 99, 24), [200, 200, 200, 200]);
    assert_eq!(pixel_at(&small, 0, 25), [50, 50, 50, 200]);
    assert_eq!(pixel_at(&small, 99, 49), [50, 50, 50, 200]);
}

#[test]
fn the_blend_refuses_another_size_and_leaves_the_frame() {
    let mut out = grey(64, 36, 200);
    let blurred = grey(32, 36, 50);
    assert!(!blend(
        &mut out.frame_mut(),
        &at(&blurred),
        &weights(0.0),
        SegmenterKind::Landscape
    ));
    assert!(!blend(
        &mut out.frame_mut(),
        &at(&grey(64, 36, 50)),
        &[0.0; 4],
        SegmenterKind::Landscape
    ));
    assert!(at(&out).plane().0.iter().all(|&byte| byte == 200));
}

// --- The segmenter's kind (`--segmenter-kind`) ---

#[test]
fn the_table_and_the_mailbox_hold_the_kinds_lengths() {
    let kind = SegmenterKind::Multiclass;
    let table = MatteTable::new(kind);
    let other = vec![0.5; SegmenterKind::Landscape.len()];
    table.put(made(stamp(1, 0, 0)), &other);
    let refused = table.newest_for(stamp(1, 0, 0), None);
    assert_eq!(refused, Lookup::None, "the other kind's length");
    table.put(made(stamp(1, 1, 33)), &vec![0.5; kind.len()]);
    let mut out = vec![-1.0; kind.len()];
    let found = table.newest_for(stamp(1, 1, 33), Some(&mut out));
    assert!(matches!(found, Lookup::Found(_)));
    assert!(out.iter().all(|&w| w == 0.5));
    let mailbox = Mailbox::new(kind);
    let mut input = vec![1.0; kind.input_len()].into_boxed_slice();
    mailbox.post(stamp(1, 0, 0), &mut input, Instant::now());
    assert_eq!(input.len(), kind.input_len(), "the mailbox's own box");
}

#[test]
fn an_inline_segmenter_is_handed_the_kinds_input() {
    let kind = SegmenterKind::Multiclass;
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    let factory: SegmenterFactory = Arc::new(move || {
        let record = Arc::clone(&record);
        Ok(Box::new(move |input: &[f32], weights: &mut [f32]| {
            *locked(&record) = Some((input.len(), input[0], weights.len()));
            weights.fill(0.5);
            Ok(())
        }) as Segmenter)
    });
    let sink = sink_of(kind);
    let parts = SegmentingParts {
        every: std::num::NonZeroU32::MIN,
        calls: Arc::new(AtomicU64::new(0)),
        sink: sink.clone(),
        route: RouteParts::Inline(factory),
    };
    let mut segmenting = parts.build().unwrap();
    let buffer = grey(64, 36, 0x80);
    segmenting.segment(&at(&buffer));
    let (length, first, weights) = locked(&seen).unwrap();
    assert_eq!((length, weights), (kind.input_len(), kind.len()));
    // The multiclass input is 2 v - 1 of the grey.
    let expected = 2.0 * 128.0 / 255.0 - 1.0;
    assert!((first - expected).abs() < 1e-6, "{first}");
    let found = sink.table.newest_for(at(&buffer).stamp(), None);
    assert!(matches!(found, Lookup::Found(_)));
}

#[test]
fn a_square_matte_blends_by_its_own_rows() {
    // 1280 x 720 under a 256 x 256 matte: v = 256 y / 720. Cover 200, blur
    // 50; the top 128 matte rows are the person, so y = 360 (v = 128) is
    // the blur and y = 359 (v = 127.64, w = 0.356) mixes to 103.
    let kind = SegmenterKind::Multiclass;
    let mut matte = vec![0.0; kind.len()];
    matte[..128 * kind.width()].fill(1.0);
    let (mut out, blurred) = (grey(1280, 720, 200), grey(1280, 720, 50));
    assert!(blend(&mut out.frame_mut(), &at(&blurred), &matte, kind));
    assert_eq!(pixel_at(&out, 640, 355), [200, 200, 200, 200]);
    assert_eq!(pixel_at(&out, 640, 359), [103, 103, 103, 200]);
    assert_eq!(pixel_at(&out, 640, 360), [50, 50, 50, 200]);
    // A landscape matte under the multiclass kind is refused, the frame
    // left as it was.
    let mut untouched = grey(1280, 720, 200);
    let landscape = weights(0.0);
    assert!(!blend(
        &mut untouched.frame_mut(),
        &at(&blurred),
        &landscape,
        kind
    ));
    assert!(at(&untouched).plane().0.iter().all(|&byte| byte == 200));
}
