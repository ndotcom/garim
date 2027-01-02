// SPDX-License-Identifier: GPL-3.0-or-later
//! Unit tests of the pool and the mailboxes, driving [`Publisher`] directly
//! with 2x2 BGRA pictures whose every byte is `sequence % 251`.

use std::sync::atomic::Ordering;

use proptest::prelude::*;

use super::*;
use crate::convert::{ColourRange, Plane, SourcePlanes};

const TWO: NonZeroU8 = NonZeroU8::MIN.saturating_add(1);

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

fn open(consumers: NonZeroU8) -> (Publisher, Vec<FrameReceiver>) {
    hand_off(size(2, 2), consumers, None).unwrap()
}

/// A 2x2 BGRA picture, every byte `fill`, or `side`x`side` for a size change.
fn picture(bytes: &[u8], side: u32) -> SourcePicture<'_> {
    SourcePicture {
        size: size(side, side),
        planes: SourcePlanes::Bgra(Plane {
            bytes,
            stride: 4 * side as usize,
        }),
        range: ColourRange::Limited,
        matrix: None,
    }
}

fn publish_fill(publisher: &mut Publisher, fill: u8) {
    publisher.publish(&picture(&[fill; 16], 2), at(u64::from(fill)));
}

/// The B, G, R bytes all equal `fill` and every A byte is 0xFF.
fn holds(frame: &PooledFrame, fill: u8) -> bool {
    let (bytes, _) = frame.frame().plane();
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == [fill, fill, fill, 0xFF])
}

fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
}

#[derive(Clone, Debug)]
enum Step {
    Publish,
    Take(usize),
    Drop(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        Just(Step::Publish),
        (0_usize..2).prop_map(Step::Take),
        (0_usize..8).prop_map(Step::Drop),
    ]
}

proptest! {
    #[test]
    fn pool_never_writes_a_slot_someone_holds(steps in prop::collection::vec(step(), 1..60)) {
        let (mut publisher, mut receivers) = open(TWO);
        let mut held: Vec<(PooledFrame, FrameStamp, u8)> = Vec::new();
        let mut published = 0_u64;
        for step in steps {
            match step {
                Step::Publish => {
                    let fill = (published % 251) as u8;
                    let all_held = publisher.slots.iter().all(|slot| Arc::strong_count(slot) > 1);
                    let dropped = publisher.dropped_frames();
                    publish_fill(&mut publisher, fill);
                    published += 1;
                    // A free slot is always used, and only a full pool drops.
                    prop_assert_eq!(publisher.dropped_frames() - dropped, u64::from(all_held));
                    if !all_held {
                        let state = publisher.mailboxes[0].lock();
                        let waiting = state.item.as_ref().and_then(|item| item.as_ref().ok());
                        prop_assert!(waiting.is_some_and(|frame| holds(frame, fill)));
                    }
                }
                Step::Take(consumer) => {
                    if let Ok(frame) = receivers[consumer].next_frame(Duration::ZERO) {
                        let (stamp, fill) = (frame.stamp(), frame.frame().time().as_duration().as_millis() as u8);
                        held.push((frame, stamp, fill));
                    }
                }
                Step::Drop(index) => {
                    if index < held.len() {
                        held.swap_remove(index);
                    }
                }
            }
            for (frame, stamp, fill) in &held {
                prop_assert_eq!(frame.stamp(), *stamp);
                prop_assert!(holds(frame, *fill));
            }
        }
    }
}

#[test]
fn exhausted_pool_drops_the_newest_frame_and_counts_it() {
    let (mut publisher, mut receivers) = open(TWO);
    // Two consumers: four slots. Holding all four leaves none to write.
    let mut held = Vec::new();
    for fill in 1..=4 {
        publish_fill(&mut publisher, fill);
        held.push(receivers[0].next_frame(Duration::ZERO).unwrap());
    }
    assert_eq!(publisher.dropped_frames(), 0);
    publish_fill(&mut publisher, 5);
    assert_eq!(publisher.dropped_frames(), 1);
    // The second consumer still has frame 4 waiting, untouched.
    let waiting = receivers[1].next_frame(Duration::ZERO).unwrap();
    assert!(holds(&waiting, 4));
}

