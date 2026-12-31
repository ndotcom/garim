// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's own loops (ADR-0032): a channel thread that reads the host's records and ends the
//! process at the channel's end, and the camera thread that opens the
//! camera the host asked for and copies its frames into the ring.
//!
//! Exit codes: 1 the channel ended or failed (asked, or the host is
//! gone: the child does not tell them apart); 2 refused (not hardened, a
//! region without the start's value or of another size, a record the host
//! never sends); 3 a panic caught; 4 a camera error reported mid-stream.
//! Never 0.
//!
//! Everything the child sends goes through one sender behind a lock whose
//! `put` never blocks, so the lock is held for one bounded copy. A full
//! channel drops a `Log` and counts it (the count rides in the next `Log`
//! that fits, under [`LOG_DROPPED`]); a full channel on any other record,
//! or a peer that is gone, ends the child. The child's `tracing` is
//! not set up; it logs only through `Log` records.
//!
//! After the camera is open, the frame path allocates nothing: a frame is
//! taken from the receiver, published into the ring (allocation-free),
//! and the ended code is one atomic load.

use std::num::{NonZeroU8, NonZeroU32};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use garim_core::{CaptureErrorKind, CaptureGeneration, FrameSize, Stage, StageError};

use super::records::{ChildState, Decoded, Decoder, DeviceBytes, Malformed, Record};
use super::ring::Writer;
use super::seams::{Notify, Put, Receiver, Region, Sender, Wake, Woke};
use crate::capture::{Capture, CaptureRequest, DeviceId, WhenGone};
use crate::handoff::FrameReceiver;

/// The channel ended or failed.
pub(crate) const EXIT_CHANNEL_ENDED: u8 = 1;
/// The child refused to run.
pub(crate) const EXIT_REFUSED: u8 = 2;
/// A panic was caught.
pub(crate) const EXIT_PANICKED: u8 = 3;
/// The camera reported an error mid-stream.
pub(crate) const EXIT_CAMERA_FAILED: u8 = 4;

/// The neutral half's log code for `Log` records a full channel dropped;
/// its first number is how many (the neutral half owns codes below
/// 0x0100, a backend those above).
pub(crate) const LOG_DROPPED: u16 = 0x0001;

/// How long one wait of the channel thread lasts before it looks again;
/// a record or the channel's end wakes it sooner.
const CHANNEL_WAIT: Duration = Duration::from_secs(1);
/// How long the camera thread waits for a frame before it looks again.
const FRAME_WAIT: Duration = Duration::from_secs(1);

/// How the child's process ends: the backend's exit, which makes no error
/// report and runs no tidy stop; the fake's ends only its thread.
pub(crate) type Exit = Arc<dyn Fn(u8) -> ! + Send + Sync>;

/// The one way the child's process ends: through the cell, so that the
/// code that stands is the first one decided, whoever decides it (the
/// camera path's return, the channel thread, the state sink, the logger, a
/// backend's own notify path or host watch). A backend makes it before a
/// second thread exists that may end the child, and hands clones to each.
#[derive(Clone)]
pub(crate) struct Ender {
    cell: Arc<Cell>,
    exit: Exit,
}

impl Ender {
    /// The handle over the backend's `exit`, with a cell of its own.
    pub(crate) fn new(exit: Exit) -> Ender {
        Ender {
            cell: Arc::default(),
            exit,
        }
    }

    /// Ends the process with the first code decided; `code` stands only if
    /// none was, and is marked so that a later end carries it.
    pub(crate) fn end(&self, code: u8) -> ! {
        (self.exit)(self.cell.end(code))
    }
}

/// The child's one sender, shared by everything that sends.
type SharedSender = Arc<Mutex<dyn Sender>>;

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A sender is a byte queue's handle and the cell holds one value
    // written in one statement: a panic elsewhere corrupts neither.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn send(sender: &Mutex<dyn Sender>, record: Record) -> Put {
    lock(sender).put(&record.encode())
}

/// What a backend hands [`run_until`]: the child's ends of the region and
/// the channel, the frame signal, and its [`Ender`].
pub(crate) struct ChildSide<R, S, Rx, W, N> {
    region: Arc<R>,
    sender: Arc<Mutex<S>>,
    receiver: Rx,
    wake: W,
    notify: N,
    states: StateSink,
    logger: Logger,
    ender: Ender,
}

impl<R: Region, S: Sender, Rx: Receiver, W: Wake, N: Notify> ChildSide<R, S, Rx, W, N> {
    /// The side of one child. `sender` is shared with the state sink, the
    /// logger and, where the wake is the channel, with `notify`.
    pub(crate) fn new(
        region: Arc<R>,
        sender: Arc<Mutex<S>>,
        receiver: Rx,
        wake: W,
        notify: N,
        ender: Ender,
    ) -> ChildSide<R, S, Rx, W, N> {
        let shared: SharedSender = sender.clone();
        ChildSide {
            region,
            states: StateSink {
                sender: Arc::clone(&shared),
                ender: ender.clone(),
            },
            logger: Logger {
                sender: shared,
                ender: ender.clone(),
                dropped: Arc::default(),
            },
            sender,
            receiver,
            wake,
            notify,
            ender,
        }
    }

    /// Where the backend's own threads report the camera's state.
    pub(crate) fn states(&self) -> StateSink {
        self.states.clone()
    }

    /// Where the backend's own threads log.
    pub(crate) fn logger(&self) -> Logger {
        self.logger.clone()
    }
}

/// Sends the camera's state to the host; for a backend's own threads,
/// never a frame callback's path. A full channel or a host that is gone
/// ends the child.
#[derive(Clone)]
pub(crate) struct StateSink {
    sender: SharedSender,
    ender: Ender,
}

impl StateSink {
    /// Sends `what`; on failure the process ends here, with the code
    /// already decided or else 1.
    pub(crate) fn report(&self, what: ChildState) {
        if send(&self.sender, Record::State { what }) != Put::Done {
            self.ender.end(EXIT_CHANNEL_ENDED)
        }
    }
}

/// Sends log lines to the host as fixed codes with numbers.
#[derive(Clone)]
pub(crate) struct Logger {
    sender: SharedSender,
    ender: Ender,
    /// Lines a full channel dropped, not yet told.
    dropped: Arc<AtomicU64>,
}

impl Logger {
    /// Sends the line `code` with `numbers`. A full channel drops it and
    /// counts it; the count goes first in the next line that fits. A host
    /// that is gone ends the child here (the code already decided, or 1).
    pub(crate) fn log(&self, code: u16, numbers: [u64; 3]) {
        let put = {
            let mut sender = lock(&self.sender);
            let dropped = self.dropped.load(Ordering::Relaxed);
            let told = if dropped == 0 {
                Put::Done
            } else {
                let record = Record::Log {
                    code: LOG_DROPPED,
                    numbers: [dropped, 0, 0],
                };
                sender.put(&record.encode())
            };
            if told == Put::Done {
                self.dropped.fetch_sub(dropped, Ordering::Relaxed);
                sender.put(&Record::Log { code, numbers }.encode())
            } else {
                told
            }
        };
        match put {
            Put::Done => {}
            Put::Full => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Put::PeerGone => self.ender.end(EXIT_CHANNEL_ENDED),
        }
    }
}

/// What the host asked for, assembled by the channel thread.
struct OpenRequest {
    start_value: u64,
    device: DeviceId,
    size: FrameSize,
    fps: NonZeroU32,
}

/// The one-slot hand-over from the channel thread to the camera thread;
/// the channel thread never waits on it.
#[derive(Default)]
struct Cell {
    request: Mutex<Option<OpenRequest>>,
    /// The code the process is ending with: the first decided, by any
    /// holder of the [`Ender`] or by the camera path at each of
    /// `run_until`'s returns; 0 before. Read by the camera thread, so that
    /// where `exit` ends only its own thread (the fake) the camera thread
    /// ends too.
    ended: AtomicU8,
    turn: Condvar,
}

impl Cell {
    fn put(&self, request: OpenRequest) {
        *lock(&self.request) = Some(request);
        self.turn.notify_all();
    }

    /// Marks the code the process ends with and returns the code that
    /// stands: the first one marked. A later mark changes nothing.
    fn end(&self, code: u8) -> u8 {
        let guard = lock(&self.request);
        let stands = match self
            .ended
            .compare_exchange(0, code, Ordering::SeqCst, Ordering::SeqCst)
        {
            Ok(_) => code,
            Err(first) => first,
        };
        drop(guard);
        self.turn.notify_all();
        stands
    }

    fn ended(&self) -> Option<u8> {
        Some(self.ended.load(Ordering::SeqCst)).filter(|code| *code != 0)
    }

    /// The request, or the code the channel ended with.
    fn take(&self) -> Result<OpenRequest, u8> {
        let mut request = self
            .turn
            .wait_while(lock(&self.request), |r| {
                r.is_none() && self.ended().is_none()
            })
            .unwrap_or_else(PoisonError::into_inner);
        request
            .take()
            .ok_or(self.ended().unwrap_or(EXIT_CHANNEL_ENDED))
    }

    /// Waits until the channel thread ends the process.
    fn wait_end(&self) -> u8 {
        let _guard = self
            .turn
            .wait_while(lock(&self.request), |_| self.ended().is_none())
            .unwrap_or_else(PoisonError::into_inner);
        self.ended().unwrap_or(EXIT_CHANNEL_ENDED)
    }
}

/// The host's records in the order it sends them: `Start`, the id's
/// chunks, `Open`; anything else, or anything after `Open`, is refused.
#[derive(Default)]
struct Assembly {
    start: Option<u64>,
    device: DeviceBytes,
    sent: bool,
}

impl Assembly {
    fn add(&mut self, record: Record) -> Result<Option<OpenRequest>, Malformed> {
        match (record, self.start, self.sent) {
            (Record::Start { value }, None, false) => self.start = Some(value),
            (Record::DeviceChunk(chunk), Some(_), false) => self.device.push(&chunk)?,
            (Record::Open { size, fps }, Some(start_value), false) => {
                self.sent = true;
                let device = std::mem::take(&mut self.device).into_id()?;
                return Ok(Some(OpenRequest {
                    start_value,
                    device,
                    size,
                    fps,
                }));
            }
            _ => return Err(Malformed),
        }
        Ok(None)
    }
}