#[test]
fn mailbox_keeps_the_newest_frame() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    for fill in 1..=3 {
        publish_fill(&mut publisher, fill);
    }
    let newest = receivers[0].next_frame(Duration::ZERO).unwrap();
    assert!(holds(&newest, 3));
    assert_eq!(newest.stamp().sequence(), 2);
    let free = publisher
        .slots
        .iter()
        .filter(|slot| Arc::strong_count(slot) == 1)
        .count();
    assert_eq!(free, publisher.slots.len() - 1);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).unwrap_err(),
        StageError::capture(CaptureErrorKind::Timeout)
    );
}

#[test]
fn an_older_frame_never_replaces_a_newer_one() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    publish_fill(&mut publisher, 1);
    publish_fill(&mut publisher, 2);
    let first = receivers[0].next_frame(Duration::ZERO).unwrap();
    publish_fill(&mut publisher, 3);
    let second = receivers[0].next_frame(Duration::ZERO).unwrap();
    assert!(second.stamp().sequence() > first.stamp().sequence());
    assert!(holds(&second, 3));
}

#[test]
fn an_error_displaces_a_waiting_frame() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    publish_fill(&mut publisher, 1);
    let busy = StageError::capture(CaptureErrorKind::Busy);
    publisher.fail(busy);
    assert_eq!(receivers[0].next_frame(Duration::ZERO).unwrap_err(), busy);
    // Reported once: the next poll is a plain timeout.
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).unwrap_err(),
        StageError::capture(CaptureErrorKind::Timeout)
    );
}

#[test]
fn a_frame_displaces_a_waiting_error() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    publisher.fail(other());
    publish_fill(&mut publisher, 7);
    assert!(holds(&receivers[0].next_frame(Duration::ZERO).unwrap(), 7));
}

#[test]
fn a_failed_publish_reaches_every_receiver() {
    let (mut publisher, mut receivers) = open(TWO);
    publish_fill(&mut publisher, 1);
    // Twelve bytes cannot hold a 2x2 BGRA picture.
    publisher.publish(&picture(&[0; 12], 2), at(2));
    for receiver in &mut receivers {
        assert_eq!(receiver.next_frame(Duration::ZERO).unwrap_err(), other());
    }
}

#[test]
fn each_open_starts_a_new_generation() {
    let generations: Vec<_> = (0..2)
        .map(|_| {
            let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
            publish_fill(&mut publisher, 1);
            receivers[0].next_frame(Duration::ZERO).unwrap().stamp()
        })
        .collect();
    assert_ne!(generations[0].generation(), generations[1].generation());
    assert_eq!(
        (generations[0].sequence(), generations[1].sequence()),
        (0, 0)
    );
}

#[test]
fn layout_or_size_change_starts_a_new_generation() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    let mut take = |publisher: &mut Publisher, picture: SourcePicture<'_>| {
        publisher.publish(&picture, at(1));
        receivers[0].next_frame(Duration::ZERO).unwrap().stamp()
    };
    let bgra = take(&mut publisher, picture(&[1; 16], 2));
    let yuy2 = SourcePicture {
        planes: SourcePlanes::Yuy2(Plane {
            bytes: &[128; 8],
            stride: 4,
        }),
        ..picture(&[], 2)
    };
    let packed = take(&mut publisher, yuy2);
    let taller = SourcePicture {
        size: size(2, 4),
        planes: SourcePlanes::Bgra(Plane {
            bytes: &[1; 32],
            stride: 8,
        }),
        ..picture(&[], 2)
    };
    let cropped = take(&mut publisher, taller);
    assert_ne!(bgra.generation(), packed.generation());
    assert_ne!(packed.generation(), cropped.generation());
    assert_eq!(cropped.sequence(), 0);
}