/// The channel thread's body: reads records until the channel ends, which
/// exits the process at once. A panic exits with 3.
fn channel_thread(mut receiver: impl Receiver, mut wake: impl Wake, ender: &Ender) {
    let _: Result<(), _> = catch_unwind(AssertUnwindSafe(|| {
        read_requests(&mut receiver, &mut wake, ender)
    }));
    ender.end(EXIT_PANICKED)
}

fn read_requests(receiver: &mut impl Receiver, wake: &mut impl Wake, ender: &Ender) -> ! {
    let mut decoder = Decoder::default();
    let mut assembly = Assembly::default();
    loop {
        match decoder.next(|into| receiver.take(into).ok()) {
            Decoded::Record(record) => match assembly.add(record) {
                Ok(Some(request)) => ender.cell.put(request),
                Ok(None) => {}
                Err(Malformed) => ender.end(EXIT_REFUSED),
            },
            Decoded::Nothing => {
                if wake.wait(CHANNEL_WAIT) == Woke::PeerGone {
                    ender.end(EXIT_CHANNEL_ENDED)
                }
            }
            Decoded::PeerEnded => ender.end(EXIT_CHANNEL_ENDED),
            Decoded::Malformed => ender.end(EXIT_REFUSED),
        }
    }
}

/// The capture mode's camera-thread loop; returns that path's exit code,
/// which the backend passes to its `exit`. The channel thread it starts
/// first exits the process by itself (through `side`'s exit) at the
/// channel's end. The backend calls this from a thread it chooses (macOS
/// keeps its main thread for its run loop). `hardened` is the outcome of
/// the process's own hardening: false refuses (2) before any camera is
/// opened.
///
/// The code this returns is marked in the side's cell before it returns,
/// and the code that stands is the first one marked, so that whatever ends
/// the process (this function's caller, the channel thread, the state
/// sink, the logger, a backend's notify path, and on Windows the host watch
/// and `run_with`'s returns, each through the [`Ender`]) carries the one
/// first decided. Not covered: the host may end the child from outside
/// first (its own terminate, or its letting go in answer to a record the
/// child sent, such as `Failed`, before this function has returned: then
/// the channel thread, or the state sink when the camera reports while it
/// is dropped, can end the child with 1 first); a
/// panic that aborts inside a system callback ends the process with the
/// system's own status (on macOS the fatal-signal handler's); and a panic
/// in the drops after the mark (a backend wrapper's own code) is not seen
/// by the cell.
pub(crate) fn run_until<S, R, Tx, Rx, W, N>(
    system: &S,
    side: ChildSide<R, Tx, Rx, W, N>,
    hardened: bool,
) -> u8
where
    S: Capture,
    R: Region,
    Tx: Sender,
    Rx: Receiver,
    W: Wake,
    N: Notify,
{
    let ChildSide {
        region,
        sender,
        receiver,
        wake,
        mut notify,
        ender,
        ..
    } = side;
    let cell = Arc::clone(&ender.cell);
    let channel = thread::Builder::new()
        .name(String::from("garim-capture-channel"))
        .spawn(move || channel_thread(receiver, wake, &ender));
    // The channel thread is detached: the process's exit ends it. Marked as
    // every return is: a backend's own threads may already hold the
    // `Ender`.
    if channel.is_err() {
        return cell.end(EXIT_CHANNEL_ENDED);
    }
    let sender: SharedSender = sender;
    let camera = Camera {
        region: &*region,
        sender: &*sender,
        notify: &mut notify,
        cell: &cell,
    };
    let code =
        catch_unwind(AssertUnwindSafe(|| camera.run(system, hardened))).unwrap_or(EXIT_PANICKED);
    // Marked by the tail expression, before this function's locals and
    // `side`'s remaining fields drop. Among those are owners of the child's
    // sender (the `sender` local, the clones `states` and `logger` hold,
    // and whatever a backend's `notify` holds); when the last owner drops,
    // the channel ends for the host, whose answer could otherwise let the
    // channel thread exit with 1 first.
    cell.end(code)
}

/// What the camera thread works with.
struct Camera<'a> {
    region: &'a dyn Region,
    sender: &'a Mutex<dyn Sender>,
    notify: &'a mut dyn Notify,
    cell: &'a Cell,
}

impl Camera<'_> {
    fn run(mut self, system: &impl Capture, hardened: bool) -> u8 {
        if !hardened {
            return EXIT_REFUSED;
        }
        let request = match self.cell.take() {
            Ok(request) => request,
            Err(code) => return code,
        };
        // The region must carry this start's value and the size asked.
        let Some(mut writer) = Writer::new(self.region.words(), request.size, request.start_value)
        else {
            return EXIT_REFUSED;
        };
        let opened = system.open(
            &request.device,
            CaptureRequest {
                output_size: request.size,
                fps: request.fps,
                consumers: NonZeroU8::MIN,
                // The child never reopens: the host decides.
                when_gone: WhenGone::NotFound,
            },
        );
        if let Some(code) = self.cell.ended() {
            return code;
        }
        let (camera, mut receivers) = match opened {
            Ok(opened) => opened,
            Err(error) => return self.refuse_open(error),
        };
        if send(self.sender, Record::Opened { size: request.size }) != Put::Done {
            return EXIT_CHANNEL_ENDED;
        }
        let code = match receivers.first_mut() {
            Some(receiver) => self.stream(receiver, &mut writer),
            None => self.report(StageError::capture(CaptureErrorKind::Other)),
        };
        drop(camera);
        code
    }

    /// Tells the host the open failed and waits for it to end the child.
    fn refuse_open(&self, error: StageError) -> u8 {
        if send(
            self.sender,
            Record::Failed {
                kind: kind_of(error),
            },
        ) != Put::Done
        {
            return EXIT_CHANNEL_ENDED;
        }
        self.cell.wait_end()
    }

    /// Tells the host the camera failed mid-stream: 4, or 1 when it could
    /// not be told.
    fn report(&self, error: StageError) -> u8 {
        match send(
            self.sender,
            Record::Failed {
                kind: kind_of(error),
            },
        ) {
            Put::Done => EXIT_CAMERA_FAILED,
            Put::Full | Put::PeerGone => EXIT_CHANNEL_ENDED,
        }
    }

    /// Copies frames into the ring until the camera fails or the channel
    /// ends. Allocates nothing per frame.
    fn stream(&mut self, receiver: &mut FrameReceiver, writer: &mut Writer<'_>) -> u8 {
        let mut epochs = Epochs::default();
        loop {
            if let Some(code) = self.cell.ended() {
                return code;
            }
            match receiver.next_frame(FRAME_WAIT) {
                Ok(pooled) => {
                    let frame = pooled.frame();
                    let epoch = epochs.of(frame.generation());
                    let notify = &mut *self.notify;
                    if !writer.publish(&frame, epoch, || notify.frame()) {
                        return self.report(StageError::capture(CaptureErrorKind::Other));
                    }
                }
                Err(error) if error.stage == Stage::Capture(CaptureErrorKind::Timeout) => {}
                Err(error) => {
                    return self.cell.ended().unwrap_or_else(|| self.report(error));
                }
            }
        }
    }
}

/// The ring's epoch for each capture generation: a new number whenever
/// the generation changes (`CaptureGeneration` exposes no number of its
/// own), from 1.
#[derive(Default)]
struct Epochs {
    last: Option<CaptureGeneration>,
    number: u64,
}

impl Epochs {
    fn of(&mut self, generation: CaptureGeneration) -> u64 {
        if self.last != Some(generation) {
            self.last = Some(generation);
            self.number = self.number.wrapping_add(1);
        }
        self.number
    }
}