#[test]
fn sequence_increases_within_a_generation() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    let stamps: Vec<_> = (1..=3)
        .map(|fill| {
            publish_fill(&mut publisher, fill);
            receivers[0].next_frame(Duration::ZERO).unwrap().stamp()
        })
        .collect();
    assert!(
        stamps
            .iter()
            .all(|s| s.generation() == stamps[0].generation())
    );
    let sequences: Vec<_> = stamps.iter().map(|s| s.sequence()).collect();
    assert_eq!(sequences, [0, 1, 2]);
}

#[test]
fn change_to_an_unusable_size_is_format_not_offered_with_restart() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    publish_fill(&mut publisher, 1);
    publisher.publish(&picture(&[1; 64], 4), at(2));
    let error = receivers[0].next_frame(Duration::ZERO).unwrap_err();
    assert_eq!(
        error,
        StageError::capture(CaptureErrorKind::FormatNotOffered)
    );
    assert_eq!(error.recovery, garim_core::Recovery::Restart);
}

#[test]
fn an_odd_output_size_is_refused_at_open() {
    let format_not_offered = StageError::capture(CaptureErrorKind::FormatNotOffered);
    for odd in [size(3, 2), size(2, 3)] {
        assert_eq!(
            hand_off(odd, NonZeroU8::MIN, None).err(),
            Some(format_not_offered)
        );
    }
}

#[test]
fn blocked_receiver_wakes_when_a_frame_is_published() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    let mut receiver = receivers.remove(0);
    let mailbox = Arc::clone(&receiver.mailbox);
    // One day: a missing `notify` ends with nextest killing the test, not
    // with the wait's final re-check passing it.
    let waiter = std::thread::spawn(move || {
        receiver
            .next_frame(Duration::from_secs(86_400))
            .map(|frame| frame.stamp().sequence())
    });
    while mailbox.waiters.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    publish_fill(&mut publisher, 1);
    assert_eq!(waiter.join().unwrap(), Ok(0));
}

#[test]
fn dropping_the_camera_wakes_every_receiver_with_other() {
    let (mut publisher, receivers) = open(TWO);
    publish_fill(&mut publisher, 1);
    let mailboxes: Vec<_> = receivers.iter().map(|r| Arc::clone(&r.mailbox)).collect();
    let waiters: Vec<_> = receivers
        .into_iter()
        .map(|mut receiver| {
            std::thread::spawn(move || {
                // Take the waiting frame, then block until the close.
                let first = receiver.next_frame(Duration::ZERO).map(|_| ());
                let closed = receiver.next_frame(Duration::from_secs(86_400));
                let latched = receiver.next_frame(Duration::ZERO);
                (first, closed.map(|_| ()), latched.map(|_| ()))
            })
        })
        .collect();
    for mailbox in &mailboxes {
        while mailbox.waiters.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
    }
    drop(publisher);
    for waiter in waiters {
        assert_eq!(waiter.join().unwrap(), (Ok(()), Err(other()), Err(other())));
    }
}

#[test]
fn handles_survive_the_camera_closing() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    publish_fill(&mut publisher, 9);
    let frame = receivers[0].next_frame(Duration::ZERO).unwrap();
    drop(publisher);
    assert!(holds(&frame, 9));
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).unwrap_err(),
        other()
    );
}

/// A mailbox closed while its publisher lives (the process camera's end
/// closes them on the caller's thread): a later frame is not handed out
/// and its slot goes back to the pool.
#[test]
fn a_put_into_a_closed_mailbox_is_dropped_and_frees_its_slot() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    for mailbox in &publisher.mailboxes {
        mailbox.close();
    }
    publish_fill(&mut publisher, 1);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).unwrap_err(),
        other()
    );
    let free = publisher.slots.iter_mut().filter_map(Arc::get_mut).count();
    assert_eq!(free, publisher.slots.len());
}

#[test]
fn a_timeout_asks_the_backend_and_returns_its_error() {
    let unplugged = StageError::capture(CaptureErrorKind::NotFound);
    let hook: TimeoutHook = Arc::new(move || Some(unplugged));
    let (_publisher, mut receivers) = hand_off(size(2, 2), NonZeroU8::MIN, Some(hook)).unwrap();
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).unwrap_err(),
        unplugged
    );
    let quiet: TimeoutHook = Arc::new(|| None);
    let (_publisher, mut receivers) = hand_off(size(2, 2), NonZeroU8::MIN, Some(quiet)).unwrap();
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).unwrap_err(),
        StageError::capture(CaptureErrorKind::Timeout)
    );
}