fn kind_of(error: StageError) -> CaptureErrorKind {
    match error.stage {
        Stage::Capture(kind) => kind,
        _ => CaptureErrorKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;
    use std::time::Duration;

    use garim_core::{
        CaptureErrorKind, CaptureTime, FrameBuffer, FrameSize, PixelFormat, StageError,
    };

    use super::*;
    use crate::convert::Layout;
    use crate::fake::FakePicture;
    use crate::process::fake::{
        FakeNotify, FakeProcess, FakeReceiver, FakeRegion, FakeSender, FakeSystem, FakeWake, Probe,
        pipe,
    };
    use crate::process::records::{Decoded, Decoder, Record, device_chunks};
    use crate::process::ring::{CopyOutcome, Peek, Reader, init, words_for};
    use crate::process::seams::Exited;

    const START: u64 = 0x5eed_0002;
    const LONG: Duration = Duration::from_secs(3600);
    /// The host clock's reading: later than every frame here.
    const NOW: CaptureTime = CaptureTime::from_duration(Duration::from_secs(1000));
    /// Room for this many records in the child's channel to the host.
    const ROOMY: usize = 16;

    fn size() -> FrameSize {
        FrameSize::new(4, 2).unwrap()
    }

    fn at(millis: u64) -> CaptureTime {
        CaptureTime::from_duration(Duration::from_millis(millis))
    }

    type Side = ChildSide<FakeRegion, FakeSender, FakeReceiver, FakeWake, FakeNotify>;

    /// A child run by `run_until` on a fake process's thread, with the test
    /// as its host: the host's ends of both channels and the region.
    struct Child {
        process: Arc<FakeProcess>,
        system: FakeSystem,
        to_child: Option<FakeSender>,
        /// The host's receiving end; `None` once a test has dropped it.
        from_child: Option<FakeReceiver>,
        wake: FakeWake,
        decoder: Decoder,
        region: Arc<FakeRegion>,
        reader_of_requests: Probe,
        camera_thread: Option<JoinHandle<()>>,
        states: StateSink,
        logger: Logger,
    }

    /// The child's side over fresh fakes, and the host's ends.
    fn side(
        process: &Arc<FakeProcess>,
        records_to_host: usize,
    ) -> (
        Side,
        FakeSender,
        FakeReceiver,
        FakeWake,
        Arc<FakeRegion>,
        Probe,
    ) {
        let region = Arc::new(FakeRegion::new(words_for(size()).unwrap()));
        init(region.words(), size(), START);
        let (to_child, child_rx, child_wake, _) = pipe(64 * ROOMY);
        let (child_tx, from_child, wake, notify) = pipe(64 * records_to_host);
        let probe = child_rx.probe();
        let side = ChildSide::new(
            Arc::clone(&region),
            Arc::new(Mutex::new(child_tx)),
            child_rx,
            child_wake,
            notify,
            Ender::new(process.exit()),
        );
        (side, to_child, from_child, wake, region, probe)
    }

    impl Child {
        fn start(system: FakeSystem, records_to_host: usize, hardened: bool) -> Child {
            Child::start_with(system, records_to_host, hardened, |code| code)
        }

        /// As [`Child::start`]; the camera thread passes `run_until`'s code
        /// through `after` before it exits with what `after` returns.
        fn start_with(
            system: FakeSystem,
            records_to_host: usize,
            hardened: bool,
            after: impl FnOnce(u8) -> u8 + Send + 'static,
        ) -> Child {
            let process = FakeProcess::new();
            let closing = system.clone();
            // A process that exits takes its camera system with it.
            process.on_exit(Box::new(move || closing.close()));
            let (side, to_child, from_child, wake, region, probe) = side(&process, records_to_host);
            let (states, logger) = (side.states(), side.logger());
            let exit = process.exit();
            let running = system.clone();
            let camera_thread = process.spawn(move || {
                let code = run_until(&running, side, hardened);
                exit(after(code))
            });
            Child {
                process,
                system,
                to_child: Some(to_child),
                from_child: Some(from_child),
                wake,
                decoder: Decoder::default(),
                region,
                reader_of_requests: probe,
                camera_thread: Some(camera_thread),
                states,
                logger,
            }
        }

        fn send(&mut self, record: Record) {
            let sender = self.to_child.as_mut().unwrap();
            assert_eq!(sender.put(&record.encode()), Put::Done);
        }

        /// `Start` with `value`, the fake device's chunks, `Open`.
        fn ask_to_open(&mut self, value: u64) {
            self.send(Record::Start { value });
            for chunk in device_chunks(&FakeSystem::device()).unwrap() {
                self.send(chunk);
            }
            self.send(Record::Open {
                size: size(),
                fps: std::num::NonZeroU32::MIN,
            });
        }

        /// The child's next record; waits for it (never returns if none
        /// comes: the test's timeout is the oracle).
        fn next_record(&mut self) -> Record {
            loop {
                let from_child = self.from_child.as_mut().unwrap();
                match self.decoder.next(|into| from_child.take(into).ok()) {
                    Decoded::Record(record) => return record,
                    Decoded::Nothing => {
                        self.wake.wait(LONG);
                    }
                    other => panic!("the child's channel gave {other:?}"),
                }
            }
        }

        /// Waits for the child's frame signal.
        fn wait_frame(&mut self) {
            while self.wake.wait(LONG) != Woke::Frame {}
        }

        /// The host's end: drops its sender (the ask), then waits for the
        /// code, the channel thread's end and the camera thread's join.
        fn finish(mut self) -> u8 {
            self.to_child = None;
            let code = self.process.wait_code();
            self.reader_of_requests.wait_reader_gone();
            self.camera_thread.take().unwrap().join().unwrap();
            code
        }
    }

    #[test]
    fn the_child_refuses_when_not_hardened() {
        let child = Child::start(FakeSystem::new(), ROOMY, false);
        assert_eq!(child.process.wait_code(), EXIT_REFUSED);
        let system = child.system.clone();
        assert_eq!(child.finish(), EXIT_REFUSED);
        assert_eq!(system.opens(), 0);
    }

    #[test]
    fn the_child_refuses_a_region_without_its_start_value() {
        let mut child = Child::start(FakeSystem::new(), ROOMY, true);
        child.ask_to_open(START + 1);
        assert_eq!(child.process.wait_code(), EXIT_REFUSED);
        let system = child.system.clone();
        assert_eq!(child.finish(), EXIT_REFUSED);
        assert_eq!(system.opens(), 0);
        // And an all-zero region (no header at all) the same way.
        let process = FakeProcess::new();
        let (side, mut to_child, _from_child, _wake, _region, probe) = side(&process, ROOMY);
        let zero = Arc::new(FakeRegion::new(words_for(size()).unwrap()));
        let side = ChildSide {
            region: zero,
            ..side
        };
        let system = FakeSystem::new();
        let exit = process.exit();
        let running = system.clone();
        let camera = process.spawn(move || exit(run_until(&running, side, true)));
        for record in [
            Record::Start { value: 0 },
            Record::Open {
                size: size(),
                fps: std::num::NonZeroU32::MIN,
            },
        ] {
            assert_eq!(to_child.put(&record.encode()), Put::Done);
        }
        assert_eq!(process.wait_code(), EXIT_REFUSED);
        drop(to_child);
        probe.wait_reader_gone();
        camera.join().unwrap();
        assert_eq!(system.opens(), 0);
    }

    #[test]
    fn an_unexpected_record_ends_the_child() {
        let unexpected = [
            vec![Record::Opened { size: size() }],
            vec![
                Record::Start { value: START },
                Record::Start { value: START },
            ],
            vec![Record::Open {
                size: size(),
                fps: std::num::NonZeroU32::MIN,
            }],
        ];
        for records in unexpected {
            let mut child = Child::start(FakeSystem::new(), ROOMY, true);
            for record in records {
                child.send(record);
            }
            assert_eq!(child.process.wait_code(), EXIT_REFUSED);
            assert_eq!(child.finish(), EXIT_REFUSED);
        }
        // A record after `Open` ends a child that has opened.
        let mut child = Child::start(FakeSystem::new(), ROOMY, true);
        child.ask_to_open(START);
        assert_eq!(child.next_record(), Record::Opened { size: size() });
        child.send(Record::Start { value: START });
        assert_eq!(child.process.wait_code(), EXIT_REFUSED);
        assert_eq!(child.finish(), EXIT_REFUSED);
        // Malformed bytes too.
        let mut child = Child::start(FakeSystem::new(), ROOMY, true);
        let sender = child.to_child.as_mut().unwrap();
        assert_eq!(sender.put(&[0xff; 64]), Put::Done);
        assert_eq!(child.process.wait_code(), EXIT_REFUSED);
        assert_eq!(child.finish(), EXIT_REFUSED);
    }

    #[test]
    fn the_child_opens_and_says_opened() {
        let mut child = Child::start(FakeSystem::new(), ROOMY, true);
        child.ask_to_open(START);
        assert_eq!(child.next_record(), Record::Opened { size: size() });
        assert_eq!(child.system.opens(), 1);
        assert_eq!(child.system.opened_device(), Some(FakeSystem::device()));
        assert!(!child.process.has_exited());
        assert_eq!(child.finish(), EXIT_CHANNEL_ENDED);
    }

    #[test]
    fn the_child_reports_a_failed_open_and_waits() {
        let busy = StageError::capture(CaptureErrorKind::Busy);
        let mut child = Child::start(FakeSystem::new().failing_open(busy), ROOMY, true);
        child.ask_to_open(START);
        assert_eq!(
            child.next_record(),
            Record::Failed {
                kind: CaptureErrorKind::Busy
            }
        );
        // It stays (the host ends it): no exit until the channel ends.
        assert!(!child.process.has_exited());
        assert_eq!(child.finish(), EXIT_CHANNEL_ENDED);
    }

    #[test]
    fn frames_cross_into_the_ring_with_their_capture_time() {
        let mut child = Child::start(FakeSystem::new(), ROOMY, true);
        child.ask_to_open(START);
        assert_eq!(child.next_record(), Record::Opened { size: size() });
        let picture = FakePicture::marker(Layout::Bgra, size());
        let region = Arc::clone(&child.region);
        let reader = Reader::new(region.words(), size()).unwrap();
        let mut last = (0, at(0));
        for (n, millis) in [(1, 5), (2, 6)] {
            reader.clear_wake_pending();
            child.system.deliver(&picture.picture(), at(millis));
            child.wait_frame();
            let peek = reader.peek(last.0, last.1, &|| NOW);
            assert_eq!(
                peek,
                Peek::Ready {
                    n,
                    time: at(millis),
                    epoch: 1
                }
            );
            let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
            assert_eq!(reader.copy(n, &mut out.frame_mut()), CopyOutcome::Copied);
            let copied = out.frame(garim_core::CaptureGeneration::next(), 0, at(0));
            assert!(
                copied
                    .plane()
                    .0
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| *pixel == [0x11, 0x22, 0x33, 0xFF])
            );
            last = (n, at(millis));
        }
        // A new generation of the camera is a new epoch in the ring.
        child
            .system
            .fail(StageError::capture(CaptureErrorKind::Timeout));
        reader.clear_wake_pending();
        child.system.deliver(&picture.picture(), at(7));
        child.wait_frame();
        assert_eq!(
            reader.peek(last.0, last.1, &|| NOW),
            Peek::Ready {
                n: 3,
                time: at(7),
                epoch: 2
            }
        );
        assert_eq!(child.finish(), EXIT_CHANNEL_ENDED);
    }

    #[test]
    fn a_mid_stream_failure_exits_4() {
        let mut child = Child::start(FakeSystem::new(), ROOMY, true);
        child.ask_to_open(START);
        assert_eq!(child.next_record(), Record::Opened { size: size() });
        child
            .system
            .fail(StageError::capture(CaptureErrorKind::NotFound));
        assert_eq!(
            child.next_record(),
            Record::Failed {
                kind: CaptureErrorKind::NotFound
            }
        );
        assert_eq!(child.process.wait_code(), EXIT_CAMERA_FAILED);
        assert_eq!(child.finish(), EXIT_CAMERA_FAILED);
    }

    /// Would hang if the channel thread waited on the camera thread.
    #[test]
    fn the_child_exits_1_when_its_channel_ends() {
        // Before anything was asked.
        let child = Child::start(FakeSystem::new(), ROOMY, true);
        assert_eq!(child.finish(), EXIT_CHANNEL_ENDED);
        // While the camera thread is inside an `open` that does not return.
        let mut child = Child::start(FakeSystem::new().gated(), ROOMY, true);
        child.ask_to_open(START);
        child.system.wait_opens(1);
        assert_eq!(child.finish(), EXIT_CHANNEL_ENDED);
        // While streaming.
        let mut child = Child::start(FakeSystem::new(), ROOMY, true);
        child.ask_to_open(START);
        assert_eq!(child.next_record(), Record::Opened { size: size() });
        assert_eq!(child.finish(), EXIT_CHANNEL_ENDED);
    }

    #[test]
    fn a_full_channel_drops_a_log_and_counts_it() {
        let process = FakeProcess::new();
        let (side, _to_child, mut from_child, _wake, _region, _probe) = side(&process, 2);
        let logger = side.logger();
        logger.log(0x0100, [1, 2, 3]);
        logger.log(0x0101, [4, 5, 6]);
        logger.log(0x0102, [7, 8, 9]);
        let mut decoder = Decoder::default();
        let mut next = || decoder.next(|into| from_child.take(into).ok());
        let line = |code, numbers| Decoded::Record(Record::Log { code, numbers });
        assert_eq!(next(), line(0x0100, [1, 2, 3]));
        assert_eq!(next(), line(0x0101, [4, 5, 6]));
        assert_eq!(next(), Decoded::Nothing);
        logger.log(0x0103, [10, 11, 12]);
        assert_eq!(next(), line(LOG_DROPPED, [1, 0, 0]));
        assert_eq!(next(), line(0x0103, [10, 11, 12]));
        assert!(!process.has_exited());
    }

    #[test]
    fn a_full_channel_on_another_record_ends_the_child() {
        // A backend thread's state report.
        let process = FakeProcess::new();
        let (side, _to_child, _from_child, _wake, _region, _probe) = side(&process, 0);
        let states = side.states();
        let reporting = process.spawn(move || states.report(ChildState::Disconnected));
        reporting.join().unwrap();
        assert_eq!(process.wait_code(), EXIT_CHANNEL_ENDED);
        // The camera thread's `Opened`.
        let mut child = Child::start(FakeSystem::new(), 0, true);
        child.ask_to_open(START);
        assert_eq!(child.process.wait_code(), EXIT_CHANNEL_ENDED);
        assert_eq!(child.finish(), EXIT_CHANNEL_ENDED);
    }

    #[test]
    fn a_panic_in_the_loop_exits_3() {
        let mut child = Child::start(FakeSystem::new().panicking_open(), ROOMY, true);
        child.ask_to_open(START);
        assert_eq!(child.process.wait_code(), EXIT_PANICKED);
        assert_eq!(child.finish(), EXIT_PANICKED);
    }

    #[test]
    fn the_first_ended_code_stands() {
        let cell = Cell::default();
        assert_eq!(cell.end(EXIT_REFUSED), EXIT_REFUSED);
        assert_eq!(cell.end(EXIT_PANICKED), EXIT_REFUSED);
        assert_eq!(cell.end(EXIT_CHANNEL_ENDED), EXIT_REFUSED);
        assert_eq!(cell.ended(), Some(EXIT_REFUSED));
    }

    /// A child whose camera thread stops between `run_until`'s return and
    /// its exit: the code returned, and the sender that lets it go on.
    fn held_after_return(
        system: FakeSystem,
        hardened: bool,
    ) -> (Child, mpsc::Receiver<u8>, mpsc::Sender<()>) {
        let (returned_tx, returned) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let child = Child::start_with(system, ROOMY, hardened, move |code| {
            let _ = returned_tx.send(code);
            let _ = held.recv();
            code
        });
        (child, returned, release)
    }

    /// The host ends the channel after `run_until` returned `code` and
    /// before the camera thread exits: the channel thread's exit is the
    /// first one recorded, and it must carry `code`, not the channel's 1.
    fn the_returned_code_stands_then_finish(
        mut child: Child,
        returned: &mpsc::Receiver<u8>,
        release: mpsc::Sender<()>,
        code: u8,
    ) {
        assert_eq!(returned.recv(), Ok(code));
        child.to_child = None;
        assert_eq!(child.process.wait_code(), code);
        drop(release);
        assert_eq!(child.finish(), code);
    }

    #[test]
    fn a_panics_3_stands_when_the_channel_ends_after_the_return() {
        let (mut child, returned, release) =
            held_after_return(FakeSystem::new().panicking_open(), true);
        child.ask_to_open(START);
        the_returned_code_stands_then_finish(child, &returned, release, EXIT_PANICKED);
    }

    #[test]
    fn a_refusals_2_stands_when_the_channel_ends_after_the_return() {
        let (child, returned, release) = held_after_return(FakeSystem::new(), false);
        the_returned_code_stands_then_finish(child, &returned, release, EXIT_REFUSED);
    }

    /// A child whose `run_until` returned 3 (a panicking open) and is held
    /// before its exit, with the host's receiving end dropped (its sender
    /// kept, so the channel thread does not end first): the code returned
    /// and the sender that lets it go on.
    fn panicked_with_a_dead_channel() -> (Child, mpsc::Sender<()>) {
        let (mut child, returned, release) =
            held_after_return(FakeSystem::new().panicking_open(), true);
        child.ask_to_open(START);
        assert_eq!(returned.recv(), Ok(EXIT_PANICKED));
        child.from_child = None;
        (child, release)
    }

    #[test]
    fn a_state_report_on_a_dead_channel_after_a_decided_code_ends_with_that_code() {
        let (child, release) = panicked_with_a_dead_channel();
        let states = child.states.clone();
        let reporting = child
            .process
            .spawn(move || states.report(ChildState::Disconnected));
        reporting.join().unwrap();
        assert_eq!(child.process.wait_code(), EXIT_PANICKED);
        drop(release);
        assert_eq!(child.finish(), EXIT_PANICKED);
    }

    #[test]
    fn a_log_on_a_dead_channel_after_a_decided_code_ends_with_that_code() {
        let (child, release) = panicked_with_a_dead_channel();
        let logger = child.logger.clone();
        let logging = child.process.spawn(move || logger.log(0x0100, [1, 2, 3]));
        logging.join().unwrap();
        assert_eq!(child.process.wait_code(), EXIT_PANICKED);
        drop(release);
        assert_eq!(child.finish(), EXIT_PANICKED);
        // A full channel only drops the line: the child goes on.
        let process = FakeProcess::new();
        let (side, _to_child, _from_child, _wake, _region, _probe) = side(&process, 0);
        side.logger().log(0x0100, [1, 2, 3]);
        assert!(!process.has_exited());
    }

    #[test]
    fn an_end_marks_the_cell_so_a_later_end_carries_its_code() {
        let codes = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&codes);
        let ender = Ender::new(Arc::new(move |code| {
            recorded.lock().unwrap().push(code);
            panic!("the child exits {code}");
        }));
        for code in [EXIT_CHANNEL_ENDED, EXIT_REFUSED] {
            let ending = ender.clone();
            assert!(std::thread::spawn(move || ending.end(code)).join().is_err());
        }
        assert_eq!(
            *codes.lock().unwrap(),
            [EXIT_CHANNEL_ENDED, EXIT_CHANNEL_ENDED]
        );
    }

    /// A sink that exited without marking the cell fails the direct check
    /// of the cell after the report; as a second check the camera thread,
    /// over a camera that stays open, returns only once the cell holds a
    /// code (the host's sender is kept until it has), so it would hang.
    #[test]
    fn the_sinks_end_with_1_when_nothing_was_decided() {
        let process = FakeProcess::new();
        let (side, mut to_child, mut from_child, mut wake, _region, _probe) = side(&process, ROOMY);
        let states = side.states();
        let ender = side.ender.clone();
        let exit = process.exit();
        let system = FakeSystem::new();
        let running = system.clone();
        let camera = process.spawn(move || exit(run_until(&running, side, true)));
        let mut asked = vec![Record::Start { value: START }];
        asked.extend(device_chunks(&FakeSystem::device()).unwrap());
        asked.push(Record::Open {
            size: size(),
            fps: std::num::NonZeroU32::MIN,
        });
        for record in asked {
            assert_eq!(to_child.put(&record.encode()), Put::Done);
        }
        // Streaming: `Opened` has come.
        let mut decoder = Decoder::default();
        loop {
            match decoder.next(|into| from_child.take(into).ok()) {
                Decoded::Record(record) => {
                    break assert_eq!(record, Record::Opened { size: size() });
                }
                Decoded::Nothing => {
                    wake.wait(LONG);
                }
                other => panic!("the child's channel gave {other:?}"),
            }
        }
        drop(from_child);
        let reporting = process.spawn(move || states.report(ChildState::Disconnected));
        reporting.join().unwrap();
        assert_eq!(ender.cell.ended(), Some(EXIT_CHANNEL_ENDED));
        assert_eq!(process.wait_code(), EXIT_CHANNEL_ENDED);
        camera.join().unwrap();
        drop(to_child);
    }

    #[test]
    fn state_reports_reach_the_host_as_records() {
        let mut child = Child::start(FakeSystem::new(), ROOMY, true);
        child.ask_to_open(START);
        assert_eq!(child.next_record(), Record::Opened { size: size() });
        let states = child.states.clone();
        let reporting = child.process.spawn(move || {
            states.report(ChildState::InterruptedBegan);
            states.report(ChildState::RuntimeError);
        });
        reporting.join().unwrap();
        assert_eq!(
            child.next_record(),
            Record::State {
                what: ChildState::InterruptedBegan
            }
        );
        assert_eq!(
            child.next_record(),
            Record::State {
                what: ChildState::RuntimeError
            }
        );
        child.logger.log(0x0100, [1, 0, 0]);
        assert_eq!(
            child.next_record(),
            Record::Log {
                code: 0x0100,
                numbers: [1, 0, 0]
            }
        );
        assert_eq!(child.finish(), EXIT_CHANNEL_ENDED);
    }
}