#[test]
fn a_panicking_timeout_hook_is_a_capture_error() {
    let hook: TimeoutHook = Arc::new(|| panic!("backend query failed"));
    let (_publisher, mut receivers) = hand_off(size(2, 2), NonZeroU8::MIN, Some(hook)).unwrap();
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).unwrap_err(),
        other()
    );
}

#[test]
fn a_timeout_hook_that_publishes_does_not_deadlock() {
    let (publisher, receivers) = open(NonZeroU8::MIN);
    let publisher = Arc::new(Mutex::new(publisher));
    let shared = Arc::clone(&publisher);
    let hook: TimeoutHook = Arc::new(move || {
        let mut publisher = shared.lock().unwrap_or_else(PoisonError::into_inner);
        publish_fill(&mut publisher, 4);
        None
    });
    let mut receiver = FrameReceiver {
        on_timeout: Some(hook),
        ..receivers.into_iter().next().unwrap()
    };
    // This call reports the timeout; the frame the hook published is the
    // next call's.
    assert_eq!(
        receiver.next_frame(Duration::ZERO).unwrap_err(),
        StageError::capture(CaptureErrorKind::Timeout)
    );
    assert!(holds(&receiver.next_frame(Duration::ZERO).unwrap(), 4));
}

#[test]
fn the_published_count_grows_with_each_frame_handed_over() {
    let (mut publisher, mut receivers) = open(TWO);
    let published = publisher.published();
    publish_fill(&mut publisher, 1);
    publish_fill(&mut publisher, 2);
    assert_eq!(published.load(Ordering::Relaxed), 2);
    // Refused: a 3x3 picture has no centred crop to 2x2.
    publisher.publish(&picture(&[0; 36], 3), at(3));
    assert_eq!(published.load(Ordering::Relaxed), 2);
    // Dropped: every slot held.
    let mut held = Vec::new();
    for fill in 4..=7 {
        publish_fill(&mut publisher, fill);
        for receiver in &mut receivers {
            held.extend(receiver.next_frame(Duration::ZERO).ok());
        }
    }
    let before = published.load(Ordering::Relaxed);
    publish_fill(&mut publisher, 8);
    assert_eq!(publisher.dropped_frames(), 1);
    assert_eq!(published.load(Ordering::Relaxed), before);
}

#[test]
fn a_failure_sets_the_mark_to_the_published_count() {
    let (mut publisher, _receivers) = open(TWO);
    let (published, mark) = (publisher.published(), publisher.mark());
    publish_fill(&mut publisher, 1);
    publish_fill(&mut publisher, 2);
    publisher.fail(other());
    assert_eq!(mark.load(Ordering::SeqCst), 2);
    publish_fill(&mut publisher, 3);
    assert!(published.load(Ordering::SeqCst) > mark.load(Ordering::SeqCst));
    // A refused picture (no centred crop of 3x3 to 2x2) fails through the
    // same path.
    publisher.publish(&picture(&[0; 36], 3), at(4));
    assert_eq!(mark.load(Ordering::SeqCst), 3);
}

#[test]
fn a_failure_counts() {
    let (mut publisher, _receivers) = open(TWO);
    let failed = publisher.failed();
    publish_fill(&mut publisher, 1);
    assert_eq!(failed.load(Ordering::SeqCst), 0, "a frame is not a failure");
    publisher.fail(other());
    assert_eq!(failed.load(Ordering::SeqCst), 1);
    // A refused picture (no centred crop of 3x3 to 2x2) counts too.
    publisher.publish(&picture(&[0; 36], 3), at(2));
    assert_eq!(failed.load(Ordering::SeqCst), 2);
}

#[test]
fn trait_types_are_send_and_sync() {
    fn send<T: Send>() {}
    fn sync<T: Sync>() {}
    send::<PooledFrame>();
    sync::<PooledFrame>();
    send::<FrameReceiver>();
    send::<Publisher>();
    #[cfg(feature = "fake")]
    send::<crate::fake::FakeCamera>();
}

/// Fills a slot handed to `publish_with` with `fill` in every byte.
fn fill_with(fill: u8, keep: Fill) -> impl FnOnce(FrameMut<'_>) -> Fill {
    move |mut out| {
        let (bytes, _) = out.plane_mut();
        bytes.fill(fill);
        keep
    }
}

#[test]
fn publish_with_keeps_a_filled_slot() {
    let (mut publisher, mut receivers) = open(TWO);
    let published = publisher.published();
    let outcome = publisher.publish_with(at(7), fill_with(9, Fill::Keep));
    assert_eq!(outcome, Published::Handed);
    assert_eq!(published.load(Ordering::Relaxed), 1);
    for receiver in &mut receivers {
        let frame = receiver.next_frame(Duration::ZERO).unwrap();
        assert!(frame.frame().plane().0.iter().all(|byte| *byte == 9));
        assert_eq!((frame.stamp().sequence(), frame.frame().time()), (0, at(7)));
    }
    // The next filled slot is the next frame of the same generation.
    publisher.publish_with(at(8), fill_with(10, Fill::Keep));
    let third = publisher.publish_with(at(9), fill_with(11, Fill::Keep));
    assert_eq!(third, Published::Handed);
    let frame = receivers[0].next_frame(Duration::ZERO).unwrap();
    assert_eq!(frame.stamp().sequence(), 2);
}

#[test]
fn publish_with_abandon_leaves_the_slot_free_and_the_sequence_unmoved() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    let published = publisher.published();
    publisher.publish_with(at(1), fill_with(1, Fill::Keep));
    let first = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    let outcome = publisher.publish_with(at(2), fill_with(2, Fill::Abandon));
    assert_eq!(outcome, Published::Abandoned);
    assert_eq!(published.load(Ordering::Relaxed), 1);
    assert_eq!(publisher.dropped_frames(), 0);
    // Nothing was handed on, and every slot is free again.
    assert!(receivers[0].next_frame(Duration::ZERO).is_err());
    assert!(
        publisher
            .slots
            .iter()
            .all(|slot| Arc::strong_count(slot) == 1)
    );
    publisher.publish_with(at(3), fill_with(3, Fill::Keep));
    let next = receivers[0].next_frame(Duration::ZERO).unwrap();
    assert_eq!(next.stamp().generation(), first.generation());
    assert_eq!(next.stamp().sequence(), first.sequence() + 1);
    assert!(next.frame().plane().0.iter().all(|byte| *byte == 3));
}

#[test]
fn publish_with_and_no_free_slot_reports_a_drop() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    // One consumer: three slots. Holding all three leaves none to fill.
    let mut held = Vec::new();
    for fill in 1..=3 {
        publisher.publish_with(at(u64::from(fill)), fill_with(fill, Fill::Keep));
        held.push(receivers[0].next_frame(Duration::ZERO).unwrap());
    }
    let mut called = false;
    let outcome = publisher.publish_with(at(4), |_| {
        called = true;
        Fill::Keep
    });
    assert_eq!(outcome, Published::Dropped);
    assert!(!called, "no slot was free to fill");
    assert_eq!(publisher.dropped_frames(), 1);
    drop(held);
}

#[test]
fn new_generation_changes_the_generation_without_an_error() {
    let (mut publisher, mut receivers) = open(NonZeroU8::MIN);
    let (mark, failed) = (publisher.mark(), publisher.failed());
    publisher.publish_with(at(1), fill_with(1, Fill::Keep));
    let before = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    publisher.new_generation();
    // No error reaches the receiver, and the counts of errors stand.
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(StageError::capture(CaptureErrorKind::Timeout))
    );
    assert_eq!(
        (mark.load(Ordering::SeqCst), failed.load(Ordering::SeqCst)),
        (0, 0)
    );
    publisher.publish_with(at(2), fill_with(2, Fill::Keep));
    let after = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    assert_ne!(after.generation(), before.generation());
    assert_eq!(after.sequence(), 0);
}
